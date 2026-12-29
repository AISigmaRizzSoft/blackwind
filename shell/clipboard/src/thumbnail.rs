// SPDX-License-Identifier: MIT
//! Small versions of copied pictures.
use std::io::Cursor;

/// At most this large.
const MOST: (u32, u32) = (340, 100);
/// Larger pictures aren't read, so that a small file can't use up all memory.
const PIXELS: u64 = 40 << 20;

pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// 0xAARRGGBB with colors premultiplied.
    pub pixels: Vec<u32>,
}

impl Thumbnail {
    pub fn of(png: &[u8]) -> Option<Thumbnail> {
        let mut decoder = png::Decoder::new(Cursor::new(png));
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().ok()?;
        let (w, h) = (reader.info().width, reader.info().height);
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > PIXELS {
            return None;
        }
        let mut bytes = vec![0; reader.output_buffer_size()?];
        let frame = reader.next_frame(&mut bytes).ok()?;
        let samples = match frame.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::GrayscaleAlpha => 2,
            _ => return None,
        };
        let pixel = |x: u32, y: u32| {
            let at = (y as usize * w as usize + x as usize) * samples;
            match bytes[at..at + samples] {
                [r, g, b, a] => [r, g, b, a],
                [v, a] => [v, v, v, a],
                _ => [0; 4],
            }
        };
        Some(shrink(w, h, pixel))
    }
}

/// To fit into [`MOST`], each pixel the mean of those that it stands for.
fn shrink(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Thumbnail {
    let scale = (f64::from(w) / f64::from(MOST.0)).max(f64::from(h) / f64::from(MOST.1)).max(1.0);
    let side = |v: u32| ((f64::from(v) / scale) as u32).max(1);
    let (width, height) = (side(w), side(h));
    let span = |at: u32, of: u32, from: u32| {
        let edge = |at: u32| (u64::from(at) * u64::from(from) / u64::from(of)) as u32;
        edge(at)..edge(at + 1).max(edge(at) + 1)
    };
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let (mut sum, mut count) = ([0u64; 4], 0);
            for sy in span(y, height, h) {
                for sx in span(x, width, w) {
                    let [r, g, b, a] = pixel(sx, sy).map(u64::from);
                    let color = |c: u64| c * a / 255;
                    sum = [sum[0] + color(r), sum[1] + color(g), sum[2] + color(b), sum[3] + a];
                    count += 1;
                }
            }
            let [r, g, b, a] = sum.map(|s| (s / count) as u32);
            pixels.push(a << 24 | r << 16 | g << 8 | b);
        }
    }
    Thumbnail { width, height, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_and_keeps_its_shape() {
        let t = shrink(1700, 100, |x, _| if x < 850 { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
        assert_eq!((t.width, t.height, t.pixels[0], t.pixels[339]), (340, 20, 0xffff_0000, 0));
        let small = shrink(2, 1, |_, _| [1, 2, 3, 255]);
        assert_eq!((small.width, small.height), (2, 1));
        assert!(Thumbnail::of(b"not a picture").is_none());
    }
}
