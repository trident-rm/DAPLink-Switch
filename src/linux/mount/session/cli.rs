//! One-shot CLI writes use the same locked volume access as the TUI.
use super::{
    automatic, Action, Batch, Block, Change, Device, Filter, MountStatus, Outcome, Probe, Session,
    State, Volumes,
};
use crate::linux::{authorize, mount::interactive};
use anyhow::{bail, ensure, Context, Result};
use std::{path::Path, sync::atomic::AtomicBool};

pub fn write(
    home: &Path,
    filter: &Filter,
    json: bool,
    action: Change,
    check: impl FnOnce(&Device) -> Result<()>,
) -> Result<(Outcome, State)> {
    let prompt = || {
        ensure!(
            interactive(json),
            "需要 sudo 授权。请先在交互终端运行 sudo -v 或 dap mount。"
        );
        authorize::sudo()
    };
    Session::new(home, filter, &AtomicBool::new(false)).write_with(action, check, prompt, automatic)
}

impl Session<'_> {
    // CLI writes have no preview. Read, check and write on the same mount,
    // then return the reading captured before releasing it.
    pub(super) fn write_with(
        mut self,
        action: Change,
        check: impl FnOnce(&Device) -> Result<()>,
        mut prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<(Outcome, State)> {
        self.cli_write = true;
        let inventory = self.inventory()?;
        let [probe] = inventory.probes.as_slice() else {
            bail!("未能唯一确定配置盘。{}", inventory.warnings.join(" "));
        };
        let mut batch = Batch {
            prompt: Some(&mut prompt),
            run: &mut run,
        };
        let (lock, mut visit) = self.open(probe, &mut batch)?;
        // Defer both precondition and write errors until cleanup completes.
        let before = visit.read(&self.engine());
        let result =
            check(&before).and_then(|()| visit.switch(&self, &mut batch, &lock, before, action));
        let (_, mut device) = self.finish(probe, visit, lock, &mut batch);
        let outcome = if let Some(owned) = self.pending.first() {
            let issue = format!(
                "{} 解除占用并核对挂载点后，运行 dap unmount --busid {} 重试卸载。",
                owned.error, owned.disk.usb.bus_id
            );
            let mut out = result.with_context(|| issue.clone())?;
            out.unmount_failed = true;
            out.message.push_str(&format!(" {issue}"));
            device.mount = MountStatus::UnmountFailed;
            device.ready = false;
            device.drive = owned.mount.root.display().to_string();
            device.issue = issue;
            out
        } else {
            let mut out = result?;
            self.refresh_mount(probe, &mut device);
            if !device.ready {
                out.message.push_str(&format!(" {}", device.issue));
            } else if device.mount == MountStatus::Unmounted {
                out.message.push_str(" 配置盘已卸载。");
            } else {
                out.message.push_str(" 拔线前请用原工具卸载配置盘。");
            }
            out
        };
        let mut state = self.engine().local_state();
        device.match_profiles(&state.profiles);
        state.devices.push(device);
        Ok((outcome, state))
    }

    // Another program can mount the new connection before we do. Only
    // inspect its identity and mount metadata, never adopt it for cleanup.
    fn refresh_mount(&self, original: &Probe, device: &mut Device) {
        let current = self.inventory().ok().and_then(|inventory| {
            inventory
                .probes
                .into_iter()
                .find(|p| p.disk.usb == original.disk.usb)
        });
        if current.as_ref().map(|p| &p.disk) != Some(&original.disk) {
            device.undo = Default::default();
        }
        // Keep the last confirmed mount status on a scan error. A failed
        // lookup doesn't prove that a borrowed mount was released.
        let latest = current.as_ref().unwrap_or(original);
        device.port = latest.port();
        device.drive = device.port.root.display().to_string();
        device.mount = if latest.mounted.is_some() {
            MountStatus::Existing
        } else {
            MountStatus::Unmounted
        };
        if current.is_none() {
            device.ready = false;
            device.issue = "无法确认当前连接，拔线前请核对配置盘挂载状态。".into();
        } else if device.port.readonly {
            device.ready = false;
            device.issue = "配置盘为只读。拔线前请用原工具卸载。".into();
        }
    }
}
