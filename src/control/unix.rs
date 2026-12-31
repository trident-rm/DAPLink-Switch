//! Claim only the probe's management interface. Leave storage and CDC alone.
use super::{matches_firmware, Packet, REQUEST, VALUE};
use crate::{files::Port, platform};
use anyhow::{ensure, Context, Result};
use nusb::{
    transfer::{ControlIn, ControlOut, ControlType, Recipient},
    Interface, MaybeFuture,
};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(500);

pub(super) struct Channel(Interface);

impl Channel {
    pub(super) fn open(port: &Port) -> Result<Option<Self>> {
        let info = platform::usb_device(port)?;
        ensure!(
            info.serial_number()
                .is_some_and(|s| s.eq_ignore_ascii_case(&port.usb.serial)),
            "USB 序列号已变化。"
        );
        if !matches_firmware(
            port,
            info.vendor_id(),
            info.product_id(),
            info.device_version(),
        ) {
            return Ok(None);
        }
        let device = info
            .open()
            .wait()
            .context("无法打开探针，请检查 USB 访问权限。")?;
        let desc = device.device_descriptor();
        ensure!(
            matches_firmware(
                port,
                desc.vendor_id(),
                desc.product_id(),
                desc.device_version()
            ) && platform::usb_device(port)?.id() == info.id(),
            "USB 设备或固件已变化。"
        );
        let iface = device
            .claim_interface(0)
            .wait()
            .context("无法独占 USB 接口 0，请退出调试器。")?;
        Ok(Some(Self(iface)))
    }

    pub(super) fn read(&self) -> Result<Packet> {
        let reply = self
            .0
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Interface,
                    request: REQUEST,
                    value: VALUE,
                    index: 0,
                    length: 16,
                },
                TIMEOUT,
            )
            .wait()?;
        reply.as_slice().try_into().context("管理响应长度异常。")
    }

    pub(super) fn send(&self, packet: &Packet) -> Result<()> {
        self.0
            .control_out(
                ControlOut {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Interface,
                    request: REQUEST,
                    value: VALUE,
                    index: 0,
                    data: packet,
                },
                TIMEOUT,
            )
            .wait()?;
        Ok(())
    }
}
