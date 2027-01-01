//! Layout works in display columns. Only the final paint pass emits terminal escapes.
use crate::cli::clean;
use crate::tui::mouse::{List, Target};
use crossterm::{
    queue,
    style::{Color, Colors, Print, SetColors},
};
use std::{
    io::{self, Write},
    ops::Range,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ink {
    Navy,
    Panel,
    Teal,
    White,
    Muted,
    Cyan,
    Mint,
    Amber,
    Red,
}
use Ink::*;

impl Ink {
    pub fn color(self, depth: u16) -> Color {
        let ((r, g, b), index, basic) = match self {
            Navy => ((11, 20, 37), 233, Color::Black),
            Panel => ((26, 45, 72), 17, Color::DarkBlue),
            Teal => ((12, 52, 69), 23, Color::DarkBlue),
            White => ((232, 241, 255), 255, Color::White),
            Muted => ((157, 179, 206), 146, Color::Grey),
            Cyan => ((81, 222, 255), 81, Color::Cyan),
            Mint => ((103, 233, 184), 121, Color::Green),
            Amber => ((255, 202, 104), 221, Color::Yellow),
            Red => ((255, 135, 141), 210, Color::Red),
        };
        match depth {
            0..=255 => basic,
            256 => Color::AnsiValue(index),
            _ => Color::Rgb { r, g, b },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Paint(pub Ink, pub Ink);

pub(super) const PLAIN: Paint = Paint(White, Navy);
pub(super) const DIM: Paint = Paint(Muted, Navy);
pub(super) const BAR: Paint = Paint(White, Panel);
pub(super) const FOCUS: Paint = Paint(Navy, Cyan);
pub(super) const HOVER: Paint = Paint(Navy, Mint);

pub(super) struct Line {
    pub text: String,
    pub base: Paint,
    // Mouse coordinates are terminal columns. Paint accents below use bytes.
    pub targets: Vec<(Range<usize>, Target)>,
    pub list: Option<List>,
    accents: Vec<(Range<usize>, Paint)>,
}

impl Default for Line {
    fn default() -> Self {
        Self::new("", PLAIN)
    }
}

impl Line {
    pub fn same_paint(&self, other: &Self) -> bool {
        self.base == other.base && self.text == other.text && self.accents == other.accents
    }

    pub fn new(text: &str, base: Paint) -> Self {
        Self {
            text: clean(text),
            base,
            targets: Vec::new(),
            list: None,
            accents: Vec::new(),
        }
    }

    pub fn at(&mut self, column: usize, text: &str, paint: Paint) {
        let pad = column.saturating_sub(self.text.width());
        self.text.push_str(&" ".repeat(pad));
        let start = self.text.len();
        self.text.push_str(&clean(text));
        if paint != self.base {
            self.accents.push((start..self.text.len(), paint));
        }
    }

    pub fn write(&self, out: &mut impl Write, width: usize, depth: u16) -> io::Result<()> {
        debug_assert!(self.text.width() <= width, "{}", self.text);
        if depth == 0 {
            return queue!(out, Print(&self.text));
        }
        let mut print = |text: &str, Paint(fg, bg): Paint| {
            if !text.is_empty() {
                queue!(
                    out,
                    SetColors(Colors::new(fg.color(depth), bg.color(depth))),
                    Print(text)
                )?;
            }
            Ok::<_, io::Error>(())
        };
        let mut start = 0;
        for (range, style) in &self.accents {
            print(&self.text[start..range.start], self.base)?;
            print(&self.text[range.clone()], *style)?;
            start = range.end;
        }
        print(&self.text[start..], self.base)?;
        if self.base.1 != Navy {
            print(
                &" ".repeat(width.saturating_sub(self.text.width())),
                self.base,
            )?;
        }
        Ok(())
    }
}

fn prefix(text: &str, width: usize) -> &str {
    let mut used = 0;
    let end = text
        .char_indices()
        .find_map(|(i, c)| {
            used += c.width().unwrap_or(0);
            (used > width).then_some(i)
        })
        .unwrap_or(text.len());
    let mut head = &text[..end];
    // A variation selector can widen the preceding symbol. Check the
    // displayed string before placing it next to the address or rate.
    while head.width() > width {
        let last = head
            .rfind(|c: char| c.width().unwrap_or(0) > 0)
            .unwrap_or(0);
        head = &head[..last];
    }
    head
}

pub(super) fn clip(text: &str, width: usize) -> String {
    let safe = clean(text);
    if safe.width() <= width {
        safe
    } else if width == 0 {
        String::new()
    } else {
        format!("{}…", prefix(&safe, width - 1))
    }
}

// Spaces and punctuation in file names are significant, including on both
// sides of a line break. Do not apply the prose wrapper's trimming rules.
pub(super) fn path_rows(path: &std::path::Path, width: usize, limit: usize) -> Vec<String> {
    let text = clean(&path.to_string_lossy());
    let mut rest = text.as_str();
    let mut rows = Vec::new();
    while !rest.is_empty() {
        if rows.len() + 1 == limit {
            rows.push(clip(rest, width));
            break;
        }
        let row = prefix(rest, width);
        rows.push(row.to_owned());
        rest = &rest[row.len()..];
    }
    rows
}

pub(super) fn wrap(text: &str, width: usize, rows: usize) -> Vec<String> {
    if rows == 0 {
        return Vec::new();
    }
    let text = clean(text.trim());
    let mut rest = text.as_str();
    let mut lines = Vec::new();
    while lines.len() + 1 < rows && rest.width() > width {
        let head = prefix(rest, width);
        let split = head.rfind('。').map_or(head.len(), |i| i + '。'.len_utf8());
        lines.push(rest[..split].to_owned());
        rest = rest[split..].trim_start();
    }
    lines.push(clip(rest, width));
    lines
}
