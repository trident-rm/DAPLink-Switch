use super::*;
use crate::{
    engine::Action,
    tui::{mouse::Effect, paste::Stage, Request, Update},
};
use crossterm::event::{Event, MouseButton::Left, MouseEventKind, MouseEventKind::*};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

fn pointer(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

// Exercise native hit testing on every platform without touching the console.
fn frame(screen: &mut Screen, size: (u16, u16)) -> Renderer {
    screen.mouse.enabled = true;
    Renderer {
        size,
        depth: 0,
        previous: Renderer::frame(screen, "离线演示", size, Renderer::bounds(size.0).1),
    }
}

fn locate(renderer: &Renderer, target: Target) -> MouseEvent {
    let (left, _) = Renderer::bounds(renderer.size.0);
    for (y, line) in renderer.previous.iter().enumerate() {
        for (range, action) in &line.targets {
            if *action == target {
                return pointer(Moved, left + range.start as u16, y as u16);
            }
        }
    }
    panic!("missing {target:?}");
}

#[test]
fn mount_copy_button_and_chooser_share_mouse_and_keyboard_targets() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    screen.view.select_device(0);
    let (tx, rx) = mpsc::sync_channel(1);
    let button = Target::Key(KeyCode::Char('c'));
    let now = Instant::now();
    let click = |screen: &mut Screen, target, time| -> anyhow::Result<()> {
        let rendered = frame(screen, (40, 13));
        let pos = locate(&rendered, target);
        for kind in [Down(Left), Up(Left)] {
            screen.mouse_event(MouseEvent { kind, ..pos }, rendered.hit(pos), time, &tx)?;
        }
        Ok(())
    };
    let normal = frame(&mut screen, (80, 24));
    let usb = &normal.previous[locate(&normal, button).row as usize].text;
    assert!(usb.contains("SN 0000DEAD") && usb.contains("C 复制挂载点"));
    let path = "/run/daplink-switch-1000-FAED-4873-0000DEAD-1-2";
    screen
        .view
        .state
        .mount_issues
        .push(crate::engine::MountPoint {
            usb: screen.view.state.devices[1].usb.clone(),
            root: path.into(),
            label: "挂载失败",
        });
    screen.view.state.warning = format!("自动挂载失败，按 R 重试。请手动核对挂载点 {path}。");
    for size in [(40, 13), (80, 24), (120, 30)] {
        let renderer = frame(&mut screen, size);
        let pos = locate(&renderer, button);
        assert!(pos.row > locate(&renderer, Target::Profile(0)).row);
        assert!(renderer
            .previous
            .iter()
            .all(|l| l.text.width() <= Renderer::bounds(size.0).1));
    }
    click(&mut screen, button, now)?;
    let choices = frame(&mut screen, (40, 13));
    assert!(choices.previous[0].text.contains("选择要复制的挂载点"));
    assert!(choices.previous.iter().all(|l| l.text.width() <= 38));
    click(&mut screen, Target::Mount(0), now + Duration::from_secs(1))?;
    let crate::tui::copy::State::Requested(point) = &screen.copy else {
        panic!("no copy")
    };
    assert_eq!(point.root, std::path::Path::new(path));
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-1");
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn hover_only_repaints_the_clickable_row_and_never_changes_enter() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let size = (80, 24);
    let now = Instant::now();
    screen.view.select_device(0);
    screen.view.state.devices[1].ready = false;
    let original = frame(&mut screen, size);
    for target in [
        Target::Profile(1),
        Target::Profile(0),
        Target::Device(1),
        Target::Device(0),
    ] {
        let pos = locate(&original, target);
        let hit = original.hit(pos);
        assert_eq!(screen.mouse_event(pos, hit, now, &tx)?, Effect::Redraw);
        let hovered = frame(&mut screen, size);
        for (y, (before, after)) in original.previous.iter().zip(&hovered.previous).enumerate() {
            assert_eq!(after.text, before.text);
            if y == usize::from(pos.row) {
                assert!(after.base == HOVER);
            } else {
                assert!(after.same_paint(before));
            }
        }
        let right = MouseEvent {
            column: pos.column + 1,
            ..pos
        };
        assert_eq!(
            screen.mouse_event(right, hovered.hit(right), now + Duration::from_secs(1), &tx)?,
            Effect::None
        );
        assert!(screen.view.action(false).is_err());
        assert_eq!(screen.view.row(), Some(0));
        assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-1");
    }
    let margin = pointer(Moved, 0, 0);
    screen.mouse_event(margin, original.hit(margin), now, &tx)?;
    assert!(screen.mouse.hot.is_none());

    // The keyboard preview and mouse affordance can be on different rows.
    screen.event(Event::Key(KeyCode::Down.into()), &tx)?;
    let renderer = frame(&mut screen, size);
    let pos = locate(&renderer, Target::Profile(2));
    screen.mouse_event(pos, renderer.hit(pos), now, &tx)?;
    let hovered = frame(&mut screen, size);
    let cursor = locate(&hovered, Target::Profile(1));
    assert!(hovered.previous[usize::from(cursor.row)].base == FOCUS);
    assert!(hovered.previous[usize::from(pos.row)].base == HOVER);
    let (d, Action::Set(profile)) = screen.view.action(false)? else {
        panic!("expected profile")
    };
    assert_eq!(d.usb.bus_id, "1-1");
    assert_eq!(profile.id, "central");
    screen.event(Event::Key(KeyCode::Home.into()), &tx)?;
    assert!(screen.mouse.hot.is_none());
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn profile_wheel_moves_the_cursor_even_when_every_row_fits() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let now = Instant::now();
    for online in [false, true] {
        if online {
            screen.view.select_device(0);
        } else {
            // No device selected: the list is still clickable for browsing.
            assert!(screen.view.device().is_none());
        }
        for (direction, row) in [
            (ScrollDown, 1),
            (ScrollUp, 0),
            (ScrollUp, 2),
            (ScrollDown, 0),
        ] {
            let renderer = frame(&mut screen, (80, 24));
            let pos = locate(&renderer, Target::Profile(2));
            let hit = renderer.hit(pos);
            screen.mouse_event(pos, hit, now, &tx)?;
            assert_eq!(screen.mouse.hot, Some(Target::Profile(2)));
            screen.mouse_event(
                MouseEvent {
                    kind: direction,
                    ..pos
                },
                hit,
                now,
                &tx,
            )?;
            assert!(screen.mouse.hot.is_none());
            assert_eq!(screen.view.row(), Some(row));
            assert_eq!(
                screen.view.preview(),
                online.then(|| &screen.view.state.profiles[row])
            );
            assert!(rx.try_recv().is_err());
        }
    }
    Ok(())
}

#[test]
fn only_a_matching_left_click_can_submit_a_change() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let now = Instant::now();
    let size = (150, 24);
    let renderer = frame(&mut screen, size);
    let host = locate(&renderer, Target::Device(1));
    for kind in [Down(Left), Up(Left)] {
        screen.mouse_event(MouseEvent { kind, ..host }, renderer.hit(host), now, &tx)?;
    }
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-2");
    let renderer = frame(&mut screen, size);
    let pos = locate(&renderer, Target::Profile(2));
    let down = MouseEvent {
        kind: Down(Left),
        ..pos
    };
    let up = MouseEvent {
        kind: Up(Left),
        ..pos
    };
    let hit = renderer.hit(pos);
    for event in [
        MouseEvent {
            kind: Drag(Left),
            ..pos
        },
        MouseEvent {
            kind: Up(Left),
            column: 1,
            ..pos
        },
        MouseEvent {
            kind: Up(Left),
            row: pos.row - 1,
            ..pos
        },
        MouseEvent {
            kind: Up(Left),
            ..locate(&renderer, Target::Profile(1))
        },
    ] {
        screen.mouse_event(down, hit, now, &tx)?;
        screen.mouse_event(event, renderer.hit(event), now, &tx)?;
        screen.mouse_event(up, hit, now, &tx)?;
        assert!(rx.try_recv().is_err());
    }
    for event in [Event::FocusLost, Event::Resize(100, 24)] {
        screen.mouse_event(down, hit, now, &tx)?;
        screen.event(event, &tx)?;
        screen.mouse_event(up, hit, now, &tx)?;
        assert!(rx.try_recv().is_err());
    }
    // A different device can be automatically selected during a press.
    screen.mouse_event(down, hit, now, &tx)?;
    let mut state = two_hosts()?.view.state;
    state.devices.pop();
    screen.receive(Update {
        state,
        result: None,
        synced: None,
    });
    screen.mouse_event(up, hit, now, &tx)?;
    assert!(rx.try_recv().is_err());
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-1");

    let renderer = frame(&mut screen, size);
    let pos = locate(&renderer, Target::Profile(2));
    let click = |s: &mut Screen, target: Hit| -> anyhow::Result<()> {
        for kind in [Down(Left), Up(Left)] {
            s.mouse_event(MouseEvent { kind, ..pos }, target, now, &tx)?;
        }
        Ok(())
    };
    click(&mut screen, renderer.hit(pos))?;
    let Request::Change(change) = rx.try_recv()? else {
        panic!("expected a write")
    };
    let (d, Action::Set(p)) = *change else {
        panic!("expected profile")
    };
    assert_eq!(d.usb.bus_id, "1-1");
    assert_eq!(p.id, "tele");
    assert!(screen.writing);
    click(&mut screen, renderer.hit(pos))?;
    assert!(rx.try_recv().is_err());
    screen.writing = false;
    screen.view.finish_write(d.port, true, true);
    let shifted = frame(&mut screen, size);
    // The reminder can put another target under the same coordinates.
    assert_eq!(shifted.hit(pos).target, Some(Target::Profile(1)));
    click(&mut screen, shifted.hit(pos))?;
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn device_wheel_cycles_unique_hosts_and_restores_each_preview() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let wheel = |screen: &mut Screen, size, kind| -> anyhow::Result<()> {
        let renderer = frame(screen, size);
        let host = screen.view.device().map_or(0, |d| {
            screen
                .view
                .state
                .devices
                .iter()
                .position(|v| v.usb == d.usb)
                .unwrap()
        });
        let pos = locate(&renderer, Target::Device(host));
        let hit = renderer.hit(pos);
        screen.mouse_event(pos, hit, Instant::now(), &tx)?;
        screen.mouse_event(MouseEvent { kind, ..pos }, hit, Instant::now(), &tx)?;
        assert!(screen.mouse.hot.is_none());
        Ok(())
    };
    let wide = (80, 24);
    wheel(&mut screen, wide, ScrollUp)?;
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-2");
    screen.view.select_profile(1);
    wheel(&mut screen, wide, ScrollDown)?;
    assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-1");
    assert!(screen.view.preview().is_none());
    screen.view.select_profile(2);

    let mut duplicate = screen.view.state.devices[0].clone();
    duplicate.usb.bus_id = "1-3".into();
    screen
        .view
        .state
        .devices
        .extend([duplicate.clone(), duplicate]);
    screen.demo = false;
    let port = screen.view.device().unwrap().port.clone();
    screen.view.finish_write(port, true, true);
    screen.view.select_profile(2);
    for (kind, bus, profile) in [(ScrollUp, "1-2", "central"), (ScrollDown, "1-1", "tele")] {
        wheel(&mut screen, (40, 13), kind)?;
        assert_eq!(screen.view.device().unwrap().usb.bus_id, bus);
        assert_eq!(screen.view.preview().unwrap().id, profile);
        let renderer = frame(&mut screen, (40, 13));
        assert!(renderer
            .previous
            .iter()
            .any(|line| line.text.starts_with('›') && line.text.contains(bus)));
    }
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn profile_positions_stay_stable_while_the_wheel_changes_previews() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    screen.mouse.enabled = true;
    screen.view.select_device(1);
    screen.view.state.profiles[1].description = "宽字符。".repeat(40);
    for width in 38..=116 {
        for height in [13, 18, 24] {
            let mut positions = None;
            for i in 0..3 {
                screen.view.select_profile(i);
                let lines = layout(&screen, "Linux", width, height);
                assert_eq!(lines.len(), height);
                assert!(lines.iter().all(|l| l.text.width() <= width));
                assert!(lines
                    .iter()
                    .any(|l| l.text.contains("来源") && l.text.ends_with(" 单击写入")));
                let rows: Vec<_> = lines
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| matches!(l.targets.first(), Some((_, Target::Profile(_)))))
                    .map(|(y, _)| y)
                    .collect();
                assert!(!rows.is_empty());
                assert_eq!(positions.get_or_insert_with(|| rows.clone()), &rows);
            }
        }
    }
    Ok(())
}

#[test]
fn buttons_follow_chinese_display_columns_and_ignore_disabled_actions() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    let (tx, _rx) = mpsc::sync_channel(1);
    for size in [(40, 13), (65, 16), (80, 24), (160, 29)] {
        let renderer = frame(&mut screen, size);
        let (left, width) = Renderer::bounds(size.0);
        for (row, line) in renderer.previous.iter().enumerate() {
            assert!(line.text.width() <= width);
            if !line.text.contains("选择") && !line.text.contains("退出") {
                continue;
            }
            for (label, key) in [
                ("应用", None),
                ("撤销", None),
                ("Tab", Some(KeyCode::Tab)),
                ("同步", Some(KeyCode::Char('s'))),
                ("退出", Some(KeyCode::Char('q'))),
            ] {
                if let Some((prefix, _)) = line.text.split_once(label) {
                    let x = left + (prefix.width() + label.width() - 1) as u16;
                    let pos = pointer(Moved, x, row as u16);
                    assert_eq!(renderer.hit(pos).target, key.map(Target::Key));
                }
            }
        }
        let pos = locate(&renderer, Target::Key(KeyCode::Tab));
        assert_eq!(
            screen.mouse_event(pos, renderer.hit(pos), Instant::now(), &tx)?,
            Effect::Redraw
        );
        let hot = frame(&mut screen, size);
        let y = pos.row as usize;
        assert!(!hot.previous[y].same_paint(&renderer.previous[y]));
        screen.mouse.cancel();
    }
    screen.view.select_device(0);
    screen.view.select_profile(1);
    let targets = |s: &mut Screen, size| {
        frame(s, size)
            .previous
            .into_iter()
            .flat_map(|l| l.targets.into_iter().map(|(_, t)| t))
            .collect::<Vec<_>>()
    };
    assert!(targets(&mut screen, (80, 24)).contains(&Target::Key(KeyCode::Enter)));
    assert!(targets(&mut screen, (39, 24)).is_empty());
    screen.reading = true;
    assert_eq!(
        targets(&mut screen, (80, 24)),
        [Target::Key(KeyCode::Char('q'))]
    );
    screen.writing = true;
    assert!(targets(&mut screen, (80, 24)).is_empty());
    Ok(())
}

#[test]
fn import_page_owns_the_wheel_and_submit_button() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let (tx, rx) = mpsc::sync_channel(1);
    let mut page = Page::new(Default::default(), Some("提示".repeat(150)));
    page.stage = Stage::Waiting("q\nu".into());
    screen.paste = Some(page);
    let renderer = frame(&mut screen, (40, 13));
    let now = Instant::now();
    let wheel = pointer(ScrollDown, 7, 5);
    screen.mouse_event(wheel, renderer.hit(wheel), now, &tx)?;
    assert_eq!(screen.paste.as_ref().unwrap().scroll, 1);
    let pos = locate(&renderer, Target::Key(KeyCode::F(2)));
    for kind in [Down(Left), Up(Left)] {
        screen.mouse_event(MouseEvent { kind, ..pos }, renderer.hit(pos), now, &tx)?;
    }
    let Request::Import { text, .. } = rx.try_recv()? else {
        panic!("expected import")
    };
    assert_eq!(text, "q\nu");
    let saving = frame(&mut screen, (40, 13));
    assert!(saving.previous.iter().all(|line| line.targets.is_empty()));
    assert!(screen.view.preview().is_none());
    Ok(())
}
