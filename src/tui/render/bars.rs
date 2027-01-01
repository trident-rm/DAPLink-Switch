use super::{
    line::{clip, wrap, Ink, Ink::*, Line, Paint, BAR, FOCUS, HOVER},
    Screen,
};
use crate::tui::mouse::Target;
use crate::{config, engine::Device, profiles::Profile};
use crossterm::event::KeyCode;
use unicode_width::UnicodeWidthStr;

pub(super) fn banner(screen: &Screen, label: &str, width: usize) -> Line {
    let state = &screen.view.state;
    let sync = if let Some(stamp) = &state.synced_at {
        let method = state.update_method.map_or("同步", |m| m.label());
        format!("{method} {stamp}")
    } else if screen.demo {
        String::new()
    } else {
        "尚未同步".to_owned()
    };
    // Keep the update method and time when the platform and polling interval
    // no longer fit. Never drop the demo indicator.
    let mut line = Line::new("", BAR);
    let room = width.saturating_sub(sync.width());
    if room >= 18 && (!screen.demo || room >= 28) {
        line.at(0, " DAPLink Switch ", FOCUS);
        if room >= 20 + label.width() {
            line.at(18, label, BAR);
        }
    } else {
        line.at(0, if screen.demo { " 演示 " } else { " DAP " }, FOCUS);
    }
    let mut end = width;
    let auto = "自动检测 2s ";
    if line.text.width() + 3 + auto.width() <= room {
        end -= auto.width() + 2;
    }
    if !sync.is_empty() {
        let sync = clip(&sync, end - line.text.width() - 1);
        line.at(end - sync.width(), &sync, Paint(Muted, Panel));
    }
    if end != width {
        line.at(end + 2, auto, Paint(Cyan, Panel));
    }
    line
}

pub(super) fn replug(device: &Device, width: usize) -> [Line; 3] {
    let title = format!("【重要】烧录器主机 Bus {}", device.usb.bus_id);
    #[cfg(windows)]
    let (action, effect) = (
        "请手动重新插拔烧录器主机",
        "重新上电后配置才会生效，请核对目标板！",
    );
    #[cfg(unix)]
    let replug = "手动重新插拔后，配置才会生效！";
    #[cfg(target_os = "macos")]
    let (action, effect) = ("请先弹出配置盘", replug);
    #[cfg(target_os = "linux")]
    let (action, effect) = match device.mount {
        crate::engine::MountStatus::Unmounted => {
            ("配置盘已卸载，可直接重新插拔", "重新上电后配置才会生效！")
        }
        crate::engine::MountStatus::UnmountFailed => ("卸载失败，请勿拔线", "按 R 重试卸载"),
        crate::engine::MountStatus::Existing => ("请先用原工具卸载配置盘", replug),
        crate::engine::MountStatus::Manual => ("请先卸载配置盘", replug),
    };
    [title.as_str(), action, effect].map(|text| {
        let text = clip(text, width);
        let mut line = Line::new("", Paint(Navy, Amber));
        line.at((width - text.width()) / 2, &text, line.base);
        line
    })
}

// Only an explicit preview can make Enter the primary action. The initial
// cursor on a matching profile is just a starting point for navigation.
pub(super) fn next_key(screen: &Screen) -> &'static str {
    let v = &screen.view;
    if screen.writing || screen.reading {
        return "";
    }
    if v.state.profiles.is_empty() && !screen.syncing {
        return if screen.demo { "P" } else { "S" };
    }
    let Some(d) = v.device() else {
        return if v.state.devices.is_empty() {
            "↑↓"
        } else {
            "Tab"
        };
    };
    if let Some(p) = v.preview() {
        if d.ready && !d.matches(p) && (p.fixed_rate().is_none() || config::known_rate(&d.rate)) {
            return "Enter";
        }
    } else if d.ready && d.undo.address.is_some() {
        return "U";
    }
    "↑↓"
}

pub(super) fn shortcuts(screen: &Screen, width: usize) -> Vec<Line> {
    let hot = next_key(screen);
    let pointer = screen.mouse.hot_key();
    let d = screen.view.device();
    let undo = d.is_some_and(|d| d.ready && d.undo.address.is_some());
    let mut keys = vec![
        (
            "↑↓",
            "选择",
            KeyCode::Down,
            !screen.view.state.profiles.is_empty(),
        ),
        ("Enter", "应用", KeyCode::Enter, hot == "Enter"),
        ("U", "撤销", KeyCode::Char('u'), undo),
        (
            "Tab",
            if width >= 72 {
                "切换烧录器主机"
            } else {
                "换台"
            },
            KeyCode::Tab,
            screen.view.state.devices.len() > 1,
        ),
    ];
    if !screen.demo {
        keys.push(("S", "同步", KeyCode::Char('s'), !screen.syncing));
    }
    keys.extend([
        ("P", "导入", KeyCode::Char('p'), !screen.syncing),
        ("R", "刷新", KeyCode::Char('r'), true),
        ("Q", "退出", KeyCode::Char('q'), true),
    ]);
    let columns = if width >= 64 { keys.len() } else { 4 };
    keys.chunks(columns)
        .map(|group| {
            let used: usize = group
                .iter()
                .map(|(k, label, ..)| k.width() + 1 + label.width())
                .sum();
            let space = width - used;
            let gap = (space.saturating_sub(2) / (group.len() - 1)).clamp(1, 6);
            let mut x = (space - gap * (group.len() - 1)) / 2;
            let mut line = Line::new("", BAR);
            for &(key, label, code, enabled) in group {
                let disabled = screen.writing || (screen.reading && key != "Q") || !enabled;
                let hovered = pointer == Some(code)
                    || (code == KeyCode::Down && pointer == Some(KeyCode::Up));
                let style = if disabled {
                    Paint(Muted, Navy)
                } else if hovered {
                    HOVER
                } else if hot == key {
                    FOCUS
                } else {
                    Paint(Cyan, Navy)
                };
                // Borrow the space on either side of the key for its background.
                let pad = usize::from(x > 0 && gap >= 2);
                if !disabled {
                    let mut start = x - pad;
                    if code == KeyCode::Down {
                        line.targets.push((start..x + 1, Target::Key(KeyCode::Up)));
                        start = x + 1;
                    }
                    let end = x + key.width() + 1 + label.width();
                    line.targets.push((start..end, Target::Key(code)));
                }
                let cap = if pad > 0 {
                    format!(" {key} ")
                } else {
                    format!("{key} ")
                };
                line.at(x - pad, &cap, style);
                x += key.width() + 1;
                line.at(
                    x,
                    label,
                    if disabled {
                        Paint(Muted, Panel)
                    } else if hovered {
                        style
                    } else {
                        BAR
                    },
                );
                x += label.width() + gap;
            }
            line
        })
        .collect()
}

fn change(d: &Device, p: &Profile) -> String {
    let address = d.address != p.address;
    let rate = p.fixed_rate().is_some_and(|r| r != d.rate);
    let mode = p.target().mode;
    if mode != d.mode {
        let detail = match (address, rate) {
            (true, true) => "地址和速率都将变化",
            (true, false) => "地址变化，保持原速率",
            (false, true) => "速率变化，地址不变",
            (false, false) => "地址和速率不变",
        };
        return format!("模式 {} → {mode}，{detail}。", d.mode);
    }
    match (address, rate) {
        (true, true) => "地址和速率都将变化。",
        (true, false) if p.fixed_rate().is_none() => "地址变化，保持原速率。",
        (true, false) => "仅地址变化。",
        (false, true) => "仅速率变化。",
        (false, false) => "当前配置已匹配，无需写入。",
    }
    .into()
}

fn status(screen: &Screen, compact: bool) -> (&'static str, Ink, String) {
    let v = &screen.view;
    if screen.reading {
        return ("刷新", Amber, "正在逐台检测配置盘，请勿拔线…".into());
    }
    if screen.writing {
        return ("写入", Amber, "正在核对设备及配置，请勿拔出探针…".into());
    }
    if let Some(result) = &screen.notice {
        return match result {
            Ok(s) if screen.lost_connection => ("注意", Amber, s.clone()),
            Ok(s) => ("完成", Mint, s.clone()),
            Err(e) => ("错误", Red, format!("{e:#}")),
        };
    }
    if screen.syncing {
        return ("同步", Cyan, "正在从 GitHub 同步共享配置…".into());
    }
    if let Some(d) = v.device().filter(|d| !d.ready) {
        return ("锁定", Amber, d.issue.clone());
    }
    if !v.state.warning.is_empty() {
        return ("提示", Amber, v.state.warning.clone());
    }
    if v.state
        .devices
        .iter()
        .any(|d| v.state.device(Some(&d.usb)).is_none())
    {
        return ("注意", Amber, "USB 身份重复，无法选择对应设备。".into());
    }
    if v.state.profiles.is_empty() {
        return ("开始", Cyan, "按 S 同步、P 导入或编辑本地清单。".into());
    }
    let Some(d) = v.device() else {
        return if v.state.devices.is_empty() {
            (
                "浏览",
                Amber,
                "请检查 USB 连接和配置盘，连接烧录器主机后可应用。".into(),
            )
        } else {
            ("浏览", Cyan, "选定烧录器主机后，用 ↑↓ 预览切换。".into())
        };
    };
    let hint = hint(screen, compact);
    if let Some(p) = v.preview() {
        if p.fixed_rate().is_some() && !config::known_rate(&d.rate) {
            return ("注意", Amber, "速率未知，只能应用 keep。".into());
        }
        ("预览", Cyan, format!("{}{hint}", change(d, p)))
    } else {
        ("提示", Cyan, hint.into())
    }
}

fn hint(screen: &Screen, compact: bool) -> &'static str {
    if screen.demo && compact {
        "仅修改模拟设备。"
    } else if screen.demo {
        "模拟设备，不会访问 USB。"
    } else {
        "写入前请停止调试、烧录和串口通信。"
    }
}

pub(super) fn messages(screen: &Screen, width: usize, limit: usize) -> (Vec<Line>, usize) {
    let (label, color, msg) = status(screen, width < 54);
    let button = super::copy::Button::new(screen, width, true);
    let mut rows = wrap(&msg, width - 8, limit);
    if rows.last().unwrap().width() + button.space() > width - 8 {
        if rows.len() < limit {
            rows.push(String::new());
        } else {
            let last = rows.last_mut().unwrap();
            *last = clip(last, width - 8 - button.space());
        }
    }
    let mut reserved = rows.len();
    if let Some(d) = screen
        .view
        .device()
        .filter(|d| d.ready && screen.mouse.enabled)
    {
        let hint = hint(screen, width < 54);
        for profile in &screen.view.state.profiles {
            if reserved == limit {
                break;
            }
            let preview = format!("{}{hint}", change(d, profile));
            reserved = reserved.max(wrap(&preview, width - 8, limit).len());
        }
    }
    let mut lines: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let mut line = Line::new("", BAR);
            if i == 0 {
                line.at(0, &format!(" {label} "), Paint(Navy, color));
            }
            line.at(7, text, BAR);
            line
        })
        .collect();
    button.paint(lines.last_mut().unwrap());
    (lines, reserved)
}
