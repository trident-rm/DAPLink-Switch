//! Copy paths from the same snapshot as the displayed warning or USB row.
//! This action never sends a request to the device worker.
use super::{clipboard, Screen};
use crate::engine::MountPoint;
use crossterm::{clipboard::CopyToClipboard, event::KeyCode, execute};
use std::{
    io::Write,
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Choose {
        points: Vec<MountPoint>,
        selected: Option<usize>,
    },
    Requested(MountPoint),
    Sending {
        point: MountPoint,
        job: thread::JoinHandle<Result<(), &'static str>>,
    },
    Copied {
        point: MountPoint,
        until: Instant,
    },
    Manual {
        point: MountPoint,
        reason: &'static str,
        sent: bool,
        scroll: usize,
    },
}

impl State {
    pub(super) fn captures_input(&self) -> bool {
        !matches!(self, Self::Idle | Self::Copied { .. })
    }

    pub(super) fn manual(&self) -> bool {
        matches!(self, Self::Manual { .. })
    }

    pub(super) fn choose(&mut self, row: usize) {
        if let Self::Choose { points, .. } = self {
            if row < points.len() {
                *self = Self::Requested(points.remove(row));
            }
        }
    }

    // Only the terminal thread may send escape sequences. A slow desktop
    // clipboard must not stall polling or hold up a device operation.
    pub(super) fn poll(&mut self, now: Instant, out: &mut impl Write) -> bool {
        match self {
            Self::Requested(point) => {
                let text = point.root.display().to_string();
                let job = thread::spawn(move || clipboard::system(&text));
                *self = Self::Sending {
                    point: point.clone(),
                    job,
                };
            }
            Self::Sending { job, .. } if job.is_finished() => {
                let Self::Sending { point, job } = std::mem::take(self) else {
                    unreachable!()
                };
                *self = Self::finish(
                    point,
                    job.join().unwrap_or(Err("复制任务异常退出")),
                    now,
                    out,
                );
            }
            Self::Copied { until, .. } if now >= *until => *self = Self::Idle,
            _ => return false,
        }
        true
    }

    pub(super) fn finish(
        point: MountPoint,
        result: Result<(), &'static str>,
        now: Instant,
        out: &mut impl Write,
    ) -> Self {
        match result {
            Ok(()) => Self::Copied {
                point,
                until: now + Duration::from_secs(2),
            },
            Err(reason) => {
                let text = point.root.display().to_string();
                let sent = execute!(out, CopyToClipboard::to_clipboard_from(text)).is_ok();
                Self::Manual {
                    point,
                    reason,
                    sent,
                    scroll: 0,
                }
            }
        }
    }

    pub(super) fn handle(&mut self, key: KeyCode) {
        if key == KeyCode::Esc && !matches!(self, Self::Sending { .. }) {
            *self = Self::Idle;
            return;
        }
        if let Self::Manual { scroll, .. } = self {
            match key {
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                _ => {}
            }
        }
        if let Self::Choose { points, selected } = self {
            let n = points.len();
            if n == 0 {
                return;
            }
            match key {
                KeyCode::Up | KeyCode::Char('k') => {
                    *selected = Some((selected.unwrap_or(0) + n - 1) % n);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    *selected = Some(selected.map_or(0, |i| (i + 1) % n));
                }
                KeyCode::Enter => {
                    if let Some(i) = *selected {
                        self.choose(i);
                    }
                }
                _ => {}
            }
        }
    }
}

impl Screen {
    pub(super) fn can_copy(&self) -> bool {
        !self.demo
            && !self.writing
            && !self.reading
            && (!self.view.state.mount_issues.is_empty()
                || self
                    .view
                    .device()
                    .is_some_and(|d| !d.port.root.as_os_str().is_empty()))
    }

    fn mount_points(&self) -> Vec<MountPoint> {
        let mut points: Vec<MountPoint> = Vec::new();
        for point in &self.view.state.mount_issues {
            if !points.iter().any(|p| p.root == point.root) {
                points.push(point.clone());
            }
        }
        if let Some(d) = self.view.device() {
            let root = &d.port.root;
            if !root.as_os_str().is_empty() && !points.iter().any(|p| p.root == *root) {
                points.push(MountPoint {
                    usb: d.usb.clone(),
                    root: root.clone(),
                    label: "已挂载",
                });
            }
        }
        points
    }

    pub(super) fn start_copy(&mut self) {
        if !self.can_copy() {
            return;
        }
        let mut points = self.mount_points();
        self.copy = match points.len() {
            0 => State::Idle,
            1 => State::Requested(points.remove(0)),
            _ => State::Choose {
                points,
                selected: Some(0),
            },
        };
    }

    pub(super) fn update_copy(&mut self) {
        if let State::Choose { points, .. } = &self.copy {
            let current = self.mount_points();
            if *points != current {
                // Keep consuming Enter even after the last choice disappears.
                self.copy = State::Choose {
                    points: current,
                    selected: None,
                };
            }
        } else if let State::Copied { point, .. } = &self.copy {
            if !self.mount_points().contains(point) {
                self.copy = State::Idle;
            }
        }
    }
}
