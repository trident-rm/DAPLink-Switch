//! The terminal owns the visible selection. The worker never picks a target.
#[cfg(target_os = "linux")]
mod authorize;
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
    time::Duration,
};
use view::View;
use worker::{Message, Request, Update};

const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

struct Terminal {
    colors: bool,
}
impl Terminal {
    fn enter() -> Result<Self> {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "dap tui 需要交互式终端。脚本请使用 dap status --json。"
        );
        terminal::enable_raw_mode()?;
        let guard = Self {
            colors: anstream::AutoStream::choice(&io::stdout()) != anstream::ColorChoice::Never,
        };
        crossterm::style::force_color_output(guard.colors);
        execute!(io::stdout(), EnterAlternateScreen, Hide)?;
        #[cfg(unix)]
        execute!(io::stdout(), event::EnableBracketedPaste)?;
        Ok(guard)
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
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
    paste: Option<paste::Page>,
    notice: Option<Result<String>>,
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
        self.view.update(update.state);
        self.notice = update.result.map(|result| {
            self.writing = false;
            result.map(|(port, outcome)| {
                self.view.finish_write(port, outcome.replug);
                outcome.message
            })
        });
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
        if let Some(page) = &mut self.paste {
            if page.handle(event, requests)? {
                self.paste = None;
            }
        } else if let Event::Key(key) = event {
            if key.kind == KeyEventKind::Press && !self.writing {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('q' | 'Q'))
                    || key.modifiers.contains(KeyModifiers::CONTROL)
                        && key.code == KeyCode::Char('c')
                {
                    return Ok(true);
                }
                if !self.reading {
                    self.key(key.code, requests)?;
                }
            }
        }
        Ok(false)
    }

    fn key(&mut self, code: KeyCode, requests: &SyncSender<Request>) -> Result<()> {
        self.notice = None;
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
                if !render::fits(terminal::size()?) {
                    return Ok(());
                }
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
            _ => self.view.navigate(code),
        }
        Ok(())
    }
}

fn interact(
    terminal: Terminal,
    host: &dyn Host,
    requests: SyncSender<Request>,
    updates: Receiver<Message>,
) -> Result<u8> {
    let mut screen = Screen {
        demo: host.is_demo(),
        ..Screen::default()
    };
    let mut renderer = render::Renderer::new(terminal.colors);
    #[cfg(target_os = "linux")]
    let mut terminal = terminal;
    let mut dirty = false;
    loop {
        match updates.try_recv() {
            Ok(Message::Update(update)) => dirty |= screen.receive(*update),
            #[cfg(target_os = "linux")]
            Ok(Message::Refreshing) => {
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
                drop(terminal);
                let result = authorize::sudo();
                terminal = Terminal::enter()?;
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
        if screen.event(event::read()?, &requests)? {
            break;
        }
        dirty = true;
    }
    Ok(0)
}

pub fn run(
    home: PathBuf,
    host: &(dyn Host + Sync),
    filter: &Filter,
    #[cfg(target_os = "linux")] auto_mount: bool,
) -> Result<u8> {
    let terminal = Terminal::enter()?;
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
