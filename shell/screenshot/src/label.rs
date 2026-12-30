// SPDX-License-Identifier: MIT
//! Text and buttons as pictures, drawn by Knight.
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
