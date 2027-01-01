use crate::{
    config,
    files::{self, Port, Undo},
    profiles::{self, Profile, ProfileMatch, Store},
    usb::{Filter, Usb},
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[cfg(target_os = "linux")]
#[derive(Serialize, Default, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum MountStatus {
    #[default]
    Manual,
    Existing,
    Unmounted,
    UnmountFailed,
}

#[cfg(target_os = "linux")]
impl MountStatus {
    fn is_manual(&self) -> bool {
        *self == Self::Manual
    }
}

#[derive(Serialize, Default, Debug, Clone, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Device {
    #[serde(flatten)]
    pub usb: Usb,
    pub drive: String,
    pub mode: String,
    pub profile_matches: Vec<ProfileMatch>,
    pub address: String,
    pub rate: String,
    pub ready: bool,
    pub issue: String,
    #[serde(flatten)]
    pub undo: Undo,
    #[serde(skip)]
    pub port: Port,
    #[cfg(target_os = "linux")]
    #[serde(rename = "MountStatus", skip_serializing_if = "MountStatus::is_manual")]
    pub mount: MountStatus,
}

impl Device {
    pub fn mode_label(&self) -> &str {
        if self.mode.is_empty() {
            "未知"
        } else {
            &self.mode
        }
    }

    pub fn matches(&self, profile: &Profile) -> bool {
        profile
            .target()
            .matches(&self.mode, &self.address, &self.rate)
    }

    pub fn match_profiles(&mut self, profiles: &[Profile]) {
        self.profile_matches = profiles
            .iter()
            .filter(|p| self.matches(p))
            .map(Profile::key)
            .collect();
    }

    pub fn undo_label(&self) -> Option<String> {
        let target = self.undo.target()?;
        Some(format!(
            "{}  {}  {}",
            target.mode,
            target.address,
            target.rate.unwrap_or("保持原速率")
        ))
    }
}

// A diagnostic can outlive the device row. Its path is for display and
// copying only, never a Port that could be used for device I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountPoint {
    pub usb: Usb,
    pub root: PathBuf,
    pub label: &'static str,
}

#[derive(Serialize, Default, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct State {
    pub profiles: Vec<Profile>,
    #[serde(skip)]
    pub subscription: Option<profiles::Subscription>,
    pub update_method: Option<profiles::UpdateMethod>,
    pub synced_at: Option<String>,
    pub devices: Vec<Device>,
    pub warning: String,
    #[serde(skip)]
    pub mount_issues: Vec<MountPoint>,
}

impl State {
    pub fn restrict(&mut self, filter: &Filter) -> Result<()> {
        if filter.active() {
            self.devices.retain(|d| filter.matches(&d.usb));
            ensure!(
                self.devices.len() == 1,
                "USB 筛选条件匹配 {} 台，请核对 dap status 并唯一指定设备。{}",
                self.devices.len(),
                self.warning
            );
        }
        Ok(())
    }

    pub fn device(&self, selected: Option<&Usb>) -> Option<&Device> {
        let usb = selected?;
        let mut matches = self.devices.iter().filter(|d| &d.usb == usb);
        let device = matches.next()?;
        matches.next().is_none().then_some(device)
    }
}

pub const REPLUG: &str = if cfg!(windows) {
    "手动重新插拔烧录器主机后才会生效！"
} else if cfg!(target_os = "macos") {
    "若配置盘仍挂载，请先弹出。手动重新插拔后才会生效！"
} else {
    "若配置盘仍挂载，请先卸载。手动重新插拔后才会生效！"
};

#[derive(Default, Debug)]
pub struct Outcome {
    pub message: String,
    pub changed: bool,
    pub replug: bool,
    #[cfg(target_os = "linux")]
    pub unmount_failed: bool,
}
impl Outcome {
    pub fn note(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
            ..Default::default()
        }
    }
}

pub enum Action {
    Set(Profile),
    SetById(Profile, String),
    Undo,
}

pub trait Host {
    fn activate(
        &self,
        _port: &Port,
        _previous: &config::Config,
        _expected: &[u8],
    ) -> Result<Option<String>> {
        Ok(None)
    }
    fn scan(&self) -> Result<Vec<Port>>;
    fn label(&self) -> &'static str;
    fn backup_connection(&self, port: &Port) -> Option<String> {
        port.connection.clone()
    }
    fn mount_hint(&self, _ports: &[Port]) -> String {
        String::new()
    }
    fn is_demo(&self) -> bool {
        false
    }
}

pub struct Demo(pub PathBuf, Option<PathBuf>);
impl Host for Demo {
    fn scan(&self) -> Result<Vec<Port>> {
        Ok(std::iter::once(&self.0)
            .chain(self.1.iter())
            .enumerate()
            .map(|(i, root)| {
                let bus_id = format!("1-{}", i + 1);
                Port {
                    root: root.clone(),
                    usb: Usb::probe("FAED", "4873", "0000DEAD", &bus_id).unwrap(),
                    connection: Some(format!("demo-{i}")),
                    identity: "demo".into(),
                    ..Default::default()
                }
            })
            .collect())
    }
    fn label(&self) -> &'static str {
        "离线演示"
    }
    fn is_demo(&self) -> bool {
        true
    }
}
impl Demo {
    pub fn create(root: &Path) -> Result<Self> {
        files::save(
            &Store::new(&root.join("state")).shared,
            profiles::DEMO.as_bytes(),
        )?;
        Ok(Self(
            Self::volume(root.join("Horco V208"), "master", "2M")?,
            None,
        ))
    }
    pub fn multiple(root: &Path) -> Result<Self> {
        let mut demo = Self::create(root)?;
        demo.1 = Some(Self::volume(root.join("Horco V208 B"), "usb", "500K")?);
        Ok(demo)
    }
    fn volume(dir: PathBuf, mode: &str, rate: &str) -> Result<PathBuf> {
        fs::create_dir(&dir)?;
        fs::write(dir.join("README.TXT"), b"Horco CMSIS-DAP V208\r\n")?;
        fs::write(dir.join("CONF.TXT"), format!("[base]\r\nmode={mode}\r\naddr=1af12ab4\r\n[advance]\r\nrate={rate}\r\nesp_down=enable\r\n"))?;
        Ok(dir)
    }
}

pub struct Engine<'a> {
    pub home: PathBuf,
    pub host: &'a dyn Host,
}

impl Engine<'_> {
    fn backups(&self, usb: &Usb) -> Result<PathBuf> {
        Ok(self.home.join("backups").join(usb.key()?))
    }

    pub fn local_state(&self) -> State {
        match Store::new(&self.home).load() {
            Ok(catalog) => State {
                profiles: catalog.profiles,
                subscription: Some(catalog.subscription),
                update_method: catalog.update_method,
                synced_at: catalog.synced_at,
                ..State::default()
            },
            Err(e) => State {
                warning: format!("配置错误，已暂停应用 profile。{e:#} "),
                ..State::default()
            },
        }
    }

    pub fn query(&self, filter: &Filter) -> Result<State> {
        let mut state = self.state()?;
        state.restrict(filter)?;
        Ok(state)
    }

    pub fn state(&self) -> Result<State> {
        let ports = self.host.scan()?;
        let mut state = self.inspect(&ports);
        state.warning.push_str(&self.host.mount_hint(&ports));
        Ok(state)
    }

    fn inspect(&self, ports: &[Port]) -> State {
        let mut state = self.local_state();
        for p in ports {
            let unique = ports.iter().filter(|x| x.usb == p.usb).count() == 1;
            let mut d = self.describe(p, p.config(), unique);
            d.match_profiles(&state.profiles);
            state.devices.push(d);
        }
        state
    }

    pub fn describe(&self, p: &Port, config: Result<config::Config>, unique: bool) -> Device {
        let mut d = Device {
            usb: p.usb.clone(),
            drive: p
                .root
                .display()
                .to_string()
                .trim_end_matches('\\')
                .to_string(),
            port: p.clone(),
            ..Default::default()
        };
        let inspect = config.and_then(|cfg| {
            d.mode.clone_from(&cfg.mode);
            d.address.clone_from(&cfg.address);
            d.rate.clone_from(&cfg.rate);
            let dir = self.backups(&p.usb)?;
            ensure!(unique, "相同 USB 身份对应多个设备或挂载盘，已停止操作。");
            ensure!(!p.readonly, "配置盘为只读。");
            let connection = self.host.backup_connection(p);
            d.undo = files::previous(&dir, connection.as_deref(), &cfg).unwrap_or_default();
            d.ready = true;
            Ok(())
        });
        if let Err(e) = inspect {
            d.issue = format!("{e:#}");
        }
        d
    }

    fn confirm(&self, p: &Port, filter: &Filter) -> Result<()> {
        let ports = self.host.scan()?;
        // A newly attached probe can make a previously unique selector ambiguous.
        let mut matches = ports.iter().filter(|candidate| {
            if filter.active() {
                filter.matches(&candidate.usb)
            } else {
                candidate.usb == p.usb
            }
        });
        ensure!(
            matches.next() == Some(p) && matches.next().is_none() && !p.readonly,
            "探针身份、筛选结果或挂载盘已变化，已停止操作。请重新检测。"
        );
        p.verify_marker()
    }

    pub fn switch(&self, filter: &Filter, d: &Device, action: Action) -> Result<Outcome> {
        #[cfg(windows)]
        let _gate = if self.host.is_demo() {
            None
        } else {
            Some(crate::windows::lock()?)
        };
        self.switch_locked(
            filter,
            d,
            action,
            &files::session_lock(&self.home)?,
            |p, old, expected| self.host.activate(p, old, expected),
        )
    }

    // Linux automatic mounts hold the same lock over mount, I/O and unmount.
    pub fn switch_locked(
        &self,
        filter: &Filter,
        d: &Device,
        action: Action,
        _lock: &files::SessionLock,
        activate: impl FnOnce(&Port, &config::Config, &[u8]) -> Result<Option<String>>,
    ) -> Result<Outcome> {
        let p = &d.port;
        ensure!(
            d.ready && p.usb == d.usb && !p.readonly,
            "探针当前不可写。{}",
            d.issue
        );
        let dir = self.backups(&p.usb)?;
        self.confirm(p, filter)?;
        let old = p.bytes()?;
        let cfg = config::parse(&old)?;
        ensure!(
            cfg.mode == d.mode && cfg.address == d.address && cfg.rate == d.rate,
            "模式、地址或速率已变化，请刷新后再试。"
        );
        let connection = self.host.backup_connection(p);
        let connection = connection.as_deref();
        let target = match &action {
            Action::Undo => {
                let target = d.undo.target().context("本次连接没有匹配的撤销记录。")?;
                ensure!(
                    files::previous(&dir, connection, &cfg).as_ref() == Some(&d.undo),
                    "撤销记录已变化。"
                );
                target
            }
            Action::Set(profile) | Action::SetById(profile, _) => {
                let profiles = Store::new(&self.home).load()?.profiles;
                let valid = if let Action::SetById(_, selector) = &action {
                    profiles::choose(&profiles, selector)? == profile
                } else {
                    profiles.contains(profile)
                };
                ensure!(valid, "profile 已变化，请刷新后再试。");
                profile.target()
            }
        };
        let expected = cfg.patched(&old, target)?;
        let config::Target {
            mode,
            address,
            rate,
        } = target;
        if old == expected {
            return Ok(Outcome::note(format!(
                "当前配置已匹配 {mode} {address}，未重复写入。"
            )));
        }
        let mut file = files::locked_conf(p)?;
        self.confirm(p, filter)?;
        ensure!(files::read_fd(&mut file, 4096)? == old, "配置已变化。");
        let backup = files::backup(&dir, connection, &cfg, target, &old)?;
        self.confirm(p, filter)?;
        ensure!(
            files::read_fd(&mut file, 4096)? == old,
            "备份后配置发生变化。"
        );

        // Rewrite one contiguous span. A length change shifts all following bytes.
        let start = old
            .iter()
            .zip(&expected)
            .take_while(|(a, b)| a == b)
            .count();
        let end = if old.len() == expected.len() {
            old.iter()
                .zip(&expected)
                .rposition(|(a, b)| a != b)
                .unwrap()
                + 1
        } else {
            expected.len()
        };
        file.seek(SeekFrom::Start(start as u64))?;
        (|| -> Result<()> {
            ensure!(
                file.write(&expected[start..end])? == end - start,
                "写入长度不足。"
            );
            if expected.len() < old.len() {
                file.set_len(expected.len() as u64)?;
            }
            file.sync_all()?;
            drop(file);
            self.confirm(p, filter)?;
            ensure!(p.bytes()? == expected, "关闭文件后回读不一致。");
            Ok(())
        })()
        .with_context(|| {
            format!(
                "写入后未完成校验，请重新核对配置。原文件备份在 {}",
                backup.display()
            )
        })?;

        // Hold the write locks across activation. A lost acknowledgement
        // cannot undo a verified file write and must never trigger a retry.
        let (replug, text) = if self.host.is_demo() {
            (false, "仅更新了临时副本，没有访问 USB。".to_owned())
        } else {
            match activate(p, &cfg, &expected) {
                Ok(Some(message)) => (false, message),
                Ok(None) => (true, String::new()),
                Err(err) => (true, format!("自动生效未确认，暂停烧录。{err:#} ")),
            }
        };
        let rate = rate.unwrap_or("保持原速率");
        let note = if connection.is_none() {
            "无法识别本次连接，已备份但无法撤销。"
        } else {
            ""
        };
        Ok(Outcome {
            changed: true,
            replug,
            #[cfg(target_os = "linux")]
            unmount_failed: false,
            message: format!("已写入并校验 {address} {rate}，模式 {mode}。{text}{note}"),
        })
    }
}

#[cfg(test)]
mod tests;
