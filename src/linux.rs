//! Only accept actual FAT block devices. Walk from major:minor to the nearest USB parent.
use crate::{engine::Host, files::Port, usb::Usb};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

pub(crate) mod authorize;
pub mod mount;

const MOUNTINFO: &str = "/proc/self/mountinfo";
const SYS_BLOCK: &str = "/sys/dev/block";

pub struct System;
impl Host for System {
    fn activate(
        &self,
        port: &Port,
        previous: &crate::config::Config,
        expected: &[u8],
    ) -> Result<Option<String>> {
        mount::activate_cli(port, previous, expected)
    }

    fn label(&self) -> &'static str {
        "Linux USB"
    }
    fn scan(&self) -> Result<Vec<Port>> {
        scan(
            &fs::read(MOUNTINFO).context("无法读取 Linux 挂载信息。")?,
            Path::new(SYS_BLOCK),
        )
    }
    fn mount_hint(&self, ports: &[Port]) -> String {
        mount::hint(Path::new(SYS_BLOCK), ports)
    }
}

fn decode(bytes: &[u8]) -> Option<PathBuf> {
    let mut buf = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let oct = std::str::from_utf8(bytes.get(i + 1..i + 4)?).ok()?;
            buf.push(u8::from_str_radix(oct, 8).ok()?);
            i += 4;
        } else {
            buf.push(bytes[i]);
            i += 1;
        }
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(buf));
    path.is_absolute().then_some(path)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    dev: u64,
    path: PathBuf,
    usb: Usb,
    connection: Option<String>,
    diskseq: Option<u64>,
}

impl Block {
    fn identified(&self) -> bool {
        self.connection.is_some() || self.diskseq.is_some()
    }

    // An unmounted snapshot carries the connection identity only. It cannot
    // be used for I/O until a fresh mount has been checked.
    fn port(&self) -> Port {
        Port {
            usb: self.usb.clone(),
            connection: self.connection.clone(),
            diskseq: self.diskseq,
            identity: self.path.to_string_lossy().into_owned(),
            dev: Some(self.dev),
            ..Port::default()
        }
    }
}

fn device_number(key: &str) -> Option<u64> {
    let (major, minor) = key.split_once(':')?;
    Some(libc::makedev(major.parse().ok()?, minor.parse().ok()?) as u64)
}

// A bus address can be reused. Include the lifetime of the USB device node,
// not the mount ID, so remounting a still-connected probe preserves undo.
fn connection(usb: &Path) -> Option<String> {
    let number = |key: &str| {
        fs::read_to_string(usb.join(key))
            .ok()?
            .trim()
            .parse::<u16>()
            .ok()
    };
    let (bus, dev) = (number("busnum")?, number("devnum")?);
    let node = fs::metadata(format!("/dev/bus/usb/{bus:03}/{dev:03}")).ok()?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(format!(
        "{}-{bus}-{dev}-{}-{}-{}",
        boot.trim(),
        node.ino(),
        node.ctime(),
        node.ctime_nsec()
    ))
}

fn usb_parent(path: &Path) -> Option<&Path> {
    path.ancestors().find(|d| d.join("idVendor").is_file())
}

pub(crate) fn usb_device(port: &Port) -> Result<nusb::DeviceInfo> {
    let parent = usb_parent(Path::new(&port.identity)).context("无法定位配置盘的 USB 父设备。")?;
    ensure!(
        parent.file_name().and_then(|n| n.to_str()) == Some(&port.usb.bus_id)
            && port.connection.is_some()
            && connection(parent) == port.connection,
        "配置盘的 USB 连接已变化。"
    );
    Ok(nusb::DeviceInfo::from_sysfs_path(parent)?)
}

// A hot switch normally keeps the volume mounted, but a radio error can
// trigger a firmware reset. Flush pending FAT metadata on this volume only.
pub(crate) fn sync_volume(port: &Port) -> Result<()> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&port.root)?;
    ensure!(Some(dir.metadata()?.dev()) == port.dev, "配置盘已变化。");
    // SAFETY: the directory descriptor remains open throughout syncfs.
    if unsafe { libc::syncfs(dir.as_raw_fd()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("无法同步配置盘。");
    }
    Ok(())
}

// Partitions share their parent disk's sequence number. Keep the original
// path and device number as well to distinguish partitions.
fn diskseq(path: &Path) -> Option<u64> {
    let disk = if path.join("partition").is_file() {
        path.parent()?
    } else {
        path
    };
    fs::read_to_string(disk.join("diskseq"))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|&seq| seq != 0)
}

fn block(sys: &Path, dev: u64) -> Option<Block> {
    let key = format!("{}:{}", libc::major(dev), libc::minor(dev));
    let path = fs::canonicalize(sys.join(key)).ok()?;
    let usb = usb_parent(&path)?;
    let field = |name: &str| {
        fs::read_to_string(usb.join(name))
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
    };
    let identity = Usb::probe(
        &field("idVendor")?,
        &field("idProduct")?,
        &field("serial")?,
        usb.file_name()?.to_str()?,
    )?;
    let connection = connection(usb);
    Some(Block {
        dev,
        diskseq: diskseq(&path),
        path,
        usb: identity,
        connection,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Mount {
    id: u64,
    dev: u64,
    root: PathBuf,
    fat_volume: bool,
    readonly: bool,
}

impl Mount {
    fn parse(line: &[u8]) -> Option<Self> {
        let f: Vec<_> = line.split(|b| *b == b' ').collect();
        let sep = f.iter().position(|v| *v == b"-")?;
        if sep < 6 || f.len() < sep + 4 {
            return None;
        }
        let ro = |x: &[u8]| x.split(|b| *b == b',').any(|v| v == b"ro");
        Some(Self {
            id: std::str::from_utf8(f[0]).ok()?.parse().ok()?,
            dev: device_number(std::str::from_utf8(f[2]).ok()?)?,
            root: decode(f[4])?,
            fat_volume: f[3] == b"/" && matches!(f[sep + 1], b"vfat" | b"msdos" | b"exfat"),
            readonly: ro(f[5]) || ro(f[sep + 3]),
        })
    }

    fn port(&self, sys: &Path) -> Option<Port> {
        if !self.fat_volume {
            return None;
        }
        let disk = block(sys, self.dev)?;
        Some(Port {
            root: self.root.clone(),
            arrival: self.id,
            readonly: self.readonly,
            ..disk.port()
        })
    }
}

fn mounts(input: &[u8]) -> impl Iterator<Item = Mount> + '_ {
    input.split(|b| *b == b'\n').filter_map(Mount::parse)
}

fn scan(input: &[u8], sys: &Path) -> Result<Vec<Port>> {
    anyhow::ensure!(
        sys.is_dir(),
        "找不到 sysfs 块设备目录。请检查 Linux 的 USB 存储支持。"
    );
    Ok(mounts(input).filter_map(|m| m.port(sys)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Demo, Engine};
    use std::os::unix::{fs::symlink, fs::MetadataExt};
    #[test]
    fn disk_sequence_identifies_the_whole_disk_across_mounts() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let disk = tmp.path();
        let partition = disk.join("sdb1");
        fs::create_dir(&partition)?;
        fs::write(partition.join("partition"), "1\n")?;
        assert_eq!(diskseq(&disk.join("missing")), None);
        for (value, expected) in [("0", None), ("bad", None), ("42\n", Some(42))] {
            fs::write(disk.join("diskseq"), value)?;
            assert_eq!(diskseq(disk), expected);
            assert_eq!(diskseq(&partition), expected);
        }
        Ok(())
    }
    #[test]
    fn mount_identity_and_volume_device_guard() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let sys = tmp.path().join("sys");
        let usb = tmp.path().join("1-5.3");
        let block = usb.join("host/block/sdb/sdb1");
        fs::create_dir_all(&block)?;
        fs::create_dir(&sys)?;
        fs::write(usb.join("idVendor"), "FAED\n")?;
        fs::write(usb.join("idProduct"), "4874\n")?;
        fs::write(usb.join("serial"), "0000DeAf\n")?;
        let demo = Demo::create(tmp.path())?;
        let dev = demo.0.metadata()?.dev();
        let num = format!("{}:{}", libc::major(dev), libc::minor(dev));
        symlink(&block, sys.join(&num))?;
        let mount = demo.0.to_str().unwrap().replace(' ', r"\040");
        let m = format!("52 2 {num} / {mount} rw,nosuid,nodev shared:3 - vfat /dev/sdb1 rw\n");
        let ps = scan(m.as_bytes(), &sys)?;
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].usb.serial, "0000DEAF");
        assert_eq!(ps[0].root, demo.0);
        let mut p = ps[0].clone();
        p.verify_marker()?;
        p.dev = Some(dev + 1);
        assert!(p.bytes().is_err());
        assert!(scan(m.replace("vfat", "ext4").as_bytes(), &sys)?.is_empty());
        assert!(scan(m.replace("vfat", "9p").as_bytes(), &sys)?.is_empty());
        assert!(scan(m.replace("rw,", "ro,").as_bytes(), &sys)?[0].readonly);
        assert!(scan(m.replace(" / ", " /dir ").as_bytes(), &sys)?.is_empty());
        struct Fake<'a>(&'a str, &'a Path);
        impl Host for Fake<'_> {
            fn label(&self) -> &'static str {
                "fake"
            }
            fn scan(&self) -> Result<Vec<Port>> {
                scan(self.0.as_bytes(), self.1)
            }
        }
        let h = Fake(&m, &sys);
        let e = Engine {
            home: tmp.path().join("state"),
            host: &h,
        };
        let state = e.state()?;
        e.switch(
            &crate::usb::Filter::default(),
            &state.devices[0],
            crate::engine::Action::Set(state.profiles[2].clone()),
        )?;
        assert_eq!(e.state()?.devices[0].address, "1af12ab7");
        fs::write(usb.join("idVendor"), "abcd")?;
        assert!(scan(m.as_bytes(), &sys)?.is_empty());
        Ok(())
    }
    #[test]
    fn symlinks_are_never_opened() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let demo = Demo::create(tmp.path())?;
        let p = demo.scan()?.remove(0);
        fs::rename(p.path(), demo.0.join("real"))?;
        symlink("real", p.path())?;
        assert!(p.bytes().is_err());
        assert!(crate::files::locked_conf(&p).is_err());
        Ok(())
    }
}
