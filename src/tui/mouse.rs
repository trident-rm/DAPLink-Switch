//! Targets come from the last painted frame. A state change, resize, key or
//! focus transition cancels a gesture before any row indices can be reused.
use super::{Request, Screen};
use anyhow::Result;
use crossterm::event::{Event, KeyCode, MouseButton, MouseEvent, MouseEventKind};
use std::{
    sync::mpsc::SyncSender,
    time::{Duration, Instant},
};

const DOUBLE_CLICK: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Device(usize),
    Profile(usize),
    Mount(usize),
    Key(KeyCode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    Devices,
    Profiles,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Hit {
    pub target: Option<Target>,
    pub list: Option<List>,
}

#[derive(Default)]
pub(super) struct Mouse {
    pub enabled: bool,
    pub hot: Option<Target>,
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
        self.pressed = None;
        self.hot = None;
    }

    pub fn hot_key(&self) -> Option<KeyCode> {
        match self.hot {
            Some(Target::Key(key)) => Some(key),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    None,
    Redraw,
    Quit,
}

impl Screen {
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
        match event.kind {
            Moved => {
                // Hover only changes the paint. In particular it cannot arm Enter.
                mouse.pressed = None;
                let old = std::mem::replace(&mut mouse.hot, hit.target);
                return Ok(redraw(old != hit.target));
            }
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
                return self.click(target, requests);
            }
            ScrollDown | ScrollUp => {
                mouse.cancel();
                let down = event.kind == ScrollDown;
                let key = if down { KeyCode::Down } else { KeyCode::Up };
                if self.copy.captures_input() {
                    self.copy.handle(key);
                } else if let Some(page) = &mut self.paste {
                    page.handle(Event::Key(key.into()), requests)?;
                } else {
                    match hit.list {
                        Some(List::Devices) => {
                            self.notice = None;
                            self.view.step_device(down);
                            self.update_copy();
                        }
                        Some(List::Profiles) => self.key(key, requests)?,
                        None => return Ok(redraw(highlighted)),
                    }
                }
                return Ok(Effect::Redraw);
            }
            _ => {
                mouse.cancel();
                return Ok(redraw(highlighted));
            }
        }
        Ok(Effect::None)
    }

    fn click(&mut self, target: Target, requests: &SyncSender<Request>) -> Result<Effect> {
        self.mouse.hot = None;
        match target {
            // Buttons share the keyboard dispatcher, including the import
            // page's exclusive handling of Enter, Esc and F2.
            Target::Key(code) => {
                if self.event(Event::Key(code.into()), requests)? {
                    return Ok(Effect::Quit);
                }
            }
            Target::Mount(row) => self.copy.choose(row),
            _ if self.paste.is_some() || self.copy.captures_input() => return Ok(Effect::None),
            Target::Device(row) => {
                self.view.select_device(row);
                self.notice = None;
            }
            Target::Profile(row) => {
                // The clicked row can differ from the keyboard or wheel selection.
                self.view.select_profile(row);
                if self.view.device().is_some() {
                    self.key(KeyCode::Enter, requests)?;
                }
            }
        }
        self.update_copy();
        Ok(Effect::Redraw)
    }
}
