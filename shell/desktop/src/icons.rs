// SPDX-License-Identifier: MIT
//! Pictures of apps, and of anything else in a PNG file.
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

/// Icons that were read before, by path.
#[derive(Default)]
pub struct Icons(BTreeMap<String, Option<Image>>);

impl Icons {
    /// A widget with the icon, or else the first letter of the name on a color.
    /// The size is 20, 32 or 48.
    pub fn widget(&mut self, ui: &mut Ui, name: &str, path: &str, size: u32) -> Id {
        if !path.is_empty() {
            if let Some(image) = self.0.entry(path.into()).or_insert_with(|| read_png(path)) {
                let icon = ui.image(image.clone(), size as f32, size as f32);
                ui.set_align(icon, Align::Center, Align::Center);
                return icon;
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
