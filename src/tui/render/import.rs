use super::line::{wrap, Ink::*, Line, Paint, BAR, FOCUS, PLAIN};
use crate::tui::{
    mouse::Target,
    paste::{Page, Stage},
};
use crossterm::event::KeyCode;
use unicode_width::UnicodeWidthStr;

pub(super) fn paste_layout(
    page: &mut Page,
    demo: bool,
    width: usize,
    height: usize,
    hot: Option<KeyCode>,
) -> Vec<Line> {
    let mut body = Vec::new();
    let spaced = height >= 19;
    let mut add = |text: &str, color, limit| {
        if spaced {
            body.push(Line::default());
        }
        body.extend(wrap(text, width, limit).iter().map(|s| Line::new(s, color)));
    };
    let (title, status, keys) = match &page.stage {
        Stage::Done(report) => {
            add(&report.message, Paint(Mint, Navy), 12);
            for change in &report.changes {
                add(change, PLAIN, 32);
            }
            (
                "共享配置已导入",
                "未写入探针。".to_owned(),
                Some(("Enter 返回", KeyCode::Enter)),
            )
        }
        Stage::Saving => ("粘贴导入共享配置", "正在校验并保存共享清单…".into(), None),
        stage => {
            if let Some(problem) = &page.problem {
                add(problem, Paint(Red, Navy), 6);
            }
            add("01    用浏览器打开以下链接", PLAIN, 2);
            add(&page.source.url(), Paint(Cyan, Teal), 10);
            add(
                "02    找到「共享 Profile」下的 TOML 代码块，点击右上角的复制按钮。",
                PLAIN,
                3,
            );
            add("03    回到此终端，粘贴完整清单。", PLAIN, 2);
            add(
                "导入会替换全部共享配置，不写入探针。",
                Paint(Amber, Navy),
                2,
            );
            let status = match stage {
                Stage::Waiting(input) if input.is_empty() => "等待粘贴… 未自动导入时按 F2".into(),
                Stage::Waiting(input) => format!("已收到 {} 字节，按 ", input.len()),
                _ => "超过 1 MiB，按 ".into(),
            };
            ("粘贴导入共享配置", status, Some(("Esc 取消", KeyCode::Esc)))
        }
    };
    let mut header = Line::new("", BAR);
    header.at(0, &format!(" {title} "), FOCUS);
    if demo {
        header.at(width - 9, "离线演示", BAR);
    }
    let mut lines = vec![header];
    let visible = height - 3 - usize::from(spaced);
    let overflow = body.len().saturating_sub(visible);
    page.scroll = page.scroll.min(overflow);
    lines.extend(body.into_iter().skip(page.scroll).take(visible));
    lines.resize_with(visible + 1, Line::default);
    let button = |line: &mut Line, text: &str, code: KeyCode| {
        let x = line.text.width();
        line.targets.push((x..x + text.width(), Target::Key(code)));
        line.at(
            x,
            text,
            if hot == Some(code) {
                Paint(Navy, Mint)
            } else {
                FOCUS
            },
        );
    };
    let mut status = Line::new(&format!(" {status}"), Paint(Cyan, Teal));
    match &page.stage {
        Stage::Waiting(input) if !input.is_empty() => button(&mut status, "F2 导入", KeyCode::F(2)),
        Stage::TooLong => button(&mut status, "F2 清空后重试", KeyCode::F(2)),
        _ => {}
    }
    lines.push(status);
    if spaced {
        lines.push(Line::default());
    }
    let mut footer = Line::new("", BAR);
    if let Some((label, code)) = keys {
        button(&mut footer, &format!(" {label} "), code);
    }
    if overflow > 0 {
        footer.targets.push((15..16, Target::Key(KeyCode::Up)));
        footer.targets.push((16..17, Target::Key(KeyCode::Down)));
        footer.at(
            15,
            &format!("↑↓ 滚动  {}/{}", page.scroll + 1, overflow + 1),
            if matches!(hot, Some(KeyCode::Up | KeyCode::Down)) {
                Paint(Navy, Mint)
            } else {
                BAR
            },
        );
    }
    lines.push(footer);
    lines
}
