//! All USB I/O, including automatic refresh and post-write readback, happens
//! on the same worker. Commands carry the exact device and profile shown.
use crate::{
    engine::{Action, Device, Engine, Outcome, State},
    files::Port,
    profiles::{sync, Store, Subscription},
    usb::Filter,
};
use anyhow::Result;
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender},
    time::Duration,
};

pub(super) enum Request {
    Poll,
    Refresh,
    Sync,
    Import { source: Subscription, text: String },
    Change(Box<(Device, Action)>),
}

pub(super) enum Message {
    Update(Box<Update>),
    #[cfg(target_os = "linux")]
    Refreshing,
    #[cfg(target_os = "linux")]
    Authorize(SyncSender<Result<()>>),
}

pub(super) struct Update {
    pub state: State,
    pub result: Option<Result<(Port, Outcome)>>,
    pub synced: Option<Result<sync::Report>>,
}

pub(super) fn scan(engine: &Engine, filter: &Filter) -> State {
    let mut state = match engine.state() {
        Ok(state) => state,
        Err(e) => return scan_error(engine, e),
    };
    if let Err(e) = state.restrict(filter) {
        state.devices.clear();
        state.warning = format!("{e:#}");
    }
    state
}

fn scan_error(engine: &Engine, err: anyhow::Error) -> State {
    let mut state = engine.local_state();
    state.warning = format!("检测失败。{err:#} {}", state.warning);
    state
}

#[cfg(target_os = "linux")]
fn authorize(updates: &SyncSender<Message>) -> Result<()> {
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    updates
        .send(Message::Authorize(reply))
        .map_err(|_| anyhow::anyhow!("界面已关闭。"))?;
    answer.recv()?
}

pub(super) fn change(
    engine: &Engine,
    filter: &Filter,
    (device, action): (Device, Action),
) -> Result<(Port, Outcome)> {
    // The managed Linux TUI goes through Session::change. With automatic
    // mounts disabled, even a firmware restart must leave the mount alone.
    #[cfg(target_os = "linux")]
    let outcome = engine.switch_locked(
        filter,
        &device,
        action,
        &crate::files::session_lock(&engine.home)?,
        crate::linux::mount::activate_existing,
    )?;
    #[cfg(not(target_os = "linux"))]
    let outcome = engine.switch(filter, &device, action)?;
    Ok((device.port, outcome))
}

pub(super) fn run(
    engine: Engine,
    filter: &Filter,
    requests: Receiver<Request>,
    updates: SyncSender<Message>,
    interval: Duration,
    #[cfg(target_os = "linux")] mut mounts: Option<&mut crate::linux::mount::Session<'_>>,
) {
    // USB enumeration may take a while. Make local profiles available first.
    let mut local = engine.local_state();
    local.warning.push_str("正在检测 Horco V208…");
    if updates
        .send(Message::Update(Box::new(Update {
            state: local,
            result: None,
            synced: None,
        })))
        .is_err()
    {
        return;
    }
    let mut request = Request::Poll;
    let mut download = None;
    let store = Store::new(&engine.home);
    loop {
        let mut synced = None;
        #[cfg(target_os = "linux")]
        let poll = matches!(request, Request::Poll | Request::Refresh);
        #[cfg(target_os = "linux")]
        let retry = matches!(request, Request::Refresh);
        let result = match request {
            Request::Poll | Request::Refresh => None,
            Request::Sync => {
                if !engine.host.is_demo() && download.is_none() {
                    let home = engine.home.clone();
                    // Only the read-only download can outlive the TUI. Publish on
                    // this worker so an explicit write can never race the commit.
                    download = Some(std::thread::spawn(move || sync::download(&home)));
                }
                None
            }
            Request::Import { source, text } => {
                synced = Some(sync::import(&store, source, &text, false));
                None
            }
            Request::Change(pair) => {
                #[cfg(target_os = "linux")]
                let result = match mounts.as_deref_mut() {
                    Some(session) => session.change(*pair, || authorize(&updates)),
                    None => change(&engine, filter, *pair),
                };
                #[cfg(not(target_os = "linux"))]
                let result = change(&engine, filter, *pair);
                Some(result)
            }
        };
        if result.is_none()
            && synced.is_none()
            && download.as_ref().is_some_and(|job| job.is_finished())
        {
            let response = download
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("下载任务异常退出。")));
            synced = Some(response.and_then(|data| sync::apply(&store, data, false)));
        }
        let refresh = || scan(&engine, filter);
        #[cfg(target_os = "linux")]
        let state = match mounts.as_deref_mut() {
            Some(session) => {
                let state = if poll {
                    if retry && updates.send(Message::Refreshing).is_err() {
                        break;
                    }
                    session.refresh(retry, || authorize(&updates))
                } else {
                    session.state()
                };
                state.unwrap_or_else(|e| {
                    let mut state = scan_error(&engine, e);
                    session.add_pending(&mut state);
                    state
                })
            }
            None => refresh(),
        };
        #[cfg(not(target_os = "linux"))]
        let state = refresh();
        if updates
            .send(Message::Update(Box::new(Update {
                state,
                result,
                synced,
            })))
            .is_err()
        {
            break;
        }
        request = match requests.recv_timeout(interval) {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => Request::Poll,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}
