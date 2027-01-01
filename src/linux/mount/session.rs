//! A configuration snapshot lives for one connection. A mount created here
//! lives for one operation, unless releasing it fails.
use super::{
    block, candidates, exact, ids, preserve_mount, Action, Attached, Block, CheckMount, Filter,
    Mode, Mount, Port, Request, RollbackFailed, Volumes, NO_DISK,
};
use crate::{
    config,
    control::{self, Restart},
    engine::{Action as Change, Device, Engine, Host, MountPoint, MountStatus, Outcome, State},
    files::{self, SessionLock},
};
use anyhow::{bail, ensure, Context, Result};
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

fn automatic(v: &Volumes, op: Action, disk: Option<&Block>, root: &Path) -> Result<()> {
    v.execute(op, disk, root, Mode::Automatic)
}

type Run<'a> = dyn FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()> + 'a;

struct Batch<'a> {
    prompt: Option<&'a mut dyn FnMut() -> Result<()>>,
    run: &'a mut Run<'a>,
}

impl Batch<'_> {
    // Drop the session lock before prompting, then repeat all identity
    // checks. Authorize only mount or unmount, never replay the I/O itself.
    fn authorized<T>(&mut self, mut operation: impl FnMut(&mut Run) -> Result<T>) -> Result<T> {
        match operation(self.run) {
            Err(err) if err.is::<PasswordRequired>() => {
                let Some(ask) = self.prompt.take() else {
                    return Err(err);
                };
                ask()?;
                operation(self.run)
            }
            other => other,
        }
    }
}

struct Probe {
    disk: Block,
    mounted: Option<Port>,
}

impl Probe {
    fn port(&self) -> Port {
        self.mounted.clone().unwrap_or_else(|| self.disk.port())
    }

    fn can_resume(&self, snapshot: &Device) -> bool {
        self.disk.identified() || self.mounted.as_ref() == Some(&snapshot.port)
    }
}

#[derive(Default)]
struct Inventory {
    probes: Vec<Probe>,
    warnings: Vec<String>,
    mount_issues: Vec<MountPoint>,
}

struct Snapshot {
    disk: Block,
    // Cache failures as well, so an idle poll never prompts again.
    reading: Result<Device, MountFailure>,
}

struct MountFailure {
    message: String,
    point: Option<MountPoint>,
}

fn failed_mount(disk: &Block, err: &anyhow::Error) -> Option<MountPoint> {
    if err.is::<RollbackFailed>() {
        return None; // Already reported with the pending unmount.
    }
    let check = err.downcast_ref::<CheckMount>()?;
    Some(MountPoint {
        usb: disk.usb.clone(),
        root: check.root.clone(),
        label: "挂载失败",
    })
}

struct Owned {
    disk: Block,
    mount: Mount,
    rollback: bool,
    error: String,
}

impl Owned {
    fn failed(&mut self, err: &anyhow::Error) {
        self.error = format!(
            "Bus {} 卸载失败，请勿拔线。按 R 重试。{} {err:#}",
            self.disk.usb.bus_id,
            self.mount.root.display()
        );
    }
}

// A restart can replace the volume in the middle of a single write. Keep
// the reading and the cleanup obligation tied to the same mount.
struct Visit {
    port: Port,
    config: Option<config::Config>,
    owned: Option<Owned>,
}

impl Visit {
    fn attached(disk: &Block, attached: Attached) -> Self {
        Self {
            port: attached.port,
            config: Some(attached.config),
            owned: Some(Owned {
                disk: disk.clone(),
                mount: attached.mount,
                rollback: false,
                error: String::new(),
            }),
        }
    }

    fn release_for_restart(
        &mut self,
        session: &Session,
        batch: &mut Batch,
        expected: &[u8],
        step: &Restart,
    ) -> Result<()> {
        let v = &session.volumes;
        let owned = self.owned.as_mut().context("配置盘已卸载。")?;
        // A fallback reset may already have disconnected the original disk.
        // Only release() can safely recognize its registered offline mount.
        if matches!(step, Restart::Unmount) {
            ensure!(
                v.port(&owned.disk, &owned.mount)? == self.port,
                "配置盘已变化。"
            );
        }
        // The write has already been read back. Never read this path again
        // after detach, even if sending the USB request subsequently fails.
        self.config = Some(config::parse(expected)?);
        if let Err(err) = v.release(session.uid, owned, |op, disk, root| {
            (batch.run)(v, op, disk, root)
        }) {
            // A password prompt is safe only during final cleanup, after
            // abandoning the restart and dropping the write lock.
            if !err.is::<PasswordRequired>() {
                owned.failed(&err);
            }
            return Err(err);
        }
        let disk = self.owned.take().unwrap().disk;
        if matches!(step, Restart::Unmount) {
            v.confirm_unmounted(&disk, &self.port.root)?;
        }
        Ok(())
    }

    fn remount(&mut self, session: &Session, batch: &mut Batch, disk: &Block) -> Result<()> {
        let v = &session.volumes;
        match v.remount(disk, session.uid, |op, disk, root| {
            (batch.run)(v, op, disk, root)
        }) {
            Ok(Some(attached)) => *self = Self::attached(disk, attached),
            Ok(None) => {} // Another tool mounted it first. Never adopt it.
            Err(err) => {
                if let Some(RollbackFailed(mount)) = err.downcast_ref() {
                    let mut owned = Owned {
                        disk: disk.clone(),
                        mount: mount.clone(),
                        rollback: true,
                        error: String::new(),
                    };
                    owned.failed(&err);
                    self.owned = Some(owned);
                }
                return Err(err);
            }
        }
        Ok(())
    }

    fn activate(
        &mut self,
        session: &Session,
        batch: &mut Batch,
        previous: &config::Config,
        expected: &[u8],
    ) -> Result<Option<String>> {
        if self.owned.is_none() {
            return (session.activate)(&self.port, previous, expected, &mut preserve_mount);
        }
        let old = self.port.clone();
        (session.activate)(&old, previous, expected, &mut |step| {
            if self.port != old {
                return Ok(()); // Already mounted the new connection.
            }
            // A firmware fallback from HOT goes straight to polling.
            if self.owned.is_some() {
                self.release_for_restart(session, batch, expected, &step)?;
            }
            if matches!(step, Restart::Poll) {
                if let Some(disk) = (session.reconnect)(&session.volumes, &old, session.uid)? {
                    self.remount(session, batch, &disk)?;
                }
            }
            Ok(())
        })
    }
}

type Activate = fn(
    &Port,
    &config::Config,
    &[u8],
    &mut dyn FnMut(Restart) -> Result<()>,
) -> Result<Option<String>>;

pub struct Session<'a> {
    home: &'a Path,
    filter: &'a Filter,
    closing: &'a AtomicBool,
    volumes: Volumes<'a>,
    uid: u32,
    activate: Activate,
    reconnect: fn(&Volumes, &Port, u32) -> Result<Option<Block>>,
    snapshots: Vec<Snapshot>,
    pending: Vec<Owned>,
}

// Recheck all candidates during Engine::switch_locked. An unmounted
// second probe can invalidate an explicit selector mid-preview.
impl Host for Session<'_> {
    fn label(&self) -> &'static str {
        "Linux USB"
    }

    fn backup_connection(&self, port: &Port) -> Option<String> {
        // Some Linux hosts expose the block device but no USB device node.
        // diskseq is unique only within this boot. Do not use it alone to
        // match a backup persisted across boots.
        port.connection.clone().or_else(|| {
            let sequence = port.diskseq?;
            let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
            let boot = boot.trim();
            (!boot.is_empty()).then(|| format!("{boot}-disk-{sequence}"))
        })
    }

    fn scan(&self) -> Result<Vec<Port>> {
        Ok(self
            .inventory()?
            .probes
            .into_iter()
            .filter_map(|p| p.mounted)
            .collect())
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
            activate: control::activate,
            reconnect: |v, old, uid| v.restart_candidate(old, uid),
            snapshots: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn engine(&self) -> Engine<'_> {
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
                Ok(mounted) => result.probes.push(Probe {
                    disk: disk.clone(),
                    mounted,
                }),
                Err(e) => {
                    result.mount_issues.extend(failed_mount(disk, &e));
                    result
                        .warnings
                        .push(format!("Bus {} {e:#}", disk.usb.bus_id));
                }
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
            v.registered(self.uid, &disk.usb, m, Some(disk))
                .with_context(|| CheckMount::new(&m.root, ""))?;
        } else {
            ensure!(
                v.managed(self.uid, &m.root).is_none(),
                CheckMount::new(&m.root, "设备号指向其他探针的挂载点。")
            );
        }
        v.port(disk, m)
            .map(Some)
            .with_context(|| CheckMount::new(&m.root, ""))
    }

    fn detect(&mut self) -> Result<Inventory> {
        let inventory = self.inventory().inspect_err(|_| {
            self.snapshots.clear();
        })?;
        self.snapshots
            .retain(|s| inventory.probes.iter().any(|p| p.disk == s.disk));
        Ok(inventory)
    }

    fn snapshot(&self, disk: &Block) -> Option<&Snapshot> {
        self.snapshots.iter().find(|s| &s.disk == disk)
    }

    // A failed unmount remains actionable even if the next scan fails or
    // there is no longer a device row (e.g. an explicit USB filter).
    pub fn add_pending(&self, state: &mut State) {
        for owned in self.pending.iter().rev() {
            state.warning.insert_str(0, &owned.error);
        }
        state
            .mount_issues
            .extend(self.pending.iter().map(|owned| MountPoint {
                usb: owned.disk.usb.clone(),
                root: owned.mount.root.clone(),
                label: "卸载失败",
            }));
    }

    // Merge the last reading with current local profiles and mount metadata.
    // No probe filesystem is accessed while the TUI is idle.
    fn display(&self, inventory: Inventory) -> State {
        let mut state = self.engine().local_state();
        self.add_pending(&mut state);
        for probe in inventory.probes {
            let Some(snapshot) = self.snapshot(&probe.disk) else {
                continue;
            };
            let mut d = match &snapshot.reading {
                Ok(device) => device.clone(),
                Err(failure) => {
                    state.warning.push_str(&failure.message);
                    state.mount_issues.extend(failure.point.clone());
                    continue;
                }
            };
            if let Some(owned) = self.pending.iter().find(|o| o.disk == probe.disk) {
                d.mount = MountStatus::UnmountFailed;
                d.ready = false;
                d.issue.clone_from(&owned.error);
            } else {
                let port = probe.port();
                if !probe.can_resume(&d) {
                    d.ready = false;
                    d.issue = "无法确认同一次连接，已暂停跨挂载写入。可先挂载再按 R。".into();
                } else if port.readonly {
                    d.ready = false;
                    d.issue = "配置盘为只读。".into();
                }
                d.mount = if probe.mounted.is_some() {
                    MountStatus::Existing
                } else {
                    MountStatus::Unmounted
                };
                d.drive = port.root.display().to_string();
                d.port = port;
            }
            d.match_profiles(&state.profiles);
            state.devices.push(d);
        }
        state.warning.push_str(&inventory.warnings.join(" "));
        state.mount_issues.extend(inventory.mount_issues);
        state
    }

    pub fn state(&mut self) -> Result<State> {
        let inventory = self.detect()?;
        Ok(self.display(inventory))
    }

    pub fn refresh(&mut self, retry: bool, prompt: impl FnMut() -> Result<()>) -> Result<State> {
        self.refresh_with(retry, prompt, automatic)
    }

    fn refresh_with(
        &mut self,
        retry: bool,
        mut prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<State> {
        let mut batch = Batch {
            prompt: Some(&mut prompt),
            run: &mut run,
        };
        let mut retried = Vec::new();
        if retry {
            for owned in std::mem::take(&mut self.pending) {
                retried.push(owned.disk.clone());
                self.release(owned, None, &mut batch);
            }
        }
        let inventory = self.detect()?;
        let mut attempted = false;
        for probe in &inventory.probes {
            if self.closing.load(Ordering::Relaxed) {
                break;
            }
            if retried.contains(&probe.disk)
                || self.pending.iter().any(|o| o.disk == probe.disk)
                || (!retry && self.snapshot(&probe.disk).is_some())
            {
                continue;
            }
            attempted = true;
            // A failed read is attached to this connection. Continue with
            // other probes and publish all results together.
            let _ = self.visit(probe, None, &mut batch);
        }
        if attempted {
            self.state()
        } else {
            Ok(self.display(inventory))
        }
    }

    pub fn change(
        &mut self,
        change: (Device, Change),
        prompt: impl FnMut() -> Result<()>,
    ) -> Result<(Port, Outcome)> {
        self.change_with(change, prompt, automatic)
    }

    fn change_with(
        &mut self,
        (device, action): (Device, Change),
        mut prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<(Port, Outcome)> {
        let inventory = self.detect()?;
        let probe = inventory
            .probes
            .iter()
            .find(|p| p.disk.usb == device.usb)
            .context("设备已断开或不再唯一，请重新检测。")?;
        let snapshot = self
            .snapshot(&probe.disk)
            .context("设备已变化，请重新检测。")?;
        ensure!(
            device.ready
                && probe.port() == device.port
                && snapshot
                    .reading
                    .as_ref()
                    .is_ok_and(|d| d.ready && probe.can_resume(d))
                && !self.pending.iter().any(|o| o.disk == probe.disk),
            "设备、连接或挂载状态已变化，请按 R 刷新。"
        );
        let port = device.port.clone();
        let mut batch = Batch {
            prompt: Some(&mut prompt),
            run: &mut run,
        };
        let mut outcome = self
            .visit(probe, Some((device, action)), &mut batch)?
            .context("未执行写入。")?;
        // The new mount can fail to detach after a confirmed restart, when
        // the old connection is no longer selected in the device list.
        outcome.unmount_failed = self.pending.iter().any(|o| o.disk.usb == port.usb);
        Ok((port, outcome))
    }

    fn open(&self, probe: &Probe, batch: &mut Batch) -> Result<(SessionLock, Option<Attached>)> {
        let disk = &probe.disk;
        let exact = exact(&disk.usb);
        let filter = if self.filter.active() {
            self.filter
        } else {
            &exact
        };
        let v = &self.volumes;
        batch.authorized(|run| {
            let lock = files::session_lock(self.home)?;
            if let Some(port) = &probe.mounted {
                ensure!(
                    self.mounted(disk, &v.table()?)?.as_ref() == Some(port),
                    "已有挂载已变化。"
                );
                return Ok((lock, None));
            }
            ensure!(!self.closing.load(Ordering::Relaxed), "正在退出。");
            let (_, attached) = v.apply(
                Request::Mount {
                    no_auto_unmount: false,
                },
                filter,
                self.uid,
                Some(disk),
                |op, disk, root| run(v, op, disk, root),
            )?;
            let attached = attached.context("挂载状态已变化。")?;
            Ok((lock, Some(attached)))
        })
    }

    fn visit(
        &mut self,
        probe: &Probe,
        change: Option<(Device, Change)>,
        batch: &mut Batch,
    ) -> Result<Option<Outcome>> {
        let disk = &probe.disk;
        self.snapshots.retain(|s| s.disk != *disk);
        let (lock, attached) = self.open(probe, batch).map_err(|e| {
            let bus = &disk.usb.bus_id;
            let message = if let Some(RollbackFailed(mount)) = e.downcast_ref() {
                self.pending.retain(|old| old.mount.root != mount.root);
                self.pending.push(Owned {
                    disk: disk.clone(),
                    mount: mount.clone(),
                    rollback: true,
                    error: format!("Bus {bus} 卸载失败，请勿拔线。按 R 重试。{e:#}"),
                });
                format!("Bus {bus} 挂载校验或登记失败，按 R 重新读取。")
            } else {
                format!("Bus {bus} 自动挂载失败，按 R 重试。{e:#}")
            };
            self.snapshots.push(Snapshot {
                disk: disk.clone(),
                reading: Err(MountFailure {
                    message,
                    point: failed_mount(disk, &e),
                }),
            });
            e.context(format!("Bus {bus} 自动挂载失败，按 R 重试。"))
        })?;
        let mut visit = match attached {
            Some(attached) => {
                // A verified new mount may have replaced a stale one after replug.
                self.pending.retain(|o| o.mount.root != attached.mount.root);
                Visit::attached(disk, attached)
            }
            None => Visit {
                port: probe.port(),
                config: None,
                owned: None,
            },
        };

        // No early returns between mount and cleanup. Rebind only the port,
        // preserving the preview's configuration and undo record for switch.
        let engine = self.engine();
        let result = change.map(|(mut device, action)| {
            device.port = visit.port.clone();
            visit.config = None;
            engine.switch_locked(
                self.filter,
                &device,
                action,
                &lock,
                |_, previous, expected| visit.activate(self, batch, previous, expected),
            )
        });
        let Visit {
            port,
            config,
            owned,
        } = visit;
        let config = config.map_or_else(|| port.config(), Ok);
        let mut device = engine.describe(&port, config, true);
        let mut snapshot = disk.clone();
        if let Some(owned) = owned {
            if !owned.rollback {
                snapshot = owned.disk.clone();
            }
            if owned.error.is_empty() {
                self.release(owned, Some(lock), batch);
            } else {
                self.pending.push(owned);
            }
        }
        if probe.mounted.is_none() {
            device.port = snapshot.port();
            device.drive.clear();
        }
        self.snapshots.push(Snapshot {
            disk: snapshot,
            reading: Ok(device),
        });
        result.transpose()
    }

    fn unmount(
        &self,
        owned: &Owned,
        mut lock: Option<SessionLock>,
        batch: &mut Batch,
    ) -> Result<()> {
        let v = &self.volumes;
        batch.authorized(|run| {
            let _lock = match lock.take() {
                Some(held) => held,
                None => files::session_lock(self.home)?,
            };
            v.release(self.uid, owned, |op, disk, root| run(v, op, disk, root))
        })
    }

    fn release(&mut self, mut owned: Owned, lock: Option<SessionLock>, batch: &mut Batch) {
        if let Err(err) = self.unmount(&owned, lock, batch) {
            owned.failed(&err);
            self.pending.push(owned);
        }
    }

    pub fn close(self, prompt: impl FnMut() -> Result<()>) -> Result<()> {
        self.close_with(prompt, automatic, |message| {
            anstream::println!("{}", crate::cli::clean(message))
        })
    }

    fn close_with(
        self,
        mut prompt: impl FnMut() -> Result<()>,
        mut run: impl FnMut(&Volumes, Action, Option<&Block>, &Path) -> Result<()>,
        mut report: impl FnMut(&str),
    ) -> Result<()> {
        let mut batch = Batch {
            prompt: Some(&mut prompt),
            run: &mut run,
        };
        let mut failures = Vec::new();
        for owned in &self.pending {
            let bus = &owned.disk.usb.bus_id;
            match self.unmount(owned, None, &mut batch) {
                Ok(()) => report(&format!("Bus {bus} 配置盘已卸载。")),
                Err(e) => failures.push(format!("Bus {bus} {}。{e:#}", owned.mount.root.display())),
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
        let registered = self.registered(uid, usb, m, live.as_ref())?;
        // A rollback without a receipt can only continue on the original
        // verified live connection. Never clean an unregistered offline disk.
        ensure!(
            registered || (owned.rollback && live.as_ref().is_some_and(Block::identified)),
            "缺少本次挂载登记。"
        );
        self.detach(live.as_ref(), &m.root, m, &mut run)?;
        if registered {
            self.forget(usb)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
