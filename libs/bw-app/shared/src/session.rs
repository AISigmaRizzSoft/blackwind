// SPDX-License-Identifier: MIT
//! Programs with libknight windows. The interface crate explains it.
use crate::kana::Kana;
use crate::keyboard::Keyboard;
use crate::pictures::Pictures;
use crate::settings::{css, load, theme_css};
use bw_native::{Display, Event as Input, Incoming, Kind, Outgoing, Shape, MAXIMIZED};
use bw_native::{Popup, Shell};
use bwbus::{Bus, Call, Value};
use interface::{News, Settings};
use knight::{Action, Event, Fonts, Key, Origin, Ui};
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, Result};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const REPEAT_DELAY: Duration = Duration::from_millis(500);
/// What we copy, and what we can paste, best first.
const TEXT: [&str; 2] = ["text/plain;charset=utf-8", "text/plain"];
/// Nobody wants more than this in a text field.
const MAX_PASTE: usize = 1 << 20;
const PASTE_TIME: Duration = Duration::from_secs(2);
const REPEAT_EVERY: Duration = Duration::from_millis(33);
/// How far one notch of the wheel goes, in pixels.
const NOTCH: f32 = 48.0;
/// Largest window side, as the compositor has it.
const MAX_SIDE: u32 = bw_native::MAX_SIZE;

struct Window {
    ui: Ui,
    size: (u32, u32),
    /// Before it was maximized or resized.
    first_size: (u32, u32),
    pixels: Vec<u32>,
    stale: bool,
}

pub struct Session {
    bus: Bus,
    display: Display,
    fonts: Fonts,
    /// The program's own style sheet.
    css: String,
    settings: Settings,
    windows: BTreeMap<u32, Window>,
    /// The window with the keyboard.
    focus: Option<u32>,
    keyboard: Keyboard,
    /// See [`Input::Locks`].
    locks: u32,
    /// The input method, if it is on.
    kana: Option<Kana>,
    /// What was copied here, and its number.
    copied: (u32, Rc<Vec<u8>>),
    outgoing: Outgoing,
    /// What can be pasted: the offer and its format.
    offered: Option<(u32, &'static str)>,
    /// Text on its way to a window, and when to give up. What the user does
    /// until then has to wait.
    pasting: Option<(u32, Incoming, Instant)>,
    waiting: VecDeque<Input>,
    /// What the pointer was made to look like.
    shape: Shape,
    /// The key being held, and when it repeats next.
    held: Option<(u32, Instant)>,
    pictures: Option<Pictures>,
    news: VecDeque<News>,
}

impl Session {
    pub fn new(css: &str) -> Result<Session> {
        let mut bus = Bus::connect()?;
        let display = Display::open(&mut bus)?;
        let fonts = match std::env::var_os("KNIGHT_FONTS") {
            Some(folder) => Fonts::in_folder(Path::new(&folder)),
            None => Fonts::installed(),
        }
        .ok_or_else(|| Error::other("no fonts found"))?;
        let settings = load();
        Ok(Session {
            bus,
            display,
            fonts,
            css: css.into(),
            kana: settings.kana.then(Kana::default),
            settings,
            windows: BTreeMap::new(),
            focus: None,
            keyboard: Keyboard::new()?,
            locks: 0,
            copied: (0, Rc::default()),
            outgoing: Outgoing::default(),
            offered: None,
            pasting: None,
            waiting: VecDeque::new(),
            shape: Shape::Arrow,
            held: None,
            pictures: None,
            news: VecDeque::new(),
        })
    }

    /// Show the windows, and tell systemb that this program is up. Others that
    /// start after it can then rely on them, such as on where a panel is.
    pub fn ready(&mut self) -> Result<()> {
        self.draw()?;
        self.bus.ready()
    }

    /// Call another program.
    pub fn call_program(&mut self, to: &str, member: &str, body: &Value) -> Result<(Value, Vec<bwos::Handle>)> {
        self.bus.call(to, member, body.clone(), &[])
    }

    /// With what was asked for, or why not.
    pub fn post_program(&mut self, to: &str, member: &str, body: &Value) -> Result<()> {
        self.bus.post(to, member, body.clone())
    }

    pub fn answer(&self, call: &Call, fine: Option<&Value>, why: &str) -> Result<()> {
        self.bus.reply(call, fine.map(|v| (v.clone(), vec![])).ok_or(why.into()))
    }

    // Windows.

    /// Create a window. It appears once [`Session::next`] waits.
    pub fn open_window(&mut self, title: &str, width: u32, height: u32) -> Result<u32> {
        let mut ui = Ui::new(self.fonts.clone(), title);
        style(&mut ui, &self.settings, &self.css);
        let id = self.display.create(title, width, height)?;
        self.display.set_transparent(id)?;
        self.display.record_mut(id)?.grip = true;
        let size = (width, height);
        self.windows.insert(id, Window { ui, size, first_size: size, pixels: vec![], stale: true });
        Ok(id)
    }

    pub fn open_popup_window(&mut self, parent: u32, x: i32, y: i32, width: u32, height: u32) -> Result<u32> {
        let id = self.open_window("", width, height)?;
        let mut record = self.display.record_mut(id)?;
        record.popup = Some(Popup { parent, x, y });
        record.grip = false;
        Ok(id)
    }

    pub fn place_popup(&mut self, popup: u32, x: i32, y: i32) -> Result<()> {
        if let Some(p) = &mut self.display.record_mut(popup)?.popup {
            (p.x, p.y) = (x, y);
        }
        Ok(())
    }

    pub fn keep_above(&mut self, window: u32) -> Result<()> {
        self.display.record_mut(window)?.above = true;
        Ok(())
    }

    pub fn modifiers(&self) -> u32 {
        self.keyboard.mask()
    }

    /// Does nothing if it is closed already.
    pub fn close_window(&mut self, window: u32) -> Result<()> {
        if self.windows.remove(&window).is_some() {
            if self.focus == Some(window) {
                self.focus = None;
                self.held = None;
            }
            self.news.retain(|n| {
                !matches!(n, News::Action(w, _) | News::Key(w, _) | News::Typed(w, _) | News::Press(w) | News::Focus(w, _) | News::Close(w) if *w == window)
            });
            self.display.destroy(window)?;
        }
        Ok(())
    }

    /// Where a window is in libknight, for the program.
    pub fn ui_of(&self, window: u32) -> u64 {
        self.windows.get(&window).map_or(0, |w| w.ui.raw() as usize as u64)
    }

    fn ui(&mut self, window: u32) -> &mut Ui {
        &mut self.windows.get_mut(&window).expect("window is closed").ui
    }

    pub fn size(&self, window: u32) -> (u32, u32) {
        self.windows.get(&window).expect("window is closed").size
    }

    pub fn resize(&mut self, window: u32, width: u32, height: u32) -> Result<()> {
        let size = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        self.display.resize(window, size.0, size.1)?;
        let Some(w) = self.windows.get_mut(&window) else { return Ok(()) };
        w.stale |= w.size != size;
        w.size = size;
        Ok(())
    }

    /// Make a window part of the desktop shell, or move it.
    pub fn place(&mut self, window: u32, place: Shell) -> Result<()> {
        self.windows.get_mut(&window).expect("window is closed").stale = true;
        self.display.place(window, place)
    }

    /// Bring the positions of widgets up to date.
    pub fn layout(&mut self, window: u32) {
        if let Some(w) = self.windows.get_mut(&window) {
            w.ui.layout(w.size.0 as f32, w.size.1 as f32);
        }
    }

    // Settings.

    pub fn settings_now(&self) -> &Settings {
        &self.settings
    }

    /// Use these settings from now on. Doesn't save them.
    pub fn use_settings(&mut self, settings: &Settings) -> Result<()> {
        for w in self.windows.values_mut() {
            style(&mut w.ui, settings, &self.css);
        }
        if settings.kana != self.kana.is_some() {
            self.finish_typing()?;
            self.kana = settings.kana.then(Kana::default);
        }
        self.settings = settings.clone();
        Ok(())
    }

    // Pictures.

    fn pictures(&mut self) -> Result<&mut Pictures> {
        if self.pictures.is_none() {
            self.pictures = Some(Pictures::new()?);
        }
        Ok(self.pictures.as_mut().unwrap())
    }

    pub fn look_for_pictures(&mut self) -> Result<()> {
        self.pictures()?.find();
        Ok(())
    }

    pub fn get_picture(&mut self, path: &str, width: u32, height: u32) -> Result<()> {
        self.pictures()?.read(path, (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE)));
        Ok(())
    }

    // Events.

    /// Wait until something happens, or for this long.
    pub fn next_news(&mut self, time: Option<Duration>) -> Result<News> {
        let until = time.and_then(|t| Instant::now().checked_add(t));
        loop {
            // Whoever gets the news may change anything, so one at a time.
            if let Some(n) = self.news.pop_front() {
                return Ok(n);
            }
            self.outgoing.go_on();
            if let Some((window, text, until)) = &mut self.pasting {
                if text.go_on() || *until <= Instant::now() {
                    let (window, text) = (*window, String::from_utf8_lossy(&text.take()).into_owned());
                    self.pasting = None;
                    if self.windows.contains_key(&window) {
                        self.send(window, Event::Text(text))?;
                    }
                    continue;
                }
            } else if let Some(input) = self.waiting.pop_front() {
                self.input(input)?;
                continue;
            }
            if let Some(input) = self.display.next_event()? {
                if self.pasting.is_some() {
                    self.waiting.push_back(input);
                } else {
                    self.input(input)?;
                }
                continue;
            }
            if let Some(p) = self.display.next_paste() {
                if p.source == self.copied.0 {
                    self.outgoing.send(p.to, self.copied.1.clone());
                }
                continue;
            }
            if let Some(call) = self.bus.next_call()? {
                return Ok(News::Call(call));
            }
            if let Some(news) = self.pictures.as_ref().and_then(Pictures::next) {
                return Ok(news);
            }
            let now = Instant::now();
            if let Some((code, at)) = self.held.filter(|(_, at)| *at <= now) {
                self.held = Some((code, now.max(at) + REPEAT_EVERY));
                self.stroke(code, true)?;
                continue;
            }
            if until.is_some_and(|u| u <= now) {
                return Ok(News::Time);
            }
            self.draw()?;
            let next = self.held.map(|(_, at)| at).into_iter().chain(until);
            let next = next.chain(self.pasting.as_ref().map(|p| p.2)).min();
            let more = self.outgoing.waits().chain(self.pasting.as_ref().map(|p| p.1.wait()));
            let more = more.chain(self.pictures.as_ref().map(Pictures::wait)).collect();
            self.display.wait_with(&self.bus, more, next.map(|at| at.saturating_duration_since(now)))?;
        }
    }

    fn draw(&mut self) -> Result<()> {
        for (id, w) in &mut self.windows {
            w.ui.layout(w.size.0 as f32, w.size.1 as f32);
            let length = (w.size.0 * w.size.1) as usize;
            if w.ui.needs_paint() || w.pixels.len() != length {
                w.pixels.resize(length, 0);
                w.ui.paint(&mut w.pixels, w.size.0 as usize, 1.0);
                w.stale = true;
            }
            for p in w.ui.take_css_problems() {
                eprintln!("style sheet: {p}");
            }
            if w.stale {
                let (least, _) = w.ui.wanted_size();
                self.display.record_mut(*id)?.least = (least.0 as u32, least.1 as u32);
                w.stale = !self.display.draw(*id, &w.pixels)?;
            }
        }
        Ok(())
    }

    fn input(&mut self, input: Input) -> Result<()> {
        let window = match input {
            Input::PointerMove { window, .. }
            | Input::PointerLeave { window }
            | Input::Button { window, .. }
            | Input::Scroll { window, .. }
            | Input::Key { window, .. }
            | Input::Held { window, .. }
            | Input::Focus { window, .. }
            | Input::Configure { window, .. }
            | Input::Close { window } => window,
            Input::Offer { kind: Kind::Copied, offer, .. } => {
                let formats = self.display.formats(Kind::Copied, offer).unwrap_or_default();
                self.offered = TEXT.into_iter().find(|t| formats.iter().any(|f| f == t)).map(|t| (offer, t));
                return Ok(());
            }
            Input::Cancelled { source, .. } => {
                if source == self.copied.0 {
                    self.copied.1 = Rc::default();
                }
                return Ok(());
            }
            // Nothing can be dropped here yet.
            Input::Offer { .. }
            | Input::DragMove { .. }
            | Input::DragLeave { .. }
            | Input::Drop { .. }
            | Input::Accepted { .. }
            | Input::Dropped { .. }
            | Input::Dragging { .. }
            | Input::Finished { .. } => return Ok(()),
            Input::Locks { on } => {
                self.locks = on;
                self.keyboard.set_locks(on);
                return Ok(());
            }
            Input::Presented { .. } | Input::Moved { .. } | Input::Removed { .. } => return Ok(()),
            other => {
                self.news.push_back(News::System(other));
                return Ok(());
            }
        };
        // Late events about a window we closed. Keys must still go up.
        if !self.windows.contains_key(&window) {
            return Ok(());
        }
        match input {
            Input::PointerMove { x, y, .. } => {
                self.send(window, Event::PointerMove { x: x as f32, y: y as f32 })?;
                let shape = if self.ui(window).points_at_text() { Shape::Text } else { Shape::Arrow };
                if std::mem::replace(&mut self.shape, shape) != shape {
                    self.display.pointer(shape)?;
                }
            }
            Input::PointerLeave { .. } => {
                self.shape = Shape::Arrow;
                self.send(window, Event::PointerLeave)?;
            }
            Input::Button { button, pressed, x, y, .. } => {
                if pressed {
                    self.finish_typing()?;
                    self.news.push_back(News::Press(window));
                }
                // To the middle of the pixel.
                self.send(window, Event::Button { button, pressed, x: x as f32 + 0.5, y: y as f32 + 0.5 })?;
            }
            Input::Scroll { y, .. } => {
                self.send(window, Event::Scroll { y: y as f32 / 120.0 * NOTCH })?;
            }
            Input::Key { code, pressed: true, .. } => {
                // A modifier affects the keys after it, not itself.
                self.stroke(code, false)?;
                self.keyboard.update(code, true);
                self.held = self.keyboard.repeats(code).then(|| (code, Instant::now() + REPEAT_DELAY));
            }
            Input::Key { code, pressed: false, .. } => {
                self.keyboard.update(code, false);
                self.held.take_if(|h| h.0 == code);
            }
            Input::Held { code, .. } => self.keyboard.update(code, true),
            Input::Focus { focused, .. } => {
                self.held = None;
                self.finish_typing()?;
                self.keyboard.reset();
                self.keyboard.set_locks(self.locks);
                self.focus = focused.then_some(window);
                self.send(window, Event::WindowFocus(focused))?;
                self.news.push_back(News::Focus(window, focused));
            }
            Input::Configure { width, height, state, .. } => {
                let w = self.windows.get_mut(&window).unwrap();
                let (least, _) = w.ui.wanted_size();
                let side = |asked: u32, first: u32, least: f32| match asked {
                    0 => first,
                    a => a.max(least as u32),
                };
                let size = (side(width, w.first_size.0, least.0), side(height, w.first_size.1, least.1));
                w.ui.set_class(w.ui.root(), "maximized", state & MAXIMIZED != 0);
                // It waits for an answer even if nothing changed.
                w.stale = true;
                self.resize(window, size.0, size.1)?;
            }
            Input::Close { .. } => self.news.push_back(News::Close(window)),
            _ => {}
        }
        Ok(())
    }

    /// Pass an event to the engine and do what only we can.
    fn send(&mut self, window: u32, event: Event) -> Result<bool> {
        // Events are about what the last one led to, even if it wasn't drawn.
        self.layout(window);
        let ui = self.ui(window);
        let used = ui.event(event);
        for a in ui.take_actions() {
            match a {
                Action::Copy(text) => {
                    self.copied = (self.copied.0.wrapping_add(1).max(1), Rc::new(text.into_bytes()));
                    self.display.offer(Kind::Copied, self.copied.0, &TEXT.map(String::from))?;
                }
                Action::Paste => {
                    if let Some((offer, format)) = self.offered {
                        let (text, to) = Incoming::new(MAX_PASTE)?;
                        self.display.paste(offer, format, &to)?;
                        self.pasting = Some((window, text, Instant::now() + PASTE_TIME));
                    }
                }
                Action::MoveWindow => self.display.start_move(window)?,
                a => self.news.push_back(News::Action(window, a)),
            }
        }
        Ok(used)
    }

    fn stroke(&mut self, code: u32, repeat: bool) -> Result<()> {
        let s = self.keyboard.stroke(code);
        let Some(window) = self.focus else { return Ok(()) };
        if s.key == Some(Key::Space) && s.modifiers.ctrl {
            self.finish_typing()?;
            self.kana = if self.kana.is_some() { None } else { Some(Kana::default()) };
            return Ok(());
        }
        if s.text.is_empty() && s.key.is_none() {
            return Ok(());
        }
        let shortcut = s.modifiers.ctrl || s.modifiers.alt;
        if self.ui(window).text_input().is_some() {
            if let Some(e) = self.kana.as_mut().filter(|_| !shortcut).and_then(|k| k.key(s.key, &s.text)) {
                self.send(window, e)?;
                return Ok(());
            }
            // Anything else ends the word first.
            self.finish_typing()?;
        }
        if let Some(key) = s.key {
            if self.send(window, Event::Key { key, modifiers: s.modifiers, repeat })? {
                return Ok(());
            }
        }
        let typed = !s.text.is_empty() && self.send(window, Event::Text(s.text.clone()))?;
        if !typed && !s.text.is_empty() {
            self.news.push_back(News::Typed(window, s.text));
        }
        if let Some(key) = s.key.filter(|_| !typed && !shortcut) {
            self.news.push_back(News::Key(window, key));
        }
        Ok(())
    }

    /// Have the input method hand over what it has.
    fn finish_typing(&mut self) -> Result<()> {
        if let (Some(e), Some(window)) = (self.kana.as_mut().and_then(Kana::finish), self.focus) {
            self.send(window, e)?;
        }
        Ok(())
    }
}

fn style(ui: &mut Ui, settings: &Settings, own: &str) {
    for p in ui.set_css(Origin::App, &format!("{}{own}", css(settings))) {
        eprintln!("style sheet: {p}");
    }
    for p in ui.set_css(Origin::Theme, &theme_css(settings)) {
        eprintln!("theme.css: {p}");
    }
}
