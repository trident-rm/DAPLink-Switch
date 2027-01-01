use super::*;
use crate::{engine::Demo, files::Port, profiles};
use std::{cell::RefCell, fs};

#[derive(Default)]
struct Probes(RefCell<Option<Vec<Port>>>);
impl Host for Probes {
    fn label(&self) -> &'static str {
        "测试"
    }
    fn scan(&self) -> Result<Vec<Port>> {
        self.0
            .borrow()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("模拟扫描错误"))
    }
}

fn custom(address: &str) -> String {
    format!(
        r#"[[profiles]]
id = "bench"
name = "调试台"
description = "保持速率"
address = "{address}"
rate = "keep"
"#
    )
}

#[test]
fn copy_uses_the_full_diagnostic_path_without_dismissing_notices_or_accessing_usb() -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut screen = Screen::default();
    let path = "/run/daplink-switch-1000-FAED-4874-0123ABCD-1-2";
    screen.view.state.warning = format!("请手动核对挂载点 {path}。");
    screen
        .view
        .state
        .mount_issues
        .push(crate::engine::MountPoint {
            usb: crate::usb::Usb::probe("faed", "4874", "0123ABCD", "1-2").unwrap(),
            root: path.into(),
            label: "挂载失败",
        });
    screen.notice = Some(Ok("请勿拔线".into()));
    screen.lost_connection = true;
    screen.event(Event::Key(KeyCode::Char('C').into()), &tx)?;
    let copy::State::Requested(point) = &screen.copy else {
        panic!("no copy")
    };
    assert_eq!(point.root, PathBuf::from(path));
    assert!(screen.notice.is_some() && screen.lost_connection);
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn chooser_deduplicates_by_path_and_keeps_enter_after_disconnect() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let mut screen = Screen::default();
    let mut initial = engine.state()?;
    let warning = crate::engine::MountPoint {
        usb: crate::usb::Usb::probe("faed", "4874", "0123ABCD", "1-2").unwrap(),
        root: "/run/stale".into(),
        label: "卸载失败",
    };
    initial.mount_issues = vec![warning.clone(), warning.clone()];
    screen.view.update(initial);
    screen.view.select_profile(1);
    let key = |s: &mut Screen, code: KeyCode| s.event(Event::Key(code.into()), &tx);
    key(&mut screen, KeyCode::Char('c'))?;
    let copy::State::Choose { points, selected } = &screen.copy else {
        panic!("no chooser")
    };
    assert_eq!(*selected, Some(0));
    assert_eq!(points.len(), 2);
    assert_eq!(points[0], warning);
    assert_eq!(points[1].root, demo.0);
    screen.reading = true;
    key(&mut screen, KeyCode::Enter)?;
    assert!(matches!(screen.copy, copy::State::Choose { .. }));
    screen.reading = false;
    key(&mut screen, KeyCode::Down)?;
    screen.receive(Update {
        state: engine.state()?,
        result: None,
        synced: None,
    });
    key(&mut screen, KeyCode::Enter)?;
    assert!(matches!(
        screen.copy,
        copy::State::Choose { selected: None, .. }
    ));
    key(&mut screen, KeyCode::Down)?;
    key(&mut screen, KeyCode::Enter)?;
    let copy::State::Requested(point) = &screen.copy else {
        panic!("no copy")
    };
    assert_eq!(point.root, demo.0);
    assert_eq!(screen.view.preview().unwrap().id, "central");
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn confirmed_and_unconfirmed_copies_keep_the_underlying_warning() -> Result<()> {
    let mut screen = Screen::default();
    let (tx, rx) = mpsc::sync_channel(1);
    screen
        .view
        .state
        .mount_issues
        .push(crate::engine::MountPoint {
            root: "/run/abc".into(),
            usb: Default::default(),
            label: "挂载失败",
        });
    screen.view.state.warning = "请手动核对挂载点 /run/abc。".into();
    let now = Instant::now();
    let mut out = Vec::new();
    for confirmed in [true, false] {
        screen.event(Event::Key(KeyCode::Char('c').into()), &tx)?;
        let copy::State::Requested(point) = &screen.copy else {
            panic!("no copy")
        };
        screen.copy = copy::State::finish(
            point.clone(),
            if confirmed { Ok(()) } else { Err("不可用") },
            now,
            &mut out,
        );
        if confirmed {
            assert!(out.is_empty());
            assert!(!screen
                .copy
                .poll(now + Duration::from_millis(1999), &mut out));
            assert!(screen.copy.poll(now + Duration::from_secs(2), &mut out));
            assert!(matches!(screen.copy, copy::State::Idle));
        } else {
            #[cfg(unix)]
            assert_eq!(out, b"\x1b]52;c;L3J1bi9hYmM=\x1b\\");
            assert!(screen.copy.manual());
            screen.event(Event::Key(KeyCode::Enter.into()), &tx)?;
            assert!(!screen.event(Event::Key(KeyCode::Esc.into()), &tx)?);
            assert!(!screen.copy.captures_input());
        }
        assert!(screen.view.state.warning.contains("手动核对"));
        assert!(rx.try_recv().is_err());
    }
    Ok(())
}

#[test]
fn offline_scan_failure_and_filter_errors_keep_local_profiles() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let probes = Probes::default();
    let engine = Engine {
        home: dir.path().join("state"),
        host: &probes,
    };
    let demo = Demo::multiple(dir.path())?;
    let path = profiles::Store::new(&engine.home).local;
    fs::write(path, custom("12345678"))?;
    let filter = Filter {
        serial: Some("0000DEAD".into()),
        ..Default::default()
    };
    let mut view = View::default();
    view.update(worker::scan(&engine, &filter));
    assert!(view.state.warning.contains("模拟扫描错误"));
    view.navigate(KeyCode::End);
    assert_eq!(view.row(), Some(3));
    for ports in [vec![], demo.scan()?] {
        probes.0.replace(Some(ports));
        view.update(worker::scan(&engine, &filter));
        assert!(view.state.warning.contains("筛选"));
        assert_eq!(view.row(), Some(3));
        assert!(view.device().is_none());
        assert!(view.action(false).is_err());
        assert!(view.action(true).is_err());
    }
    probes.0.replace(Some(vec![]));
    view.update(worker::scan(&engine, &Filter::default()));
    assert!(view.state.warning.is_empty());
    assert_eq!(view.row(), Some(3));
    probes.0.replace(Some(demo.scan()?[..1].to_vec()));
    view.update(worker::scan(&engine, &filter));
    assert!(view.device().is_some());
    assert_eq!(view.row(), Some(0));
    assert!(view.action(false).is_err());
    view.navigate(KeyCode::End);
    let pending = view.action(false)?;
    probes.0.replace(Some(demo.scan()?));
    assert!(worker::change(&engine, &filter, pending).is_err());
    assert!(!engine.home.join("backups").exists());
    Ok(())
}

#[test]
fn single_device_is_always_selected_without_reusing_a_previous_preview() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let probes = Probes::default();
    let engine = Engine {
        home: dir.path().join("state"),
        host: &probes,
    };
    let ports = Demo::multiple(dir.path())?.scan()?;
    let mut view = View::default();
    probes.0.replace(Some(ports[..1].to_vec()));
    view.update(engine.state()?);
    view.navigate(KeyCode::Down);
    probes.0.replace(Some(ports.clone()));
    view.update(engine.state()?);
    assert_eq!(view.preview().unwrap().id, "central");
    view.navigate(KeyCode::Tab);
    view.navigate(KeyCode::End);
    view.navigate(KeyCode::Tab);
    assert_eq!(view.preview().unwrap().id, "central");
    probes.0.replace(Some(ports[1..].to_vec()));
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().usb.bus_id, "1-2");
    assert!(view.action(false).is_err());
    assert_eq!(view.row(), None);
    view.navigate(KeyCode::Down);
    assert_eq!(view.row(), Some(0));
    let mut new_probe = ports[1].clone();
    new_probe.connection = Some("new-connection".into());
    probes.0.replace(Some(vec![new_probe]));
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().usb.bus_id, "1-2");
    assert!(view.action(false).is_err());
    probes.0.replace(Some(vec![]));
    view.update(engine.state()?);
    probes.0.replace(Some(ports[..1].to_vec()));
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().usb.bus_id, "1-1");
    assert!(view.preview().is_none());
    view.navigate(KeyCode::Down);
    let mut state = engine.state()?;
    state.devices[0].mode = "usb".into();
    view.update(state);
    assert!(view.preview().is_none());
    Ok(())
}

#[test]
fn replug_reminders_follow_the_written_connection_across_refresh_and_navigation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut ports = Demo::multiple(dir.path())?.scan()?;
    let probes = Probes(RefCell::new(Some(ports.clone())));
    let engine = Engine {
        home: dir.path().join("state"),
        host: &probes,
    };
    let mut screen = Screen::default();
    let (tx, _rx) = mpsc::sync_channel(1);
    let write = |screen: &mut Screen, undo| -> Result<()> {
        let result = worker::change(&engine, &Filter::default(), screen.view.action(undo)?);
        screen.receive(Update {
            state: engine.state()?,
            result: Some(result),
            synced: None,
        });
        Ok(())
    };
    screen.view.update(engine.state()?);
    screen.key(KeyCode::Tab, &tx)?;
    screen.key(KeyCode::Home, &tx)?;
    write(&mut screen, false)?;
    assert!(!screen.view.needs_replug(), "already matched");
    screen.key(KeyCode::Down, &tx)?;
    write(&mut screen, false)?;
    assert!(screen.view.needs_replug());
    screen.key(KeyCode::Up, &tx)?;
    let mut refreshed = engine.state()?;
    refreshed.synced_at = Some("2026-12-30T12:00:00Z".into());
    screen.receive(Update {
        state: refreshed,
        result: None,
        synced: None,
    });
    assert!(screen.view.needs_replug());
    screen.key(KeyCode::Tab, &tx)?;
    assert!(!screen.view.needs_replug());
    screen.key(KeyCode::Home, &tx)?;
    write(&mut screen, false)?;
    assert_eq!(screen.view.device().unwrap().mode, "master");
    assert!(screen.view.needs_replug());
    write(&mut screen, true)?;
    assert_eq!(screen.view.device().unwrap().mode, "usb");
    assert!(screen.view.needs_replug());
    ports[1].connection = Some("reconnected".into());
    probes.0.replace(Some(ports.clone()));
    screen.view.update(engine.state()?);
    assert!(screen.view.device().is_none());
    screen.key(KeyCode::Tab, &tx)?;
    assert!(screen.view.needs_replug());
    screen.key(KeyCode::Tab, &tx)?;
    assert!(!screen.view.needs_replug());
    probes.0.replace(Some(vec![]));
    screen.view.update(engine.state()?);
    probes.0.replace(Some(ports[..1].to_vec()));
    screen.view.update(engine.state()?);
    assert!(!screen.view.needs_replug());
    Ok(())
}

#[test]
fn lost_activation_result_stays_visible_without_following_a_replacement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let mut screen = Screen::default();
    screen.view.update(engine.state()?);
    let original = screen.view.device().unwrap().port.clone();
    screen.receive(Update {
        state: engine.local_state(),
        result: Some(Ok((
            original,
            crate::engine::Outcome {
                message: "已写入并校验。等待重启超时。".into(),
                changed: true,
                replug: true,
                #[cfg(target_os = "linux")]
                unmount_failed: false,
            },
        ))),
        synced: None,
    });
    let mut replacement = engine.state()?;
    replacement.devices[0].port.connection = Some("new".into());
    screen.receive(Update {
        state: replacement,
        result: None,
        synced: None,
    });
    assert!(!screen.view.needs_replug());
    let message = screen.notice.as_ref().unwrap().as_ref().unwrap();
    assert!(message.contains("Bus 1-1") && message.contains("超时") && message.contains("手动"));
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn reboot_cleanup_warning_identifies_the_original_bus_even_after_selection_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::multiple(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let mut screen = Screen::default();
    screen.view.update(engine.state()?);
    screen.view.select_device(0);
    let original = screen.view.device().unwrap().port.clone();
    let mut updated = engine.state()?;
    updated.devices.remove(0);
    screen.receive(Update {
        state: updated,
        result: Some(Ok((
            original,
            crate::engine::Outcome {
                message: "已写入并校验。自动生效未确认。".into(),
                changed: true,
                replug: true,
                unmount_failed: true,
            },
        ))),
        synced: None,
    });
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-2");
    assert!(!screen.view.needs_replug());
    let message = screen.notice.as_ref().unwrap().as_ref().unwrap();
    assert!(message.contains("Bus 1-1") && message.contains("请勿拔线"));
    assert!(message.contains("已写入并校验") && !message.contains("重新插拔"));
    Ok(())
}

#[test]
fn profile_changes_require_fresh_selection_but_do_not_block_undo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let path = profiles::Store::new(&engine.home).local;
    let mut view = View::default();
    fs::write(&path, custom("01234567"))?;
    view.update(engine.state()?);
    view.navigate(KeyCode::End);
    let filter = Filter::default();
    let stale = view.action(false)?;
    fs::write(&path, custom("12345678"))?;
    assert!(worker::change(&engine, &filter, stale).is_err());
    view.update(engine.state()?);
    assert!(view.action(false).is_err());
    view.navigate(KeyCode::End);
    fs::write(&path, "")?;
    view.update(engine.state()?);
    assert!(view.action(false).is_err());
    view.navigate(KeyCode::Down);
    worker::change(&engine, &filter, view.action(false)?)?;
    fs::write(&path, "invalid")?;
    view.update(engine.state()?);
    assert!(view.action(false).is_err());
    assert!(view.state.warning.contains("local.toml"));
    assert_eq!(view.device().unwrap().address, "375f0497");
    worker::change(&engine, &filter, view.action(true)?)?;
    fs::write(&path, "")?;
    view.update(engine.state()?);
    assert_eq!(view.row(), Some(0));
    assert_eq!(view.device().unwrap().address, "1af12ab4");
    Ok(())
}

#[test]
fn multiple_devices_keep_independent_previews_and_undo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::multiple(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let mut view = View::default();
    let filter = Filter::default();
    view.update(engine.state()?);
    assert!(view.device().is_none());
    view.navigate(KeyCode::Tab);
    view.navigate(KeyCode::Down);
    view.navigate(KeyCode::Tab);
    assert_eq!(view.row(), None);
    assert!(view.action(false).is_err());
    view.navigate(KeyCode::End);
    view.navigate(KeyCode::Tab);
    assert_eq!(view.row(), Some(1));
    assert!(!engine.home.join("backups").exists());
    worker::change(&engine, &filter, view.action(false)?)?;
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().address, "375f0497");
    view.navigate(KeyCode::Tab);
    assert_eq!(view.row(), Some(2));
    worker::change(&engine, &filter, view.action(false)?)?;
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().address, "1af12ab7");
    worker::change(&engine, &filter, view.action(true)?)?;
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().rate, "500K");
    view.navigate(KeyCode::Tab);
    assert_eq!(view.device().unwrap().address, "375f0497");
    Ok(())
}

#[test]
fn worker_refreshes_without_input_then_processes_explicit_writes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let home = dir.path().join("state");
    let path = profiles::Store::new(&home).local;
    let (send, requests) = mpsc::sync_channel(1);
    let (publish, updates) = mpsc::sync_channel(1);
    let mut screen = Screen::default();
    std::thread::scope(|scope| -> Result<()> {
        scope.spawn(move || {
            worker::run(
                Engine { home, host: &demo },
                &Filter::default(),
                requests,
                publish,
                Duration::from_millis(20),
                #[cfg(target_os = "linux")]
                None,
            )
        });
        // Drop both endpoints before the scoped join, including on failure.
        let (send, updates) = (send, updates);
        let receive = || -> Result<Update> {
            match updates.recv_timeout(Duration::from_secs(3))? {
                Message::Update(update) => Ok(*update),
                #[cfg(target_os = "linux")]
                Message::Authorize(_) | Message::Refreshing => {
                    panic!("demo must never manage mounts")
                }
            }
        };
        let wait = |screen: &mut Screen, ready: fn(&Screen) -> bool| -> Result<()> {
            for _ in 0..20 {
                screen.receive(receive()?);
                if ready(screen) {
                    return Ok(());
                }
            }
            bail!("timed out waiting for worker");
        };
        wait(&mut screen, |s| s.view.device().is_some())?;
        fs::write(path, custom("12345678"))?;
        wait(&mut screen, |s| s.view.state.profiles.len() == 4)?;
        screen.view.navigate(KeyCode::End);
        for (undo, expected) in [(false, "12345678"), (true, "1af12ab4")] {
            send.send(Request::Change(Box::new(screen.view.action(undo)?)))?;
            screen.writing = true;
            wait(&mut screen, |s| !s.writing)?;
            assert_eq!(screen.view.device().unwrap().address, expected);
            assert_eq!(screen.view.device().unwrap().rate, "2M");
            assert!(screen.view.preview().is_none());
            assert!(screen.notice.as_ref().unwrap().is_ok());
            assert!(!screen.view.needs_replug(), "demo only");
            send.send(Request::Refresh)?;
            assert!(!screen.receive(receive()?));
            assert!(screen.notice.as_ref().unwrap().is_ok());
        }
        Ok(())
    })
}

#[test]
fn duplicate_rows_are_individually_selectable_and_all_matches_are_visible() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let store = profiles::Store::new(&engine.home);
    let keep = custom("1af12ab4").replace("bench", "trident");
    let other = custom("01020304").replace("bench", "trident");
    fs::write(&store.local, format!("{keep}{keep}{other}"))?;
    let mut view = View::default();
    view.update(engine.state()?);
    let d = view.device().unwrap();
    let matches = serde_json::to_value(&d.profile_matches)?;
    assert_eq!(
        matches,
        serde_json::json!([
            {"Source":"shared","Index":1,"Id":"trident"},
            {"Source":"local","Index":1,"Id":"trident"},
            {"Source":"local","Index":2,"Id":"trident"},
        ])
    );
    assert!(profiles::choose(&view.state.profiles, "trident").is_err());
    assert!(profiles::choose(&view.state.profiles, "local/trident").is_err());
    assert_eq!(
        profiles::choose(&view.state.profiles, "shared/trident")?.index,
        1
    );
    view.navigate(KeyCode::End);
    assert_eq!(view.row(), Some(5));
    view.navigate(KeyCode::Up);
    assert_eq!(view.row(), Some(4));
    view.navigate(KeyCode::Up);
    assert_eq!(view.row(), Some(3));
    view.navigate(KeyCode::End);
    let pending = view.action(false)?;
    fs::write(&store.local, format!("{other}{keep}{keep}"))?;
    assert!(worker::change(&engine, &Filter::default(), pending).is_err());
    view.update(engine.state()?);
    assert!(view.preview().is_none());
    view.navigate(KeyCode::Home);
    for _ in 0..3 {
        view.navigate(KeyCode::Down);
    }
    worker::change(&engine, &Filter::default(), view.action(false)?)?;
    view.update(engine.state()?);
    assert_eq!(view.device().unwrap().address, "01020304");
    assert_eq!(view.device().unwrap().profile_matches.len(), 1);
    Ok(())
}

#[test]
fn only_explicit_sync_starts_a_single_download_and_demo_stays_offline() -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut screen = Screen::default();
    screen.key(KeyCode::Char('r'), &tx)?;
    assert!(matches!(rx.try_recv(), Ok(Request::Refresh)));
    screen.key(KeyCode::Char('S'), &tx)?;
    assert!(matches!(rx.try_recv(), Ok(Request::Sync)));
    screen.key(KeyCode::Char('s'), &tx)?;
    screen.key(KeyCode::Char('p'), &tx)?;
    assert!(screen.paste.is_none());
    assert!(rx.try_recv().is_err());
    assert!(screen.syncing);
    screen.receive(Update {
        state: Default::default(),
        result: None,
        synced: Some(Err(anyhow::anyhow!("offline"))),
    });
    assert!(!screen.syncing);
    assert!(screen.paste.is_none());
    assert!(screen.notice.unwrap().is_err());
    let mut demo = Screen {
        demo: true,
        ..Screen::default()
    };
    demo.key(KeyCode::Char('s'), &tx)?;
    assert!(!demo.syncing && rx.try_recv().is_err());
    Ok(())
}

#[test]
fn download_failure_keeps_the_attempted_subscription_and_captures_all_input() -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut screen = Screen::default();
    let source = profiles::Subscription {
        repo: "team/test".into(),
        issue: 42,
    };
    let failure = sync::Unavailable {
        subscription: source.clone(),
        reason: "匿名请求已限流".into(),
    };
    screen.receive(Update {
        state: Default::default(),
        result: None,
        synced: Some(Err(failure.into())),
    });
    let page = screen.paste.as_ref().unwrap();
    assert!(page.problem.as_ref().unwrap().contains("已限流"));
    assert_eq!(page.source.url(), "https://github.com/team/test/issues/42");
    let key = |code| Event::Key(event::KeyEvent::from(code));
    for c in "qQusrpJ".chars() {
        assert!(!screen.event(key(KeyCode::Char(c)), &tx)?);
    }
    screen.event(key(KeyCode::Enter), &tx)?;
    screen.event(key(KeyCode::Tab), &tx)?;
    assert!(rx.try_recv().is_err());
    // A background refresh must not dismiss the page or change its source.
    screen.receive(Update {
        state: crate::engine::State {
            subscription: Some(Default::default()),
            ..Default::default()
        },
        result: None,
        synced: None,
    });
    screen.event(key(KeyCode::F(2)), &tx)?;
    let Request::Import {
        source: actual,
        text,
    } = rx.try_recv()?
    else {
        panic!("unexpected device request");
    };
    assert_eq!(actual, source);
    assert_eq!(text, "qQusrpJ\r\t");
    screen.event(Event::Paste("second".into()), &tx)?;
    assert!(rx.try_recv().is_err());
    screen.receive(Update {
        state: Default::default(),
        result: None,
        synced: Some(Err(anyhow::anyhow!("格式有误"))),
    });
    assert!(!screen.event(key(KeyCode::Esc), &tx)?);
    assert!(screen.paste.is_none());
    screen.event(Event::Paste("q\rus".into()), &tx)?;
    assert!(rx.try_recv().is_err());
    assert!(screen.event(key(KeyCode::Char('q')), &tx)?);
    Ok(())
}

#[test]
fn oversized_paste_cannot_import_a_valid_prefix_or_suffix() -> Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut page = paste::Page::new(Default::default(), None);
    page.stage = paste::Stage::Waiting("x".repeat(sync::MAX_INPUT));
    for c in "超限".chars() {
        page.handle(Event::Key(KeyCode::Char(c).into()), &tx)?;
    }
    assert!(matches!(page.stage, paste::Stage::TooLong));
    page.handle(Event::Key(KeyCode::F(2).into()), &tx)?;
    page.handle(Event::Paste("x".repeat(sync::MAX_INPUT + 1)), &tx)?;
    assert!(rx.try_recv().is_err());
    assert!(page.problem.as_ref().unwrap().contains("1 MiB"));
    page.handle(Event::Paste(custom("12345678")), &tx)?;
    assert!(matches!(rx.try_recv(), Ok(Request::Import { .. })));
    Ok(())
}

#[test]
fn refreshing_a_changed_shared_row_drops_only_the_affected_preview() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::multiple(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let store = profiles::Store::new(&engine.home);
    fs::write(&store.local, custom("87654321"))?;
    let mut view = View::default();
    view.update(engine.state()?);
    view.navigate(KeyCode::Tab);
    view.navigate(KeyCode::Down);
    assert_eq!(view.preview().unwrap().id, "central");
    let queued = view.action(false)?;
    view.navigate(KeyCode::Tab);
    view.navigate(KeyCode::End);
    assert_eq!(view.preview().unwrap().id, "bench");
    fs::write(
        &store.shared,
        profiles::DEMO.replace("375f0497", "11112222"),
    )?;
    view.update(engine.state()?);
    assert_eq!(view.preview().unwrap().id, "bench");
    view.navigate(KeyCode::Tab);
    assert!(view.preview().is_none());
    assert!(view.action(false).is_err());
    assert!(worker::change(&engine, &Filter::default(), queued).is_err());
    assert!(!engine.home.join("backups").exists());
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn quitting_with_a_pending_password_request_releases_the_worker() -> Result<()> {
    let (worker, ui) = mpsc::sync_channel(1);
    let (reply, answer) = mpsc::sync_channel(1);
    worker.send(Message::Authorize(reply))?;
    drop(ui);
    assert!(matches!(
        answer.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn managed_preview_and_reminder_survive_remount_but_never_a_new_connection() -> Result<()> {
    use crate::engine::MountStatus;
    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let state = |mount: MountStatus, seq| -> Result<crate::engine::State> {
        let mut state = engine.state()?;
        let device = &mut state.devices[0];
        device.mount = mount;
        device.port.connection = None;
        device.port.diskseq = Some(seq);
        if mount == MountStatus::Unmounted {
            device.port.root.clear();
        } else {
            device.port.arrival = 71;
        }
        Ok(state)
    };
    let mut view = View::default();
    view.update(state(MountStatus::Unmounted, 10)?);
    let port = view.device().unwrap().port.clone();
    view.finish_write(port, true, true);
    view.navigate(KeyCode::Down);
    for mount in [MountStatus::Existing, MountStatus::Unmounted] {
        view.update(state(mount, 10)?);
        assert!(view.needs_replug() && view.preview().is_some());
    }
    view.update(state(MountStatus::Unmounted, 11)?);
    assert!(!view.needs_replug() && view.preview().is_none());
    Ok(())
}
