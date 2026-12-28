// SPDX-License-Identifier: MIT
//! A small compositor-owned inspector for the window under the pointer.
use super::{Desktop, Drag, Memory, Part, Rect};
use bwos::SharedMemory;
use bwwm::{Area, FULLSCREEN, MAXIMIZED};
use std::rc::Rc;

const PANEL: u32 = 0xff1a222d;
const EDGE: u32 = 0xff8b6cff;
const TEXT: u32 = 0xffe6edf3;

impl Desktop {
    pub(super) fn debug_part(&self) -> Option<Part> {
        let w = self.find(self.hover?)?;
        let layer = self.layers.get(&w.key.0).map_or("GONE", |l| l.name.as_str());
        let monitor = self.monitor_with(w);
        let monitor_id = self.monitors.all().get(monitor).map_or(0, |m| m.id);
        let stack = self.windows.iter().position(|other| other.key == w.key).map_or(0, |i| i + 1);
        let kind = match (w.record.shell, w.record.popup, w.record.passive) {
            (Some(shell), _, _) => match shell.level {
                bwwm::Level::Desktop => "DESKTOP LAYER",
                bwwm::Level::Panel => "PANEL",
                bwwm::Level::Overlay => "OVERLAY",
            },
            (_, Some(_), _) => "POPUP",
            (_, _, true) => "PASSIVE WINDOW",
            _ => "APPLICATION",
        };
        let tile = w.tile.map_or_else(|| "NONE".into(), rect);
        let restore = w.restore.map_or_else(|| "NONE".into(), rect);
        let target_pos = w.place.map_or_else(|| "CURRENT".into(), |(x, y)| format!("{x},{y}"));
        let target_size = w
            .want
            .or_else(|| w.asked.map(|(_, size)| size))
            .map_or_else(|| "CURRENT".into(), |(x, y)| format!("{x}x{y}"));
        let resizing = matches!(self.drag, Some(Drag::Resize { window, .. }) if window == w.key);
        let rows = [
            format!("LAYER: {}  LAYER ID: {}", layer, w.key.0),
            format!("APP: {}", self.app(w)),
            format!("TITLE: {}", w.record.title),
            format!("WINDOW: {}  STACK: {}/{}  SPACE: {}", w.id, stack, self.windows.len(), w.space),
            format!("KIND: {}  FOCUS: {}", kind, yes(self.focus == Some(w.key))),
            format!("POSITION: {},{}  SIZE: {}x{}", w.rect.x, w.rect.y, w.rect.w, w.rect.h),
            format!(
                "BUFFER: {}x{}  GEOMETRY: {},{} {}x{}",
                w.record.width,
                w.record.height,
                w.record.geometry.x,
                w.record.geometry.y,
                w.record.geometry.w,
                w.record.geometry.h
            ),
            format!("MONITOR: {}  MONITOR ID: {}", monitor + 1, monitor_id),
            format!("TILED: {}  TILE: {}", yes(self.is_tile(w)), tile),
            format!("MAXIMIZED: {}  FULLSCREEN: {}", yes(w.state & MAXIMIZED != 0), yes(w.state & FULLSCREEN != 0)),
            format!(
                "STATE FLAGS: 0x{:X}  ADJUSTING: {}",
                w.state,
                yes(w.want.is_some() || w.place.is_some() || w.asked.is_some())
            ),
            format!(
                "MINIMIZED: {}  DRAGGED: {}  RESIZING: {}",
                yes(w.minimized),
                yes(self.is_dragged(w)),
                yes(resizing)
            ),
            format!(
                "POPUP PARENT: {}  OWNER: {}",
                w.record.popup.map_or_else(|| "NONE".into(), |p| p.parent.to_string()),
                w.record.owner.map_or_else(|| "NONE".into(), |id| id.to_string())
            ),
            format!("RESTORE RECT: {}", restore),
            format!("ADJUST TARGET: POS {}  SIZE {}", target_pos, target_size),
            format!(
                "CONFIGURE: {}  ALPHA: {}  GRIP: {}",
                w.asked.map_or_else(|| "IDLE".into(), |(_, size)| format!("WAITING {}x{}", size.0, size.1)),
                yes(w.record.alpha),
                yes(w.record.grip)
            ),
        ];

        let (screen_w, screen_h) = self.monitors.around();
        let (screen_w, screen_h) = (screen_w.max(1) as usize, screen_h.max(1) as usize);
        let scale = if screen_w < 760 || screen_h < 460 { 1 } else { 2 };
        let pad = 12 * scale;
        let max_width = screen_w.saturating_sub(16).max(1);
        let columns = (max_width.saturating_sub(pad * 2) / (6 * scale)).clamp(1, 72);
        let lines: Vec<String> = rows.iter().map(|s| truncate(&clean(s), columns)).collect();
        let text_width = lines.iter().map(|s| s.chars().count()).max().unwrap_or(0) * 6 * scale;
        let width = (text_width + pad * 2 + 4 * scale).clamp((160 * scale).min(max_width), max_width);
        let header_height = 11 * scale;
        let line_height = 10 * scale;
        let room = screen_h.saturating_sub(16 + pad * 2 + header_height + 5 * scale);
        let rows_to_draw = (room / line_height).max(1).min(lines.len());
        let height =
            (pad * 2 + header_height + 5 * scale + rows_to_draw * line_height).min(screen_h.saturating_sub(16).max(1));
        let mut pixels = vec![PANEL; width.saturating_mul(height)];
        fill(&mut pixels, width, height, 0, 0, width, 3 * scale, EDGE);
        text(&mut pixels, width, height, pad, pad, &lines[0], scale, EDGE);
        let divider_y = pad + header_height + scale;
        fill(&mut pixels, width, height, pad, divider_y, width.saturating_sub(pad * 2), scale, 0xff394452);
        for (i, line) in lines.iter().skip(1).take(rows_to_draw.saturating_sub(1)).enumerate() {
            text(&mut pixels, width, height, pad, divider_y + 4 * scale + i * line_height, line, scale, TEXT);
        }

        let gap = 12;
        let (px, py) = self.pointer;
        let right = px.saturating_add(20);
        let left = px.saturating_sub(width as i32 + 20);
        let x = (if right.saturating_add(width as i32) <= screen_w as i32 - gap { right } else { left })
            .clamp(gap, (screen_w as i32 - width as i32 - gap).max(gap));
        let below = py.saturating_add(20);
        let above = py.saturating_sub(height as i32 + 20);
        let y = (if below.saturating_add(height as i32) <= screen_h as i32 - gap { below } else { above })
            .clamp(gap, (screen_h as i32 - height as i32 - gap).max(gap));

        let version = fingerprint(&lines);
        let memory = SharedMemory::create(pixels.len().saturating_mul(4)).ok()?;
        memory.copy_in(0, &pixels);
        Some(Part {
            rect: Rect { x, y, w: width as i32, h: height as i32 },
            pixels: Rc::new(Memory::Shared(memory)),
            alpha: false,
            version,
            inlay: false,
            changed: Area { x: 0, y: 0, w: width as u32, h: height as u32 },
            window: ((u32::MAX, u32::MAX), u32::MAX),
            serial: version,
        })
    }
}

fn rect(r: Rect) -> String {
    format!("{},{},{}x{}", r.x, r.y, r.w, r.h)
}

fn yes(on: bool) -> &'static str {
    if on {
        "YES"
    } else {
        "NO"
    }
}

fn clean(value: &str) -> String {
    value.chars().map(|c| if c.is_ascii() { c.to_ascii_uppercase() } else { '?' }).collect()
}

fn truncate(value: &str, columns: usize) -> String {
    let chars: Vec<_> = value.chars().collect();
    if chars.len() <= columns {
        return value.into();
    }
    let keep = columns.saturating_sub(3);
    chars[..keep].iter().collect::<String>() + "..."
}

fn fingerprint(lines: &[String]) -> u32 {
    lines
        .iter()
        .flat_map(|line| line.bytes().chain([0]))
        .fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

#[allow(clippy::too_many_arguments)]
fn fill(pixels: &mut [u32], stride: usize, height: usize, x: usize, y: usize, w: usize, h: usize, color: u32) {
    for row in y.min(height)..y.saturating_add(h).min(height) {
        let start = row * stride + x.min(stride);
        let end = row * stride + x.saturating_add(w).min(stride);
        pixels[start..end].fill(color);
    }
}

#[allow(clippy::too_many_arguments)]
fn text(pixels: &mut [u32], stride: usize, height: usize, x: usize, y: usize, value: &str, scale: usize, color: u32) {
    let mut at = x;
    for ch in value.chars() {
        let rows = glyph(ch);
        for (dy, bits) in rows.iter().enumerate() {
            for dx in 0..5 {
                if bits & (1 << (4 - dx)) != 0 {
                    fill(pixels, stride, height, at + dx * scale, y + dy * scale, scale, scale, color);
                }
            }
        }
        at += 6 * scale;
    }
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        ':' => [0, 4, 4, 0, 4, 4, 0],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '=' => [0, 31, 0, 31, 0, 0, 0],
        _ => [0; 7],
    }
}
