use super::{
    first,
    line::{clip, path_rows, Ink::*, Line, Paint, BAR, DIM, FOCUS, HOVER, PLAIN},
    Screen, Target,
};
use crate::tui::copy::State;
use crossterm::event::KeyCode;
use unicode_width::UnicodeWidthStr;

const COPY: KeyCode = KeyCode::Char('c');

// Reserve the same columns during progress and feedback, so clicking the
// button cannot move the row under the pointer.
pub(super) struct Button {
    width: usize,
    space: usize,
    label: &'static str,
    paint: Paint,
    enabled: bool,
}

impl Button {
    pub(super) fn new(screen: &Screen, width: usize, warning: bool) -> Self {
        let has_warning = !screen.view.state.mount_issues.is_empty();
        let visible = screen.can_copy() && warning == has_warning;
        let compact = width < 48;
        let (label, paint, enabled) = match screen.copy {
            State::Requested(_) | State::Sending { .. } => ("复制中", DIM, false),
            State::Copied { .. } => ("✓ 已复制", Paint(Navy, Mint), true),
            _ => (
                if compact {
                    "C 复制"
                } else {
                    "C 复制挂载点"
                },
                if screen.mouse.hot_key() == Some(COPY) {
                    HOVER
                } else {
                    Paint(Cyan, Navy)
                },
                true,
            ),
        };
        let space = if !visible {
            0
        } else if compact {
            9
        } else {
            13
        };
        Self {
            width,
            space,
            label,
            paint,
            enabled,
        }
    }

    pub(super) fn space(&self) -> usize {
        self.space
    }

    pub(super) fn paint(&self, line: &mut Line) {
        if self.space == 0 {
            return;
        }
        let start = self.width - self.space + 1;
        line.at(start, self.label, self.paint);
        if self.enabled {
            line.targets.push((start..self.width, Target::Key(COPY)));
        }
    }
}

pub(super) fn dialog(screen: &mut Screen, width: usize, height: usize) -> Option<Vec<Line>> {
    let hot = screen.mouse.hot;
    let mut lines = Vec::new();
    let mut footer = Line::new("", BAR);
    match &mut screen.copy {
        State::Choose { points, selected } => {
            let mut header = Line::new(" 选择要复制的挂载点 ", FOCUS);
            if screen.mouse.enabled && !points.is_empty() {
                header.at(width - 10, "单击复制", BAR);
            }
            lines.push(header);
            lines.push(if selected.is_none() {
                let message = if points.is_empty() {
                    "挂载点已变化，暂无可复制的路径"
                } else {
                    "挂载点已变化，请重新选择"
                };
                Line::new(message, Paint(Amber, Navy))
            } else {
                Line::default()
            });
            let stride = if height >= 19 { 4 } else { 3 };
            let count = (height - 3) / stride;
            let start = first(points.len(), *selected, count);
            for (i, point) in points.iter().enumerate().skip(start).take(count) {
                let target = Target::Mount(i);
                let current = *selected == Some(i);
                let paint = if hot == Some(target) {
                    HOVER
                } else if current {
                    FOCUS
                } else {
                    PLAIN
                };
                let marker = if current { "›" } else { " " };
                let bus = if point.usb.bus_id.is_empty() {
                    "?"
                } else {
                    &point.usb.bus_id
                };
                let text = format!(" {marker} Bus {bus}   {}", point.label);
                let mut row = Line::new(&clip(&text, width), paint);
                row.targets.push((0..width, target));
                lines.push(row);
                let path = path_rows(&point.root, width - 3, 2);
                for part in path {
                    let mut row = Line::new(&format!("   {part}"), paint);
                    row.targets.push((0..width, target));
                    lines.push(row);
                }
                lines.resize_with(2 + (i - start + 1) * stride, Line::default);
            }
            for (x, text, key) in [
                (0, " ↑", KeyCode::Up),
                (2, "↓ 选择 ", KeyCode::Down),
                (11, " Enter 复制 ", KeyCode::Enter),
                (25, " Esc 取消 ", KeyCode::Esc),
            ] {
                let enabled = match key {
                    KeyCode::Enter => selected.is_some(),
                    KeyCode::Up | KeyCode::Down => !points.is_empty(),
                    _ => true,
                };
                let style = if !enabled {
                    DIM
                } else if hot == Some(Target::Key(key)) {
                    HOVER
                } else {
                    BAR
                };
                footer.at(x, text, style);
                if enabled {
                    footer.targets.push((x..x + text.width(), Target::Key(key)));
                }
            }
        }
        State::Manual {
            point,
            reason,
            sent,
            scroll,
        } => {
            lines.push(Line::new(" 手动复制挂载点 ", FOCUS));
            lines.push(Line::new(reason, Paint(Amber, Navy)));
            if *sent {
                lines.push(Line::new("已发送到终端，复制结果未确认。", PLAIN));
            }
            lines.push(Line::new("可用终端框选下方路径复制。", PLAIN));
            lines.push(Line::default());
            let path = path_rows(&point.root, width, usize::MAX);
            let visible = height - lines.len() - 1;
            let overflow = path.len().saturating_sub(visible);
            *scroll = (*scroll).min(overflow);
            lines.extend(
                path.iter()
                    .skip(*scroll)
                    .take(visible)
                    .map(|s| Line::new(s, PLAIN)),
            );
            footer.at(0, " Esc 返回 ", FOCUS);
            if overflow > 0 {
                footer.at(12, "↑↓ 滚动", BAR);
            }
        }
        _ => return None,
    }
    lines.resize_with(height - 1, Line::default);
    lines.push(footer);
    Some(lines)
}
