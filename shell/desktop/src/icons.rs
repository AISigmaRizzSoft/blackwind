// SPDX-License-Identifier: MIT
//! Pictures of apps.
use bw_app::{Align, Id, Image, Ui};
use std::collections::BTreeMap;
use std::io::BufReader;

/// Pictures larger than this in memory are not opened.
const MAX_BYTES: usize = 256 << 20;

pub fn read_png(path: &str) -> Option<Image> {
    let file = BufReader::new(std::fs::File::open(path).ok()?);
    let mut decoder = png::Decoder::new_with_limits(file, png::Limits { bytes: MAX_BYTES });
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut bytes = vec![0; reader.output_buffer_size().filter(|b| *b <= MAX_BYTES)?];
    let info = reader.next_frame(&mut bytes).ok()?;
    let pixel = |r: u8, g: u8, b: u8, a: u8| {
        let c = |v: u8| (v as u32 * a as u32 + 127) / 255;
        (a as u32) << 24 | c(r) << 16 | c(g) << 8 | c(b)
    };
    let bytes = &bytes[..info.buffer_size()];
    let pixels = match info.color_type {
        png::ColorType::Rgba => bytes.as_chunks().0.iter().map(|[r, g, b, a]| pixel(*r, *g, *b, *a)).collect(),
        png::ColorType::GrayscaleAlpha => bytes.as_chunks().0.iter().map(|[v, a]| pixel(*v, *v, *v, *a)).collect(),
        _ => return None,
    };
    Image::new(info.width as usize, info.height as usize, pixels)
}

/// What to show for an app or one of its windows.
#[derive(Clone, Default, PartialEq)]
pub struct Picture {
    /// The window's own, by the compositor's number for it, or 0. It goes first.
    pub own: u32,
    /// The file of the app's icon, if there is one.
    pub path: String,
}

#[derive(Default)]
pub struct Icons {
    /// Those that were read before, by path.
    files: BTreeMap<String, Option<Image>>,
    /// Those of windows, by the compositor's numbers.
    own: BTreeMap<u32, Image>,
}

fn show(ui: &mut Ui, image: &Image, size: u32) -> Id {
    let icon = ui.image(image.clone(), size as f32, size as f32);
    ui.set_align(icon, Align::Center, Align::Center);
    icon
}

impl Icons {
    pub fn knows(&self, own: u32) -> bool {
        self.own.contains_key(&own)
    }

    pub fn learn(&mut self, own: u32, image: Image) {
        self.own.insert(own, image);
    }

    /// Only these windows' icons are still there.
    pub fn keep(&mut self, own: &[u32]) {
        self.own.retain(|n, _| own.contains(n));
    }

    /// The same as [`Icons::widget`] for a window.
    pub fn of_window(&mut self, ui: &mut Ui, name: &str, picture: &Picture, size: u32) -> Id {
        match self.own.get(&picture.own) {
            Some(image) => show(ui, image, size),
            None => self.widget(ui, name, &picture.path, size),
        }
    }

    /// A widget with the icon, or else the first letter of the name on a color.
    /// The size is 20, 32 or 48.
    pub fn widget(&mut self, ui: &mut Ui, name: &str, path: &str, size: u32) -> Id {
        if !path.is_empty() {
            if let Some(image) = self.files.entry(path.into()).or_insert_with(|| read_png(path)) {
                return show(ui, image, size);
            }
        }
        let tile = ui.column(0.0);
        let tint = name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 6;
        for class in ["letter", &format!("size{size}"), &format!("tint{tint}")] {
            ui.set_class(tile, class, true);
        }
        ui.set_align(tile, Align::Center, Align::Center);
        let first = name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?');
        let letter = ui.text(&first.to_uppercase().to_string());
        ui.set_align(letter, Align::Center, Align::Center);
        ui.set_expand(letter, false, true);
        ui.add(tile, letter);
        tile
    }
}
