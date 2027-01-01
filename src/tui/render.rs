mod bars;
mod copy;
mod import;
mod line;

use super::{
    mouse::{Hit, List, Target},
    Screen,
};
use crate::{engine::Device, profiles::Profile};
use crossterm::{
    cursor::MoveTo,
    event::MouseEvent,
    queue,
    style::{available_color_count, ResetColor, SetBackgroundColor},
    terminal::{self, Clear, ClearType},
};
use import::paste_layout;
use line::{clip, wrap, Ink::*, Line, Paint, DIM, FOCUS, HOVER, PLAIN};
use std::io::{self, Write};
use unicode_width::UnicodeWidthStr;

pub(super) fn fits((cols, rows): (u16, u16)) -> bool {
    cols >= 40 && rows >= 13
}

// Reserve the address, rate and mode before clipping either name.
// The same column stops apply to both tables, even in a 40-column terminal.
struct Columns {
    role: usize,
    name: usize,
    address: usize,
    rate: usize,
    marker: usize,
}

impl Columns {
    fn new(width: usize) -> Self {
        let name = width * 32 / 100;
        let marker = width - if width >= 60 { 8 } else { 6 };
        let address = (width * 56 / 100).min(marker - 14);
        Self {
            role: name - if width >= 60 { 7 } else { 5 },
            name,
            address,
            rate: (width * 74 / 100).clamp(address + 9, marker - 5),
            marker,
        }
    }

    fn heading(&self, title: &str, field: &str, right: usize) -> Line {
        let mut line = Line::new("", Paint(Muted, Panel));
        let inset = usize::from(self.name >= 16);
        line.at(
            inset,
            &clip(title, self.name - inset - 1),
            Paint(Cyan, Panel),
        );
        line.at(self.name, field, line.base);
        line.at(self.address, "地址", line.base);
        // The click warning needs two extra columns in a narrow window.
        line.at(self.rate.min(right - 5), "速率", line.base);
        line
    }

    fn host(&self, d: &Device, active: bool, profiles: &[Profile], hovered: bool) -> Line {
        let base = if hovered { HOVER } else { PLAIN };
        let mut line = Line::new(if active { "›" } else { "" }, base);
        let bus = if d.usb.bus_id.is_empty() {
            "?"
        } else {
            &d.usb.bus_id
        };
        let bus = if bus.width() + 4 <= self.role - 3 {
            format!("Bus {bus}")
        } else {
            bus.to_owned()
        };
        line.at(
            2,
            &clip(&bus, self.role - 3),
            if active && !hovered {
                Paint(Cyan, Navy)
            } else {
                base
            },
        );
        if !d.ready {
            line.at(self.role - 1, " 锁定 ", Paint(Navy, Amber));
        } else if active {
            line.at(
                self.role - 1,
                " 当前 ",
                if hovered {
                    Paint(Mint, Navy)
                } else {
                    Paint(Navy, Mint)
                },
            );
        }
        let name = match &d.profile_matches[..] {
            [] => "未匹配".to_owned(),
            [one] => profiles
                .iter()
                .find(|p| one.identifies(p))
                .map_or_else(|| one.id.clone(), |p| p.name.clone()),
            many => format!("匹配 {} 项", many.len()),
        };
        line.at(self.name, &clip(&name, self.address - self.name - 1), base);
        let values = if active && !hovered {
            Paint(Mint, Navy)
        } else {
            base
        };
        line.at(
            self.address,
            if d.address.is_empty() {
                "?"
            } else {
                &d.address
            },
            values,
        );
        let rate = if d.rate.is_empty() { "?" } else { &d.rate };
        line.at(self.rate, &clip(rate, self.marker - self.rate - 1), values);
        line.at(self.marker, d.mode_label(), values);
        line
    }

    fn target(&self, d: &Device, screen: &Screen, width: usize) -> Line {
        let mut line = Line::new("", Paint(White, Teal));
        if let Some(p) = screen.view.preview() {
            line.at(self.role - 1, " 目标 ", FOCUS);
            let target = p.target();
            let rate = target.rate.unwrap_or(&d.rate);
            let value = |changed| {
                if changed {
                    Paint(Cyan, Teal)
                } else {
                    Paint(Muted, Teal)
                }
            };
            line.at(
                self.name,
                &clip(&p.name, self.address - self.name - 1),
                line.base,
            );
            line.at(self.address, &p.address, value(p.address != d.address));
            line.at(
                self.rate,
                &clip(
                    if rate.is_empty() { "?" } else { rate },
                    self.marker - self.rate - 1,
                ),
                value(rate != d.rate),
            );
            if target.rate.is_none() && line.text.width() + 6 <= self.marker {
                line.at(line.text.width() + 1, "保持", line.base);
            }
            line.at(self.marker, target.mode, value(target.mode != d.mode));
        } else if let Some(undo) = d.undo.target().filter(|_| d.ready) {
            line.at(self.role - 1, " 撤销 ", Paint(Navy, Mint));
            line.at(self.name, "按 U", line.base);
            line.at(self.address, undo.address, line.base);
            line.at(self.rate, undo.rate.unwrap_or("保持"), line.base);
            line.at(self.marker, undo.mode, line.base);
        } else {
            line.at(self.role - 1, " 目标 ", Paint(Muted, Panel));
            let hint = if !d.ready {
                "暂不可写，仅供浏览"
            } else if screen.mouse.enabled {
                "滚轮或按 ↑↓ 预览"
            } else {
                "用 ↑↓ 选择配置"
            };
            line.at(
                self.name,
                &clip(hint, width - self.name),
                Paint(Muted, Teal),
            );
        }
        line
    }

    fn profile(&self, p: &Profile, cursor: bool, current: bool, hovered: bool) -> Line {
        let base = if hovered {
            HOVER
        } else if cursor {
            FOCUS
        } else {
            PLAIN
        };
        let mut line = Line::new(if cursor { "›" } else { "" }, base);
        line.at(2, &clip(&p.name, self.name - 3), line.base);
        line.at(
            self.name,
            p.source.label(),
            if cursor || hovered { base } else { DIM },
        );
        line.at(self.address, &p.address, line.base);
        line.at(self.rate, &p.rate, line.base);
        if current {
            line.at(
                self.marker,
                "当前",
                if cursor && !hovered {
                    Paint(Navy, Mint)
                } else {
                    Paint(Mint, Navy)
                },
            );
        }
        line
    }
}

// Keep the cursor near the middle, and fill the window at either end.
fn first(total: usize, cursor: Option<usize>, visible: usize) -> usize {
    cursor
        .unwrap_or(0)
        .saturating_sub(visible / 2)
        .min(total.saturating_sub(visible))
}

fn device_detail(screen: &Screen, cols: &Columns) -> String {
    let view = &screen.view;
    let demo = screen.demo;
    if screen.reading {
        return "正在操作配置盘，请勿拔线…".into();
    }
    match view.device() {
        Some(d) => {
            let u = &d.usb;
            let mut text = if u.bus_id.width() > cols.role - 3 {
                format!("Bus {}    ", u.bus_id)
            } else {
                String::new()
            };
            #[cfg(target_os = "linux")]
            if !demo {
                if screen.writing && d.mount != crate::engine::MountStatus::Manual {
                    return "正在操作配置盘，请勿拔线…".into();
                }
                match d.mount {
                    crate::engine::MountStatus::Unmounted => text.push_str("已卸载 · 上次读取    "),
                    crate::engine::MountStatus::UnmountFailed => {
                        text.push_str("卸载失败，请勿拔线    ")
                    }
                    crate::engine::MountStatus::Existing => text.push_str("由原工具卸载    "),
                    crate::engine::MountStatus::Manual => {}
                }
            }
            text.push_str(&format!("{}:{}    SN {}", u.vid, u.pid, u.serial));
            if !demo && !d.drive.is_empty() {
                text.push_str(&format!("    {}", d.drive));
            }
            text
        }
        None if view.state.devices.is_empty() => "可浏览本地配置，按 R 重新检测".into(),
        None if screen.mouse.enabled => "单击主机或按 Tab 选机".into(),
        None => "按 Tab 选择烧录器主机".into(),
    }
}

fn layout(screen: &Screen, label: &str, width: usize, height: usize) -> Vec<Line> {
    let v = &screen.view;
    let devices = &v.state.devices;
    let profiles = &v.state.profiles;
    let selected = v.device();
    let active = devices
        .iter()
        .position(|d| selected.is_some_and(|s| s.usb == d.usb));
    let row = v.row();
    let cols = Columns::new(width);
    let keys = bars::shortcuts(screen, width);
    let reminder = selected
        .filter(|_| !screen.writing && !screen.reading)
        .filter(|_d| {
            // Even a confirmed hot switch can leave a busy configuration disk.
            #[cfg(target_os = "linux")]
            if _d.mount == crate::engine::MountStatus::UnmountFailed {
                return true;
            }
            v.needs_replug()
        })
        .map(|d| bars::replug(d, width));

    // Leave a second host row beside the selected host. In the smallest
    // window with a replug reminder this takes the banner's last free line.
    let interactive = screen.mouse.enabled && !screen.reading && !screen.writing;
    let pin_host = interactive && selected.is_some() && devices.len() > 1;
    let show_target = selected.is_some_and(|d| !profiles.is_empty() || d.undo.address.is_some());
    let reminder_rows = reminder.as_ref().map_or(0, |rows| rows.len());
    let body = height - 4 - keys.len() - usize::from(show_target) - reminder_rows;
    let hide_banner = pin_host && body == 3 && !screen.demo;
    let body = body + usize::from(hide_banner);
    let (notes, note_rows) = bars::messages(screen, width, (body - 3).clamp(1, 6));
    // Keep the wheel over the same list as preview descriptions wrap.
    let limit = (body - note_rows - 2)
        .saturating_sub(usize::from(pin_host))
        .min(3);
    let describe = |p: &Profile| {
        let text = format!(
            "[{}]    {} #{}    {}",
            p.id,
            p.source.label(),
            p.index,
            p.description
        );
        wrap(&text, width - 2, limit)
    };
    let details = row.map(|i| describe(&profiles[i])).unwrap_or_default();
    let mut detail_rows = usize::from(limit > 0).max(details.len());
    if interactive {
        for p in profiles {
            if detail_rows == limit {
                break;
            }
            detail_rows = detail_rows.max(describe(p).len());
        }
    }
    let room = body - note_rows - detail_rows;

    // A long list scrolls at the same spacing as a short one. Reclaim section
    // gaps first, switching to single-spaced rows only in short windows.
    let stride = if room >= 9 { 2 } else { 1 };
    let slots = devices.len().max(1).min(room.div_ceil(2 * stride));
    let remaining = room - (1 + (slots - 1) * stride);
    let gaps = remaining
        .saturating_sub(1 + (profiles.len().clamp(1, 3) - 1) * stride)
        .min(8);
    let visible = 1 + (remaining - gaps - 1) / stride;
    let mut lines = Vec::with_capacity(height);
    if !hide_banner {
        lines.push(bars::banner(screen, label, width));
    }
    // Give each of the eight optional blank lines a priority. The boundary
    // between the two lists stays visible the longest as the window shrinks.
    let space = |lines: &mut Vec<Line>, priority| {
        if gaps >= priority {
            lines.push(Line::default());
        }
    };

    space(&mut lines, 3);
    let title = if cols.name >= 21 {
        format!("烧录器主机  共 {} 台", devices.len())
    } else if cols.name >= 15 {
        format!("烧录器主机 {}", devices.len())
    } else {
        "烧录器主机".into()
    };
    let mut heading = cols.heading(&title, "配置", cols.marker);
    heading.at(cols.marker, "模式", heading.base);
    let device_heading = lines.len();
    lines.push(heading);
    space(&mut lines, 6);
    let start = first(devices.len(), active, slots);
    if devices.is_empty() {
        lines.push(Line::new(
            "  未检测到 Horco V208 烧录器主机",
            Paint(Amber, Navy),
        ));
    }
    for (i, d) in devices.iter().enumerate().skip(start).take(slots) {
        if i > start && stride == 2 {
            lines.push(Line::default());
        }
        let target = Target::Device(i);
        let clickable = interactive && v.state.device(Some(&d.usb)).is_some();
        let mut line = cols.host(
            d,
            Some(i) == active,
            profiles,
            clickable && screen.mouse.hot == Some(target),
        );
        if clickable {
            line.targets.push((0..width, target));
        }
        lines.push(line);
        if Some(i) == active && show_target {
            lines.push(cols.target(d, screen, width));
        }
    }
    space(&mut lines, 8);
    let usb = device_detail(screen, &cols);
    let button = copy::Button::new(screen, width, false);
    let mut detail = Line::new(
        &format!("  {}", clip(&usb, width - 2 - button.space())),
        DIM,
    );
    button.paint(&mut detail);
    lines.push(detail);
    if interactive && devices.len() > 1 {
        for line in &mut lines[device_heading..] {
            line.list = Some(List::Devices);
        }
    }
    if let Some(reminder) = reminder {
        lines.extend(reminder);
    }
    space(&mut lines, 1);

    let count = profiles.len();
    let title = match row {
        None if cols.name >= 17 => format!("Profile  {count} 项"),
        None => format!("配置 {count} 项"),
        Some(i) if cols.name >= 20 => format!("Profile  {} / {count}", i + 1),
        Some(i) if cols.name >= 13 || count < 100 => format!("配置 {}/{count}", i + 1),
        Some(i) => format!("{} / {count}", i + 1),
    };
    let profile_heading = lines.len();
    let can_write = interactive && selected.is_some_and(|d| d.ready) && !profiles.is_empty();
    let mut heading = cols.heading(&title, "来源", if can_write { width - 8 } else { width });
    if can_write {
        heading.at(width - 8, "单击写入", Paint(Amber, Panel));
    }
    lines.push(heading);
    space(&mut lines, 7);
    if profiles.is_empty() {
        lines.push(Line::new("  暂无可用的 profile", DIM));
    }
    let start = first(count, row, visible);
    for (i, p) in profiles.iter().enumerate().skip(start).take(visible) {
        if i > start && stride == 2 {
            lines.push(Line::default());
        }
        let current = selected.is_some_and(|d| d.matches(p));
        let target = Target::Profile(i);
        let mut line = cols.profile(
            p,
            Some(i) == row,
            current,
            interactive && screen.mouse.hot == Some(target),
        );
        if interactive {
            line.targets.push((0..width, target));
        }
        lines.push(line);
    }
    space(&mut lines, 4);
    lines.extend(details.iter().map(|s| Line::new(&format!("  {s}"), DIM)));
    if interactive && count > 0 {
        for line in &mut lines[profile_heading..] {
            line.list = Some(List::Profiles);
        }
    }
    space(&mut lines, 2);

    let footer = height - keys.len() - notes.len() - usize::from(gaps >= 5);
    debug_assert!(lines.len() <= footer);
    lines.resize_with(footer, Line::default);
    lines.extend(notes);
    space(&mut lines, 5);
    lines.extend(keys);
    lines
}

pub(super) struct Renderer {
    depth: u16,
    size: (u16, u16),
    previous: Vec<Line>,
}

impl Renderer {
    pub(super) fn new(colors: bool) -> Self {
        Self {
            depth: if colors { available_color_count() } else { 0 },
            size: (0, 0),
            previous: Vec::new(),
        }
    }

    pub(super) fn draw(&mut self, screen: &mut Screen, label: &str) -> io::Result<()> {
        let mut out = io::BufWriter::new(io::stdout().lock());
        self.draw_to(screen, label, terminal::size()?, &mut out)?;
        out.flush()
    }

    fn bounds(cols: u16) -> (u16, usize) {
        let margin = if cols >= 72 { 4 } else { 2 };
        let width = cols.saturating_sub(margin).min(116);
        ((cols - width) / 2, width.into())
    }

    pub(super) fn hit(&self, event: MouseEvent) -> Hit {
        let (left, width) = Self::bounds(self.size.0);
        let Some(line) = self.previous.get(usize::from(event.row)) else {
            return Hit::default();
        };
        let Some(column) = event.column.checked_sub(left) else {
            return Hit::default();
        };
        let x = usize::from(column);
        if x >= width {
            return Hit::default();
        }
        Hit {
            target: line
                .targets
                .iter()
                .find(|(range, _)| range.contains(&x))
                .map(|(_, target)| *target),
            list: line.list,
        }
    }

    pub(super) fn current(&self) -> io::Result<bool> {
        Ok(fits(self.size) && self.size == terminal::size()?)
    }

    fn frame(screen: &mut Screen, label: &str, size: (u16, u16), width: usize) -> Vec<Line> {
        let rows = usize::from(size.1);
        if !fits(size) {
            let msg = if screen.paste.is_some() || screen.copy.captures_input() {
                "请放大终端至 40 × 13，Esc 返回"
            } else {
                "请放大终端至 40 × 13，Q 退出"
            };
            vec![Line::new(&clip(msg, width), Paint(Amber, Navy))]
        } else if let Some(lines) = copy::dialog(screen, width, rows) {
            lines
        } else if let Some(page) = &mut screen.paste {
            paste_layout(page, screen.demo, width, rows, screen.mouse.hot_key())
        } else {
            layout(screen, label, width, rows)
        }
    }

    fn draw_to(
        &mut self,
        screen: &mut Screen,
        label: &str,
        size: (u16, u16),
        out: &mut impl Write,
    ) -> io::Result<()> {
        let (x, width) = Self::bounds(size.0);
        // A resize invalidates column positions, margins and the scroll window.
        // Otherwise erase only changed lines, including any newly empty ones.
        if self.size != size {
            screen.mouse.cancel();
            if self.depth > 0 {
                queue!(out, SetBackgroundColor(Navy.color(self.depth)))?;
            }
            queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
            self.previous.clear();
            self.size = size;
        }
        let lines = Self::frame(screen, label, size, width);
        for (y, line) in lines.iter().enumerate() {
            let old = self.previous.get(y);
            if old.map_or(line.text.is_empty(), |old| old.same_paint(line)) {
                continue;
            }
            queue!(out, MoveTo(x, y as u16))?;
            if old.is_some_and(|l| !l.text.is_empty()) {
                if self.depth > 0 {
                    queue!(out, SetBackgroundColor(Navy.color(self.depth)))?;
                }
                queue!(out, Clear(ClearType::UntilNewLine))?;
            }
            if !line.text.is_empty() {
                line.write(out, width, self.depth)?;
            }
        }
        if self.depth > 0 {
            queue!(out, ResetColor)?;
        }
        self.previous = lines;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
