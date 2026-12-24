// SPDX-License-Identifier: MIT
//! Programs with libknight windows: connects the engine to the compositor, the
//! keyboard, input methods and the user's settings.
//!
//! [`App`] is for programs with one window. [`Session`] can have any number, and
//! is what the shell uses.
//!
//! | Variable | Meaning |
//! |---|---|
//! | `KNIGHT_FONTS` | Use only the fonts in this folder, so that tests look the same everywhere |
//! | `XKB_DEFAULT_LAYOUT` and so on | Keyboard layout |
mod kana;
pub mod keyboard;
pub mod panels;
pub mod settings;
pub mod themes;
pub mod titlebar;

use bw_native::{Display, Event as Input, Incoming, Kind, Outgoing, Shape, MAXIMIZED};
pub use bw_native::{Event as SystemEvent, Level, Shell};
use bwbus::Bus;
pub use bwbus::{map, Call, Value};
use kana::Kana;
use keyboard::Keyboard;
pub use knight::{Action, Align, Id, Image, Key, Press, Ui};
use knight::{Event, Fonts, Origin};
pub use settings::Settings;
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

/// What a program may want to react to. The number is the window's.
pub enum News {
    Action(u32, Action),
    /// A key that no widget had a use for.
    Key(u32, Key),
    /// A mouse button went down somewhere in the window.
    Press(u32),
    Focus(u32, bool),
    /// The user wants it closed.
    Close(u32),
    /// Something that isn't about one of our windows.
    System(SystemEvent),
    /// Another program calls. Answer with [`Session::reply`].
    Call(Call),
    /// The time given to [`Session::next`] has come.
    Time,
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
        let settings = Settings::load();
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
            copied: (0, Rc::default()),
            outgoing: Outgoing::default(),
            offered: None,
            pasting: None,
            waiting: VecDeque::new(),
            shape: Shape::Arrow,
            held: None,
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
    pub fn call(&mut self, to: &str, member: &str, body: Value) -> Result<(Value, Vec<bwos::Handle>)> {
        self.bus.call(to, member, body, &[])
    }

    pub fn reply(&self, call: &Call, result: std::result::Result<Value, String>) -> Result<()> {
        self.bus.reply(call, result.map(|v| (v, vec![])))
    }

    // Windows.

    /// Create a window. It appears once [`Session::next`] waits.
    pub fn open(&mut self, title: &str, width: u32, height: u32) -> Result<u32> {
        let mut ui = Ui::new(self.fonts.clone(), title);
        style(&mut ui, &self.settings, &self.css);
        let id = self.display.create(title, width, height)?;
        self.display.set_transparent(id)?;
        let size = (width, height);
        self.windows.insert(id, Window { ui, size, first_size: size, pixels: vec![], stale: true });
        Ok(id)
    }

    /// Does nothing if it is closed already.
    pub fn close(&mut self, window: u32) -> Result<()> {
        if self.windows.remove(&window).is_some() {
            if self.focus == Some(window) {
                self.focus = None;
                self.held = None;
            }
            self.news.retain(|n| {
                !matches!(n, News::Action(w, _) | News::Key(w, _) | News::Press(w) | News::Focus(w, _) | News::Close(w) if *w == window)
            });
            self.display.destroy(window)?;
        }
        Ok(())
    }

    /// Panics if the window is closed.
    pub fn ui(&mut self, window: u32) -> &mut Ui {
        &mut self.windows.get_mut(&window).expect("window is closed").ui
    }

    pub fn size(&self, window: u32) -> (u32, u32) {
        self.windows[&window].size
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

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Use these settings from now on. Doesn't save them.
    pub fn apply(&mut self, settings: Settings) -> Result<()> {
        for w in self.windows.values_mut() {
            style(&mut w.ui, &settings, &self.css);
        }
        if settings.kana != self.kana.is_some() {
            self.finish_typing()?;
            self.kana = settings.kana.then(Kana::default);
        }
        self.settings = settings;
        Ok(())
    }

    // Events.

    /// Wait until something happens, or until this time.
    pub fn next(&mut self, until: Option<Instant>) -> Result<News> {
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
            let more = self.outgoing.waits().chain(self.pasting.as_ref().map(|p| p.1.wait())).collect();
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
        let typed = !s.text.is_empty() && self.send(window, Event::Text(s.text))?;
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

fn style(ui: &mut Ui, settings: &Settings, css: &str) {
    for p in ui.set_css(Origin::App, &format!("{}{css}", settings.css())) {
        eprintln!("style sheet: {p}");
    }
    for p in ui.set_css(Origin::Theme, &settings.theme_css()) {
        eprintln!("theme.css: {p}");
    }
}

/// A program with one window.
pub struct App {
    pub session: Session,
    window: u32,
    ready: bool,
}

impl App {
    /// Connect to the session. The window opens on the first call to
    /// [`App::next_action`], so fill it before that.
    pub fn new(title: &str, css: &str, width: u32, height: u32) -> Result<App> {
        let mut session = Session::new(css)?;
        let window = session.open(title, width, height)?;
        Ok(App { session, window, ready: false })
    }

    pub fn ui(&mut self) -> &mut Ui {
        self.session.ui(self.window)
    }

    /// Scroll so that a widget can be seen.
    pub fn reveal(&mut self, id: Id) {
        self.session.layout(self.window);
        self.ui().reveal(id);
    }

    /// Wait until the user does something. None if they closed the window.
    pub fn next_action(&mut self) -> Result<Option<Action>> {
        if !std::mem::replace(&mut self.ready, true) {
            self.session.ready()?;
        }
        loop {
            match self.session.next(None)? {
                News::Action(_, a) => return Ok(Some(a)),
                News::Close(_) => return Ok(None),
                News::Call(call) => self.session.reply(&call, Err("no methods here".into()))?,
                _ => {}
            }
        }
    }
}
