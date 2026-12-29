// SPDX-License-Identifier: MIT
//! Takes pictures of the screen for the user.
//!
//!     bw-screenshot
//!
//! It is always there, but has windows only while it is used. The compositor says when the user wants a picture, which
//! needs the `screenshot` grant. The screen stands still then, on every monitor, and the user chooses a part
//! to save or copy, which can go from one monitor to the next. Saving asks `bw-files` where to.
mod label;
mod view;

use bw_app::keyboard::Keyboard;
use bw_app::settings::ACCENTS;
use bw_app::{map, Key, Settings, Value};
use bw_native::monitors::Monitors;
use bw_native::{Display, Event, Kind, Level, Outgoing, Shape, Shell};
use bwbus::{Bus, Call};
use bwos::{Access, SharedMemory};
use label::Labels;
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::path::PathBuf;
use std::rc::Rc;
use view::{Hold, Picture, Rect};

/// How thick the pen can be.
const WIDTHS: std::ops::RangeInclusive<u32> = 1..=96;
const LEFT_BUTTON: u32 = 1;
const PNG: &str = "image/png";

/// A monitor, and what it showed, darker.
struct Monitor {
    /// Where it is on the screen.
    area: Rect,
    /// With what was drawn on it, darker too.
    dark: Picture,
    /// One more whenever something is drawn on it.
    version: u32,
}

/// What the pen drew in one go.
struct Line {
    width: u32,
    color: u32,
    points: Vec<(i32, i32)>,
}

/// What the user is working on. Positions are on the screen.
struct Shot {
    /// The screen as it was.
    clean: Picture,
    /// The same with what was drawn on it.
    whole: Picture,
    lines: Vec<Line>,
    monitors: Vec<Monitor>,
    /// The one that had the pointer.
    first: usize,
    part: Option<Rect>,
}

impl Shot {
    /// The pen went here, from where it was.
    fn draw_to(&mut self, to: (i32, i32)) {
        let Some(line) = self.lines.last_mut() else { return };
        let from = *line.points.last().expect("it began somewhere");
        line.points.push(to);
        self.whole.line(from, to, line.width, line.color);
        let around = Rect::between(from, to).grown(line.width as i32 / 2 + 2);
        self.shade(around);
    }

    /// What is on the darker monitors, again for this part of the screen.
    fn shade(&mut self, part: Rect) {
        for m in &mut self.monitors {
            let at = (m.area.x, m.area.y);
            if m.area.overlap(part).is_some() {
                m.dark.shade(&self.whole, part.from(at), at);
                m.version += 1;
            }
        }
    }

    fn undo(&mut self) {
        if self.lines.pop().is_none() {
            return;
        }
        self.whole = self.clean.clone();
        for line in &self.lines {
            for pair in line.points.windows(2) {
                self.whole.line(pair[0], pair[1], line.width, line.color);
            }
        }
        self.shade(self.whole.whole());
    }
}

/// The window that covers one monitor.
struct Window {
    id: u32,
    /// It shows something else than it should.
    stale: bool,
    /// What it showed when it was last drawn.
    drawn: Option<Shows>,
}

/// The part that is on a window, the version of the pixels, and the buttons that are on it.
type Shows = (Option<Rect>, u32, Vec<(Button, Rect)>);

struct Open {
    shot: Shot,
    /// One for each monitor, in the same order.
    windows: Vec<Window>,
    hold: Option<Hold>,
    /// The button that went down, until it goes up.
    pressed: Option<Button>,
    pointer: (i32, i32),
    /// [`Button::Move`] or [`Button::Draw`].
    tool: Button,
}

impl Open {
    fn changed(&mut self) {
        self.windows.iter_mut().for_each(|w| w.stale = true);
    }

    /// Where on the screen this is, if the window is ours.
    fn on_screen(&self, window: u32, (x, y): (i32, i32)) -> Option<(i32, i32)> {
        let at = self.windows.iter().position(|w| w.id == window)?;
        let area = self.shot.monitors[at].area;
        Some((area.x + x, area.y + y))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Move,
    Draw,
    Save,
    Copy,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Button::Move => "Move",
            Button::Draw => "Draw",
            Button::Save => "Save",
            Button::Copy => "Copy",
        }
    }
}

/// What the pointer looks like: a shape, or a ring of this width.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pointer {
    Shape(Shape),
    Ring(u32),
}

struct Tool {
    bus: Bus,
    display: Display,
    monitors: Monitors,
    labels: Labels,
    accent: u32,
    open: Option<Open>,
    shape: Pointer,
    keyboard: Keyboard,
    /// How thick the pen is.
    width: u32,
    /// Turns of the wheel that didn't make a notch yet.
    turned: i32,
    /// Those that the user is choosing a file for.
    saving: BTreeMap<i64, Shot>,
    asked: i64,
    /// What was copied, and its number.
    copied: (u32, Rc<Vec<u8>>),
    outgoing: Outgoing,
}

/// The color of the chosen tool: the accent, lighter and with its hue a little further toward cyan.
fn selected(accent: u32) -> u32 {
    let [r, g, b] = [16, 8, 0].map(|shift| (accent >> shift & 0xff) as f32 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (light, range) = ((most + least) / 2.0, most - least);
    let hue = match range {
        0.0 => 0.0,
        _ if most == r => 60.0 * (g - b) / range,
        _ if most == g => 60.0 * (b - r) / range + 120.0,
        _ => 60.0 * (r - g) / range + 240.0,
    };
    let full = if range == 0.0 { 0.0 } else { range / (1.0 - (2.0 * light - 1.0).abs()) };
    let (hue, light) = ((hue - 8.0).rem_euclid(360.0), (light + 0.08).min(0.9));
    let chroma = (1.0 - (2.0 * light - 1.0).abs()) * full;
    let part = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        let v = light - chroma / 2.0 * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (v * 255.0).round().clamp(0.0, 255.0) as u32
    };
    0xff00_0000 | part(0.0) << 16 | part(8.0) << 8 | part(4.0)
}

/// The user's accent color, as pixels have it.
fn accent(settings: &Settings) -> u32 {
    let named = ACCENTS.iter().find(|(name, _)| *name == settings.accent).map(|(_, color)| *color);
    let color = named.unwrap_or(if settings.accent.starts_with('#') { &settings.accent } else { ACCENTS[0].1 });
    0xff00_0000 | u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x8b6cff)
}

impl Tool {
    /// The screen as it is now.
    fn take(&mut self) -> Result<Shot> {
        let (about, handles) = self.bus.call("compositor", "screenshot", map([]), &[])?;
        let number = |key: &str| about.get(key).and_then(Value::int).and_then(|n| i32::try_from(n).ok()).unwrap_or(0);
        let (w, h) = (number("width"), number("height"));
        let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no picture"))?;
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        let mut whole = Picture::empty(w, h);
        if whole.pixels.is_empty() || memory.words() < whole.pixels.len() {
            return Err(Error::other("the compositor sent a part of a picture"));
        }
        memory.copy_out(0, &mut whole.pixels);
        whole.pixels.iter_mut().for_each(|p| *p |= 0xff00_0000);
        let first = self.monitors.at(number("x"), number("y"));
        let areas = self.monitors.all().iter().map(|m| {
            let (x, y, w, h) = m.place();
            Rect { x, y, w, h }
        });
        let monitors = areas
            .filter(|a| whole.whole().overlap(*a) == Some(*a))
            .map(|area| Monitor { area, dark: whole.cut(area).darker(), version: 0 })
            .collect::<Vec<_>>();
        if monitors.is_empty() {
            return Err(Error::other("the picture doesn't fit the monitors"));
        }
        let first = first.min(monitors.len() - 1);
        let clean = whole.clone();
        Ok(Shot { clean, whole, lines: vec![], monitors, first, part: None })
    }

    fn open(&mut self, shot: Shot) -> Result<()> {
        self.accent = accent(&Settings::load());
        let mut windows = vec![];
        for (i, m) in shot.monitors.iter().enumerate() {
            let id = self.display.create("Screenshot", m.area.w as u32, m.area.h as u32)?;
            let (x, y) = (m.area.x, m.area.y);
            let keyboard = i == shot.first;
            self.display.place(id, Shell { level: Level::Overlay, x, y, keyboard, hides: 0, held: false })?;
            windows.push(Window { id, stale: true, drawn: None });
        }
        self.open = Some(Open { shot, windows, hold: None, pressed: None, pointer: (0, 0), tool: Button::Move });
        Ok(())
    }

    fn close(&mut self) -> Result<Option<Shot>> {
        let Some(open) = self.open.take() else { return Ok(None) };
        for w in &open.windows {
            self.display.destroy(w.id)?;
        }
        self.shape = Pointer::Shape(Shape::Arrow);
        self.turned = 0;
        Ok(Some(open.shot))
    }

    fn size(&mut self, button: Button) -> (i32, i32) {
        let picture = self.labels.button(button.name(), self.accent);
        (picture.w, picture.h)
    }

    /// Where the buttons are: Save and Copy below the part, the tools left of it. Inside of it if there is no room.
    fn buttons(&mut self, shot: &Shot) -> Vec<(Button, Rect)> {
        const GAP: i32 = 10;
        let Some(p) = shot.part else { return vec![] };
        // The monitor that has this point of the part.
        let on = |point: (i32, i32)| {
            let monitors = &shot.monitors;
            let under = monitors.iter().find(|m| m.area.has(point));
            let area = under.or_else(|| monitors.iter().find(|m| m.area.overlap(p).is_some()));
            area.unwrap_or(&monitors[shot.first]).area
        };

        let (save, copy) = (self.size(Button::Save), self.size(Button::Copy));
        let (width, height) = (save.0 + GAP + copy.0, save.1.max(copy.1));
        let area = on((p.x + p.w / 2, p.bottom() - 1));
        let x = (p.x + (p.w - width) / 2).clamp(area.x, (area.right() - width).max(area.x));
        let below = p.bottom() + GAP;
        let y = if below + height <= area.bottom() { below } else { (p.bottom() - GAP - height).max(area.y) };
        let mut buttons = vec![
            (Button::Save, Rect { x, y, w: save.0, h: save.1 }),
            (Button::Copy, Rect { x: x + save.0 + GAP, y, w: copy.0, h: copy.1 }),
        ];

        let tools = [Button::Move, Button::Draw].map(|b| (b, self.size(b)));
        let width = tools.iter().map(|(_, s)| s.0).max().unwrap_or(0);
        let height = tools.iter().map(|(_, s)| s.1).sum::<i32>() + GAP;
        let area = on((p.x, p.y + p.h / 2));
        let left = p.x - GAP - width;
        let x = if left >= area.x { left } else { p.x + GAP };
        let mut y = (p.y + (p.h - height) / 2).clamp(area.y, (area.bottom() - height).max(area.y));
        for (tool, (_, h)) in tools {
            buttons.push((tool, Rect { x, y, w: width, h }));
            y += h + GAP;
        }
        buttons
    }

    fn draw(&mut self) -> Result<()> {
        let Some(mut open) = self.open.take() else { return Ok(()) };
        // They would be in the way while the part changes.
        let buttons = if open.hold.is_none() { self.buttons(&open.shot) } else { vec![] };
        for (i, (w, m)) in open.windows.iter_mut().zip(&open.shot.monitors).enumerate() {
            if !w.stale {
                continue;
            }
            let part = open.shot.part.map(|p| p.from((m.area.x, m.area.y)));
            let here: Vec<_> = buttons.iter().copied().filter(|(_, at)| m.area.overlap(*at).is_some()).collect();
            // With room for the handles.
            let around = Rect { x: -8, y: -8, w: m.area.w + 16, h: m.area.h + 16 };
            let part = part.filter(|p| around.overlap(*p).is_some());
            let shows: Shows = (part, m.version, here);
            let hint = open.shot.part.is_none() && i == open.shot.first;
            // Drawing a whole monitor again for nothing would slow down the others.
            if w.drawn.as_ref() == Some(&shows) {
                w.stale = false;
                continue;
            }
            let mut frame = m.dark.clone();
            if let Some(part) = shows.0 {
                frame.show(&open.shot.whole, part, (m.area.x, m.area.y));
                // Only the move tool takes hold of it.
                frame.frame(part, self.accent, open.tool == Button::Move);
            }
            for (button, at) in &shows.2 {
                let color = if *button == open.tool { selected(self.accent) } else { self.accent };
                frame.put(self.labels.button(button.name(), color), (at.x - m.area.x, at.y - m.area.y));
            }
            if hint {
                let hint = self.labels.hint("Select an area\nEsc to cancel\nTODO: window selector");
                frame.put(hint, ((frame.w - hint.w) / 2, (frame.h - hint.h) / 2));
            }
            w.stale = !self.display.draw(w.id, &frame.pixels)?;
            if !w.stale {
                // One with the hint has to be drawn again once it goes.
                w.drawn = (!hint).then_some(shows);
            }
        }
        self.open = Some(open);
        Ok(())
    }

    /// What a button that goes down here takes hold of, if not of a button on the screen.
    fn hold_at(open: &Open) -> Hold {
        match open.tool {
            // The pen draws anywhere.
            Button::Draw => Hold::Draw,
            _ => Hold::at(open.shot.part, open.pointer),
        }
    }

    /// Make the pointer look like what a press would do.
    fn show_pointer(&mut self) -> Result<()> {
        let Some(open) = self.open.take() else { return Ok(()) };
        let buttons = self.buttons(&open.shot);
        let hold = open.hold.or_else(|| {
            let on_button = buttons.iter().any(|(_, r)| r.has(open.pointer));
            (!on_button).then(|| Self::hold_at(&open))
        });
        self.open = Some(open);
        let pointer = match hold {
            Some(Hold::Draw) => Pointer::Ring(self.width),
            Some(hold) => Pointer::Shape(hold.shape()),
            None => Pointer::Shape(Shape::Arrow),
        };
        if std::mem::replace(&mut self.shape, pointer) != pointer {
            match pointer {
                Pointer::Shape(shape) => self.display.pointer(shape)?,
                Pointer::Ring(width) => {
                    let (ring, hot) = Picture::ring(width, self.accent);
                    self.display.pointer_image(&ring.pixels, (ring.w as u32, ring.h as u32), hot)?;
                }
            }
        }
        Ok(())
    }

    /// The pointer moved.
    fn point(&mut self) -> Result<()> {
        let Some(open) = &mut self.open else { return Ok(()) };
        match &mut open.hold {
            Some(Hold::Draw) => {
                open.shot.draw_to(open.pointer);
                open.changed();
            }
            Some(hold) => {
                let size = (open.shot.whole.w, open.shot.whole.h);
                let part = hold.drag(open.shot.part, open.pointer, size);
                if part != open.shot.part {
                    open.shot.part = part;
                    open.changed();
                }
            }
            None => {}
        }
        self.show_pointer()
    }

    fn press(&mut self, pressed: bool) -> Result<()> {
        let Some(mut open) = self.open.take() else { return Ok(()) };
        let buttons = self.buttons(&open.shot);
        let on = buttons.iter().find(|(_, r)| r.has(open.pointer)).map(|(b, _)| *b);
        if pressed {
            open.pressed = on;
            if on.is_none() {
                let hold = Self::hold_at(&open);
                match hold {
                    Hold::New(..) => open.shot.part = None,
                    Hold::Draw => {
                        let line = Line { width: self.width, color: self.accent, points: vec![open.pointer] };
                        open.shot.lines.push(line);
                        // A press alone makes a dot.
                        open.shot.draw_to(open.pointer);
                    }
                    _ => {}
                }
                open.hold = Some(hold);
                open.changed();
            }
            self.open = Some(open);
            return Ok(());
        }
        let clicked = open.pressed.take().filter(|b| on == Some(*b));
        if open.hold.take().is_some() {
            open.changed();
        }
        // A click that didn't drag chooses nothing.
        open.shot.part = open.shot.part.filter(|p| p.w > 1 && p.h > 1);
        if let Some(tool @ (Button::Move | Button::Draw)) = clicked {
            open.tool = tool;
            open.windows.iter_mut().for_each(|w| (w.stale, w.drawn) = (true, None));
        }
        self.open = Some(open);
        match clicked {
            Some(Button::Copy) => self.copy(),
            Some(Button::Save) => self.save(),
            _ => self.show_pointer(),
        }
    }

    /// The wheel turned: the pen gets thicker or thinner.
    fn turn(&mut self, by: i32) -> Result<()> {
        if self.open.as_ref().is_none_or(|o| o.tool != Button::Draw) {
            return Ok(());
        }
        self.turned += by;
        // 120 is one notch, and up is negative.
        let notches = self.turned / 120;
        self.turned -= notches * 120;
        for _ in 0..notches.unsigned_abs() {
            // Larger steps for thicker ones.
            let step = (self.width / 6).max(1);
            let width = if notches < 0 { self.width + step } else { self.width.saturating_sub(step) };
            self.width = width.clamp(*WIDTHS.start(), *WIDTHS.end());
        }
        self.show_pointer()
    }

    fn key(&mut self, window: u32, code: u32, pressed: bool) -> Result<()> {
        if !pressed {
            self.keyboard.update(code, false);
            return Ok(());
        }
        // A modifier affects the keys after it, not itself.
        let stroke = self.keyboard.stroke(code);
        self.keyboard.update(code, true);
        if !self.is_ours(window) {
            return Ok(());
        }
        match stroke.key {
            Some(Key::Escape) => {
                self.close()?;
            }
            Some(Key::Letter('z')) if stroke.modifiers.ctrl => {
                if let Some(open) = self.open.as_mut().filter(|o| o.hold.is_none()) {
                    open.shot.undo();
                    open.changed();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn copy(&mut self) -> Result<()> {
        let Some(open) = &self.open else { return Ok(()) };
        let Some(part) = open.shot.part else { return Ok(()) };
        self.copied = (self.copied.0.wrapping_add(1).max(1), Rc::new(open.shot.whole.cut(part).png()?));
        // While our window still has the keyboard: only then may we.
        self.display.offer(Kind::Copied, self.copied.0, &[PNG.to_string()])?;
        self.close()?;
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        // The question belongs in front, and this covers everything.
        let Some(shot) = self.close()? else { return Ok(()) };
        let folder = folder();
        if let Err(e) = std::fs::create_dir_all(&folder) {
            eprintln!("bw-screenshot: can't make {}: {e}", folder.display());
        }
        let now = bwos::local_time();
        let name = format!(
            "Screenshot {}-{:02}-{:02} {:02}.{:02}.{:02}.png",
            now.year,
            now.month + 1,
            now.day,
            now.hour,
            now.minute,
            now.second
        );
        self.asked += 1;
        let filter = map([("name", "PNG image".into()), ("patterns", Value::List(vec!["*.png".into()]))]);
        let body = map([
            ("id", self.asked.into()),
            ("kind", "save".into()),
            ("app", "Screenshot".into()),
            ("title", "Save screenshot".into()),
            ("folder", folder.to_string_lossy().as_ref().into()),
            ("name", name.as_str().into()),
            ("filters", Value::List(vec![filter])),
        ]);
        match self.bus.call("files", "choose-files", body, &[]) {
            Ok(_) => {
                self.saving.insert(self.asked, shot);
                Ok(())
            }
            // Better there than nowhere.
            Err(e) => {
                eprintln!("bw-screenshot: nothing can ask where to save: {e}");
                write(&shot, folder.join(name));
                Ok(())
            }
        }
    }

    fn call(&mut self, call: Call) -> Result<()> {
        if call.from != "files" || call.member != "files-chosen" {
            return self.bus.reply(&call, Err("no such method".into()));
        }
        self.bus.reply(&call, Ok((map([]), vec![])))?;
        let id = call.body.get("id").and_then(Value::int).unwrap_or(0);
        let Some(shot) = self.saving.remove(&id) else { return Ok(()) };
        let path = call.body.get("paths").and_then(Value::list).and_then(|p| p.first()).and_then(Value::str);
        match path {
            Some(path) => write(&shot, path.into()),
            // Not saved after all. It is still there, unless another one is by now.
            None if self.open.is_none() => self.open(shot)?,
            None => {}
        }
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<()> {
        if self.monitors.hear(&event) {
            // The picture is of monitors that aren't like that any more.
            self.close()?;
            return Ok(());
        }
        match event {
            Event::Screenshot if self.open.is_none() => match self.take() {
                Ok(shot) => self.open(shot)?,
                Err(e) => eprintln!("bw-screenshot: {e}"),
            },
            Event::PointerMove { window, x, y } => {
                if let Some(at) = self.open.as_ref().and_then(|o| o.on_screen(window, (x, y))) {
                    self.open.as_mut().expect("it is there").pointer = at;
                    self.point()?;
                }
            }
            Event::Button { window, button: LEFT_BUTTON, pressed, x, y } => {
                if let Some(at) = self.open.as_ref().and_then(|o| o.on_screen(window, (x, y))) {
                    self.open.as_mut().expect("it is there").pointer = at;
                    self.press(pressed)?;
                }
            }
            Event::Scroll { window, y, .. } if self.is_ours(window) => self.turn(y)?,
            Event::Key { window, code, pressed } => self.key(window, code, pressed)?,
            Event::Held { code, .. } => self.keyboard.update(code, true),
            Event::Focus { .. } => self.keyboard.reset(),
            Event::Close { window } if self.is_ours(window) => {
                self.close()?;
            }
            Event::Cancelled { kind: Kind::Copied, source } if source == self.copied.0 => self.copied.1 = Rc::default(),
            _ => {}
        }
        Ok(())
    }

    fn is_ours(&self, window: u32) -> bool {
        self.open.as_ref().is_some_and(|o| o.windows.iter().any(|w| w.id == window))
    }

    fn run(&mut self) -> Result<()> {
        self.bus.ready()?;
        loop {
            self.outgoing.go_on();
            while let Some(event) = self.display.next_event()? {
                self.event(event)?;
            }
            while let Some(paste) = self.display.next_paste() {
                if paste.source == self.copied.0 {
                    self.outgoing.send(paste.to, self.copied.1.clone());
                }
            }
            while let Some(call) = self.bus.next_call()? {
                self.call(call)?;
            }
            self.draw()?;
            self.display.wait_with(&self.bus, self.outgoing.waits().collect(), None)?;
        }
    }
}

/// Where pictures are saved, unless the user says otherwise.
fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into())).join("Pictures/Screenshots")
}

fn write(shot: &Shot, path: PathBuf) {
    let Some(part) = shot.part else { return };
    if let Err(e) = shot.whole.cut(part).png().and_then(|png| std::fs::write(&path, png)) {
        eprintln!("bw-screenshot: can't save {}: {e}", path.display());
    }
}

fn start() -> Result<()> {
    let mut bus = Bus::connect()?;
    let display = Display::open(&mut bus)?;
    let mut tool = Tool {
        bus,
        display,
        monitors: Monitors::default(),
        labels: Labels::new()?,
        accent: 0,
        open: None,
        shape: Pointer::Shape(Shape::Arrow),
        keyboard: Keyboard::new()?,
        width: 4,
        turned: 0,
        saving: BTreeMap::new(),
        asked: 0,
        copied: (0, Rc::default()),
        outgoing: Outgoing::default(),
    };
    tool.run()
}

fn main() {
    if let Err(e) = start() {
        eprintln!("bw-screenshot: {e}");
        std::process::exit(1);
    }
}
