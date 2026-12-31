//! A highlighted profile can be the probe's current value or an explicit
//! preview. Only the latter is a request the user can apply with Enter.
use crate::{
    engine::{Action, Device, State},
    files::Port,
    profiles::{self, Profile, ProfileMatch},
    usb::Usb,
};
use anyhow::{ensure, Context, Result};
use crossterm::event::KeyCode;
use std::collections::{HashMap, HashSet};

// Only presentation state can follow a verified connection across mounts.
// The worker still checks the exact displayed port before any change.
fn same_connection(device: &Device, previous: &Port) -> bool {
    let port = &device.port;
    #[cfg(target_os = "linux")]
    if device.mount != crate::engine::MountStatus::Manual
        && (port.connection.is_some() || port.diskseq.is_some())
    {
        return port.usb == previous.usb
            && port.connection == previous.connection
            && port.diskseq == previous.diskseq
            && port.identity == previous.identity
            && port.dev == previous.dev;
    }
    port == previous
}

#[derive(Default)]
pub(super) struct View {
    pub state: State,
    selected: Option<Usb>,
    previews: HashMap<Usb, Profile>,
    pending_replug: HashSet<Usb>,
    browsing: Option<ProfileMatch>,
}

impl View {
    pub fn device(&self) -> Option<&Device> {
        self.state.device(self.selected.as_ref())
    }

    pub fn update(&mut self, state: State) {
        let retained = |usb: &Usb| {
            let old = self.state.device(Some(usb))?;
            let new = state.device(Some(usb))?;
            same_connection(new, &old.port).then_some((old, new))
        };
        self.previews.retain(|usb, profile| {
            retained(usb).is_some_and(|(old, new)| {
                old.ready == new.ready
                    && old.mode == new.mode
                    && old.address == new.address
                    && old.rate == new.rate
            }) && state.profiles.contains(profile)
        });
        self.pending_replug.retain(|usb| retained(usb).is_some());
        if self
            .selected
            .as_ref()
            .is_some_and(|usb| retained(usb).is_none())
        {
            self.selected = None;
        }
        if self.selected.is_none() {
            if let [only] = state.devices.as_slice() {
                // Automatic selection must never arm Enter with an old preview.
                self.previews.remove(&only.usb);
                self.selected = Some(only.usb.clone());
            }
        }
        self.state = state;
    }

    // Return whether the original connection can still display its reminder.
    pub fn finish_write(&mut self, port: Port, changed: bool, replug: bool) -> bool {
        if self
            .state
            .device(Some(&port.usb))
            .is_some_and(|d| same_connection(d, &port))
        {
            self.previews.remove(&port.usb);
            if replug {
                self.pending_replug.insert(port.usb);
            } else if changed {
                self.pending_replug.remove(&port.usb);
            }
            return true;
        }
        false
    }

    pub fn needs_replug(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|usb| self.pending_replug.contains(usb))
    }

    pub fn row(&self) -> Option<usize> {
        let profiles = &self.state.profiles;
        if let Some(d) = self.device() {
            if let Some(preview) = self.previews.get(&d.usb) {
                return profiles.iter().position(|p| p == preview);
            }
            profiles.iter().position(|p| d.matches(p))
        } else {
            self.browsing
                .as_ref()
                .and_then(|key| profiles.iter().position(|p| key.identifies(p)))
                .or_else(|| (!profiles.is_empty()).then_some(0))
        }
    }

    pub fn preview(&self) -> Option<&Profile> {
        self.previews.get(self.selected.as_ref()?)
    }

    pub fn select_device(&mut self, row: usize) {
        let usb = &self.state.devices[row].usb;
        if self.state.device(Some(usb)).is_some() {
            self.selected = Some(usb.clone());
        }
    }

    pub fn select_profile(&mut self, row: usize) {
        let profile = &self.state.profiles[row];
        if let Some(usb) = &self.selected {
            self.previews.insert(usb.clone(), profile.clone());
        } else {
            self.browsing = Some(profile.key());
        }
    }

    pub fn step_device(&mut self, forward: bool) {
        let devices = &self.state.devices;
        let start = devices
            .iter()
            .position(|d| Some(&d.usb) == self.selected.as_ref())
            .map_or(0, |i| i + usize::from(forward));
        let (before, after) = devices.split_at(start);
        let mut choices = after
            .iter()
            .chain(before)
            .filter(|d| self.state.device(Some(&d.usb)).is_some());
        let next = if forward {
            choices.next()
        } else {
            choices.next_back()
        };
        self.selected = next.map(|d| d.usb.clone());
    }

    pub fn navigate(&mut self, key: KeyCode) {
        if key == KeyCode::Tab {
            self.step_device(true);
            return;
        }
        let n = self.state.profiles.len();
        if n == 0 {
            return;
        }
        let row = match key {
            KeyCode::Up | KeyCode::Char('k') => (self.row().unwrap_or(0) + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.row().map_or(0, |i| (i + 1) % n),
            KeyCode::Home => 0,
            KeyCode::End => n - 1,
            _ => return,
        };
        self.select_profile(row);
    }

    pub fn action(&self, undo: bool) -> Result<(Device, Action)> {
        let d = self.device().context(if self.state.devices.is_empty() {
            "请先连接设备并检查配置盘。"
        } else {
            "请按 Tab 选择烧录器主机。"
        })?;
        ensure!(d.ready, "{}", d.issue);
        let action = if undo {
            ensure!(d.undo.address.is_some(), "本次连接没有匹配的撤销记录。");
            Action::Undo
        } else {
            ensure!(
                !self.state.profiles.is_empty(),
                "{} {}",
                profiles::EMPTY,
                self.state.warning
            );
            let p = self.preview().context("请先用 ↑↓ 选择要应用的 profile。")?;
            Action::Set(p.clone())
        };
        Ok((d.clone(), action))
    }
}
