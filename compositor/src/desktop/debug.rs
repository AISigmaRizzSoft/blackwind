// SPDX-License-Identifier: MIT
//! A small compositor-owned inspector for the window under the pointer.
use super::{Desktop, Drag, Memory, Part, Rect};
use bwos::SharedMemory;
use bwtext::{Cut, Fit, Font, Fonts, Ink};
use bwwm::{Area, FULLSCREEN, MAXIMIZED};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const PANEL: u32 = 0xff1a222d;
const EDGE: u32 = 0xff8b6cff;
const TEXT: u32 = 0xffe6edf3;
const DIVIDER: u32 = 0xff394452;

/// What says how it looks: its lines, whether they are small, the most room, and whether the installed fonts are there.
type Content = (Vec<String>, bool, (usize, usize), bool);

#[derive(Clone)]
struct Drawn {
    pixels: Rc<Memory>,
    size: (usize, usize),
    version: u32,
}

/// What it needs, from when it is first shown.
#[derive(Default)]
pub(super) struct Debug {
    letters: Option<Letters>,
    /// The library for them can't be used, which was said already.
    failed: bool,
    drawn: Option<(Content, Drawn)>,
}

struct Letters {
    /// The font that is always there, for as long as the others take.
    simple: Fonts,
    /// Finding all fonts can take long, so another thread does it. The screen can't wait.
    installed: Arc<OnceLock<Fonts>>,
}

impl Debug {
    fn letters(&mut self) -> Option<&Letters> {
        if self.letters.is_none() && !self.failed {
            self.failed = true;
            // After an update there may be another version, which must not end the session.
            bwtext::abi::ready().inspect_err(|e| eprintln!("bw-compositor: no debug window: {e}")).ok()?;
            let installed = Arc::new(OnceLock::new());
            let found = installed.clone();
            let look = move || drop(found.set(Fonts::installed()));
            std::thread::Builder::new().name("fonts".into()).spawn(look).ok()?;
            self.failed = false;
            self.letters = Some(Letters { simple: Fonts::built_in(), installed });
        }
        self.letters.as_ref()
    }

    /// The window with these lines, the first of which is its title.
    fn draw(&mut self, lines: Vec<String>, small: bool, most: (usize, usize)) -> Option<Drawn> {
        let letters = self.letters()?;
        let installed = letters.installed.get();
        let fonts = installed.unwrap_or(&letters.simple).clone();
        let content = (lines, small, most, installed.is_some());
        if let Some((_, drawn)) = self.drawn.as_ref().filter(|(c, _)| *c == content) {
            return Some(drawn.clone());
        }
        let (size, pad, thick) = if small { (10.0, 10, 1) } else { (15.0, 20, 2) };
        let font = Font { size, line_height: Some(1.35), ..Font::default() };
        let room = most.0.saturating_sub(pad * 2).max(1);
        let fit = Fit { cut: Cut::End, ..Fit::default() };
        let texts: Vec<_> = content.0.iter().map(|l| fonts.lay_out(l, &[], &font, Some(room as f32), fit)).collect();
        let line = fonts.line_height(&font) as usize;
        let wide = texts.iter().map(|t| t.size().0 as usize).max().unwrap_or(0);
        let width = (wide + pad * 2).min(most.0);
        // Below the title there is a thin line, with some room around it.
        let extra = 6 * thick;
        let height = (pad * 2 + extra + line * texts.len()).min(most.1);
        let mut pixels = vec![PANEL; width * height];
        fill(&mut pixels, width, (0, 0, width, 3 * thick), EDGE);
        fill(&mut pixels, width, (pad, pad + line + extra / 2, width.saturating_sub(pad * 2), thick), DIVIDER);
        for (i, text) in texts.iter().enumerate() {
            let (y, color) = if i == 0 { (pad, EDGE) } else { (pad + extra + i * line, TEXT) };
            let color = [16, 8, 0, 24].map(|s| (color >> s & 255) as f32 / 255.0);
            text.draw(&mut pixels, width, &Ink { x: pad as f32, y: y as f32, color, ..Ink::default() }, &[]);
        }
        let memory = SharedMemory::create(pixels.len() * 4).ok()?;
        memory.copy_in(0, &pixels);
        let (pixels, version) = (Rc::new(Memory::Shared(memory)), fingerprint(&content));
        let drawn = Drawn { pixels, size: (width, height), version };
        self.drawn = Some((content, drawn.clone()));
        Some(drawn)
    }
}

impl Desktop {
    /// When to see whether the fonts for it are there.
    pub fn finds_fonts_at(&self) -> Option<Instant> {
        let debug = self.debug.borrow();
        let waits = debug.drawn.as_ref().is_some_and(|((.., installed), _)| !installed);
        (self.debug_window && waits).then(|| Instant::now() + Duration::from_millis(30))
    }

    pub fn find_fonts(&mut self) {
        let debug = self.debug.get_mut();
        let there = debug.letters.as_ref().is_some_and(|l| l.installed.get().is_some());
        if self.debug_window && there && debug.drawn.as_ref().is_some_and(|((.., installed), _)| !installed) {
            self.dirty = true;
        }
    }

    pub(super) fn debug_part(&self) -> Option<Part> {
        let w = self.find(self.hover?)?;
        let layer = self.layers.get(&w.key.0).map_or("gone", |l| l.name.as_str());
        let monitor = self.monitor_with(w);
        let monitor_id = self.monitors.all().get(monitor).map_or(0, |m| m.id);
        let stack = self.windows.iter().position(|other| other.key == w.key).map_or(0, |i| i + 1);
        let kind = match (w.record.shell, w.record.popup, w.record.passive) {
            (Some(shell), _, _) => match shell.level {
                bwwm::Level::Desktop => "desktop layer",
                bwwm::Level::Panel => "panel",
                bwwm::Level::Overlay => "overlay",
            },
            (_, Some(_), _) => "popup",
            (_, _, true) => "passive window",
            _ => "application",
        };
        let tile = w.tile.map_or_else(|| "none".into(), rect);
        let restore = w.restore.map_or_else(|| "none".into(), rect);
        let target_pos = w.place.map_or_else(|| "current".into(), |(x, y)| format!("{x},{y}"));
        let target_size = w
            .want
            .or_else(|| w.asked.map(|(_, size)| size))
            .map_or_else(|| "current".into(), |(x, y)| format!("{x}x{y}"));
        let resizing = matches!(self.drag, Some(Drag::Resize { window, .. }) if window == w.key);
        let rows = [
            format!("Layer: {}  Layer ID: {}", layer, w.key.0),
            format!("App: {}", self.app(w)),
            format!("Title: {}", w.record.title),
            format!("Window: {}  Stack: {}/{}  Space: {}", w.id, stack, self.windows.len(), w.space),
            format!("Kind: {}  Focus: {}", kind, yes(self.focus == Some(w.key))),
            format!("Position: {},{}  Size: {}x{}", w.rect.x, w.rect.y, w.rect.w, w.rect.h),
            format!(
                "Buffer: {}x{}  Geometry: {},{} {}x{}",
                w.record.width,
                w.record.height,
                w.record.geometry.x,
                w.record.geometry.y,
                w.record.geometry.w,
                w.record.geometry.h
            ),
            format!("Monitor: {}  Monitor ID: {}", monitor + 1, monitor_id),
            format!("Tiled: {}  Tile: {}", yes(self.is_tile(w)), tile),
            format!("Maximized: {}  Fullscreen: {}", yes(w.state & MAXIMIZED != 0), yes(w.state & FULLSCREEN != 0)),
            format!(
                "State flags: 0x{:X}  Adjusting: {}",
                w.state,
                yes(w.want.is_some() || w.place.is_some() || w.asked.is_some())
            ),
            format!(
                "Minimized: {}  Dragged: {}  Resizing: {}",
                yes(w.minimized),
                yes(self.is_dragged(w)),
                yes(resizing)
            ),
            format!(
                "Popup parent: {}  Owner: {}",
                w.record.popup.map_or_else(|| "none".into(), |p| p.parent.to_string()),
                w.record.owner.map_or_else(|| "none".into(), |id| id.to_string())
            ),
            format!("Restore rect: {}", restore),
            format!("Adjust target: position {}  size {}", target_pos, target_size),
            format!(
                "Configure: {}  Alpha: {}  Grip: {}",
                w.asked.map_or_else(|| "idle".into(), |(_, size)| format!("waiting {}x{}", size.0, size.1)),
                yes(w.record.alpha),
                yes(w.record.grip)
            ),
        ];

        let (screen_w, screen_h) = self.monitors.around();
        let (screen_w, screen_h) = (screen_w.max(1) as usize, screen_h.max(1) as usize);
        let small = screen_w < 760 || screen_h < 460;
        let most = (screen_w.saturating_sub(16).max(1), screen_h.saturating_sub(16).max(1));
        let drawn = self.debug.borrow_mut().draw(rows.map(|r| clean(&r)).into(), small, most)?;
        let (width, height) = drawn.size;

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

        Some(Part {
            rect: Rect { x, y, w: width as i32, h: height as i32 },
            pixels: drawn.pixels,
            alpha: false,
            version: drawn.version,
            inlay: false,
            changed: Area { x: 0, y: 0, w: width as u32, h: height as u32 },
            window: ((u32::MAX, u32::MAX), u32::MAX),
            serial: drawn.version,
        })
    }
}

fn rect(r: Rect) -> String {
    format!("{},{},{}x{}", r.x, r.y, r.w, r.h)
}

fn yes(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

/// Titles can have anything in them, but take one line.
fn clean(value: &str) -> String {
    value.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn fingerprint(content: &Content) -> u32 {
    let (lines, small, most, installed) = content;
    let other = format!("{small} {most:?} {installed}");
    let lines = lines.iter().chain([&other]);
    lines
        .flat_map(|line| line.bytes().chain([0]))
        .fold(0x811c_9dc5, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

fn fill(pixels: &mut [u32], stride: usize, (x, y, w, h): (usize, usize, usize, usize), color: u32) {
    let height = pixels.len() / stride;
    for row in y.min(height)..y.saturating_add(h).min(height) {
        let start = row * stride + x.min(stride);
        let end = row * stride + x.saturating_add(w).min(stride);
        pixels[start..end].fill(color);
    }
}
