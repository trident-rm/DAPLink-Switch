//! Resolve each mounted FAT volume's BSD name in IOKit and walk its own parents.
use crate::{config, engine::Host, files::Port, usb::Usb};
use anyhow::{ensure, Context, Result};
use nusb::MaybeFuture;
use std::{
    ffi::{c_void, CStr, CString, OsString},
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::PathBuf,
    ptr::{null, null_mut},
};

type Ref = *const c_void;
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOBSDNameMatching(main: u32, options: u32, name: *const libc::c_char) -> Ref;
    fn IOServiceGetMatchingService(main: u32, matching: Ref) -> u32;
    fn IORegistryEntryGetParentEntry(
        entry: u32,
        plane: *const libc::c_char,
        parent: *mut u32,
    ) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: Ref, alloc: Ref, options: u32) -> Ref;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
    fn IOObjectRelease(item: u32) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFStringCreateWithCString(alloc: Ref, s: *const libc::c_char, encoding: u32) -> Ref;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(s: Ref, buf: *mut libc::c_char, n: isize, encoding: u32) -> bool;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(value: Ref, kind: isize, target: *mut c_void) -> bool;
}

struct Node(u32);
struct Property(Ref);
impl Drop for Node {
    fn drop(&mut self) {
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}
impl Drop for Property {
    fn drop(&mut self) {
        unsafe {
            CFRelease(self.0);
        }
    }
}
const UTF8: u32 = 0x08000100;

impl Node {
    fn prop(&self, k: &CStr) -> Option<Property> {
        // SAFETY: CF Create functions return owned references; only wrap non-null results.
        unsafe {
            let raw = CFStringCreateWithCString(null(), k.as_ptr(), UTF8);
            if raw.is_null() {
                return None;
            }
            let key = Property(raw);
            let value = IORegistryEntryCreateCFProperty(self.0, key.0, null(), 0);
            if value.is_null() {
                None
            } else {
                Some(Property(value))
            }
        }
    }
    fn number(&self, key: &CStr) -> Option<i64> {
        let val = self.prop(key)?;
        // A locationID can use the full unsigned 32-bit range.
        let mut n = 0i64;
        unsafe {
            (CFGetTypeID(val.0) == CFNumberGetTypeID()
                && CFNumberGetValue(val.0, 4, (&mut n as *mut i64).cast()))
            .then_some(n)
        }
    }
    fn serial(&self) -> Option<String> {
        let val = self
            .prop(c"USB Serial Number")
            .or_else(|| self.prop(c"kUSBSerialNumberString"))?;
        let mut buf = [0i8; 128];
        unsafe {
            if CFGetTypeID(val.0) != CFStringGetTypeID()
                || !CFStringGetCString(val.0, buf.as_mut_ptr(), 128, UTF8)
            {
                return None;
            }
            let serial = CStr::from_ptr(buf.as_ptr())
                .to_str()
                .ok()?
                .to_ascii_uppercase();
            config::serial_ok(&serial).then_some(serial)
        }
    }
    fn parent(&self) -> Option<Node> {
        let mut p = 0;
        if unsafe { IORegistryEntryGetParentEntry(self.0, c"IOService".as_ptr(), &mut p) } != 0
            || p == 0
        {
            return None;
        }
        Some(Node(p))
    }
}

fn boot_session() -> Option<String> {
    let mut data = [0u8; 64];
    let mut len = data.len();
    // SAFETY: sysctl writes at most len bytes to the supplied buffer.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            data.as_mut_ptr().cast(),
            &mut len,
            null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let uuid = CStr::from_bytes_until_nul(&data).ok()?.to_str().ok()?;
    (uuid.len() == 36).then(|| uuid.to_string())
}

fn identity(bsd: &[u8]) -> Option<(Usb, u64)> {
    if !bsd.starts_with(b"/dev/disk") {
        return None;
    }
    let name = CString::new(&bsd[5..]).ok()?;
    let query = unsafe { IOBSDNameMatching(0, 0, name.as_ptr()) };
    if query.is_null() {
        return None;
    }
    // IOServiceGetMatchingService consumes the matching dictionary.
    let raw = unsafe { IOServiceGetMatchingService(0, query) };
    if raw == 0 {
        return None;
    }
    let mut node = Node(raw);
    for _ in 0..24 {
        if let (Some(v), Some(p)) = (node.number(c"idVendor"), node.number(c"idProduct")) {
            if v != 0xfaed || !matches!(p, 0x4873 | 0x4874) {
                return None;
            }
            if let Some(sn) = node.serial() {
                let mut id = 0;
                if unsafe { IORegistryEntryGetRegistryEntryID(node.0, &mut id) } != 0 {
                    return None;
                }
                let location = node
                    .number(c"locationID")
                    .filter(|n| *n != 0)
                    .map(|n| format!("{:08x}", n as u32))
                    .unwrap_or_default();
                let usb = Usb::probe("FAED", &format!("{p:04x}"), &sn, &location)?;
                return Some((usb, id));
            }
        }
        node = node.parent()?;
    }
    None
}
fn bytes(arr: &[libc::c_char]) -> Vec<u8> {
    arr.iter()
        .take_while(|x| **x != 0)
        .map(|x| *x as u8)
        .collect()
}

pub(crate) fn usb_device(port: &Port) -> Result<nusb::DeviceInfo> {
    // The registry ID identifies this connection, even with duplicate serials.
    let location = u32::from_str_radix(&port.usb.bus_id, 16)?;
    nusb::list_devices()
        .wait()?
        .find(|d| d.registry_entry_id() == port.arrival && d.location_id() == location)
        .context("找不到配置盘对应的 USB 连接。")
}

pub(crate) fn unmount_for_restart(port: &Port) -> Result<()> {
    let bsd = port.identity.as_bytes();
    ensure!(
        identity(bsd) == Some((port.usb.clone(), port.arrival)),
        "配置盘身份已变化。"
    );
    // Unmount this FAT volume, without ejecting its composite USB parent.
    let result = std::process::Command::new("/usr/sbin/diskutil")
        .args(["unmount", &port.identity])
        .output()?;
    ensure!(
        result.status.success(),
        "无法卸载配置盘，请关闭占用文件的程序。"
    );
    ensure!(
        identity(bsd) == Some((port.usb.clone(), port.arrival))
            && !System.scan()?.iter().any(|p| p.usb == port.usb),
        "卸载后无法确认 USB 连接或配置盘状态。"
    );
    Ok(())
}

pub struct System;
impl Host for System {
    fn activate(
        &self,
        port: &Port,
        previous: &config::Config,
        expected: &[u8],
    ) -> Result<Option<String>> {
        crate::control::activate(port, previous, expected)
    }

    fn label(&self) -> &'static str {
        "macOS USB"
    }
    fn scan(&self) -> Result<Vec<Port>> {
        let mut ptr = null_mut();
        // Scans run serially. Copy all needed fields before the next getmntinfo call.
        let n = unsafe { libc::getmntinfo(&mut ptr, libc::MNT_NOWAIT) };
        ensure!(n > 0 && !ptr.is_null(), "macOS 无法枚举已挂载宗卷。");
        let mounts = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
        let mut ports = Vec::new();
        for v in mounts {
            let root = bytes(&v.f_mntonname);
            if !root.starts_with(b"/Volumes/")
                || !matches!(bytes(&v.f_fstypename).as_slice(), b"msdos" | b"exfat")
            {
                continue;
            }
            let bsd = bytes(&v.f_mntfromname);
            let Some((usb, arrival)) = identity(&bsd) else {
                continue;
            };
            let root = PathBuf::from(OsString::from_vec(root));
            let Ok(meta) = root.symlink_metadata() else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            ports.push(Port {
                root,
                usb,
                connection: boot_session().map(|boot| format!("{boot}-{arrival}")),
                identity: String::from_utf8_lossy(&bsd).into_owned(),
                arrival,
                dev: Some(meta.dev()),
                readonly: v.f_flags & libc::MNT_RDONLY as u32 != 0,
            });
        }
        Ok(ports)
    }
}
