// SPDX-License-Identifier: MIT
//! Text as pictures, drawn by Knight.
use crate::view::Picture;
use knight::{Fonts, Origin, Ui};
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::path::Path;

pub struct Labels {
    fonts: Fonts,
    /// Those drawn already, by text and color.
    drawn: BTreeMap<(String, u32), Picture>,
}

impl Labels {
    pub fn new() -> Result<Labels> {
        let fonts = match std::env::var_os("KNIGHT_FONTS") {
            Some(folder) => Fonts::in_folder(Path::new(&folder)),
            None => Fonts::installed(),
        };
        Ok(Labels { fonts: fonts.ok_or_else(|| Error::other("no fonts found"))?, drawn: BTreeMap::new() })
    }

    pub fn button(&mut self, text: &str, color: u32) -> &Picture {
        let css = format!("window {{ background: #{:06x}; padding: 6px 16px }}", color & 0xff_ffff);
        self.picture(text, color, &[text], &css)
    }

    /// Lines of text in the middle of each other.
    pub fn hint(&mut self, text: &str) -> &Picture {
        let lines: Vec<&str> = text.lines().collect();
        self.picture(text, 0, &lines, "window { background: rgba(0, 0, 0, 0.65); padding: 14px 24px }")
    }

    fn picture(&mut self, key: &str, color: u32, lines: &[&str], css: &str) -> &Picture {
        let fonts = &self.fonts;
        self.drawn.entry((key.to_string(), color)).or_insert_with(|| {
            let mut ui = Ui::new(fonts.clone(), "");
            let css = format!("{css}\nwindow {{ color: #ffffff; border: none; border-radius: 10px }}");
            for problem in ui.set_css(Origin::App, &css) {
                eprintln!("bw-screenshot: {problem}");
            }
            for line in lines {
                let line = ui.text(line);
                ui.set_align(line, knight::Align::Center, knight::Align::Center);
                ui.add(ui.root(), line);
            }
            ui.layout(1024.0, 768.0);
            let (_, (w, h)) = ui.wanted_size();
            let (w, h) = (w.ceil().max(1.0), h.ceil().max(1.0));
            ui.layout(w, h);
            let mut picture = Picture::empty(w as i32, h as i32);
            ui.paint(&mut picture.pixels, w as usize, 1.0);
            picture
        })
    }
}
