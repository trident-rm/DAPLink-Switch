//! Targets come from the last painted frame. A state change, resize, key or
//! focus transition cancels a gesture before any row indices can be reused.
use super::{Request, Screen};
use anyhow::Result;
use crossterm::event::{Event, KeyCode, MouseButton, MouseEvent, MouseEventKind};
use std::{
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};

const DWELL: Duration = Duration::from_millis(150);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Device(usize),
    Profile(usize),
    Key(KeyCode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    Devices,
    Profiles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub list: List,
    pub first: usize,
    pub last_start: usize,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Hit {
    pub target: Option<Target>,
    pub window: Option<Window>,
}

#[derive(Default)]
pub(super) struct Mouse {
    pub enabled: bool,
    pub hot: Option<KeyCode>,
    pub device_top: Option<usize>,
    pub profile_top: Option<usize>,
    pending: Option<(usize, Instant)>,
    pressed: Option<Target>,
    last_click: Option<(u16, u16, Instant)>,
}

impl Mouse {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Self::default()
        }
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.pressed = None;
        self.hot = None;
    }

    pub fn recenter(&mut self) {
        self.device_top = None;
        self.profile_top = None;
    }

    pub fn timeout(&self) -> Duration {
        let poll = Duration::from_millis(50);
        self.pending.map_or(poll, |(_, due)| {
            poll.min(due.saturating_duration_since(Instant::now()))
        })
    }

    fn moved(&mut self, hit: Hit, now: Instant) -> bool {
        self.pressed = None;
        let hot = match hit.target {
            Some(Target::Key(key)) => Some(key),
            _ => None,
        };
        if let Some(Target::Profile(row)) = hit.target {
            // Keep the viewport where the pointer found this row. Horizontal
            // movement within one profile does not restart the dwell timer.
            self.profile_top = hit.window.map(|w| w.first);
            if self.pending.is_none_or(|(i, _)| i != row) {
                self.pending = Some((row, now + DWELL));
            }
        } else {
            self.pending = None;
        }
        std::mem::replace(&mut self.hot, hot) != hot
    }

    fn scroll(&mut self, window: Window, down: bool) -> bool {
        let next = if down {
            (window.first + 1).min(window.last_start)
        } else {
            window.first.saturating_sub(1)
        };
        if next == window.first {
            return false;
        }
        match window.list {
            List::Devices => self.device_top = Some(next),
            List::Profiles => self.profile_top = Some(next),
        }
        true
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    None,
    Redraw,
    Quit,
}

impl Screen {
    pub(super) fn hover(&mut self, now: Instant) -> bool {
        let Some((row, due)) = self.mouse.pending else {
            return false;
        };
        if now < due {
            return false;
        }
        self.mouse.pending = None;
        if self.view.row() == Some(row)
            && (self.view.device().is_none() || self.view.preview().is_some())
        {
            return false;
        }
        self.view.select_profile(row);
        true
    }

    pub(super) fn mouse_event(
        &mut self,
        event: MouseEvent,
        hit: Hit,
        now: Instant,
        requests: &SyncSender<Request>,
    ) -> Result<Effect> {
        use MouseEventKind::*;
        let mouse = &mut self.mouse;
        if !mouse.enabled || self.writing {
            return Ok(Effect::None);
        }
        let redraw = |changed| {
            if changed {
                Effect::Redraw
            } else {
                Effect::None
            }
        };
        let highlighted = mouse.hot.is_some();
        if !event.modifiers.is_empty()
            || (self.reading && hit.target != Some(Target::Key(KeyCode::Char('q'))))
        {
            mouse.cancel();
            return Ok(redraw(highlighted));
        }
        if event.kind == Moved {
            return Ok(redraw(mouse.moved(hit, now)));
        }
        mouse.pending = None;
        match event.kind {
            Down(MouseButton::Left) => {
                // A successful write can insert the three-line replug reminder
                // under a second click. Guard the position, not just the ID.
                let repeat = mouse.last_click.is_some_and(|(col, row, time)| {
                    event.row == row
                        && event.column.abs_diff(col) <= 2
                        && now.duration_since(time) < DOUBLE_CLICK
                });
                mouse.pressed = hit.target.filter(|_| !repeat);
            }
            Up(MouseButton::Left) => {
                let Some(target) = mouse.pressed.take().filter(|t| Some(*t) == hit.target) else {
                    return Ok(Effect::None);
                };
                mouse.last_click = Some((event.column, event.row, now));
                return self.click(target, hit.window, requests);
            }
            ScrollDown | ScrollUp => {
                mouse.cancel();
                let down = event.kind == ScrollDown;
                if let Some(page) = &mut self.paste {
                    let key = if down { KeyCode::Down } else { KeyCode::Up };
                    page.handle(Event::Key(key.into()), requests)?;
                    return Ok(Effect::Redraw);
                }
                let scrolled = hit.window.is_some_and(|w| mouse.scroll(w, down));
                return Ok(redraw(scrolled || highlighted));
            }
            _ => {
                mouse.cancel();
                return Ok(redraw(highlighted));
            }
        }
        Ok(Effect::None)
    }

    fn click(
        &mut self,
        target: Target,
        window: Option<Window>,
        requests: &SyncSender<Request>,
    ) -> Result<Effect> {
        self.mouse.hot = None;
        match target {
            // Buttons share the keyboard dispatcher, including the import
            // page's exclusive handling of Enter, Esc and F2.
            Target::Key(code) => {
                if self.event(Event::Key(code.into()), requests)? {
                    return Ok(Effect::Quit);
                }
            }
            _ if self.paste.is_some() => return Ok(Effect::None),
            Target::Device(row) => {
                self.view.select_device(row);
                self.notice = None;
                self.mouse.recenter();
            }
            Target::Profile(row) => {
                // A click may precede the hover deadline, or the terminal may
                // not report motion at all. Always use the clicked row.
                self.view.select_profile(row);
                self.mouse.profile_top = window.map(|w| w.first);
                if self.view.device().is_some() {
                    self.key(KeyCode::Enter, requests)?;
                }
            }
        }
        Ok(Effect::Redraw)
    }
}
