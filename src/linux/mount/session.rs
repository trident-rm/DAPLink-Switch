//! Mounts owned by one interactive session. The USB key identifies a probe,
//! while the mount ID distinguishes successive mounts at its dedicated path.
use super::{
    block, candidates, ids, Action, Block, Filter, Mode, Mount, Port, Request, Volumes, NO_DISK,
};
use crate::{
    engine::{Engine, Host, MountStatus, State},
    files,
};
use anyhow::{bail, ensure, Result};
use std::{
    fmt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug)]
pub(super) struct PasswordRequired;

impl fmt::Display for PasswordRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("需要 sudo 授权。")
    }
}

impl std::error::Error for PasswordRequired {}

pub(super) fn password_required(stderr: &[u8]) -> bool {
    // Automatic commands run with LC_ALL=C. Never retry a mount/umount
    // error as an authentication failure.
    String::from_utf8_lossy(stderr).lines().any(|line| {
        (line.starts_with("sudo:") || line.starts_with("sudo-rs:"))
            && line.contains("a password is required")
    })
}

// Release the session lock for the prompt, then repeat selection and all
// identity checks. One prompt per batch even if several probes need it.
fn authorized<T>(
    mut operation: impl FnMut() -> Result<T>,
    prompt: &mut Option<impl FnMut() -> Result<()>>,
) -> Result<T> {
    match operation() {
        Err(err) if err.is::<PasswordRequired>() => {
            let Some(mut ask) = prompt.take() else {
                return Err(err);
            };
            ask()?;
            operation()
        }
        other => other,
    }
}

#[derive(Default)]
struct Inventory {
    ports: Vec<Port>,
    missing: Vec<Block>,
    warnings: Vec<String>,
}

struct Owned {
    disk: Block,
    mount: Mount,
}

impl Owned {
    fn matches(&self, port: &Port) -> bool {
        self.mount.id == port.arrival
            && self.mount.root == port.root
            && Some(self.mount.dev) == port.dev
            && self.disk.usb == port.usb
            && self.disk.connection == port.connection
            && self.disk.path == Path::new(&port.identity)
    }
}

pub struct Session<'a> {
    home: &'a Path,
    filter: &'a Filter,
    closing: &'a AtomicBool,
    volumes: Volumes<'a>,
    uid: u32,
    owned: Vec<Owned>,
    failures: Vec<(Block, String)>,
}

// Recheck the full set of candidates during Engine::switch as well. An
// unmounted second probe can invalidate an explicit selector mid-preview.
impl Host for Session<'_> {
    fn label(&self) -> &'static str {
        "Linux USB"
    }

    fn scan(&self) -> Result<Vec<Port>> {
        Ok(self.inventory()?.ports)
    }
}

impl<'a> Session<'a> {
    pub fn new(home: &'a Path, filter: &'a Filter, closing: &'a AtomicBool) -> Self {
        Self {
            home,
            filter,
            closing,
            volumes: Volumes::system(home),
            uid: ids().0,
            owned: Vec::new(),
            failures: Vec::new(),
        }
    }

    pub fn engine(&self) -> Engine<'_> {
        Engine {
            home: self.home.to_owned(),
            host: self,
        }
    }

    fn inventory(&self) -> Result<Inventory> {
        let v = &self.volumes;
        let mut disks = candidates(v.sys)?;
        disks.retain(|d| self.filter.matches(&d.usb));
        ensure!(
            !self.filter.active() || disks.len() == 1,
            "USB 筛选条件匹配 {} 个设备或分区，请唯一指定设备。",
            disks.len()
        );
        let mut result = Inventory::default();
        if disks.is_empty() {
            result.warnings.push(NO_DISK.into());
            return Ok(result);
        }
        let table = v.table()?;
        for disk in &disks {
            if disks.iter().filter(|b| b.usb == disk.usb).count() != 1 {
                let warning = format!("Bus {} 对应多个分区，已跳过。", disk.usb.bus_id);
                if !result.warnings.contains(&warning) {
                    result.warnings.push(warning);
                }
                continue;
            }
            match self.mounted(disk, &table) {
                Ok(Some(port)) => result.ports.push(port),
                Ok(None) => result.missing.push(disk.clone()),
                Err(e) => result
                    .warnings
                    .push(format!("Bus {} {e:#}", disk.usb.bus_id)),
            }
        }
        Ok(result)
    }

    fn mounted(&self, disk: &Block, table: &[Mount]) -> Result<Option<Port>> {
        let v = &self.volumes;
        let root = v.root(self.uid, &disk.usb)?;
        let Some(m) = Volumes::lookup(table, Some(disk.dev), &root)?.filter(|m| m.dev == disk.dev)
        else {
            // Includes old mounts at this path. Only apply() can clean one.
            return Ok(None);
        };
        if m.root == root {
            v.registered(self.uid, &disk.usb, m, Some(disk))?;
        } else {
            ensure!(
                v.managed(self.uid, &m.root).is_none(),
                "设备号指向其他探针的挂载点。"
            );
        }
        Ok(Some(v.port(disk, m)?))
    }

    pub fn refresh(&mut self, retry: bool, prompt: impl FnMut() -> Result<()>) -> Result<State> {
        self.refresh_with(retry, prompt, |v, op, disk, root| {
            v.execute(op, disk, root, Mode::Automatic)
        })
    }

    fn refresh_with(
        &mut self,
        retry: bool,
        prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<State> {
        let mut inventory = self.inventory()?;
        self.failures
            .retain(|(disk, _)| !retry && inventory.missing.contains(disk));
        let mut prompt = Some(prompt);
        let mut attempted = false;
        for disk in &inventory.missing {
            if self.closing.load(Ordering::Relaxed) {
                break;
            }
            if self.failures.iter().any(|(failed, _)| failed == disk) {
                continue;
            }
            attempted = true;
            let usb = &disk.usb;
            let exact = Filter {
                serial: Some(usb.serial.clone()),
                bus_id: Some(usb.bus_id.clone()),
                vid: Some(usb.vid.clone()),
                pid: Some(usb.pid.clone()),
            };
            let filter = if self.filter.active() {
                self.filter
            } else {
                &exact
            };
            let v = &self.volumes;
            let result = authorized(
                || {
                    let _lock = files::session_lock(self.home)?;
                    v.apply(
                        Request::Mount {
                            no_auto_unmount: false,
                        },
                        filter,
                        self.uid,
                        Some(disk),
                        |op, disk, root| run(v, op, disk, root),
                    )
                },
                &mut prompt,
            );
            match result {
                Ok((_, Some(mount))) => {
                    // Reconnecting on the same port can replace our stale mount.
                    self.owned.retain(|old| old.mount.root != mount.root);
                    self.owned.push(Owned {
                        disk: disk.clone(),
                        mount,
                    });
                }
                Ok((_, None)) => {}
                Err(e) => self.failures.push((
                    disk.clone(),
                    format!("Bus {} 自动挂载失败，按 R 重试。{e:#}", usb.bus_id),
                )),
            }
        }
        if attempted {
            inventory = self.inventory()?;
        }
        let mut state = self.engine().inspect(&inventory.ports);
        for device in &mut state.devices {
            device.mount = if self.owned.iter().any(|o| o.matches(&device.port)) {
                MountStatus::UnmountOnExit
            } else {
                MountStatus::Existing
            };
        }
        for (_, message) in &self.failures {
            state.warning.push_str(message);
        }
        state.warning.push_str(&inventory.warnings.join(" "));
        Ok(state)
    }

    pub fn close(self, prompt: impl FnMut() -> Result<()>) -> Result<()> {
        self.close_with(
            prompt,
            |v, op, disk, root| v.execute(op, disk, root, Mode::Automatic),
            |message| anstream::println!("{}", crate::cli::clean(message)),
        )
    }

    fn close_with(
        self,
        prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
        mut report: impl FnMut(&str),
    ) -> Result<()> {
        let mut prompt = Some(prompt);
        let mut failures = Vec::new();
        let v = &self.volumes;
        for owned in &self.owned {
            let usb = &owned.disk.usb;
            let result = authorized(
                || {
                    let _lock = files::session_lock(self.home)?;
                    v.release(self.uid, owned, |op, disk, root| run(v, op, disk, root))
                },
                &mut prompt,
            );
            match result {
                Ok(()) => report(&format!("Bus {} 配置盘已卸载。", usb.bus_id)),
                Err(e) => failures.push(format!(
                    "Bus {} {}。{e:#}",
                    usb.bus_id,
                    owned.mount.root.display()
                )),
            }
        }
        if !failures.is_empty() {
            bail!("自动卸载未完成，请勿拔线。{}", failures.join(" "));
        }
        Ok(())
    }
}

impl Volumes<'_> {
    fn release(
        &self,
        uid: u32,
        owned: &Owned,
        mut run: impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<()> {
        let m = &owned.mount;
        let usb = &owned.disk.usb;
        let table = self.table()?;
        ensure!(self.root(uid, usb)? == m.root, "专用挂载点已变化。");
        let Some(current) = Self::lookup(&table, Some(m.dev), &m.root)? else {
            return Ok(()); // Already unmounted elsewhere.
        };
        ensure!(current == m, "挂载已被替换，取消自动卸载。");
        let live = block(self.sys, m.dev);
        if let Some(disk) = &live {
            ensure!(disk == &owned.disk, "设备已变化，取消自动卸载。");
        }
        ensure!(
            self.registered(uid, usb, m, live.as_ref())?,
            "缺少本次挂载登记。"
        );
        self.detach(live.as_ref(), &m.root, m, &mut run)?;
        self.forget(usb)
    }
}

#[cfg(test)]
mod tests;
