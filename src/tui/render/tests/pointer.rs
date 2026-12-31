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
fn dwell_is_stable_across_wrapping_and_yields_to_keys_and_wheel() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.view.select_device(1);
    let profiles = &mut screen.view.state.profiles;
    *profiles = profiles
        .iter()
        .cycle()
        .take(30)
        .cloned()
        .enumerate()
        .map(|(i, mut p)| {
            p.index = i + 1;
            if i % 2 == 1 {
                p.description = "详细说明".repeat(30);
            }
            p
        })
        .collect();
    let (tx, rx) = mpsc::sync_channel(1);
    let now = Instant::now();
    let size = (80, 24);
    let renderer = frame(&mut screen, size);
    let pos = locate(&renderer, Target::Profile(1));
    screen.mouse_event(pos, renderer.hit(pos), now, &tx)?;
    assert!(!screen.hover(now + Duration::from_millis(149)));
    assert!(screen.view.preview().is_none());
    let right = MouseEvent {
        column: pos.column + 1,
        ..pos
    };
    screen.mouse_event(
        right,
        renderer.hit(right),
        now + Duration::from_millis(149),
        &tx,
    )?;
    assert!(screen.hover(now + Duration::from_millis(150)));
    assert_eq!(screen.view.row(), Some(1));
    let renderer = frame(&mut screen, size);
    assert_eq!(locate(&renderer, Target::Profile(1)), pos);
    let next = locate(&renderer, Target::Profile(0));
    screen.mouse_event(next, renderer.hit(next), now, &tx)?;
    screen.mouse_event(
        MouseEvent {
            kind: ScrollDown,
            ..pos
        },
        renderer.hit(pos),
        now,
        &tx,
    )?;
    assert!(!screen.hover(now + Duration::from_secs(1)));
    assert_eq!(screen.view.row(), Some(1));
    let renderer = frame(&mut screen, size);
    assert_eq!(renderer.hit(pos).target, Some(Target::Profile(2)));
    screen.mouse_event(pos, renderer.hit(pos), now, &tx)?;
    screen.event(Event::Key(KeyCode::End.into()), &tx)?;
    assert!(!screen.hover(now + Duration::from_secs(1)));
    assert_eq!(screen.view.row(), Some(29));
    assert!(screen.mouse.profile_top.is_none());
    assert!(rx.try_recv().is_err());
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
    screen.view.finish_write(d.port, true);
    let shifted = frame(&mut screen, size);
    // The reminder can put another target under the same coordinates.
    assert_eq!(shifted.hit(pos).target, Some(Target::Profile(1)));
    click(&mut screen, shifted.hit(pos))?;
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn device_wheel_keeps_the_selected_host_and_comparison_on_screen() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    let devices = &mut screen.view.state.devices;
    *devices = devices
        .iter()
        .cycle()
        .take(12)
        .cloned()
        .enumerate()
        .map(|(i, mut d)| {
            d.usb.bus_id = format!("1-{i}");
            d.port.usb = d.usb.clone();
            d
        })
        .collect();
    screen.demo = false;
    screen.view.select_device(5);
    let (tx, rx) = mpsc::sync_channel(1);
    for (size, direction) in [((80, 24), ScrollDown), ((40, 13), ScrollUp)] {
        if size == (40, 13) {
            let port = screen.view.device().unwrap().port.clone();
            screen.view.finish_write(port, true);
            assert!(screen.view.needs_replug());
        }
        screen.view.select_profile(1);
        for _ in 0..12 {
            let renderer = frame(&mut screen, size);
            let pos = locate(&renderer, Target::Device(5));
            assert!(renderer.previous[usize::from(pos.row) + 1]
                .text
                .contains("375f0497"));
            screen.mouse_event(
                MouseEvent {
                    kind: direction,
                    ..pos
                },
                renderer.hit(pos),
                Instant::now(),
                &tx,
            )?;
        }
        let renderer = frame(&mut screen, size);
        locate(
            &renderer,
            Target::Device(if direction == ScrollDown { 11 } else { 0 }),
        );
        assert_eq!(screen.view.device().unwrap().usb.bus_id, "1-5");
        assert_eq!(screen.view.row(), Some(1));
    }
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn profile_positions_do_not_depend_on_hovered_content() -> anyhow::Result<()> {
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
                screen.mouse.profile_top = Some(0);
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
