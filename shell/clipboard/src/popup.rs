// SPDX-License-Identifier: MIT
//! The list at the pointer: Knight's widgets in a window of ours.
use crate::history::Entry;
use bw_app::keyboard::Keyboard;
use bw_app::{Key, Level, Settings, Shell};
use bw_native::{Display, Event};
use knight::{Action, Align, Event as Input, Fonts, Id, Image, Origin, Ui};
use std::io::{Error, Result};
use std::path::Path;

const WIDTH: i32 = 380;
/// It scrolls if the texts need more.
const HEIGHT: i32 = 420;
/// How far a notch of the wheel scrolls.
const NOTCH: f32 = 48.0;
const CSS: &str = "window { padding: 6px }
button.entry { background: transparent }
button.entry:hover, button.entry:focus { background: @control }
.empty { padding: 12px }";

/// What an event led to.
pub enum Then {
    Stay,
    Close,
    /// The one with this place in the history
    Choose(usize),
    /// Take that one out of the history.
    Remove(usize),
}

pub struct Popup {
    pub window: u32,
    /// Where it was asked to be.
    pub place: (i32, i32),
    ui: Ui,
    entries: Vec<Id>,
    size: (i32, i32),
    keyboard: Keyboard,
    /// The window shows something else than it should.
    stale: bool,
}

/// The list, and its entries, which may be too many to show at once.
fn widgets(fonts: Fonts, history: &[Entry], scrolls: bool) -> (Ui, Vec<Id>) {
    let mut ui = Ui::new(fonts, "Clipboard");
    let settings = Settings::load();
    let own = ui.set_css(Origin::App, &format!("{}{CSS}", settings.css()));
    for problem in own.into_iter().chain(ui.set_css(Origin::Theme, &settings.theme_css())) {
        eprintln!("bw-clipboard: {problem}");
    }
    let list = ui.column(2.0);
    let entries: Vec<Id> = history
        .iter()
        .map(|e| {
            let entry = ui.button("");
            ui.set_class(entry, "entry", true);
            // A button's own text would be in the middle.
            ui.clear(entry);
            let shown = match &e.picture {
                Some(p) => {
                    let image = Image::new(p.width as usize, p.height as usize, p.pixels.clone());
                    ui.image(image.expect("it has as many pixels"), p.width as f32, p.height as f32)
                }
                None => ui.text(&e.preview()),
            };
            ui.set_align(shown, Align::Start, Align::Center);
            ui.set_expand(shown, true, false);
            ui.add(entry, shown);
            ui.add(list, entry);
            entry
        })
        .collect();
    if entries.is_empty() {
        let empty = ui.text("Nothing was copied yet");
        ui.set_class(empty, "empty", true);
        ui.set_align(empty, Align::Center, Align::Center);
        ui.add(list, empty);
    }
    if scrolls {
        let scroll = ui.scroll();
        ui.set_expand(scroll, true, true);
        ui.add(scroll, list);
        ui.add(ui.root(), scroll);
    } else {
        ui.add(ui.root(), list);
    }
    (ui, entries)
}

impl Popup {
    /// With its corner at the pointer, or as close as the monitor lets it be.
    pub fn open(
        display: &mut Display,
        history: &[Entry],
        (x, y): (i32, i32),
        (mx, my, mw, mh): (i32, i32, i32, i32),
        marked: usize,
    ) -> Result<Popup> {
        let fonts = match std::env::var_os("KNIGHT_FONTS") {
            Some(folder) => Fonts::in_folder(Path::new(&folder)),
            None => Fonts::installed(),
        };
        let fonts = fonts.ok_or_else(|| Error::other("no fonts found"))?;
        // As high as the texts, up to a point.
        let (mut ui, mut entries) = widgets(fonts.clone(), history, false);
        ui.layout(WIDTH as f32, HEIGHT as f32);
        let needed = ui.wanted_size().1 .1.ceil() as i32;
        if needed > HEIGHT {
            (ui, entries) = widgets(fonts, history, true);
        }
        let size = (WIDTH.min(mw), needed.clamp(1, HEIGHT.min(mh)));
        ui.layout(size.0 as f32, size.1 as f32);
        // Enter takes the marked one, which is the newest at first.
        if let Some(entry) = entries.get(marked.min(entries.len().saturating_sub(1))).copied() {
            ui.focus(Some(entry));
            ui.reveal(entry);
        }
        let place = (x, y);

        let window = display.create("Clipboard", size.0 as u32, size.1 as u32)?;
        display.set_transparent(window)?;
        let (x, y) = (x.clamp(mx, (mx + mw - size.0).max(mx)), y.clamp(my, (my + mh - size.1).max(my)));
        display.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
        Ok(Popup { window, place, ui, entries, size, keyboard: Keyboard::new()?, stale: true })
    }

    pub fn event(&mut self, event: Event) -> Then {
        let ours = self.window;
        let input = match event {
            Event::PointerMove { window, x, y } if window == ours => Input::PointerMove { x: x as f32, y: y as f32 },
            Event::PointerLeave { window } if window == ours => Input::PointerLeave,
            Event::Button { window, button, pressed, x, y } if window == ours => {
                Input::Button { button, pressed, x: x as f32 + 0.5, y: y as f32 + 0.5 }
            }
            Event::Scroll { window, y, .. } if window == ours => Input::Scroll { y: y as f32 / 120.0 * NOTCH },
            Event::Key { window, code, pressed } => {
                if !pressed {
                    self.keyboard.update(code, false);
                    return Then::Stay;
                }
                let stroke = self.keyboard.stroke(code);
                self.keyboard.update(code, true);
                match stroke.key {
                    _ if window != ours => return Then::Stay,
                    Some(Key::Escape) => return Then::Close,
                    Some(Key::Delete) => return self.marked().map_or(Then::Stay, Then::Remove),
                    Some(key @ (Key::Up | Key::Down)) => {
                        self.step(key == Key::Down);
                        return Then::Stay;
                    }
                    Some(key) => Input::Key { key, modifiers: stroke.modifiers, repeat: false },
                    None => return Then::Stay,
                }
            }
            Event::Held { code, .. } => {
                self.keyboard.update(code, true);
                return Then::Stay;
            }
            // The user went elsewhere.
            Event::Focus { window, focused: false } if window == ours => return Then::Close,
            Event::Close { window } if window == ours => return Then::Close,
            _ => return Then::Stay,
        };
        self.ui.layout(self.size.0 as f32, self.size.1 as f32);
        self.ui.event(input);
        for action in self.ui.take_actions() {
            if let Action::Clicked(id) = action {
                if let Some(at) = self.entries.iter().position(|e| *e == id) {
                    return Then::Choose(at);
                }
            }
        }
        Then::Stay
    }

    fn marked(&self) -> Option<usize> {
        self.ui.focused().and_then(|f| self.entries.iter().position(|e| *e == f))
    }

    /// To the text above or below.
    fn step(&mut self, down: bool) {
        let at = self.marked();
        let last = self.entries.len().saturating_sub(1);
        let next = match (at, down) {
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
            (None, _) => 0,
        };
        if let Some(entry) = self.entries.get(next).copied() {
            self.ui.focus(Some(entry));
            self.ui.reveal(entry);
        }
    }

    pub fn draw(&mut self, display: &mut Display) -> Result<()> {
        self.ui.layout(self.size.0 as f32, self.size.1 as f32);
        if self.ui.needs_paint() || self.stale {
            let mut pixels = vec![0; (self.size.0 * self.size.1) as usize];
            self.ui.paint(&mut pixels, self.size.0 as usize, 1.0);
            self.stale = !display.draw(self.window, &pixels)?;
        }
        Ok(())
    }
}
