//! The terminal owns the visible selection. The worker never picks a target.
#[cfg(target_os = "linux")]
use crate::linux::authorize;
mod clipboard;
mod copy;
mod mouse;
mod paste;
mod render;
mod view;
mod worker;

use crate::{
    engine::{Engine, Host},
    profiles::sync,
    usb::Filter,
};
use anyhow::{bail, ensure, Result};
use crossterm::{
    cursor::{Hide, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    style::ResetColor,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    io::{self, IsTerminal},
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    time::{Duration, Instant},
};
use view::View;
use worker::{Message, Request, Update};

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

struct Terminal {
    colors: bool,
    mouse: bool,
}
impl Terminal {
    fn enter(mouse: bool) -> Result<Self> {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "dap tui 需要交互式终端。脚本请使用 dap status --json。"
        );
        terminal::enable_raw_mode()?;
        let mut guard = Self {
            colors: anstream::AutoStream::choice(&io::stdout()) != anstream::ColorChoice::Never,
            mouse: false,
        };
        crossterm::style::force_color_output(guard.colors);
        execute!(io::stdout(), EnterAlternateScreen, Hide)?;
        #[cfg(unix)]
        execute!(io::stdout(), event::EnableBracketedPaste)?;
        guard.capture_mouse(mouse)?;
        Ok(guard)
    }

    fn capture_mouse(&mut self, enabled: bool) -> io::Result<()> {
        if enabled == self.mouse {
            return Ok(());
        }
        if enabled {
            self.mouse = true;
            execute!(
                io::stdout(),
                event::EnableMouseCapture,
                event::EnableFocusChange
            )?;
        } else {
            execute!(
                io::stdout(),
                event::DisableFocusChange,
                event::DisableMouseCapture
            )?;
            self.mouse = false;
        }
        Ok(())
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.capture_mouse(false);
        #[cfg(unix)]
        let _ = execute!(io::stdout(), event::DisableBracketedPaste);
        if self.colors {
            let _ = execute!(io::stdout(), ResetColor);
        }
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

#[derive(Default)]
struct Screen {
    view: View,
    mouse: mouse::Mouse,
    copy: copy::State,
    paste: Option<paste::Page>,
    notice: Option<Result<String>>,
    lost_connection: bool,
    writing: bool,
    reading: bool,
    syncing: bool,
    demo: bool,
}

impl Screen {
    fn receive(&mut self, update: Update) -> bool {
        if !std::mem::take(&mut self.reading)
            && update.result.is_none()
            && update.synced.is_none()
            && update.state == self.view.state
        {
            return false;
        }
        self.mouse.cancel();
        self.view.update(update.state);
        self.update_copy();
        if let Some(result) = update.result {
            self.writing = false;
            self.lost_connection = false;
            self.notice = Some(result.map(|(port, outcome)| {
                let bus = port.usb.bus_id.clone();
                let retained = self
                    .view
                    .finish_write(port, outcome.changed, outcome.replug);
                #[cfg(target_os = "linux")]
                if outcome.unmount_failed && !retained {
                    self.lost_connection = true;
                    return format!(
                        "Bus {bus} 卸载失败，请勿拔线。按 R 重试。{}",
                        outcome.message
                    );
                }
                if outcome.replug && !retained {
                    // A reset can drop the original connection before the
                    // worker publishes the result. Never warn on a new probe.
                    self.lost_connection = true;
                    return format!(
                        "Bus {bus} 已写入，生效未确认。请核对原主机。{} {}",
                        crate::engine::REPLUG,
                        outcome.message
                    );
                }
                if !retained && outcome.changed {
                    return format!("Bus {bus} {}", outcome.message);
                }
                outcome.message
            }));
        } else if !self.lost_connection {
            self.notice = None;
        }
        if let Some(result) = update.synced {
            self.syncing = false;
            if let Some(page) = &mut self.paste {
                page.finish(result);
            } else if let Err(err) = result {
                if let Some(failure) = err.downcast_ref::<sync::Unavailable>() {
                    let reason = format!("共享配置同步失败。{}", failure.reason);
                    self.paste = Some(paste::Page::new(failure.subscription.clone(), Some(reason)));
                } else {
                    self.notice = Some(Err(err));
                }
            } else {
                self.notice = Some(result.map(|report| report.message));
            }
        }
        true
    }

    fn event(&mut self, event: Event, requests: &SyncSender<Request>) -> Result<bool> {
        self.mouse.cancel();
        if let Some(page) = self.paste.as_mut().filter(|_| !self.copy.captures_input()) {
            if page.handle(event, requests)? {
                self.paste = None;
            }
        } else if let Event::Key(key) = event {
            if key.kind == KeyEventKind::Press && !self.writing {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                    return Ok(true);
                }
                if self.copy.captures_input() {
                    if !self.reading || key.code == KeyCode::Esc {
                        self.copy.handle(key.code);
                    }
                    return Ok(false);
                }
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('q' | 'Q')) {
                    return Ok(true);
                }
                if !self.reading {
                    if matches!(key.code, KeyCode::Char('c' | 'C'))
                        && !(key.modifiers - KeyModifiers::SHIFT).is_empty()
                    {
                        return Ok(false);
                    }
                    if matches!(key.code, KeyCode::Enter | KeyCode::Char('u' | 'U'))
                        && !render::fits(terminal::size()?)
                    {
                        return Ok(false);
                    }
                    self.key(key.code, requests)?;
                }
            }
        }
        Ok(false)
    }

    fn key(&mut self, code: KeyCode, requests: &SyncSender<Request>) -> Result<()> {
        if matches!(code, KeyCode::Char('c' | 'C')) {
            self.start_copy();
            return Ok(());
        }
        self.notice = None;
        self.lost_connection = false;
        match code {
            KeyCode::Char('p' | 'P') if !self.syncing => {
                if let Some(source) = &self.view.state.subscription {
                    self.paste = Some(paste::Page::new(source.clone(), None));
                } else {
                    self.notice = Some(Err(anyhow::anyhow!(
                        "无法读取订阅源。{}",
                        self.view.state.warning
                    )));
                }
            }
            KeyCode::Char('s' | 'S') if !self.demo && !self.syncing => {
                match requests.try_send(Request::Sync) {
                    Ok(()) => self.syncing = true,
                    Err(mpsc::TrySendError::Full(_)) => {
                        self.notice = Some(Err(anyhow::anyhow!("正在刷新，请稍后重试。")));
                    }
                    Err(mpsc::TrySendError::Disconnected(_)) => bail!("检测任务已停止。"),
                }
            }
            KeyCode::Char('r' | 'R') => {
                // A refresh already waiting in the queue covers repeated R presses.
                if let Err(mpsc::TrySendError::Disconnected(_)) =
                    requests.try_send(Request::Refresh)
                {
                    bail!("检测任务已停止。");
                }
            }
            KeyCode::Enter | KeyCode::Char('u' | 'U') => {
                match self.view.action(code != KeyCode::Enter) {
                    Err(e) => self.notice = Some(Err(e)),
                    Ok(change) => match requests.try_send(Request::Change(Box::new(change))) {
                        Ok(()) => self.writing = true,
                        Err(mpsc::TrySendError::Full(_)) => {
                            self.notice = Some(Err(anyhow::anyhow!("正在刷新，请稍后重试。")));
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => bail!("检测任务已停止。"),
                    },
                }
            }
            _ => {
                self.view.navigate(code);
                self.update_copy();
            }
        }
        Ok(())
    }
}

fn interact(
    mut terminal: Terminal,
    host: &dyn Host,
    requests: SyncSender<Request>,
    updates: Receiver<Message>,
) -> Result<u8> {
    let mut screen = Screen {
        demo: host.is_demo(),
        mouse: mouse::Mouse::new(terminal.mouse),
        ..Screen::default()
    };
    let mut renderer = render::Renderer::new(terminal.colors);
    let mut dirty = false;
    loop {
        if screen.copy.poll(Instant::now(), &mut io::stdout()) {
            screen.mouse.cancel();
            screen.update_copy();
            dirty = true;
        }
        terminal.capture_mouse(screen.mouse.enabled && !screen.copy.manual())?;
        match updates.try_recv() {
            Ok(Message::Update(update)) => dirty |= screen.receive(*update),
            #[cfg(target_os = "linux")]
            Ok(Message::Refreshing) => {
                screen.mouse.cancel();
                screen.reading = true;
                dirty = true;
            }
            #[cfg(target_os = "linux")]
            Ok(Message::Authorize(reply)) => {
                // Never route a paste into a password prompt.
                if screen.paste.is_some() {
                    let _ = reply.send(Err(anyhow::anyhow!("请退出导入页后按 R 授权。")));
                    continue;
                }
                if screen.copy.captures_input() {
                    let _ = reply.send(Err(anyhow::anyhow!("请退出复制页后按 R 授权。")));
                    continue;
                }
                screen.mouse.cancel();
                drop(terminal);
                let result = authorize::sudo();
                terminal = Terminal::enter(screen.mouse.enabled)?;
                renderer = render::Renderer::new(terminal.colors);
                dirty = true;
                let _ = reply.send(result);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => bail!("检测任务已停止。"),
        }
        // Coalesce redraws when the terminal delivers a whole paste as keys.
        if dirty && (screen.paste.is_none() || !event::poll(Duration::ZERO)?) {
            renderer.draw(&mut screen, host.label())?;
            dirty = false;
        }
        if !event::poll(Duration::from_millis(50))? {
            continue;
        }
        match event::read()? {
            Event::Mouse(mouse) => {
                if !terminal.mouse {
                    continue;
                }
                // The import page can have a pending redraw after a paste.
                // Never dispatch a pointer event against the previous page.
                if dirty {
                    renderer.draw(&mut screen, host.label())?;
                    dirty = false;
                }
                if matches!(
                    mouse.kind,
                    event::MouseEventKind::Down(_) | event::MouseEventKind::Up(_)
                ) && !renderer.current()?
                {
                    screen.mouse.cancel();
                    dirty = true;
                    continue;
                }
                match screen.mouse_event(mouse, renderer.hit(mouse), Instant::now(), &requests)? {
                    mouse::Effect::Quit => break,
                    mouse::Effect::Redraw => dirty = true,
                    mouse::Effect::None => {}
                }
            }
            other => {
                // Do not copy a target the user cannot see during resizing.
                if let Event::Key(key) = &other {
                    let copy = matches!(key.code, KeyCode::Char('c' | 'C'))
                        && !key.modifiers.contains(KeyModifiers::CONTROL)
                        && screen.paste.is_none();
                    let confirm = key.code == KeyCode::Enter && screen.copy.captures_input();
                    if (copy || confirm) && !renderer.current()? {
                        dirty = true;
                        continue;
                    }
                }
                if screen.event(other, &requests)? {
                    break;
                }
                dirty = true;
            }
        }
    }
    Ok(0)
}

pub fn run(
    home: PathBuf,
    host: &(dyn Host + Sync),
    filter: &Filter,
    mouse: bool,
    #[cfg(target_os = "linux")] auto_mount: bool,
) -> Result<u8> {
    let terminal = Terminal::enter(mouse)?;
    #[cfg(target_os = "linux")]
    let closing = AtomicBool::new(false);
    #[cfg(target_os = "linux")]
    let mut session = (auto_mount && !host.is_demo())
        .then(|| crate::linux::mount::Session::new(&home, filter, &closing));
    let result = std::thread::scope(|scope| {
        let (send, requests) = mpsc::sync_channel(1);
        let (publish, updates) = mpsc::sync_channel(1);
        #[cfg(target_os = "linux")]
        let mounts = session.as_mut();
        let home = home.clone();
        scope.spawn(move || {
            worker::run(
                Engine { home, host },
                filter,
                requests,
                publish,
                REFRESH_INTERVAL,
                #[cfg(target_os = "linux")]
                mounts,
            )
        });
        let result = interact(terminal, host, send, updates);
        #[cfg(target_os = "linux")]
        closing.store(true, Ordering::Relaxed);
        result
    });
    // The terminal has been restored and any in-flight operation has finished.
    #[cfg(target_os = "linux")]
    if let Some(session) = session {
        session.close(authorize::sudo)?;
    }
    result
}

#[cfg(test)]
mod tests;
