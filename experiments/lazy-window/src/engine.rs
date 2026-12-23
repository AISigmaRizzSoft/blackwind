// SPDX-License-Identifier: MIT
//! Layout and software drawing. App and compositor run this same code.
use crate::format::{children, Kind, Node};
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;

const SIZE: f32 = 15.0;
const TEXT: u32 = 0xf4f2ff;
/// A window may paint its own area this many times over.
const MAX_OVERDRAW: i64 = 8;

/// i64 so that no combination of accepted sizes can overflow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: i64, pub y: i64, pub w: i64, pub h: i64 }

impl Rect {
    fn clip(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        Rect { x, y, w: (r - x).max(0), h: (b - y).max(0) }
    }
    fn has(self, x: i64, y: i64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// Where each node goes, and the part of it that is visible.
pub type Layout = Vec<(Rect, Rect)>;

pub struct Engine { font: Font, line: (i64, i64), glyphs: HashMap<char, (Metrics, Vec<u8>)> }

impl Engine {
    pub fn new(font: &[u8]) -> Result<Self, &'static str> {
        let font = Font::from_bytes(font, FontSettings::default())?;
        let m = font.horizontal_line_metrics(SIZE).ok_or("font has no line metrics")?;
        Ok(Engine { line: (m.new_line_size.ceil() as i64, m.ascent.round() as i64), font, glyphs: HashMap::new() })
    }

    fn text_width(&self, s: &str) -> i64 {
        s.chars().map(|c| self.font.metrics(c, SIZE).advance_width).sum::<f32>().ceil() as i64
    }

    /// One pass up for natural sizes, one pass down for positions.
    pub fn layout(&self, nodes: &[Node], w: usize, h: usize) -> Result<Layout, &'static str> {
        let mut natural = vec![(0i64, 0i64); nodes.len()];
        for i in (0..nodes.len()).rev() {
            let n = &nodes[i];
            let (cw, ch) = match n.kind {
                Kind::Label | Kind::Button => (self.text_width(&n.text), self.line.0),
                Kind::Image => (n.image.0 as i64, n.image.1 as i64),
                Kind::Column | Kind::Row => {
                    let row = n.kind == Kind::Row;
                    let (mut along, mut across, mut count) = (0, 0, 0);
                    for c in children(nodes, i) {
                        let (a, b) = if row { natural[c] } else { (natural[c].1, natural[c].0) };
                        along += a;
                        across = across.max(b);
                        count += 1;
                    }
                    along += n.gap as i64 * (count - 1).max(0);
                    if row { (along, across) } else { (across, along) }
                }
            };
            let pad = 2 * n.pad as i64;
            natural[i] = ((cw + pad).max(n.min.0 as i64), (ch + pad).max(n.min.1 as i64));
        }

        let window = Rect { x: 0, y: 0, w: w as i64, h: h as i64 };
        let mut out = vec![(window, window); nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            if !matches!(n.kind, Kind::Column | Kind::Row) { continue; }
            let (r, visible) = out[i];
            let row = n.kind == Kind::Row;
            let pad = n.pad as i64;
            let inner = Rect { x: r.x + pad, y: r.y + pad, w: (r.w - 2 * pad).max(0), h: (r.h - 2 * pad).max(0) };
            let along = |c: usize| if row { natural[c].0 } else { natural[c].1 };
            let (mut used, mut grow, mut count) = (0, 0, 0);
            for c in children(nodes, i) {
                used += along(c);
                grow += nodes[c].grow as i64;
                count += 1;
            }
            used += n.gap as i64 * (count - 1).max(0);
            let mut spare = ((if row { inner.w } else { inner.h }) - used).max(0);
            let mut at = 0;
            for c in children(nodes, i) {
                let g = nodes[c].grow as i64;
                let extra = if g > 0 { spare * g / grow } else { 0 };
                spare -= extra;
                grow -= g;
                let len = along(c) + extra;
                let place = if row { Rect { x: inner.x + at, y: inner.y, w: len, h: inner.h } }
                            else { Rect { x: inner.x, y: inner.y + at, w: inner.w, h: len } };
                out[c] = (place, place.clip(visible));
                at += len + n.gap as i64;
            }
        }
        let painted: i64 = nodes.iter().zip(&out)
            .filter(|(n, _)| n.color >> 24 != 0 || n.kind == Kind::Image || !n.text.is_empty())
            .map(|(_, (_, v))| v.w * v.h).sum();
        if painted > MAX_OVERDRAW * window.w * window.h { return Err("too expensive to draw"); }
        Ok(out)
    }

    pub fn draw(&mut self, nodes: &[Node], layout: &Layout, image: &[u32], out: &mut [u32], w: usize) {
        for (n, &(r, v)) in nodes.iter().zip(layout) {
            if v.w == 0 || v.h == 0 { continue; }
            if n.color >> 24 != 0 { fill(out, w, r, v, n.radius as f32, n.color); }
            if n.kind == Kind::Image {
                let (iw, ih) = (n.image.0 as i64, n.image.1 as i64);
                let v = Rect { x: r.x, y: r.y, w: iw, h: ih }.clip(v);
                for y in v.y..v.y + v.h {
                    let src = ((y - r.y) * iw + v.x - r.x) as usize;
                    let dst = y as usize * w + v.x as usize;
                    out[dst..dst + v.w as usize].copy_from_slice(&image[src..src + v.w as usize]);
                }
            } else if !n.text.is_empty() {
                let pad = n.pad as i64;
                let x = if n.center { r.x + (r.w - self.text_width(&n.text)) / 2 } else { r.x + pad };
                self.text(out, w, &n.text, x, r.y + (r.h - self.line.0) / 2 + self.line.1, v);
            }
        }
    }

    fn text(&mut self, out: &mut [u32], w: usize, s: &str, x: i64, base: i64, v: Rect) {
        let mut pen = x as f32;
        for c in s.chars() {
            if pen as i64 > v.x + v.w { break; }
            if self.glyphs.len() > 4096 { self.glyphs.clear(); } // hostile text must not grow this forever
            let (m, cover) = self.glyphs.entry(c).or_insert_with(|| self.font.rasterize(c, SIZE));
            let g = Rect { x: pen.round() as i64 + m.xmin as i64, y: base - m.ymin as i64 - m.height as i64,
                           w: m.width as i64, h: m.height as i64 };
            let p = g.clip(v);
            for y in p.y..p.y + p.h {
                for x in p.x..p.x + p.w {
                    let a = cover[((y - g.y) * g.w + x - g.x) as usize];
                    let d = &mut out[y as usize * w + x as usize];
                    *d = mix(*d, TEXT, a as u32);
                }
            }
            pen += m.advance_width;
        }
    }
}

pub fn hit(nodes: &[Node], layout: &Layout, x: i64, y: i64) -> Option<usize> {
    (0..nodes.len()).rev().find(|&i| nodes[i].kind == Kind::Button && layout[i].1.has(x, y))
}

fn mix(under: u32, over: u32, a: u32) -> u32 {
    let ch = |s: u32| {
        let (u, o) = (under >> s & 255, over >> s & 255);
        ((u * (255 - a) + o * a + 127) / 255) << s
    };
    ch(0) | ch(8) | ch(16)
}

fn fill(out: &mut [u32], w: usize, r: Rect, v: Rect, radius: f32, color: u32) {
    let a = color >> 24;
    let radius = radius.min(r.w.min(r.h) as f32 / 2.0);
    let corner = radius.ceil() as i64;
    let solid = |row: &mut [u32]| {
        if a == 255 { row.fill(color & 0xff_ffff) } else { row.iter_mut().for_each(|d| *d = mix(*d, color, a)) }
    };
    for y in v.y..v.y + v.h {
        let row = &mut out[y as usize * w..][v.x as usize..(v.x + v.w) as usize];
        let fy = (y - r.y) as f32 + 0.5;
        let dy = (radius - fy).max(fy - (r.h as f32 - radius)).max(0.0);
        // Only the corners need per-pixel coverage.
        let (from, to) = if dy == 0.0 { (0, v.w) } else {
            let from = (r.x + corner - v.x).clamp(0, v.w);
            (from, (r.x + r.w - corner - v.x).clamp(from, v.w))
        };
        solid(&mut row[from as usize..to as usize]);
        for i in (0..from).chain(to..v.w) {
            let fx = (v.x - r.x + i) as f32 + 0.5;
            let dx = (radius - fx).max(fx - (r.w as f32 - radius)).max(0.0);
            let cover = (radius - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            let d = &mut row[i as usize];
            *d = mix(*d, color, (a as f32 * cover) as u32);
        }
    }
}
