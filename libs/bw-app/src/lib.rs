// SPDX-License-Identifier: MIT
//! Apps with a libknight window: connects the engine to the compositor, the
//! keyboard, input methods and the user's settings.
//!
//! | Variable | Meaning |
//! |---|---|
//! | `KNIGHT_FONTS` | Use only the fonts in this folder, so that tests look the same everywhere |
//! | `XKB_DEFAULT_LAYOUT` and so on | Keyboard layout |
mod kana;
mod keyboard;
pub mod settings;

use bw_native::{Display, Event as Input, MAXIMIZED};
use bwbus::Bus;
use kana::Kana;
use keyboard::Keyboard;
pub use knight::{Action, Align, Id, Press, Ui};
use knight::{Event, Fonts, Key, Origin};
pub use settings::Settings;
use std::collections::VecDeque;
use std::io::{Error, Result};
use std::path::Path;
use std::time::{Duration, Instant};

const REPEAT_DELAY: Duration = Duration::from_millis(500);
const REPEAT_EVERY: Duration = Duration::from_millis(33);
/// How far one notch of the wheel goes, in pixels.
const NOTCH: f32 = 48.0;
/// Largest window side, as the compositor has it.
const MAX_SIDE: u32 = 16384;

pub struct App {
    pub ui: Ui,
    bus: Bus,
    display: Display,
    window: Option<u32>,
    title: String,
    /// The app's own style sheet.
    css: String,
    settings: Settings,
    keyboard: Keyboard,
    /// The input method, if it is on.
    kana: Option<Kana>,
    clipboard: String,
    size: (u32, u32),
    /// Before it was maximized or resized.
    first_size: (u32, u32),
    pixels: Vec<u32>,
    /// The key being held, and when it repeats next.
    held: Option<(u32, Instant)>,
    stale: bool,
    actions: VecDeque<Action>,
}

impl App {
    /// Connect to the session. The window opens on the first call to
    /// [`App::next_action`], so fill it before that.
    pub fn new(title: &str, css: &str, width: u32, height: u32) -> Result<App> {
        let mut bus = Bus::connect()?;
        let display = Display::open(&mut bus)?;
        let fonts = match std::env::var_os("KNIGHT_FONTS") {
            Some(folder) => Fonts::in_folder(Path::new(&folder)),
            None => Fonts::installed(),
        }
        .ok_or_else(|| Error::other("no fonts found"))?;
        let mut ui = Ui::new(fonts, title);
        for p in ui.set_css(Origin::Theme, &settings::theme()) {
            eprintln!("theme.css: {p}");
        }
        let mut app = App {
            ui,
            bus,
            display,
            window: None,
            title: title.into(),
            css: css.into(),
            settings: Settings::default(),
            keyboard: Keyboard::new()?,
            kana: None,
            clipboard: String::new(),
            size: (width, height),
            first_size: (width, height),
            pixels: vec![],
            held: None,
            stale: true,
            actions: VecDeque::new(),
        };
        app.apply(Settings::load());
        Ok(app)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Use these settings in this window. Doesn't save them.
    pub fn apply(&mut self, settings: Settings) {
        for p in self.ui.set_css(Origin::App, &format!("{}{}", settings.css(), self.css)) {
            eprintln!("{}: style sheet: {p}", self.title);
        }
        if settings.kana != self.kana.is_some() {
            self.finish_typing();
            self.kana = settings.kana.then(Kana::default);
        }
        self.settings = settings;
    }

    /// Wait until the user does something. None if they closed the window.
    pub fn next_action(&mut self) -> Result<Option<Action>> {
        let window = match self.window {
            Some(w) => w,
            None => self.open()?,
        };
        loop {
            // The last action may have changed anything.
            if let Some(a) = self.actions.pop_front() {
                return Ok(Some(a));
            }
            while let Some(input) = self.display.next_event()? {
                if !self.input(window, input)? {
                    self.display.destroy(window)?;
                    self.window = None;
                    return Ok(None);
                }
                if let Some(a) = self.actions.pop_front() {
                    return Ok(Some(a));
                }
            }
            while let Some(call) = self.bus.next_call()? {
                self.bus.reply(&call, Err("no methods here".into()))?;
            }
            let now = Instant::now();
            if let Some((code, at)) = self.held.filter(|(_, at)| *at <= now) {
                self.held = Some((code, now.max(at) + REPEAT_EVERY));
                self.stroke(code, true)?;
                continue;
            }
            self.draw(window)?;
            self.display.wait_for(&self.bus, self.held.map(|(_, at)| at - now))?;
        }
    }

    fn open(&mut self) -> Result<u32> {
        let window = self.display.create(&self.title, self.size.0, self.size.1)?;
        self.display.set_transparent(window)?;
        self.window = Some(window);
        self.layout();
        self.bus.ready()?;
        Ok(window)
    }

    fn layout(&mut self) {
        self.ui.layout(self.size.0 as f32, self.size.1 as f32);
    }

    fn draw(&mut self, window: u32) -> Result<()> {
        self.layout();
        self.stale |= self.ui.needs_paint();
        if !self.stale {
            return Ok(());
        }
        if self.ui.needs_paint() || self.pixels.len() != (self.size.0 * self.size.1) as usize {
            self.pixels.resize((self.size.0 * self.size.1) as usize, 0);
            self.ui.paint(&mut self.pixels, self.size.0 as usize, 1.0);
        }
        for p in self.ui.take_css_problems() {
            eprintln!("{}: style sheet: {p}", self.title);
        }
        self.stale = !self.display.draw(window, &self.pixels)?;
        Ok(())
    }

    /// Returns false if the window should close.
    fn input(&mut self, window: u32, input: Input) -> Result<bool> {
        match input {
            Input::PointerMove { x, y, .. } => {
                self.send(Event::PointerMove { x: x as f32, y: y as f32 })?;
            }
            Input::PointerLeave { .. } => {
                self.send(Event::PointerLeave)?;
            }
            Input::Button { button, pressed, x, y, .. } => {
                if pressed {
                    self.finish_typing();
                }
                // To the middle of the pixel.
                self.send(Event::Button { button, pressed, x: x as f32 + 0.5, y: y as f32 + 0.5 })?;
            }
            Input::Scroll { y, .. } => {
                self.send(Event::Scroll { y: y as f32 / 120.0 * NOTCH })?;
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
                self.keyboard.reset();
                self.finish_typing();
                self.send(Event::WindowFocus(focused))?;
            }
            Input::Configure { width, height, state, .. } => {
                let (least, _) = self.ui.wanted_size();
                let side = |asked: u32, first: u32, least: f32| match asked {
                    0 => first,
                    a => a.max(least as u32).min(MAX_SIDE),
                };
                let size = (side(width, self.first_size.0, least.0), side(height, self.first_size.1, least.1));
                self.ui.set_class(self.ui.root(), "maximized", state & MAXIMIZED != 0);
                self.size = size;
                self.display.resize(window, size.0, size.1)?;
                // It waits for an answer even if nothing changed.
                self.stale = true;
            }
            Input::Close { .. } => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    /// Pass an event to the engine and do what only we can.
    fn send(&mut self, event: Event) -> Result<bool> {
        // Events are about what the last one led to, even if it wasn't drawn.
        self.layout();
        let used = self.ui.event(event);
        for a in self.ui.take_actions() {
            match a {
                Action::Copy(text) => self.clipboard = text,
                Action::Paste => {
                    let text = self.clipboard.clone();
                    self.send(Event::Text(text))?;
                }
                Action::MoveWindow => self.window.map_or(Ok(()), |w| self.display.start_move(w))?,
                a => self.actions.push_back(a),
            }
        }
        Ok(used)
    }

    fn stroke(&mut self, code: u32, repeat: bool) -> Result<()> {
        let s = self.keyboard.stroke(code);
        if s.key == Some(Key::Space) && s.modifiers.ctrl {
            self.finish_typing();
            self.kana = if self.kana.is_some() { None } else { Some(Kana::default()) };
            return Ok(());
        }
        if s.text.is_empty() && s.key.is_none() {
            return Ok(());
        }
        let shortcut = s.modifiers.ctrl || s.modifiers.alt;
        if self.ui.text_input().is_some() {
            if let Some(e) = self.kana.as_mut().filter(|_| !shortcut).and_then(|k| k.key(s.key, &s.text)) {
                self.send(e)?;
                return Ok(());
            }
            // Anything else ends the word first.
            self.finish_typing();
        }
        if let Some(key) = s.key {
            if self.send(Event::Key { key, modifiers: s.modifiers, repeat })? {
                return Ok(());
            }
        }
        if !s.text.is_empty() {
            self.send(Event::Text(s.text))?;
        }
        Ok(())
    }

    /// Have the input method hand over what it has.
    fn finish_typing(&mut self) {
        if let Some(e) = self.kana.as_mut().and_then(Kana::finish) {
            // Text never fails or asks for anything.
            let _ = self.send(e);
        }
    }
}
