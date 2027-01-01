use super::*;
use crate::engine::{Demo, Engine};
use crate::tui::paste::Page;
use crossterm::event::KeyCode;

#[test]
fn widths_controls_and_long_diagnostics() {
    assert_eq!(clip("探针 1234", 5), "探针…");
    assert_eq!(clip("ab\x1bcd", 9), "ab�cd");
    let symbols = "⚙️".repeat(12);
    assert!(clip(&symbols, 9).width() <= 9);
    assert!(wrap(&symbols, 10, 3).iter().all(|s| s.width() <= 10));
    let text = "已写入并校验 375f0497。手动重新插拔烧录器主机后才会生效！";
    assert_eq!(
        wrap(text, 38, 2),
        [
            "已写入并校验 375f0497。",
            "手动重新插拔烧录器主机后才会生效！"
        ]
    );
    assert_eq!(wrap(text, 86, 2), [text]);
    assert!(wrap(&"长".repeat(150), 39, 3)
        .iter()
        .all(|s| s.width() <= 39));
}

#[test]
fn narrow_import_page_wraps_the_full_link_and_keeps_exit_visible() {
    let source = crate::profiles::Subscription {
        repo: format!("{}/{}", "a".repeat(100), "b".repeat(100)),
        issue: u64::MAX,
    };
    let url = source.url();
    let mut page = Page::new(source, Some("无法连接 GitHub。".into()));
    let lines = paste_layout(&mut page, false, 38, 13, None);
    let text: String = lines.iter().map(|line| line.text.as_str()).collect();
    assert!(text.contains(&url));
    assert!(text.contains("等待粘贴") && text.contains("F2"));
    assert!(lines.last().unwrap().text.contains("↑↓"));
    page.scroll = usize::MAX;
    let end = paste_layout(&mut page, false, 38, 13, None);
    assert!(end
        .iter()
        .any(|line| line.text.contains("替换全部共享配置")));
    for screen in [lines, end] {
        assert!(screen.len() <= 13);
        assert!(screen.iter().all(|line| line.text.width() <= 38));
        assert!(screen.last().unwrap().text.contains("Esc 取消"));
    }
}

#[test]
fn copy_feedback_follows_the_original_selection_and_hides_without_a_mount() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let has = |s: &mut Screen, text: &str| {
        Renderer::frame(s, "USB", (80, 24), 76)
            .iter()
            .any(|l| l.text.contains(text))
    };
    assert!(!has(&mut screen, "复制"));
    screen.key(KeyCode::Tab, &tx)?;
    screen.key(KeyCode::Char('c'), &tx)?;
    let crate::tui::copy::State::Requested(point) = &screen.copy else {
        panic!("no copy")
    };
    screen.copy = crate::tui::copy::State::finish(
        point.clone(),
        Ok(()),
        std::time::Instant::now(),
        &mut Vec::new(),
    );
    assert!(has(&mut screen, "✓ 已复制"));
    screen.key(KeyCode::Tab, &tx)?;
    assert!(has(&mut screen, "C 复制挂载点"));
    screen.view.state.devices[1].port.root.clear();
    assert!(!has(&mut screen, "复制"));
    screen.key(KeyCode::Char('c'), &tx)?;
    assert!(!screen.copy.captures_input() && rx.try_recv().is_err());
    Ok(())
}

#[test]
fn manual_copy_preserves_spaces_at_wrap_boundaries_and_literal_punctuation() {
    let path = format!("/{}  中文。dir with spaces  ", "x".repeat(37));
    let mut screen = Screen {
        copy: crate::tui::copy::State::Manual {
            point: crate::engine::MountPoint {
                usb: Default::default(),
                root: path.clone().into(),
                label: "挂载失败",
            },
            reason: "系统剪贴板写入失败",
            sent: true,
            scroll: 0,
        },
        ..Screen::default()
    };
    let lines = Renderer::frame(&mut screen, "USB", (40, 13), 38);
    assert!(lines.iter().all(|line| line.text.width() <= 38));
    assert!(lines.iter().any(|line| line.text.contains("未确认")));
    assert!(lines.last().unwrap().text.contains("Esc 返回"));
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<String>();
    assert!(text.contains(&path), "{text}");
}

#[test]
fn first_run_and_all_current_rows_fit_the_terminal() -> anyhow::Result<()> {
    let mut screen = Screen::default();
    let lines = layout(&screen, "Linux", 38, 13);
    assert!(lines.iter().any(|l| l.text.contains("暂无可用的 profile")));
    assert!(lines.iter().any(|l| l.text.contains("S 同步")));
    assert!(lines.iter().all(|l| l.text.width() <= 38));

    let dir = tempfile::tempdir()?;
    let demo = Demo::create(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let local = crate::profiles::Store::new(&engine.home).local;
    std::fs::write(
        local,
        format!(
            "{}{}",
            crate::profiles::DEMO,
            crate::profiles::DEMO.replace("2M", "keep")
        ),
    )?;
    let mut state = engine.state()?;
    state.synced_at = Some("2026-12-30T12:00:00Z".into());
    screen.view.update(state);
    let lines = layout(&screen, "Linux", 88, 36);
    let current: Vec<_> = lines.iter().filter(|l| l.text.ends_with("当前")).collect();
    assert_eq!(current.len(), 3);
    assert!(current[0].text.contains("共享"));
    assert!(current[1].text.contains("本地"));
    assert!(current[2].text.contains("keep"));
    assert!(lines
        .iter()
        .any(|l| l.text.contains("同步 2026-12-30T12:00:00Z")));
    assert_eq!(lines.iter().filter(|l| l.base == FOCUS).count(), 1);
    assert!(screen.view.action(false).is_err());
    Ok(())
}

#[test]
fn narrow_screen_shows_mode_rate_and_keep() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::multiple(dir.path())?;
    let engine = Engine {
        home: dir.path().join("state"),
        host: &demo,
    };
    let mut state = engine.state()?;
    state.profiles[2].rate = "keep".into();
    state.profiles[2].description = "很长的说明".repeat(40);
    state.warning = "很长的诊断信息".repeat(60);
    let mut screen = Screen::default();
    screen.view.update(state);
    let v = &mut screen.view;
    v.navigate(KeyCode::Tab);
    v.navigate(KeyCode::Tab);
    v.navigate(KeyCode::Home);
    let lines = layout(&screen, "Windows USB", 38, 13);
    let active = lines.iter().position(|l| l.text.contains("1-2")).unwrap();
    assert!(lines[active].text.ends_with("1af12ab4 500K usb"));
    assert!(lines[active + 1].text.ends_with("1af12ab4 2M   master"));
    assert!(lines[active + 1].text.contains("目标"));
    assert!(lines
        .iter()
        .any(|l| l.text.contains("烧录器主机") && l.text.contains("模式")));
    screen.view.navigate(KeyCode::Up);
    assert!(fits((40, 13)));
    assert!(!fits((40, 12)));
    assert!(!fits((39, 13)));
    for height in 13..=32 {
        let lines = layout(&screen, "Windows USB", 38, height);
        assert!(lines.len() <= height);
        assert!(lines
            .iter()
            .any(|l| l.base == FOCUS && l.text.contains("Tele")));
        assert!(lines
            .iter()
            .any(|l| l.text.ends_with("1af12ab7 500K master")));
        assert!(lines.iter().any(|l| l.text.contains("1-2")));
        assert!(lines.last().unwrap().text.contains("Q 退出"));
    }
    let wide = layout(&screen, "Windows USB", 76, 24);
    assert!(wide
        .iter()
        .any(|l| l.text.contains("500K 保持") && l.text.ends_with("master")));
    Ok(())
}

fn two_hosts() -> anyhow::Result<Screen> {
    let dir = tempfile::tempdir()?;
    let demo = Demo::multiple(dir.path())?;
    let mut screen = Screen {
        demo: true,
        ..Screen::default()
    };
    screen.view.update(
        Engine {
            home: dir.path().join("state"),
            host: &demo,
        }
        .state()?,
    );
    Ok(screen)
}

#[test]
fn mode_only_preview_shows_the_change_even_without_color() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    screen.view.state.devices[0].mode = "slave".into();
    screen.view.state.devices[0].profile_matches.clear();
    screen.view.navigate(KeyCode::Tab);
    assert_eq!(screen.view.row(), None);
    screen.view.navigate(KeyCode::Home);
    assert_eq!(bars::next_key(&screen), "Enter");
    for width in [38, 76] {
        let lines = layout(&screen, "Linux", width, 13);
        assert!(lines.iter().any(|l| l.text.contains("slave → master")));
        assert!(lines
            .iter()
            .any(|l| l.text.contains("目标") && l.text.ends_with("master")));
        assert!(!lines.iter().any(|l| l.text.contains("无需写入")));
    }
    Ok(())
}

#[test]
fn replug_reminder_occupies_three_centered_rows_between_the_lists() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    screen.view.navigate(KeyCode::Tab);
    screen
        .view
        .finish_write(screen.view.device().unwrap().port.clone(), true, true);
    screen.notice = Some(Ok("已写入并校验".into()));
    for width in 38..=116 {
        for height in [13, 14, 17, 24, 31] {
            let lines = layout(&screen, "Linux", width, height);
            assert_eq!(lines.len(), height);
            let usb = lines
                .iter()
                .position(|l| l.text.contains("SN 0000DEAD"))
                .unwrap();
            let profiles = lines.iter().position(|l| l.text.contains("来源")).unwrap();
            assert!(usb + 3 < profiles);
            let alert = &lines[usb + 1..usb + 4];
            assert_eq!(
                lines
                    .iter()
                    .filter(|l| l.base == Paint(Navy, Amber))
                    .count(),
                3
            );
            for line in alert {
                assert!(line.base == Paint(Navy, Amber));
                let left = line.text.len() - line.text.trim_start().len();
                assert_eq!(left, (width - line.text.trim().width()) / 2);
            }
            assert_eq!(alert[0].text.trim(), "【重要】烧录器主机 Bus 1-1");
            #[cfg(target_os = "linux")]
            assert_eq!(alert[1].text.trim(), "请先卸载配置盘");
            #[cfg(target_os = "macos")]
            assert_eq!(alert[1].text.trim(), "请先弹出配置盘");
            #[cfg(windows)]
            assert_eq!(alert[1].text.trim(), "请手动重新插拔烧录器主机");
            assert!(alert.iter().any(|l| l.text.contains("手动重新插拔")));
            assert!(alert[2].text.contains("才会生效"));
            assert!(lines[..usb].iter().any(|l| l.text.contains("当前")));
            assert!(lines[..usb].iter().any(|l| l.text.contains("目标")));
            assert!(lines[profiles + 1..]
                .iter()
                .any(|l| l.text.contains("Trident")));
            assert!(lines[profiles + 1..]
                .iter()
                .any(|l| l.text.contains("已写入并校验")));
            assert!(lines.iter().all(|l| l.text.width() <= width));
            assert!(lines.last().unwrap().text.contains("Q 退出"));
        }
    }
    let compact = layout(&screen, "Linux", 38, 13);
    assert!(!compact.iter().any(|l| l.text.contains("[trident]")));
    let taller = layout(&screen, "Linux", 38, 14);
    assert!(taller.iter().any(|l| l.text.contains("[trident]")));
    screen.view.navigate(KeyCode::Tab);
    let other = layout(&screen, "Linux", 76, 24);
    assert!(!other.iter().any(|l| l.base == Paint(Navy, Amber)));
    screen.view.navigate(KeyCode::Tab);
    screen.writing = true;
    let lines = layout(&screen, "Linux", 38, 13);
    assert!(lines.iter().any(|l| l.text.contains("请勿拔出")));
    assert!(!lines.iter().any(|l| l.text.contains("手动重新插拔")));
    let port = screen.view.device().unwrap().port.clone();
    screen.view.finish_write(port.clone(), false, false);
    assert!(
        screen.view.needs_replug(),
        "no-op cannot clear a pending change"
    );
    screen.view.finish_write(port, true, false);
    assert!(
        !screen.view.needs_replug(),
        "confirmed hot change clears the warning"
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn replug_steps_reflect_who_will_unmount_each_probe() -> anyhow::Result<()> {
    use crate::engine::MountStatus;
    let mut screen = two_hosts()?;
    screen.demo = false;
    for (i, mount, expected) in [
        (0, MountStatus::Unmounted, "配置盘已卸载，可直接重新插拔"),
        (1, MountStatus::Existing, "请先用原工具卸载配置盘"),
    ] {
        screen.view.state.devices[i].mount = mount;
        screen.view.navigate(KeyCode::Tab);
        let port = screen.view.device().unwrap().port.clone();
        screen.view.finish_write(port, true, true);
        for width in [38, 76] {
            let lines = layout(&screen, "Linux USB", width, 13);
            assert!(lines.iter().any(|l| l.text.trim() == expected));
            assert!(lines.iter().all(|l| l.text.width() <= width));
        }
    }
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn failed_unmount_does_not_hide_the_write_or_suggest_unplugging() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    screen.view.navigate(KeyCode::Tab);
    let device = &mut screen.view.state.devices[0];
    device.mount = crate::engine::MountStatus::UnmountFailed;
    device.ready = false;
    device.issue = "卸载失败，请勿拔线。按 R 重试。".into();
    let port = device.port.clone();
    screen.notice = Some(Ok("已写入并校验".into()));
    for replug in [true, false] {
        screen.view.finish_write(port.clone(), true, replug);
        assert_eq!(screen.view.needs_replug(), replug);
        for width in [38, 76] {
            let lines = layout(&screen, "Linux USB", width, 13);
            for text in ["已写入并校验", "卸载失败，请勿拔线", "按 R 重试卸载"]
            {
                assert!(lines.iter().any(|l| l.text.contains(text)), "{text}");
            }
            assert!(!lines.iter().any(|l| l.text.contains("重新插拔")));
        }
    }
    screen.reading = true;
    let lines = layout(&screen, "Linux USB", 38, 13);
    assert!(lines.iter().any(|l| l.text.contains("请勿拔线")));
    assert!(!lines.iter().any(|l| l.text.contains("按 R 重试卸载")));
    Ok(())
}

#[test]
fn primary_shortcut_tracks_device_selection_preview_and_undo() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    assert_eq!(bars::next_key(&screen), "Tab");
    screen.view.navigate(KeyCode::Tab);
    assert_eq!(bars::next_key(&screen), "↑↓");
    screen.view.navigate(KeyCode::Down);
    assert_eq!(bars::next_key(&screen), "Enter");
    screen.writing = true;
    assert_eq!(bars::next_key(&screen), "");
    screen.writing = false;
    screen
        .view
        .finish_write(screen.view.device().unwrap().port.clone(), false, false);
    let undo = &mut screen.view.state.devices[0].undo;
    undo.mode = Some("slave".into());
    undo.address = Some("0123abcd".into());
    undo.rate = Some("500K".into());
    assert_eq!(bars::next_key(&screen), "U");
    let lines = layout(&screen, "离线演示", 76, 24);
    assert!(lines[5].text.contains("撤销") && lines[5].text.contains("0123abcd"));
    assert!(lines[5].text.contains("500K") && lines[5].text.ends_with("slave"));
    Ok(())
}

#[test]
fn double_spaced_profiles_scroll_without_displacing_the_comparison() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.view.navigate(KeyCode::Tab);
    screen.view.navigate(KeyCode::Down);
    let lines = layout(&screen, "离线演示", 76, 24);
    assert!(lines[4].text.contains("Bus 1-1") && lines[4].text.contains("当前"));
    assert!(lines[5].text.contains("目标") && lines[5].text.contains("Central"));
    assert!(lines[7].text.contains("Bus 1-2") && lines[7].text.contains("500K"));
    assert!(lines[11].text.contains("2 / 3"));
    assert!(lines[15].base == FOCUS && lines[15].text.contains("Central"));
    assert!(lines[21].text.contains("仅地址变化"));
    assert!(lines[23].text.contains("Q 退出"));
    for i in [4, 5, 7, 13, 15, 17] {
        let column = lines[i]
            .text
            .find("1af1")
            .or_else(|| lines[i].text.find("375f"))
            .unwrap();
        assert_eq!(lines[i].text[..column].width(), 42);
    }

    let profiles = &mut screen.view.state.profiles;
    *profiles = profiles
        .iter()
        .cycle()
        .take(200)
        .cloned()
        .enumerate()
        .map(|(i, mut p)| {
            p.index = i + 1;
            p.name = format!("调试台 {}", i + 1);
            p
        })
        .collect();
    screen.view.navigate(KeyCode::End);
    let lines = layout(&screen, "离线演示", 76, 24);
    assert!(lines[11].text.contains("200 / 200"));
    assert!(lines[13].text.contains("调试台 198"));
    assert!(lines[14].text.is_empty() && lines[16].text.is_empty());
    assert!(lines[17].text.contains("调试台 200") && lines[17].base == FOCUS);
    assert!(lines[5].text.contains("调试台 200"));
    assert!(lines[23].text.contains("Q 退出"));
    Ok(())
}

#[test]
fn long_fields_never_push_values_or_keys_out_of_the_viewport() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.demo = false;
    let state = &mut screen.view.state;
    state.devices[0].usb.bus_id = "1234-5.6.7.8.9".into();
    state.devices[0].drive = "/media/测试".repeat(12);
    state.profiles[1].name = "烧录器主机🚀".repeat(12);
    state.profiles[1].description = "备用主板".repeat(40);
    state.warning = "长诊断信息。".repeat(50);
    screen.view.navigate(KeyCode::Tab);
    screen.view.navigate(KeyCode::Down);
    for width in 38..=116 {
        for height in [13, 14, 17, 20, 23, 24, 31] {
            let lines = layout(&screen, "Windows USB", width, height);
            assert_eq!(lines.len(), height);
            for line in &lines {
                assert!(line.text.width() <= width, "{width}×{height} {}", line.text);
            }
            let active = lines.iter().position(|l| l.text.contains("当前")).unwrap();
            assert!(lines[active].text.contains("1af12ab4"));
            assert!(lines[active + 1].text.contains("375f0497"));
            assert!(lines
                .iter()
                .any(|l| l.base == FOCUS && l.text.contains("375f0497")));
            assert!(lines.last().unwrap().text.contains("Q 退出"));
        }
    }
    Ok(())
}

// On a legacy Windows console, crossterm can bypass the byte buffer and
// execute cursor commands directly via WinAPI.
#[cfg(unix)]
#[test]
fn redraw_skips_unchanged_rows_and_invalidates_them_on_resize() -> anyhow::Result<()> {
    let mut screen = two_hosts()?;
    screen.view.navigate(KeyCode::Tab);
    let mut renderer = Renderer::new(false);
    let mut render = |screen: &mut Screen, size| {
        let mut out = Vec::new();
        renderer
            .draw_to(screen, "离线演示", size, &mut out)
            .unwrap();
        String::from_utf8(out).unwrap()
    };
    let full = render(&mut screen, (80, 24));
    assert!(full.contains("DAPLink Switch") && !full.contains("\x1b[38;"));
    assert!(render(&mut screen, (80, 24)).is_empty());
    screen.view.navigate(KeyCode::Down);
    let diff = render(&mut screen, (80, 24));
    assert!(!diff.contains("DAPLink Switch") && diff.contains("目标"));
    assert!(render(&mut screen, (39, 13)).contains("请放大终端"));
    let narrow = render(&mut screen, (40, 13));
    assert!(narrow.contains("DAPLink Switch") && narrow.contains("Q 退出"));
    assert!(narrow.contains("1-1") && narrow.contains("1-2"));
    Ok(())
}

mod pointer;
