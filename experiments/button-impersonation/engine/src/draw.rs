// SPDX-License-Identifier: MIT
//! Software drawing into a BGRX buffer.
use fontdue::{Font, FontSettings};
use std::sync::OnceLock;

const SIZE: f32 = 15.0;

fn font() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let path = std::env::var("KNIGHT_FONT")
            .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into());
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("font {path}: {e}"));
        Font::from_bytes(bytes, FontSettings::default()).expect("usable font")
    })
}

/// No shaping, bidirectional text or fallback fonts.
pub fn text_size(s: &str) -> (i32, i32) {
    let w: f32 = s.chars().map(|c| font().metrics(c, SIZE).advance_width).sum();
    let line = font().horizontal_line_metrics(SIZE).unwrap();
    (w.ceil() as i32, line.new_line_size.ceil() as i32)
}

pub struct Canvas {
    w: i32,
    h: i32,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(w: i32, h: i32, color: u32) -> Self {
        Canvas { w, h, data: color.to_le_bytes().repeat((w * h) as usize) }
    }

    fn blend(&mut self, x: i32, y: i32, color: u32, a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = ((y * self.w + x) * 4) as usize;
        for (d, s) in self.data[i..i + 3].iter_mut().zip(color.to_le_bytes()) {
            *d = (*d as f32 + (s as f32 - *d as f32) * a).round() as u8;
        }
    }

    pub fn round_rect(&mut self, [x, y, w, h]: [i32; 4], r: f32, color: u32) {
        for py in 0..h {
            for px in 0..w {
                let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
                let dx = (r - fx).max(fx - (w as f32 - r)).max(0.0);
                let dy = (r - fy).max(fy - (h as f32 - r)).max(0.0);
                let a = (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
                self.blend(x + px, y + py, color, a);
            }
        }
    }

    pub fn text(&mut self, s: &str, x: i32, y: i32, color: u32) {
        let baseline = y + font().horizontal_line_metrics(SIZE).unwrap().ascent.round() as i32;
        let mut pen = x as f32;
        for ch in s.chars() {
            let (m, cover) = font().rasterize(ch, SIZE);
            let left = pen.round() as i32 + m.xmin;
            let top = baseline - m.ymin - m.height as i32;
            for (i, a) in cover.iter().enumerate() {
                let (px, py) = (i % m.width, i / m.width);
                self.blend(left + px as i32, top + py as i32, color, *a as f32 / 255.0);
            }
            pen += m.advance_width;
        }
    }
}
