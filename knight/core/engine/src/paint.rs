// SPDX-License-Identifier: MIT
//! Drawing. Everything is a rounded rectangle, a shadow of one, or a glyph.
use crate::driven::Drawing;
use crate::driven::Underline;
use crate::input::{cursor_x, line_in, scroll_bar, text_left};
use crate::style::{Color, Extent, Gradient, Picture, PictureSize, Shadow, Sides, Style};
use crate::text::Extra;
use crate::tree::{Id, Image, Kind, Rect, Ui};
use cosmic_text::{Buffer, Cursor};

/// Draw an image so that it covers this area.
/// A picture, enlarged or shrunk to cover this many pixels exactly.
pub fn cover(image: &Image, width: usize, height: usize) -> Image {
    let (width, height) = (width.max(1), height.max(1));
    let mut pixels = vec![0; width * height];
    let area = Rect { x: 0.0, y: 0.0, w: width as f32, h: height as f32 };
    draw_covering(&mut pixels, width, area, image);
    Image::new(width, height, pixels).expect("as many pixels as it has")
}

fn draw_covering(pixels: &mut [u32], width: usize, area: Rect, image: &Image) {
    let height = pixels.len() / width;
    let mut canvas = Canvas { pixels, width: width as i32, height: height as i32, scale: 1.0 };
    canvas.image(area, &Style::default(), image, true, area);
}

/// Put one premultiplied color on another.
fn over(top: u32, below: u32) -> u32 {
    let left = 255 - (top >> 24);
    let part = |shift: u32| ((below >> shift & 255) * left + 127) / 255 + (top >> shift & 255);
    [0, 8, 16, 24].iter().map(|s| part(*s).min(255) << s).sum()
}

struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: i32,
    height: i32,
    scale: f32,
}

/// How much of a pixel is inside an edge this far away. Positive is outside.
fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Distance from the edge of a rounded rectangle, negative inside.
fn distance(r: &Rect, radius: &[f32; 4], x: f32, y: f32) -> f32 {
    let (dx, dy) = (x - r.x - r.w / 2.0, y - r.y - r.h / 2.0);
    let corner = match (dx < 0.0, dy < 0.0) {
        (true, true) => radius[0],
        (false, true) => radius[1],
        (false, false) => radius[2],
        (true, false) => radius[3],
    };
    let (qx, qy) = (dx.abs() - r.w / 2.0 + corner, dy.abs() - r.h / 2.0 + corner);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - corner
}

/// Corners can't be larger than the box.
fn fit(radius: [f32; 4], r: &Rect) -> [f32; 4] {
    let [a, b, c, d] = radius;
    let shrink = [(r.w, a + b), (r.w, c + d), (r.h, b + c), (r.h, a + d)]
        .into_iter()
        .filter(|(_, sum)| *sum > 0.0)
        .fold(1.0, |s: f32, (side, sum)| s.min(side / sum));
    radius.map(|v| v * shrink)
}

fn between(stops: &[(f32, Color)], t: f32) -> Color {
    let after = stops.iter().position(|s| s.0 > t).unwrap_or(stops.len());
    match (after.checked_sub(1).map(|i| stops[i]), stops.get(after)) {
        (Some((a, from)), Some((b, to))) => {
            let part = (t - a) / (b - a);
            Color(std::array::from_fn(|i| from.0[i] + (to.0[i] - from.0[i]) * part))
        }
        (Some((_, c)), None) => c,
        (None, Some((_, c))) => *c,
        (None, None) => Color::TRANSPARENT,
    }
}

impl Gradient {
    /// Where the colors are, from 0 to 1, if it's this long.
    fn places(&self, length: f32, scale: f32) -> Vec<(f32, Color)> {
        let last = self.stops.len().saturating_sub(1);
        let known = |i: usize| match self.stops[i].0 {
            Extent::Auto => (i == 0).then_some(0.0).or((i == last).then_some(1.0)),
            Extent::Px(v) => Some(v * scale / length.max(1.0)),
            Extent::Part(p) => Some(p),
        };
        let mut out: Vec<(f32, Color)> = vec![];
        for (i, (_, color)) in self.stops.iter().enumerate() {
            let before = out.last().map_or(0.0, |s| s.0);
            // Others share the way to the next one that has a place.
            let at = known(i).unwrap_or_else(|| {
                let (steps, next) = (i + 1..=last).find_map(|j| Some((j - i + 1, known(j)?))).unwrap_or((1, 1.0));
                before + (next.max(before) - before) / steps as f32
            });
            out.push((at.max(before), *color));
        }
        out
    }

    /// Color at each point of a box.
    fn over(&self, r: Rect, scale: f32) -> impl Fn(f32, f32) -> Color {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        // Corners get exactly the first and last color.
        let length = (r.w * sin).abs() + (r.h * cos).abs();
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let stops = self.places(length, scale);
        // Looking colors up is much faster, but only worth it for large areas.
        // Every half pixel is close enough even for hard edges.
        let last = if length > 256.0 { (length * 2.0).min(8192.0) } else { 0.0 };
        let table: Vec<Color> = (0..=last as usize).map(|i| between(&stops, i as f32 / last)).collect();
        move |x, y| {
            let t = ((x - cx) * sin - (y - cy) * cos) / length.max(1.0) + 0.5;
            if last > 0.0 {
                table[((t * last + 0.5) as usize).min(table.len() - 1)]
            } else {
                between(&stops, t)
            }
        }
    }
}

/// Where pixels are, what they were, and how much of what is new they show.
type Corners = Vec<(usize, u32, f32)>;

impl Canvas<'_> {
    fn scaled(&self, r: Rect) -> Rect {
        let s = self.scale;
        let (x, y) = ((r.x * s).round(), (r.y * s).round());
        Rect { x, y, w: ((r.x + r.w) * s).round() - x, h: ((r.y + r.h) * s).round() - y }
    }

    /// Lines are at least one pixel thick, and always whole pixels.
    fn thickness(&self, v: f32) -> f32 {
        if v > 0.0 {
            (v * self.scale).round().max(1.0)
        } else {
            0.0
        }
    }

    fn blend(&mut self, x: i32, y: i32, c: Color, cover: f32) {
        let [r, g, b, a] = c.0;
        let a = a * cover;
        let p = &mut self.pixels[(y * self.width + x) as usize];
        if a >= 1.0 {
            let q = |v: f32| (v * 255.0 + 0.5) as u32;
            *p = 0xff000000 | q(r) << 16 | q(g) << 8 | q(b);
        } else if a > 0.0 {
            let old = |shift: u32| (*p >> shift & 255) as f32 * (1.0 - a);
            let q = |v: f32, old: f32| (v * a * 255.0 + old + 0.5) as u32;
            *p = q(1.0, old(24)) << 24 | q(r, old(16)) << 16 | q(g, old(8)) << 8 | q(b, old(0));
        }
    }

    /// Color every pixel of an area by its middle. The area and clip are in
    /// device pixels, as is everything below.
    fn each(&mut self, area: Rect, clip: Rect, f: impl Fn(f32, f32) -> (Color, f32)) {
        let r = area.overlap(&clip);
        let (x0, y0) = (r.x.floor().max(0.0) as i32, r.y.floor().max(0.0) as i32);
        let (x1, y1) = ((r.x + r.w).ceil().min(self.width as f32), (r.y + r.h).ceil().min(self.height as f32));
        for y in y0..y1 as i32 {
            for x in x0..x1 as i32 {
                let (color, cover) = f(x as f32 + 0.5, y as f32 + 0.5);
                self.blend(x, y, color, cover);
            }
        }
    }

    /// What is in the round corners of an area, before others draw there.
    /// `inside` is the area without its border.
    fn keep_corners(&self, inside: Rect, style: &Style, clip: Rect) -> Option<Corners> {
        let whole = style.border.0.iter().fold(0.0, |a: f32, b| a.max(*b));
        let radius = fit(style.radius.0.map(|v| ((v - whole) * self.scale).max(0.0)), &inside);
        let largest = radius.iter().fold(0.0, |a: f32, b| a.max(*b)).ceil();
        if largest <= 0.0 || clip.w <= 0.0 || clip.h <= 0.0 {
            return None;
        }
        let (right, below) = (inside.x + inside.w - largest, inside.y + inside.h - largest);
        let mut old = vec![];
        for (i, (x, y)) in
            [(inside.x, inside.y), (right, inside.y), (right, below), (inside.x, below)].iter().enumerate()
        {
            if radius[i] <= 0.0 {
                continue;
            }
            let r = Rect { x: *x, y: *y, w: largest, h: largest }.overlap(&clip);
            let (x0, y0) = (r.x.floor().max(0.0) as i32, r.y.floor().max(0.0) as i32);
            let x1 = (r.x + r.w).ceil().min(self.width as f32) as i32;
            let y1 = (r.y + r.h).ceil().min(self.height as f32) as i32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let cover = coverage(distance(&inside, &radius, x as f32 + 0.5, y as f32 + 0.5));
                    if cover < 1.0 {
                        let at = (y * self.width + x) as usize;
                        old.push((at, self.pixels[at], cover));
                    }
                }
            }
        }
        // Small areas have corners that touch.
        old.sort_by_key(|o| o.0);
        old.dedup_by_key(|o| o.0);
        Some(old)
    }

    fn cut_corners(&mut self, corners: &Corners) {
        for &(at, old, cover) in corners {
            let new = &mut self.pixels[at];
            if *new != old {
                *new = [0, 8, 16, 24].iter().fold(0, |all, s| {
                    let (new, old) = ((*new >> s & 255) as f32, (old >> s & 255) as f32);
                    all | ((old + (new - old) * cover + 0.5) as u32) << s
                });
            }
        }
    }

    fn fill(&mut self, r: Rect, radius: [f32; 4], clip: Rect, color: impl Fn(f32, f32) -> Color) {
        let largest = radius.iter().fold(0.0, |a: f32, b| a.max(*b)).ceil();
        let rounded = |x: f32, y: f32| (color(x, y), coverage(distance(&r, &radius, x, y)));
        // Only the rows with corners need a closer look.
        for strip in [Rect { h: largest, ..r }, Rect { y: r.y + r.h - largest, h: largest, ..r }] {
            self.each(strip, clip, rounded);
        }
        self.each(r.shrink([largest, 0.0, largest, 0.0]), clip, |x, y| (color(x, y), 1.0));
    }

    /// The same with one color, which is much faster for large areas.
    fn fill_plain(&mut self, r: Rect, radius: [f32; 4], clip: Rect, color: Color) {
        let largest = radius.iter().fold(0.0, |a: f32, b| a.max(*b)).ceil();
        let middle = r.shrink([largest, 0.0, largest, 0.0]);
        if color.0[3] < 1.0 || middle.h <= 0.0 {
            return self.fill(r, radius, clip, |_, _| color);
        }
        self.fill(r, radius, clip.overlap(&Rect { h: largest, ..r }), |_, _| color);
        let below = Rect { y: r.y + r.h - largest, h: largest, ..r };
        self.fill(r, radius, clip.overlap(&below), |_, _| color);
        let screen = Rect { x: 0.0, y: 0.0, w: self.width as f32, h: self.height as f32 };
        let m = middle.overlap(&clip).overlap(&screen);
        if m.w <= 0.0 || m.h <= 0.0 {
            return;
        }
        let (x0, x1) = (m.x.floor() as usize, (m.x + m.w).ceil() as usize);
        self.blend(x0 as i32, m.y.floor() as i32, color, 1.0);
        let width = self.width as usize;
        let value = self.pixels[m.y.floor() as usize * width + x0];
        for y in m.y.floor() as usize..(m.y + m.h).ceil() as usize {
            self.pixels[y * width + x0..y * width + x1].fill(value);
        }
    }

    fn shadow(&mut self, r: Rect, radius: [f32; 4], s: &Shadow, clip: Rect) {
        let (blur, spread) = (s.blur * self.scale, s.spread * self.scale * if s.inset { -1.0 } else { 1.0 });
        let color = s.color;
        // The shape that casts the shadow, or the hole for an inset one.
        let shape = Rect { x: r.x + s.x * self.scale, y: r.y + s.y * self.scale, ..r }.shrink([-spread; 4]);
        let bent = fit(radius.map(|v| if v > 0.0 { (v + spread).max(0.0) } else { 0.0 }), &shape);
        let reach = blur + 1.0;
        let area = if s.inset { r } else { shape.shrink([-reach; 4]) };
        self.each(area, clip, |x, y| {
            let d = distance(&shape, &bent, x, y);
            let soft = if blur > 0.0 {
                // Close to a Gaussian blur, without its long tail.
                let t = (0.5 - d / (blur * 2.0)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            } else {
                coverage(d)
            };
            let inside = coverage(distance(&r, &radius, x, y));
            (color, if s.inset { (1.0 - soft) * inside } else { soft * (1.0 - inside) })
        });
    }

    /// The area between two rounded rectangles, with a color for each side.
    fn ring(&mut self, outer: Rect, radius: [f32; 4], widths: [f32; 4], colors: [Color; 4], clip: Rect) {
        let inner = outer.shrink(widths);
        let [t, r, b, l] = widths;
        let corner = |i: usize, a: f32, b: f32| (radius[i] - a.max(b)).max(0.0);
        let inside = [corner(0, t, l), corner(1, t, r), corner(2, b, r), corner(3, b, l)];
        // Nothing to draw in the middle, so go around it.
        let deep = |a: usize, b: usize, side: f32| radius[a].max(radius[b]).max(side).ceil();
        let (top, bottom) = (deep(0, 1, t), deep(2, 3, b));
        let (left, right) = (deep(0, 3, l), deep(1, 2, r));
        let middle = outer.shrink([top, 0.0, bottom, 0.0]);
        let strips = if middle.h > 0.0 && left + right < outer.w {
            vec![
                Rect { h: top, ..outer },
                Rect { y: outer.y + outer.h - bottom, h: bottom, ..outer },
                Rect { w: left, ..middle },
                Rect { x: outer.x + outer.w - right, w: right, ..middle },
            ]
        } else {
            vec![outer]
        };
        let pixel = |x: f32, y: f32| {
            // Sides meet along the diagonals of the corners.
            let near = [
                (y - outer.y) / t.max(0.01),
                (outer.x + outer.w - x) / r.max(0.01),
                (outer.y + outer.h - y) / b.max(0.01),
                (x - outer.x) / l.max(0.01),
            ];
            let side = (0..4).fold(0, |s, i| if near[i] < near[s] { i } else { s });
            let hole = if inner.w > 0.0 && inner.h > 0.0 { coverage(distance(&inner, &inside, x, y)) } else { 0.0 };
            (colors[side], (coverage(distance(&outer, &radius, x, y)) - hole).max(0.0))
        };
        strips.into_iter().for_each(|s| self.each(s, clip, pixel));
    }

    /// Background, border, shadows and outline of a box given in layout units.
    fn decorate(&mut self, r: Rect, s: &Style, clip: Rect, find: &dyn Fn(&str) -> Option<Image>) {
        let r = self.scaled(r);
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let radius = fit(s.radius.0.map(|v| v * self.scale), &r);
        for shadow in s.shadows.iter().rev().filter(|s| !s.inset) {
            self.shadow(r, radius, shadow, clip);
        }
        if s.background.is_visible() {
            self.fill_plain(r, radius, clip, s.background);
        }
        self.backdrop(r, radius, s, clip, find);
        let widths = s.border.0.map(|w| self.thickness(w));
        for shadow in s.shadows.iter().rev().filter(|s| s.inset) {
            let least = widths.iter().fold(f32::MAX, |a, b| a.min(*b));
            self.shadow(r.shrink(widths), radius.map(|v| (v - least).max(0.0)), shadow, clip);
        }
        if widths.iter().any(|w| *w > 0.0) {
            let colors = s.border_color.0.map(|c| c.unwrap_or(s.color));
            self.ring(r, radius, widths, colors, clip);
        }
        let outline = self.thickness(s.outline);
        if outline > 0.0 {
            let grow = (s.outline_offset * self.scale).round() + outline;
            let radius = radius.map(|v| if v > 0.0 { (v + grow).max(0.0) } else { 0.0 });
            let color = s.outline_color.unwrap_or(s.color);
            self.ring(r.shrink([-grow; 4]), radius, [outline; 4], [color; 4], clip);
        }
    }

    /// An image at its own size.
    fn copy(&mut self, at: Rect, part: Rect, image: &Image) {
        let edge = |v: f32, most: i32| (v.round() as i32).clamp(0, most) as usize;
        let width = self.width as usize;
        let (x0, x1) = (edge(part.x, self.width), edge(part.x + part.w, self.width));
        for y in edge(part.y, self.height)..edge(part.y + part.h, self.height) {
            let row = (y as f32 - at.y) as usize * image.width();
            for x in x0..x1 {
                let p = image.pixels()[row + (x as f32 - at.x) as usize];
                let to = &mut self.pixels[y * width + x];
                *to = if p >> 24 == 255 { p } else { over(p, *to) };
            }
        }
    }

    /// Pictures that a style sheet puts behind a node.
    fn backdrop(&mut self, r: Rect, radius: [f32; 4], s: &Style, clip: Rect, find: &dyn Fn(&str) -> Option<Image>) {
        let b = &*s.backdrop;
        let widths = s.border.0.map(|w| self.thickness(w));
        let area = r.shrink(widths);
        if area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        for (i, p) in b.pictures.iter().enumerate().rev() {
            let image = match p {
                Picture::Url(u) => match find(u) {
                    Some(i) => Some(i),
                    None => continue,
                },
                Picture::Gradient(_) => None,
            };
            let own = image.as_ref().map(|i| (i.width() as f32 * self.scale, i.height() as f32 * self.scale));
            let size = (!b.sizes.is_empty()).then(|| b.sizes[i % b.sizes.len()]);
            let whole = (area.w, area.h);
            let fitted = |cover: bool| {
                own.map_or(whole, |(w, h)| {
                    let (x, y) = (area.w / w, area.h / h);
                    let by = if cover { x.max(y) } else { x.min(y) };
                    (w * by, h * by)
                })
            };
            let given = |e: Extent, all: f32| match e {
                Extent::Px(v) => Some(v * self.scale),
                e => e.of(all),
            };
            let (w, h) = match size {
                Some(PictureSize::Cover) => fitted(true),
                Some(PictureSize::Contain) => fitted(false),
                Some(PictureSize::Sides(w, h)) => match (given(w, area.w), given(h, area.h), own) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some((iw, ih))) => (w, ih * w / iw),
                    (None, Some(h), Some((iw, ih))) => (iw * h / ih, h),
                    (w, h, None) => (w.unwrap_or(area.w), h.unwrap_or(area.h)),
                    (None, None, Some(own)) => own,
                },
                None => own.unwrap_or(whole),
            };
            let (w, h) = (w.round().max(1.0), h.round().max(1.0));
            let zero = Extent::Part(0.0);
            let (px, py) = if b.places.is_empty() { (zero, zero) } else { b.places[i % b.places.len()] };
            let x = area.x + given(px, area.w - w).unwrap_or(0.0).round();
            let y = area.y + given(py, area.h - h).unwrap_or(0.0).round();
            let repeat = if b.repeats.is_empty() { (true, true) } else { b.repeats[i % b.repeats.len()] };
            // Without a border the edge is smooth where the corners are.
            let mut inside = if widths == [0.0; 4] { clip } else { clip.overlap(&r) };
            if !repeat.0 {
                inside = inside.overlap(&Rect { x, w, ..r });
            }
            if !repeat.1 {
                inside = inside.overlap(&Rect { y, h, ..r });
            }
            match (p, &image) {
                (Picture::Gradient(g), _) => {
                    let color = g.over(Rect { x, y, w, h }, self.scale);
                    if (w, h) == whole && (x, y) == (area.x, area.y) && widths == [0.0; 4] {
                        self.fill(r, radius, inside, color);
                    } else {
                        self.fill(r, radius, inside, |a, b| {
                            color(x + (a - x).rem_euclid(w), y + (b - y).rem_euclid(h))
                        });
                    }
                }
                (_, Some(image)) => {
                    let (sx, sy) = (image.width() as f32 / w, image.height() as f32 / h);
                    self.fill(r, radius, inside, |a, b| {
                        near(image, (a - x).rem_euclid(w) * sx, (b - y).rem_euclid(h) * sy, sx, sy)
                    });
                }
                _ => {}
            }
        }
    }

    fn image(&mut self, area: Rect, style: &Style, image: &Image, cover: bool, clip: Rect) {
        let area = self.scaled(area);
        let (iw, ih) = (image.width() as f32, image.height() as f32);
        let (across, down) = (area.w / iw, area.h / ih);
        let scale = if cover { across.max(down) } else { across.min(down) };
        if scale <= 0.0 {
            return;
        }
        let (w, h) = ((iw * scale).round().max(1.0), (ih * scale).round().max(1.0));
        let r = Rect { x: (area.x + (area.w - w) / 2.0).round(), y: (area.y + (area.h - h) / 2.0).round(), w, h };
        let radius = fit(style.radius.0.map(|v| v * self.scale), &r);
        let round = radius.iter().any(|v| *v > 0.0);
        let tint = style.image_color;
        if scale == 1.0 && !round && tint.is_none() {
            return self.copy(r, r.overlap(&area).overlap(&clip), image);
        }
        // Average over what a pixel covers, or blend neighbors when enlarging.
        let step = 1.0 / scale;
        let samples = (step.ceil() as usize).clamp(if scale == 1.0 { 1 } else { 2 }, 8);
        let count = (samples * samples) as f32 * 255.0;
        self.each(r.overlap(&area), clip, |x, y| {
            let mut sum = [0.0; 4];
            for j in 0..samples {
                for i in 0..samples {
                    let at = |v: f32, n: usize| v + (n as f32 + 0.5) / samples as f32 - 0.5;
                    let sx = ((at(x, i) - r.x) * step).clamp(0.0, iw - 1.0) as usize;
                    let sy = ((at(y, j) - r.y) * step).clamp(0.0, ih - 1.0) as usize;
                    let p = image.pixels()[sy * image.width() + sx];
                    [16, 8, 0, 24].iter().zip(&mut sum).for_each(|(s, v)| *v += (p >> s & 255) as f32);
                }
            }
            let a = sum[3] / count;
            if a == 0.0 {
                return (Color::TRANSPARENT, 0.0);
            }
            let own = Color([sum[0] / count / a, sum[1] / count / a, sum[2] / count / a, a].map(|v| v.min(1.0)));
            let color = tint.map_or(own, |t| t.fade(a.min(1.0)));
            (color, if round { coverage(distance(&r, &radius, x, y)) } else { 1.0 })
        });
    }

    fn drawings(&mut self, list: &[Drawing], (x, y): (f32, f32), clip: Rect) {
        for d in list {
            // They have as many pixels as they need.
            let (w, h) = (d.image.width() as f32 / self.scale, d.image.height() as f32 / self.scale);
            let at = Rect { x: x + d.x, y: y + d.y, w, h };
            self.image(at, &Style::default(), &d.image, false, clip);
        }
    }

    fn text(&mut self, fonts: &crate::Fonts, lines: &Buffer, (x, y): (f32, f32), color: Color, clip: Rect) {
        self.text_in(fonts, lines, (x, y), &|_| 0.0, color, clip);
    }

    /// The same, with lines where they should be in this width.
    fn text_in(
        &mut self,
        fonts: &crate::Fonts,
        lines: &Buffer,
        (x, y): (f32, f32),
        left: &dyn Fn(f32) -> f32,
        color: Color,
        clip: Rect,
    ) {
        let base = cosmic_text::Color::rgb(0, 0, 0);
        let fonts = &mut *fonts.get();
        for run in lines.layout_runs() {
            let x = x + left(run.line_w);
            let own = |c: Option<cosmic_text::Color>| match c.map(|c| c.as_rgba_tuple()) {
                Some((r, g, b, a)) => Color([r, g, b, a].map(|v| v as f32 / 255.0)).fade(color.0[3]),
                None => color,
            };
            for part in run.glyphs.chunk_by(|a, b| a.metadata == b.metadata) {
                let more = Extra::unpack(part[0].metadata);
                if more.behind == 0 && !more.overline {
                    continue;
                }
                let from = part.iter().map(|g| g.x).fold(f32::MAX, f32::min);
                let to = part.iter().map(|g| g.x + g.w).fold(f32::MIN, f32::max);
                let c = more.behind;
                let back = Color([c >> 16, c >> 8, c, c >> 24].map(|v| (v & 255) as f32 / 255.0)).fade(color.0[3]);
                let mut area = Rect { x: x + from, y: y + run.line_top, w: to - from, h: run.line_height };
                self.fill(self.scaled(area), [0.0; 4], clip, |_, _| back);
                if more.overline {
                    let color = own(part[0].color_opt);
                    area.h = 1.0;
                    area.y -= more.rise;
                    self.fill(self.scaled(area), [0.0; 4], clip, |_, _| color);
                }
            }
            for d in run.decorations {
                // They come joined with what is between them.
                let parts = run.glyphs[d.glyph_range.clone()].chunk_by(|a, b| a.metadata == b.metadata);
                for (glyphs, more) in parts.map(|g| (g, Extra::unpack(g[0].metadata))) {
                    let from = glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min);
                    let to = glyphs.iter().map(|g| g.x + g.w).fold(f32::MIN, f32::max);
                    let (what, color) = (&d.data.text_decoration, own(d.color_opt));
                    let under = own(what.underline_color_opt.or(d.color_opt));
                    let on = [
                        (more.line != Underline::No, &d.data.underline_metrics),
                        (more.strike, &d.data.strikethrough_metrics),
                    ];
                    for (i, (_, m)) in on.into_iter().enumerate().filter(|(_, (on, _))| *on) {
                        let mut y = y + run.line_y - more.rise - m.offset * d.font_size;
                        if i == 0 && more.line == Underline::Low {
                            y = y.max(run.line_top + run.line_height - 2.0);
                        }
                        let mut line = self.scaled(Rect { x: x + from, y, w: to - from, h: 1.0 });
                        line.h = self.thickness((m.thickness * d.font_size).max(1.0));
                        let color = if i == 0 { under } else { color };
                        match more.line {
                            Underline::Double if i == 0 => {
                                self.fill(line, [0.0; 4], clip, |_, _| color);
                                self.fill(Rect { y: line.y + 2.0 * line.h, ..line }, [0.0; 4], clip, |_, _| color);
                            }
                            Underline::Wave if i == 0 => {
                                let (thick, step) = (line.h * 0.7, line.h * 2.0);
                                let all = Rect { h: line.h * 3.0, ..line };
                                self.each(all, clip, |px, py| {
                                    // Up and down again, between two heights
                                    let at = ((px - all.x) / step).rem_euclid(2.0);
                                    let middle = all.y + thick + (1.0 - (at - 1.0).abs()) * (all.h - 2.0 * thick);
                                    (color, coverage((py - middle).abs() * 0.8 - thick * 0.6))
                                });
                            }
                            _ => self.fill(line, [0.0; 4], clip, |_, _| color),
                        }
                    }
                }
            }
            for g in run.glyphs {
                let color = own(g.color_opt);
                let rise = Extra::unpack(g.metadata).rise;
                let at = (x * self.scale, ((y + run.line_y - rise) * self.scale).round());
                let p = g.physical(at, self.scale);
                let Some(image) = fonts.glyphs.get_image(&mut fonts.system, p.cache_key) else { continue };
                // Emoji come with their own colors.
                let own = matches!(image.content, cosmic_text::SwashContent::Color);
                fonts.glyphs.with_pixels(&mut fonts.system, p.cache_key, base, |gx, gy, c| {
                    let (px, py) = (p.x + gx, p.y + gy);
                    let inside = clip.contains(px as f32 + 0.5, py as f32 + 0.5);
                    if !inside || px < 0 || py < 0 || px >= self.width || py >= self.height {
                        return;
                    }
                    let (r, g, b, a) = c.as_rgba_tuple();
                    if own {
                        self.blend(px, py, Color([r, g, b, a].map(|v| v as f32 / 255.0)).fade(color.0[3]), 1.0);
                    } else {
                        self.blend(px, py, color, a as f32 / 255.0);
                    }
                });
            }
        }
    }
}

/// The color around a point, averaged over what a pixel covers.
fn near(of: &Image, x: f32, y: f32, sx: f32, sy: f32) -> Color {
    let n = |s: f32| (s.ceil() as usize).clamp(if s == 1.0 { 1 } else { 2 }, 6);
    let (nx, ny, mut sum) = (n(sx), n(sy), [0.0; 4]);
    for j in 0..ny {
        for i in 0..nx {
            let at = |v: f32, i: usize, n: usize, s: f32, size: usize| {
                ((v + ((i as f32 + 0.5) / n as f32 - 0.5) * s).max(0.0) as usize).min(size - 1)
            };
            let p = of.pixels()[at(y, j, ny, sy, of.height()) * of.width() + at(x, i, nx, sx, of.width())];
            [16, 8, 0, 24].iter().zip(&mut sum).for_each(|(s, v)| *v += (p >> s & 255) as f32);
        }
    }
    let a = sum[3].max(0.01);
    Color([sum[0] / a, sum[1] / a, sum[2] / a, sum[3] / ((nx * ny) as f32 * 255.0)].map(|v| v.min(1.0)))
}

impl Ui {
    /// Who gets the pictures that style sheets name. They are only asked once for each.
    pub fn set_picture_source(&mut self, find: impl Fn(&str) -> Option<Image> + 'static) {
        self.pictures = (Some(Box::new(find)), Default::default());
        self.redraw = true;
    }
    fn picture_at(&self, url: &str) -> Option<Image> {
        let find = self.pictures.0.as_ref()?;
        if let Some(known) = self.pictures.1.borrow().get(url) {
            return known.clone();
        }
        let found = find(url);
        self.pictures.1.borrow_mut().insert(url.into(), found.clone());
        found
    }

    /// Whether [`Ui::paint`] would draw something different from last time.
    /// Call [`Ui::layout`] first.
    pub fn needs_paint(&self) -> bool {
        self.redraw || self.is_behind()
    }

    /// Draw the window into `width` pixels per row, 0xAARRGGBB with colors
    /// premultiplied. `scale` is the number of pixels per layout unit.
    pub fn paint(&mut self, pixels: &mut [u32], width: usize, scale: f32) {
        self.paint_from(self.root(), pixels, width, scale);
    }

    pub(crate) fn paint_from(&mut self, top: Id, pixels: &mut [u32], width: usize, scale: f32) {
        let height = pixels.len() / width.max(1);
        pixels.fill(0);
        self.redraw = false;
        let mut canvas = Canvas { pixels, width: width as i32, height: height as i32, scale };
        let clip = Rect { x: 0.0, y: 0.0, w: width as f32, h: height as f32 };
        // Laying out text on the way needs the engine to be changeable.
        self.paint_node(top, &mut canvas, clip);
    }

    /// Everywhere a widget and what is in it draw.
    pub(crate) fn reach(&self, id: Id, scale: f32) -> Rect {
        let n = self.node(id);
        if !n.visible || n.elsewhere {
            return Rect { w: 0.0, h: 0.0, ..n.rect };
        }
        let shadows = n.style.shadows.iter().filter(|s| !s.inset);
        let far = shadows.map(|s| s.blur + s.spread + s.x.abs().max(s.y.abs())).fold(0.0, f32::max);
        // Letters can stick out a little.
        let more = far.max(n.style.outline + n.style.outline_offset).max(2.0) + 2.0;
        let mut all = n.rect.shrink([-more; 4]);
        if !n.clip {
            for d in n.below.iter().chain(&n.above) {
                let (w, h) = (d.image.width() as f32 / scale, d.image.height() as f32 / scale);
                all = all.around(&Rect { x: n.rect.x + d.x, y: n.rect.y + d.y, w, h });
            }
            all = n.children.iter().fold(all, |all, c| all.around(&self.reach(*c, scale)));
        }
        all
    }

    fn paint_node(&mut self, id: Id, canvas: &mut Canvas, clip: Rect) {
        let n = self.node(id);
        let fade = n.style.opacity * n.fade;
        if !n.visible || n.elsewhere || fade <= 0.0 {
            return;
        }
        if fade >= 1.0 {
            return self.paint_whole(id, canvas, clip);
        }
        // Draw all of it, then go back a part of the way to what was there.
        let screen = Rect { x: 0.0, y: 0.0, w: canvas.width as f32, h: canvas.height as f32 };
        let r = canvas.scaled(self.reach(id, canvas.scale)).overlap(&clip).overlap(&screen);
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let (x, w) = (r.x.floor() as usize, (r.x + r.w).ceil() as usize - r.x.floor() as usize);
        let rows = r.y.floor() as usize..(r.y + r.h).ceil() as usize;
        let width = canvas.width as usize;
        let old: Vec<u32> = rows.clone().flat_map(|y| canvas.pixels[y * width + x..][..w].to_vec()).collect();
        self.paint_whole(id, canvas, r);
        let part = (fade * 256.0).round() as i32;
        for (y, old) in rows.zip(old.chunks(w)) {
            for (p, old) in canvas.pixels[y * width + x..][..w].iter_mut().zip(old).filter(|(p, old)| p != old) {
                *p = [0, 8, 16, 24].iter().fold(0, |all, s| {
                    let (new, old) = ((*p >> s & 255) as i32, (old >> s & 255) as i32);
                    all | (((old * 256 + (new - old) * part + 128) >> 8) as u32) << s
                });
            }
        }
    }

    fn paint_whole(&mut self, id: Id, canvas: &mut Canvas, clip: Rect) {
        self.lay_out_entry(id);
        let n = self.node(id);
        let (style, area, focused) = (n.style.clone(), n.content(), self.focus == Some(id));
        canvas.decorate(n.rect, &style, clip, &|url| self.picture_at(url));
        if let Some(image) = &n.backdrop {
            canvas.image(n.rect, &style, image, true, clip);
        }
        let corner = (n.rect.x, n.rect.y);
        let (below, above) = (n.below.clone(), n.above.clone());
        let (mut inner_clip, mut bar, mut corners) = (clip, None, None);
        if n.clip {
            let inside = canvas.scaled(n.rect.shrink(style.border.0));
            inner_clip = clip.overlap(&inside);
            corners = canvas.keep_corners(inside, &style, inner_clip);
        }
        match &n.kind {
            Kind::Label { lines: Some(how), .. } => {
                if let Some((_, lines)) = &n.lines {
                    let (wide, high) = crate::text::size(lines);
                    let at = (area.x, area.y + ((area.h - high) * how.at.1).round());
                    let (lines, how) = (lines.clone(), *how);
                    let left = move |line| how.left(area.w, wide, line);
                    canvas.text_in(&self.fonts, &lines, at, &left, style.color, clip);
                }
            }
            Kind::Label { .. } => {
                if let Some((_, lines)) = &n.lines {
                    let (at, lines) = ((text_left(area, lines), area.y), lines.clone());
                    canvas.text(&self.fonts, &lines, at, style.color, clip);
                }
            }
            Kind::Image { image, .. } => canvas.image(area, &style, image, false, clip),
            Kind::Switch { on } => {
                let part = n.part("slider");
                let x = if *on { area.x + area.w / 2.0 } else { area.x };
                let half = Rect { x, w: area.w / 2.0, ..area };
                canvas.decorate(half.shrink(part.margin.0), part, clip, &|_| None);
            }
            Kind::Slider { min, max, value, .. } => {
                let [trough, highlight, handle] = ["trough", "highlight", "slider"].map(|p| n.part(p));
                let at = ((value - min) / (max - min)) as f32 * (area.w - handle.min_width);
                let line = |x: f32, w: f32, h: f32| Rect { x: area.x + x, y: area.y + (area.h - h) / 2.0, w, h };
                canvas.decorate(line(0.0, area.w, trough.min_height), trough, clip, &|_| None);
                let half = handle.min_width / 2.0;
                canvas.decorate(line(0.0, at + half, trough.min_height), highlight, clip, &|_| None);
                canvas.decorate(line(at, handle.min_width, handle.min_height), handle, clip, &|_| None);
            }
            Kind::Entry(f) => {
                let (shown, cursor) = f.shown();
                let lines = &n.lines.as_ref().unwrap().1;
                let (left, clip) = (text_left(area, lines) - f.scroll, clip.overlap(&canvas.scaled(area)));
                let area = line_in(area, lines);
                let (selection, placeholder) = (n.part("selection"), n.part("placeholder").clone());
                let run = lines.layout_runs().next();
                let spans = |from: usize, to: usize| -> Vec<Rect> {
                    let highlight = run
                        .iter()
                        .flat_map(|r| r.highlight(Cursor::new(0, f.place(from)), Cursor::new(0, f.place(to))));
                    highlight.map(|(x, w)| Rect { x: left + x, w, ..area }).collect()
                };
                let chosen = f.selection();
                if !chosen.is_empty() && f.preedit.0.is_empty() {
                    spans(chosen.start, chosen.end)
                        .iter()
                        .for_each(|r| canvas.decorate(*r, selection, clip, &|_| None));
                }
                // A line below text that isn't finished.
                let thin = 1.0 / canvas.scale.min(1.0);
                for r in spans(f.cursor, f.cursor + f.preedit.0.len()) {
                    if !f.preedit.0.is_empty() {
                        let under = canvas.scaled(Rect { y: area.y + area.h - 2.0, h: thin, ..r });
                        canvas.fill(under, [0.0; 4], clip, |_, _| style.color);
                    }
                }
                let caret = Rect { x: left + cursor_x(lines, f.place(cursor)), w: thin, ..area };
                let (lines, hint) = (lines.clone(), f.placeholder.clone());
                if focused && (chosen.is_empty() || !f.preedit.0.is_empty()) {
                    let color = style.caret_color.unwrap_or(style.color);
                    let caret = canvas.scaled(caret);
                    canvas.fill(caret, [0.0; 4], clip, |_, _| color);
                }
                if shown.is_empty() && !hint.is_empty() {
                    let hint = self.fonts.get().layout(&hint, &[], &placeholder, None);
                    let color = placeholder.color.fade(placeholder.opacity);
                    canvas.text(&self.fonts, &hint, (text_left(area, &hint), area.y), color, clip);
                } else {
                    canvas.text(&self.fonts, &lines, (left, area.y), style.color, clip);
                }
            }
            Kind::Scroll { offset, content } => {
                inner_clip = clip.overlap(&canvas.scaled(area));
                bar = scroll_bar(area, *offset, *content);
            }
            Kind::Box { .. } | Kind::Flow { .. } | Kind::Button { .. } => {}
        }
        canvas.drawings(&below, corner, inner_clip);
        for c in self.node(id).children.clone() {
            self.paint_node(c, canvas, inner_clip);
        }
        canvas.drawings(&above, corner, inner_clip);
        if let Some(bar) = bar {
            let look = Style { background: style.color.fade(0.3), radius: Sides([2.0; 4]), ..Style::default() };
            canvas.decorate(bar, &look, inner_clip, &|_| None);
        }
        if let Some(corners) = corners {
            canvas.cut_corners(&corners);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images() {
        let red = 0xffff0000;
        let image = Image::new(2, 1, vec![red, 0x80000080]).unwrap();
        assert!(Image::new(2, 2, vec![0; 3]).is_none() && Image::new(0, 0, vec![]).is_none());
        // Twice as large, and what is too wide is cut off on both sides.
        let c = cover(&image, 2, 2);
        assert_eq!((c.width(), c.height()), (2, 2));
        let c = cover(&image, 4, 2);
        assert_eq!((c.pixels()[0], c.pixels()[4]), (red, red));
        // Half see-through blue on white.
        assert_eq!(over(0x80000080, 0xffffffff), 0xff7f7fff);
        assert_eq!(over(0, 0x12345678), 0x12345678);
        // At its own size, partly outside of the canvas.
        let mut pixels = vec![0xffffffff; 4];
        let mut canvas = Canvas { pixels: &mut pixels, width: 2, height: 2, scale: 1.0 };
        let all = Rect { x: -9.0, y: -9.0, w: 99.0, h: 99.0 };
        canvas.copy(
            Rect { x: -1.0, y: 1.0, w: 2.0, h: 1.0 },
            Rect { x: -1.0, y: 1.0, w: 2.0, h: 1.0 }.overlap(&all),
            &image,
        );
        assert_eq!(pixels, [0xffffffff, 0xffffffff, 0xff7f7fff, 0xffffffff]);
        // All in one color.
        let blue = Style { image_color: Some(Color::rgb8(0, 0, 255)), ..Style::default() };
        let mut canvas = Canvas { pixels: &mut pixels, width: 2, height: 2, scale: 1.0 };
        canvas.image(Rect { x: 0.0, y: 0.0, w: 2.0, h: 1.0 }, &blue, &image, false, all);
        assert_eq!(pixels[..2], [0xff0000ff, 0xff7f7fff]);
    }
}
