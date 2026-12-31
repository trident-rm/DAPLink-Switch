//! Local EP0 management. Never send a DAP packet to a radio peer.
use super::*;
use crate::control::{matches_firmware, Packet, REQUEST, VALUE};
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::Usb::*,
        Foundation::{GENERIC_READ, GENERIC_WRITE},
    },
};

const DAP_GUID: GUID = GUID::from_u128(0xcdb3b5ad_293b_4663_aa36_1aae46463776);
pub(crate) struct Channel {
    usb: WINUSB_INTERFACE_HANDLE,
    _file: Handle,
}
impl Drop for Channel {
    fn drop(&mut self) {
        unsafe {
            WinUsb_Free(self.usb);
        }
    }
}

// Filter on the OS-enumerated parent of the selected disk, including its
// arrival stamp. Never enumerate by VID or choose the first serial match.
fn interface_path(port: &Port) -> Result<Vec<u16>> {
    let mut paths = Vec::new();
    let mut dev = 0;
    let mut child = 0;
    let mut id = [0u16; 512];
    let mi = format!(r"USB\VID_FAED&PID_{}&MI_00\", port.usb.pid);
    // SAFETY: CM receives NUL-terminated instance IDs and counts in WCHARs.
    unsafe {
        ensure!(
            port.arrival != 0
                && CM_Locate_DevNodeW(&mut dev, wide(&port.identity).as_ptr(), 0) == 0
                && arrival(dev) == port.arrival
                && Usb::windows(&port.identity, &location(dev)).as_ref() == Some(&port.usb)
                && CM_Get_Child(&mut child, dev, 0) == 0,
            "USB 连接已变化或无法定位。"
        );
        loop {
            ensure!(
                CM_Get_Device_IDW(child, id.as_mut_ptr(), 512, 0) == 0,
                "无法读取 USB 接口。"
            );
            if text(&id).to_ascii_uppercase().starts_with(&mi) {
                let mut n = 0;
                ensure!(
                    CM_Get_Device_Interface_List_SizeW(&mut n, &DAP_GUID, id.as_ptr(), 0) == 0
                        && (1..=32768).contains(&n),
                    "读取 WinUSB 接口长度失败。"
                );
                let mut buf = vec![0u16; n as usize];
                ensure!(
                    CM_Get_Device_Interface_ListW(&DAP_GUID, id.as_ptr(), buf.as_mut_ptr(), n, 0)
                        == 0,
                    "读取 WinUSB 接口失败。"
                );
                for path in buf.split(|v| *v == 0).filter(|v| !v.is_empty()) {
                    let mut path = path.to_vec();
                    path.push(0);
                    paths.push(path);
                }
            }
            let mut next = 0;
            if CM_Get_Sibling(&mut next, child, 0) != 0 {
                break;
            }
            child = next;
        }
    }
    ensure!(paths.len() == 1, "未找到唯一的本机管理接口。");
    Ok(paths.remove(0))
}

impl Channel {
    pub(crate) fn open(port: &Port) -> Result<Option<Self>> {
        let path = interface_path(port)?;
        // SAFETY: file outlives WinUSB; all transfers are synchronous and
        // buffers remain allocated until the corresponding call returns.
        unsafe {
            let raw = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error().into());
            }
            let file = Handle(raw);
            let mut usb = null_mut();
            if WinUsb_Initialize(file.0, &mut usb) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let channel = Self { usb, _file: file };
            let mut desc = [0u8; 18];
            let mut count = 0;
            ensure!(
                WinUsb_GetDescriptor(usb, 1, 0, 0, desc.as_mut_ptr(), 18, &mut count) != 0
                    && count == 18,
                "无法读取 USB 描述符。"
            );
            let field = |i: usize| u16::from_le_bytes([desc[i], desc[i + 1]]);
            if !matches_firmware(port, field(8), field(10), field(12)) {
                return Ok(None);
            }
            Ok(Some(channel))
        }
    }

    fn transfer(&self, direction: u8, packet: &mut Packet) -> Result<()> {
        let mut count = 0;
        let setup = WINUSB_SETUP_PACKET {
            RequestType: direction,
            Request: REQUEST,
            Value: VALUE,
            Index: 0,
            Length: 16,
        };
        // SAFETY: initialized handle; null OVERLAPPED means synchronous completion.
        let ok = unsafe {
            WinUsb_ControlTransfer(self.usb, setup, packet.as_mut_ptr(), 16, &mut count, null())
        };
        if ok == 0 {
            return Err(io::Error::last_os_error().into());
        }
        ensure!(count == 16, "管理响应长度异常。");
        Ok(())
    }

    pub(crate) fn read(&self) -> Result<Packet> {
        let mut reply = [0; 16];
        self.transfer(0xc1, &mut reply)?;
        Ok(reply)
    }

    pub(crate) fn send(&self, packet: &Packet) -> Result<()> {
        let mut data = *packet;
        self.transfer(0x41, &mut data)
    }
}
