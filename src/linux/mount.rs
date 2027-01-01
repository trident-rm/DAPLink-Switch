//! Linux volume management. Discovery and status never invoke sudo.
mod record;
mod session;

pub use session::{write, Session};

use super::{block, device_number, Block, Mount, MOUNTINFO, SYS_BLOCK};
use crate::{
    config,
    control::{self, Restart},
    engine::Outcome,
    files::{self, Port},
    usb::{Filter, Usb},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    io::{self, IsTerminal},
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const NO_DISK: &str = "未发现匹配的 V208 配置盘。WSL 2 请先用 usbipd 转发设备。";

fn candidates(sys: &Path) -> Result<Vec<Block>> {
    let mut disks = Vec::new();
    for entry in fs::read_dir(sys).context("无法枚举 Linux 块设备。")? {
        let name = entry?.file_name();
        if let Some(disk) = name
            .to_str()
            .and_then(device_number)
            .and_then(|dev| block(sys, dev))
        {
            disks.push(disk);
        }
    }
    // A FAT volume may occupy either a whole disk or a partition, never guess
    // between the parent disk and its partitions.
    let parents: Vec<_> = disks
        .iter()
        .filter_map(|b| b.path.parent().map(Path::to_owned))
        .collect();
    disks.retain(|b| !parents.contains(&b.path));
    disks.sort_by(|a, b| {
        a.usb
            .serial
            .cmp(&b.usb.serial)
            .then(a.usb.bus_id.cmp(&b.usb.bus_id))
    });
    Ok(disks)
}

pub(super) fn hint(sys: &Path, ports: &[Port]) -> String {
    let Ok(disks) = candidates(sys) else {
        return "无法枚举配置盘，请检查 Linux 的 USB 存储支持。".into();
    };
    let missing: Vec<_> = disks
        .iter()
        .filter(|d| !ports.iter().any(|p| p.dev == Some(d.dev)))
        .map(|d| d.usb.to_string())
        .collect();
    match missing.as_slice() {
        [] if ports.is_empty() => NO_DISK.into(),
        [] => String::new(),
        [one] if disks.len() == 1 => format!("请运行 dap mount。未挂载 {one}"),
        _ => format!(
            "请用 dap mount --busid 或 --serial 指定烧录器主机。未挂载 {}",
            missing.join("、")
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Mount { no_auto_unmount: bool },
    Unmount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Mount,
    Unmount,
}

#[derive(PartialEq, Eq)]
struct Target {
    usb: Usb,
    disk: Option<Block>,
    root: PathBuf,
    current: Option<Mount>,
}

// Reuse the initial verification for a read-only TUI refresh.
struct Attached {
    mount: Mount,
    port: Port,
    config: config::Config,
}

// A failed verification cannot create a receipt. Keep the exact live
// identity in memory so the TUI can retry the original rollback.
#[derive(Debug)]
struct RollbackFailed(Mount);

impl std::fmt::Display for RollbackFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "卸载失败，请勿拔线。请核对 {}。", self.0.root.display())
    }
}

// Keep the actual path with the diagnostic through anyhow's context chain.
#[derive(Debug)]
struct CheckMount {
    root: PathBuf,
    reason: String,
}

impl CheckMount {
    fn new(root: &Path, reason: impl Into<String>) -> Self {
        Self {
            root: root.to_owned(),
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for CheckMount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}请手动核对挂载点 {}。",
            self.reason,
            self.root.display()
        )
    }
}

impl std::error::Error for CheckMount {}

struct Volumes<'a> {
    sys: &'a Path,
    table: &'a Path,
    run: &'a Path,
    records: PathBuf,
}

impl Volumes<'_> {
    fn system(home: &Path) -> Self {
        Self {
            sys: Path::new(SYS_BLOCK),
            table: Path::new(MOUNTINFO),
            run: Path::new("/run"),
            records: home.join("mounts"),
        }
    }

    fn restart_disk(&self, old: &Port, disks: &[Block]) -> Result<Option<Block>> {
        let mut matches = disks.iter().filter(|disk| disk.usb == old.usb);
        let Some(disk) = matches.next() else {
            return Ok(None);
        };
        ensure!(matches.next().is_none(), "重启后匹配多个分区，已停止挂载。");
        if old.connection.is_none()
            || disk.connection.is_none()
            || disk.connection == old.connection
            || Self::lookup(&self.table()?, Some(disk.dev), &old.root)?.is_some()
        {
            return Ok(None);
        }
        Ok(Some(disk.clone()))
    }

    fn table(&self) -> Result<Vec<Mount>> {
        let table = fs::read(self.table).context("无法读取 Linux 挂载信息。")?;
        table
            .split(|&b| b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| Mount::parse(line).context("无法核对 Linux 挂载记录。"))
            .collect()
    }

    fn root(&self, uid: u32, usb: &Usb) -> Result<PathBuf> {
        Ok(self
            .run
            .join(format!("daplink-switch-{uid}-{}", usb.key()?)))
    }

    // Names only identify candidates. A matching registration is required
    // before an offline candidate can actually be unmounted.
    fn managed(&self, uid: u32, root: &Path) -> Option<Usb> {
        let mut pieces = root
            .file_name()?
            .to_str()?
            .strip_prefix(&format!("daplink-switch-{uid}-"))?
            .splitn(4, '-');
        let usb = Usb::probe(
            pieces.next()?,
            pieces.next()?,
            pieces.next()?,
            pieces.next()?,
        )?;
        (self.root(uid, &usb).ok()? == root).then_some(usb)
    }

    fn target(&self, request: Request, filter: &Filter, uid: u32) -> Result<Target> {
        let disks = candidates(self.sys)?;
        let table = self.table()?;
        // Count distinct live partitions even when they share one USB key.
        let mut choices: Vec<_> = disks.iter().map(|b| b.usb.clone()).collect();
        if request == Request::Unmount {
            for usb in table.iter().filter_map(|m| self.managed(uid, &m.root)) {
                if !choices.contains(&usb) {
                    choices.push(usb);
                }
            }
        }
        choices.retain(|usb| filter.matches(usb));
        let usb = choices.first().context(NO_DISK)?;
        ensure!(
            choices.len() == 1,
            "匹配多个设备、分区或残留挂载，请用 --busid 等条件指定一台。可选 {}",
            choices
                .iter()
                .map(Usb::to_string)
                .collect::<Vec<_>>()
                .join("、")
        );
        let root = self.root(uid, usb)?;
        let disk = disks.into_iter().find(|b| b.usb == *usb);
        let current = Self::lookup(&table, disk.as_ref().map(|d| d.dev), &root)?.cloned();
        Ok(Target {
            usb: usb.clone(),
            disk,
            root,
            current,
        })
    }

    fn lookup<'a>(table: &'a [Mount], dev: Option<u64>, root: &Path) -> Result<Option<&'a Mount>> {
        let Some(i) = table
            .iter()
            .position(|m| Some(m.dev) == dev || m.root == root)
        else {
            return Ok(None);
        };
        let m = &table[i];
        let mut others = table[..i].iter().chain(&table[i + 1..]);
        ensure!(
            m.fat_volume
                && !others.any(|other| {
                    Some(other.dev) == dev
                        || other.dev == m.dev
                        || other.root == root
                        || other.root.starts_with(&m.root)
                }),
            CheckMount::new(root, "配置盘或挂载点有冲突，无法确认唯一的 FAT 卷。")
        );
        Ok(Some(m))
    }

    fn ensure_gone(&self, dev: u64) -> Result<()> {
        let number = format!("{}:{}", libc::major(dev), libc::minor(dev));
        // A broken symlink, an unsupported device or a permission error
        // must not be mistaken for a disconnected disk.
        match self.sys.join(&number).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::read_dir(self.sys).context("无法核对 sysfs 块设备目录。")?;
                Ok(())
            }
            Err(e) => Err(e).context("无法确认旧设备是否已断开。"),
            Ok(_) => bail!("设备号 {number} 仍在使用，无法确认是残留挂载。"),
        }
    }

    fn port(&self, disk: &Block, volume: &Mount) -> Result<Port> {
        let p = volume
            .port(self.sys)
            .context("无法核对挂载盘的 USB 身份。")?;
        ensure!(
            p.dev == Some(disk.dev)
                && p.usb == disk.usb
                && p.connection == disk.connection
                && p.diskseq == disk.diskseq
                && Path::new(&p.identity) == disk.path,
            "挂载盘的 USB 身份已变化。"
        );
        Ok(p)
    }

    fn verify(&self, disk: &Block, volume: &Mount) -> Result<(Port, config::Config)> {
        let p = self.port(disk, volume)?;
        let config = p.config()?;
        ensure!(!p.readonly, "配置盘为只读。");
        Ok((p, config))
    }

    fn change(
        &self,
        request: Request,
        filter: &Filter,
        uid: u32,
        run: impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<Outcome> {
        self.apply(request, filter, uid, None, run)
            .map(|(out, _)| out)
    }

    // Only a new mount returns an identity. A caller that manages its own
    // mounts must never adopt a volume it merely found at the same path.
    fn apply(
        &self,
        request: Request,
        filter: &Filter,
        uid: u32,
        expected: Option<&Block>,
        mut run: impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<(Outcome, Option<Attached>)> {
        let select = || self.target(request, filter, uid);
        let target = select()?;
        if let Some(expected) = expected {
            ensure!(
                target.disk.as_ref() == Some(expected),
                "待挂载设备已变化，请重新检测。"
            );
        }
        let Target {
            usb,
            disk,
            root,
            current,
        } = &target;
        let mut cleaned = String::new();
        if let Some(m) = current {
            let live = disk.as_ref().filter(|b| b.dev == m.dev);
            let check_path = || CheckMount::new(&m.root, "");
            if let Request::Mount {
                no_auto_unmount: true,
            } = request
            {
                ensure!(
                    live.is_some(),
                    "已禁用自动清理，挂载点 {} 被占用，请手动核对。",
                    root.display()
                );
            }
            let registered = m.root == *root
                && self
                    .registered(uid, usb, m, live)
                    .with_context(check_path)?;
            if let (Request::Mount { .. }, Some(b)) = (request, live) {
                // A reused device number can point at another probe's old mount.
                ensure!(
                    m.root == *root || self.managed(uid, &m.root).is_none(),
                    CheckMount::new(&m.root, "设备号指向其他烧录器主机的挂载点。")
                );
                self.verify(b, m).with_context(check_path)?;
                return Ok((
                    Outcome::note(format!("{usb} 已挂载到 {}。", m.root.display())),
                    None,
                ));
            }
            ensure!(
                m.root == *root,
                "{} 由其他工具挂载，请用原工具卸载。",
                m.root.display()
            );
            if !registered {
                // Legacy mounts can only be identified while still online.
                let b = live.with_context(|| {
                    CheckMount::new(&m.root, "没有对应的新版 dap 挂载登记，无法清理离线挂载。")
                })?;
                self.port(b, m)
                    .and_then(|p| p.verify_marker())
                    .with_context(check_path)?;
            }
            ensure!(
                select().with_context(check_path)? == target,
                CheckMount::new(&m.root, "设备、筛选结果或挂载记录已变化。")
            );
            self.detach(live, root, m, &mut run)
                .with_context(check_path)?;
            if registered {
                self.forget(usb).with_context(check_path)?;
            }
            cleaned = if live.is_some() {
                format!("已卸载 {usb} 的配置盘。")
            } else {
                format!("已清理 {usb} 的残留挂载 {}。", root.display())
            };
            if request == Request::Unmount {
                return Ok((
                    Outcome {
                        changed: true,
                        message: cleaned,
                        ..Default::default()
                    },
                    None,
                ));
            }
        }
        ensure!(request != Request::Unmount, "{usb} 尚未挂载。");
        let disk = disk.as_ref().context(NO_DISK)?;
        let mounted = select()
            .and_then(|next| {
                ensure!(
                    next.disk.as_ref() == Some(disk) && next.current.is_none(),
                    "设备、筛选结果或挂载点已变化，已停止挂载。"
                );
                self.attach(disk, root, uid, &mut run)
            })
            .with_context(|| CheckMount::new(root, format!("{cleaned}未能完成挂载。")))?;
        Ok((
            Outcome {
                changed: true,
                message: format!("{cleaned}已将 {usb} 挂载到 {}。", root.display()),
                ..Default::default()
            },
            Some(mounted),
        ))
    }

    fn attach(
        &self,
        disk: &Block,
        root: &Path,
        uid: u32,
        run: &mut impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<Attached> {
        run(Action::Mount, Some(disk), root)?;
        let mounted = Self::lookup(&self.table()?, Some(disk.dev), root)
            .with_context(|| format!("挂载后无法确认 {}，请手动核对。", root.display()))?
            .filter(|m| m.root == root && m.dev == disk.dev)
            .cloned()
            .context("未在专用挂载点找到目标盘，请手动核对。")?;
        let result = self.verify(disk, &mounted).and_then(|verified| {
            ensure!(
                Self::lookup(&self.table()?, Some(disk.dev), root)? == Some(&mounted),
                "校验后挂载记录已变化。"
            );
            self.register(uid, disk, &mounted)
                .context("无法保存本机挂载登记。")?;
            Ok(verified)
        });
        match result {
            Ok((port, config)) => Ok(Attached {
                mount: mounted,
                port,
                config,
            }),
            Err(err) => match self.detach(Some(disk), root, &mounted, run) {
                Ok(()) => bail!("挂载校验或登记失败，已卸载。{err:#}"),
                Err(e) => Err(
                    anyhow::anyhow!("挂载校验或登记失败。{err:#} 卸载时出错。{e:#}")
                        .context(RollbackFailed(mounted)),
                ),
            },
        }
    }

    fn detach(
        &self,
        disk: Option<&Block>,
        root: &Path,
        expected: &Mount,
        run: &mut impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            expected.root == root
                && Self::lookup(&self.table()?, Some(expected.dev), root)? == Some(expected),
            "挂载点已变化，已取消卸载。"
        );
        if disk.is_none() {
            self.ensure_gone(expected.dev)?;
        }
        run(Action::Unmount, disk, root)?;
        ensure!(
            Self::lookup(&self.table()?, Some(expected.dev), root)?.is_none(),
            "卸载后仍检测到配置盘，请核对。"
        );
        Ok(())
    }
}

// Only kernel-provided device names and a fixed, root-controlled mount path
// reach the privileged commands. No shell, user paths or filesystem labels.
fn source(disk: &Block) -> Result<PathBuf> {
    let name = disk.path.file_name().context("缺少块设备名称。")?;
    let path = Path::new("/dev").join(name);
    let meta = path
        .symlink_metadata()
        .context("找不到配置盘的设备节点。")?;
    ensure!(
        meta.file_type().is_block_device() && meta.rdev() == disk.dev,
        "块设备身份已变化。"
    );
    Ok(path)
}

fn command(device: Option<&Path>, root: &Path, uid: u32, gid: u32, interactive: bool) -> Command {
    let program = if device.is_some() {
        "/usr/bin/mount"
    } else {
        "/usr/bin/umount"
    };
    let mut cmd = if uid == 0 {
        Command::new(program)
    } else {
        let mut sudo = Command::new("/usr/bin/sudo");
        if !interactive {
            sudo.arg("-n");
        }
        sudo.arg("--").arg(program);
        sudo
    };
    cmd.arg("-i"); // Do not delegate to filesystem-specific helpers.
    if let Some(device) = device {
        cmd.args(["--onlyonce", "--mkdir=0755", "-t", "vfat,exfat", "-o"])
            .arg(format!(
                "rw,nosuid,nodev,noexec,uid={uid},gid={gid},umask=077"
            ))
            .arg(device);
    }
    cmd.arg(root);
    cmd
}

fn ids() -> (u32, u32) {
    // SAFETY: these calls only return the calling user's numeric IDs.
    unsafe { (libc::getuid(), libc::getgid()) }
}

#[derive(PartialEq)]
enum Mode {
    Interactive,
    Quiet,
    Automatic,
}

impl Volumes<'_> {
    fn execute(&self, op: Action, disk: Option<&Block>, root: &Path, mode: Mode) -> Result<()> {
        let (uid, gid) = ids();
        let device = if let Some(disk) = disk {
            ensure!(
                block(self.sys, disk.dev).as_ref() == Some(disk),
                "设备已变化，请重新检测。"
            );
            Some(source(disk)?)
        } else {
            None
        };
        let device = if op == Action::Mount {
            match root.symlink_metadata() {
                Ok(meta) => ensure!(
                    meta.is_dir()
                        && meta.uid() == 0
                        && meta.mode() & 0o022 == 0
                        && fs::read_dir(root)?.next().is_none(),
                    "专用挂载点已被占用。"
                ),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e).context("无法检查专用挂载点。"),
            }
            Some(device.context(NO_DISK)?)
        } else {
            None
        };
        let mut cmd = command(device.as_deref(), root, uid, gid, mode == Mode::Interactive);
        if mode == Mode::Interactive {
            cmd.stdin(Stdio::inherit()).stderr(Stdio::inherit());
        } else if mode == Mode::Automatic {
            cmd.env("LC_ALL", "C");
        }
        let out = cmd
            .output()
            .context("无法执行系统挂载命令，请检查 sudo 和 util-linux。")?;
        if mode == Mode::Automatic
            && uid != 0
            && !out.status.success()
            && session::password_required(&out.stderr)
        {
            return Err(session::PasswordRequired.into());
        }
        ensure!(
            out.status.success(),
            "系统{}失败，请检查权限和配置盘。{}",
            if op == Action::Mount {
                "挂载"
            } else {
                "卸载"
            },
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }
}

fn interactive(json: bool) -> bool {
    !json && io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal()
}

pub fn change(home: &Path, filter: &Filter, json: bool, request: Request) -> Result<Outcome> {
    let _lock = files::session_lock(home)?;
    let volumes = Volumes::system(home);
    let interactive = interactive(json);
    volumes.change(request, filter, ids().0, |op, disk, root| {
        volumes.execute(
            op,
            disk,
            root,
            if interactive {
                Mode::Interactive
            } else {
                Mode::Quiet
            },
        )
    })
}

fn exact(usb: &Usb) -> Filter {
    Filter {
        vid: Some(usb.vid.clone()),
        pid: Some(usb.pid.clone()),
        serial: Some(usb.serial.clone()),
        bus_id: Some(usb.bus_id.clone()),
    }
}

impl Volumes<'_> {
    // The write lock is held. Never let a new lookup substitute another
    // mount or clean offline residue when preparing a firmware reset.
    fn unmount_for_restart(
        &self,
        port: &Port,
        uid: u32,
        mut run: impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<()> {
        let filter = exact(&port.usb);
        let target = self.target(Request::Unmount, &filter, uid)?;
        let disk = target.disk.context(NO_DISK)?;
        let mounted = target.current.context("配置盘已卸载。")?;
        ensure!(self.port(&disk, &mounted)? == *port, "配置盘已变化。");
        if port.root == target.root {
            self.apply(
                Request::Unmount,
                &filter,
                uid,
                Some(&disk),
                |op, live, root| {
                    ensure!(
                        live == Some(&disk)
                            && Self::lookup(&self.table()?, Some(disk.dev), root)?
                                == Some(&mounted),
                        "重启前配置盘或挂载记录已变化。"
                    );
                    run(op, live, root)
                },
            )?;
        } else {
            ensure!(
                self.managed(uid, &port.root).is_none(),
                "配置盘挂载点不匹配。"
            );
            // Only explicit CLI writes may ask UDisks to release a desktop mount.
            let output = Command::new("/usr/bin/udisksctl")
                .args(["unmount", "--no-user-interaction", "--block-device"])
                .arg(source(&disk)?)
                .output()
                .context("无法用 udisksctl 卸载桌面配置盘。")?;
            ensure!(
                output.status.success(),
                "无法卸载配置盘，请检查权限和文件占用。"
            );
        }
        self.confirm_unmounted(&disk, &port.root)
    }

    fn confirm_unmounted(&self, disk: &Block, root: &Path) -> Result<()> {
        ensure!(
            block(self.sys, disk.dev).as_ref() == Some(disk)
                && Self::lookup(&self.table()?, Some(disk.dev), root)?.is_none(),
            "卸载后无法确认 USB 连接或配置盘状态。"
        );
        Ok(())
    }

    // Leave desktop automounts to the desktop. Only restore a dedicated
    // mount after the new USB connection and its block node are both ready.
    fn restart_candidate(&self, old: &Port, uid: u32) -> Result<Option<Block>> {
        if old.root != self.root(uid, &old.usb)? {
            return Ok(None);
        }
        let Some(disk) = self.restart_disk(old, &candidates(self.sys)?)? else {
            return Ok(None);
        };
        if source(&disk).is_err() {
            return Ok(None);
        }
        let info = super::usb_device(&disk.port())?;
        ensure!(
            control::matches_firmware(
                old,
                info.vendor_id(),
                info.product_id(),
                info.device_version()
            ) && info
                .serial_number()
                .is_some_and(|s| s.eq_ignore_ascii_case(&old.usb.serial)),
            "重启后未识别到配套固件，已取消自动挂载。"
        );
        Ok(Some(disk))
    }

    fn remount(
        &self,
        disk: &Block,
        uid: u32,
        run: impl FnMut(Action, Option<&Block>, &Path) -> Result<()>,
    ) -> Result<Option<Attached>> {
        self.apply(
            Request::Mount {
                no_auto_unmount: true,
            },
            &exact(&disk.usb),
            uid,
            Some(disk),
            run,
        )
        .map(|(_, attached)| attached)
    }
}

pub(super) fn activate_cli(
    port: &Port,
    previous: &config::Config,
    expected: &[u8],
) -> Result<Option<String>> {
    let v = Volumes::system(&crate::data_dir()?);
    let uid = ids().0;
    let run = |op, disk: Option<&Block>, root: &Path| v.execute(op, disk, root, Mode::Quiet);
    control::activate(port, previous, expected, &mut |step| {
        match step {
            Restart::Unmount => v.unmount_for_restart(port, uid, run)?,
            Restart::Poll => {
                if let Some(disk) = v.restart_candidate(port, uid)? {
                    v.remount(&disk, uid, run)
                        .context("重启后未能恢复挂载，请运行 dap mount 并核对配置。")?;
                }
            }
        }
        Ok(())
    })
}

fn preserve_mount(step: Restart) -> Result<()> {
    // A hot switch may itself fall back to a firmware reset. Wait for
    // external mounts in that case without taking ownership of them.
    ensure!(
        matches!(step, Restart::Poll),
        "需要重启主机，已保留已有挂载。"
    );
    Ok(())
}

pub(crate) fn activate_existing(
    port: &Port,
    previous: &config::Config,
    expected: &[u8],
) -> Result<Option<String>> {
    control::activate(port, previous, expected, &mut preserve_mount)
}

#[cfg(test)]
mod tests;
