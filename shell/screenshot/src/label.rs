// SPDX-License-Identifier: MIT
//! Text and buttons as pictures, drawn by Knight.
use crate::history::State;
use crate::view::Picture;
use bw_app::symbols::Symbol;
use knight::{Align, Fonts, Origin, Ui};
use std::collections::BTreeMap;

/// How wide and high buttons are.
pub const BUTTON: i32 = 36;

pub struct Labels {
    pub fonts: Fonts,
    /// Those drawn already, by text and color.
    drawn: BTreeMap<(String, u32), Picture>,
}

impl Labels {
    pub fn new() -> Labels {
        Labels { fonts: Fonts::installed(), drawn: BTreeMap::new() }
    }

    /// A round one, [`BUTTON`] wide and high.
    pub fn button(&mut self, symbol: Symbol, color: u32) -> &Picture {
        let css = format!(
            "window {{ background: #{:06x}; border-radius: {}px }}\n.symbol {{ image-color: #ffffff }}",
            color & 0xff_ffff,
            BUTTON / 2
        );
        let side = BUTTON as f32;
        self.picture(&format!("{symbol:?}"), color, &css, Some((side, side)), |ui| {
            let symbol = symbol.show(ui, 20.0);
            ui.set_expand(symbol, true, true);
            ui.add(ui.root(), symbol);
        })
    }

    /// What a button is for.
    pub fn name(&mut self, text: &str) -> &Picture {
        self.lines(text, 1, "window { background: rgba(0, 0, 0, 0.8); padding: 4px 10px; border-radius: 8px }")
    }

    /// Lines of text that go down instead of to the right
    pub fn turned(&mut self, text: &str) -> &Picture {
        let key = (text.to_string(), 6);
        if !self.drawn.contains_key(&key) {
            // It is in a column that is as wide as a button.
            let edge = if text.contains('\n') { 1 } else { 5 };
            let css =
                format!("window {{ background: rgba(0, 0, 0, 0.65); padding: {edge}px 12px; border-radius: 10px }}");
            let turned = self.lines(text, 7, &css).turned();
            self.drawn.insert(key.clone(), turned);
        }
        &self.drawn[&key]
    }

    /// A size, on something else.
    pub fn number(&mut self, number: u32) -> &Picture {
        self.lines(&number.to_string(), 3, "window { background: rgba(0, 0, 0, 0); padding: 0px; font-size: 13px }")
    }

    /// What is under the list of steps.
    pub fn back(&mut self, w: i32, h: i32) -> &Picture {
        let css = "window { background: rgba(42, 39, 54, 0.96); border-radius: 12px }";
        self.picture(&format!("{w} {h}"), 2, css, Some((w as f32, h as f32)), |_| {})
    }

    /// A step.
    pub fn row(&mut self, symbol: Symbol, text: &str, state: State, accent: u32, (w, h): (i32, i32)) -> &Picture {
        let color = match state {
            State::Now => format!("background: #{:06x}", accent & 0xff_ffff),
            State::Past => "background: rgba(0, 0, 0, 0)".into(),
            State::Undone => "background: rgba(0, 0, 0, 0); opacity: 0.4".into(),
        };
        let css =
            format!("window {{ {color}; border-radius: 7px; padding: 0px 8px }}\n.symbol {{ image-color: #ffffff }}");
        let key = format!("{symbol:?} {state:?} {w} {text}");
        self.picture(&key, accent, &css, Some((w as f32, h as f32)), |ui| {
            let row = ui.row(8.0);
            let symbol = symbol.show(ui, 16.0);
            ui.set_align(symbol, Align::Start, Align::Center);
            ui.add(row, symbol);
            ui.set_expand(row, true, true);
            let text = ui.text(text);
            ui.set_align(text, Align::Start, Align::Center);
            ui.add(row, text);
            ui.add(ui.root(), row);
        })
    }

    /// A window in a list, with room for its picture
    pub fn window(&mut self, text: &str, shows: bool, hovered: bool, (w, h): (i32, i32)) -> &Picture {
        let color = if hovered { "rgba(255, 255, 255, 0.1)" } else { "rgba(0, 0, 0, 0)" };
        let faint = if shows { "" } else { "text { opacity: 0.45 }" };
        let css = format!("window {{ background: {color}; border-radius: 7px; padding: 0px 8px 0px 74px }}\n{faint}");
        let key = format!("window {shows} {hovered} {w} {text}");
        self.picture(&key, 5, &css, Some((w as f32, h as f32)), |ui| {
            let text = ui.text(text);
            ui.set_expand(text, true, true);
            ui.set_align(text, Align::Start, Align::Center);
            ui.add(ui.root(), text);
        })
    }

    /// Something to click in a list. Without a color, only the symbol shows.
    pub fn switch(&mut self, symbol: Symbol, color: Option<u32>, side: i32) -> &Picture {
        let back = color.map_or("rgba(0, 0, 0, 0)".into(), |c| format!("#{:06x}", c & 0xff_ffff));
        let css = format!("window {{ background: {back}; border-radius: 7px }}\n.symbol {{ image-color: #ffffff }}");
        self.picture(&format!("switch {symbol:?}"), color.unwrap_or(0), &css, Some((side as f32, side as f32)), |ui| {
            let symbol = symbol.show(ui, 18.0);
            ui.set_expand(symbol, true, true);
            ui.add(ui.root(), symbol);
        })
    }

    /// The same on something else.
    pub fn plain(&mut self, text: &str) -> &Picture {
        self.lines(text, 4, "window { background: rgba(0, 0, 0, 0); padding: 0px }")
    }

    /// A button with text.
    pub fn wide(&mut self, text: &str, color: u32, (w, h): (i32, i32)) -> &Picture {
        let css = format!("window {{ background: #{:06x}; border-radius: {}px }}", color & 0xff_ffff, h / 2);
        // Symbols can have the same name.
        self.picture(&format!("button {text}"), color, &css, Some((w as f32, h as f32)), |ui| {
            let text = ui.text(text);
            ui.set_expand(text, true, true);
            ui.set_align(text, Align::Center, Align::Center);
            ui.add(ui.root(), text);
        })
    }

    /// Lines of text in the middle of each other.
    pub fn hint(&mut self, text: &str) -> &Picture {
        self.lines(text, 0, "window { background: rgba(0, 0, 0, 0.65); padding: 14px 24px; border-radius: 10px }")
    }

    fn lines(&mut self, text: &str, key: u32, css: &str) -> &Picture {
        self.picture(text, key, css, None, |ui| {
            for line in text.lines() {
                let line = ui.text(line);
                ui.set_align(line, Align::Center, Align::Center);
                ui.add(ui.root(), line);
            }
        })
    }

    fn picture(
        &mut self,
        key: &str,
        color: u32,
        css: &str,
        size: Option<(f32, f32)>,
        fill: impl FnOnce(&mut Ui),
    ) -> &Picture {
        let fonts = &self.fonts;
        self.drawn.entry((key.to_string(), color)).or_insert_with(|| {
            let mut ui = Ui::new(fonts.clone(), "");
            let css = format!("{css}\nwindow {{ color: #ffffff; border: none }}");
            for problem in ui.set_css(Origin::App, &css) {
                eprintln!("bw-screenshot: {problem}");
            }
            fill(&mut ui);
            ui.layout(1024.0, 768.0);
            let (_, wanted) = ui.wanted_size();
            let (w, h) = size.unwrap_or(wanted);
            let (w, h) = (w.ceil().max(1.0), h.ceil().max(1.0));
            ui.layout(w, h);
            let mut picture = Picture::empty(w as i32, h as i32);
            ui.paint(&mut picture.pixels, w as usize, 1.0);
            picture
        })
    }
}
