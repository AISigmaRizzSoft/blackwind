// SPDX-License-Identifier: MIT
//! The RENDER extension: drawing with transparency, which is how toolkits put
//! text and nearly everything else on screen.
//!
//! Colors are 0xAARRGGBB with the color multiplied by alpha, and arithmetic
//! rounds the way others do it, so that apps look the same here.
use crate::draw::Target;
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::{read_image, Shared, Surface};
use bw_abi::{keep, In, Keep, Out, State};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use x11rb_protocol::protocol::render::*;
use x11rb_protocol::protocol::xproto;
use x11rb_protocol::protocol::Request as R;

pub const ARGB: u32 = 0x30;
pub const RGB: u32 = 0x31;
pub const A8: u32 = 0x32;
pub const A4: u32 = 0x33;
pub const A1: u32 = 0x34;

const BAD_FORMAT: u8 = RENDER.error;
const BAD_PICTURE: u8 = RENDER.error + 1;
const BAD_OP: u8 = RENDER.error + 2;
const BAD_GLYPHSET: u8 = RENDER.error + 3;
const BAD_GLYPH: u8 = RENDER.error + 4;
/// Pixels in one set of glyphs.
const MAX_GLYPHS: usize = 64 << 20;

#[derive(Clone)]
enum Source {
    Drawable(u32),
    /// The app may free the pixmap and go on using the picture.
    Pixmap(Shared),
    Solid(u32),
    Gradient(Rc<Gradient>),
}

keep!(
    enum Source {
        Drawable(id),
        Pixmap(pixmap),
        Solid(color),
        Gradient(gradient),
    }
);

struct Gradient {
    shape: Shape,
    /// Position, and the color without alpha multiplied in.
    stops: Vec<(f32, [f32; 4])>,
}

keep!(struct Gradient { shape, stops });

enum Shape {
    Linear([f64; 2], [f64; 2]),
    /// Each with a radius.
    Radial([f64; 3], [f64; 3]),
    Conical([f64; 2], f64),
}

keep!(
    enum Shape {
        Linear(from, to),
        Radial(inner, outer),
        Conical(center, angle),
    }
);

#[derive(Clone)]
pub struct Picture {
    source: Source,
    format: u32,
    repeat: Repeat,
    /// In 1/65536.
    transform: Option<[i64; 9]>,
    smooth: bool,
    by_component: bool,
    inferiors: bool,
    pub clip: Option<Region>,
    clip_at: (i32, i32),
}

keep!(struct Picture { source, format, repeat as u32, transform, smooth, by_component, inferiors, clip, clip_at });

struct Glyph {
    info: Glyphinfo,
    image: Rc<Surface>,
}

impl Keep for Glyph {
    fn write(&self, out: &mut Out) -> State {
        let i = &self.info;
        State::List(vec![
            (i.width, i.height).write(out),
            [i.x, i.y, i.x_off, i.y_off].write(out),
            self.image.write(out),
        ])
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        let ((width, height), [x, y, x_off, y_off], image) = Keep::read(state, from)?;
        Ok(Glyph { info: Glyphinfo { width, height, x, y, x_off, y_off }, image })
    }
}

pub struct GlyphSet {
    format: u32,
    glyphs: HashMap<u32, Glyph>,
    pixels: usize,
}

keep!(struct GlyphSet { format, glyphs, pixels });

fn depth_of(format: u32) -> Res<u8> {
    Ok(match format {
        ARGB => 32,
        RGB => 24,
        A8 => 8,
        A4 => 4,
        A1 => 1,
        _ => return Err(Fail(BAD_FORMAT, format)),
    })
}

// Arithmetic with bytes, where 255 is one.

fn mul(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

fn scale(p: u32, by: u32) -> u32 {
    if by == 255 {
        return p;
    }
    // Two at a time.
    let half = |v: u32| {
        let t = (v & 0xff00ff) * by + 0x800080;
        ((t + (t >> 8 & 0xff00ff)) >> 8) & 0xff00ff
    };
    half(p) | half(p >> 8) << 8
}

fn add(a: u32, b: u32) -> u32 {
    let half = |a: u32, b: u32| {
        let t = (a & 0xff00ff) + (b & 0xff00ff);
        (t | (0x1000100 - (t >> 8 & 0xff00ff))) & 0xff00ff
    };
    half(a, b) | half(a >> 8, b >> 8) << 8
}

fn each(f: impl Fn(u32) -> u32) -> u32 {
    [0, 8, 16, 24].iter().fold(0, |p, s| p | f(*s).min(255) << s)
}

fn load(p: u32, format: u32) -> u32 {
    match format {
        ARGB => p,
        RGB => p | 0xff00_0000,
        A8 => p << 24,
        A4 => ((p & 15) * 17) << 24,
        _ => (p & 1) * 0xff00_0000,
    }
}

fn store(p: u32, format: u32) -> u32 {
    match format {
        ARGB => p,
        RGB => p & 0xff_ffff,
        A8 => p >> 24,
        A4 => p >> 28,
        _ => p >> 31,
    }
}

/// How much of the source and of what was there is kept, by the alpha of the
/// other one.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Zero,
    One,
    Alpha,
    Rest,
}

impl Part {
    fn of(self, alpha: u32) -> u32 {
        match self {
            Part::Zero => 0,
            Part::One => 255,
            Part::Alpha => alpha,
            Part::Rest => 255 - alpha,
        }
    }
}

fn parts(op: PictOp) -> Option<(Part, Part)> {
    use Part::*;
    Some(match op {
        PictOp::CLEAR => (Zero, Zero),
        PictOp::SRC => (One, Zero),
        PictOp::DST => (Zero, One),
        PictOp::OVER => (One, Rest),
        PictOp::OVER_REVERSE => (Rest, One),
        PictOp::IN => (Alpha, Zero),
        PictOp::IN_REVERSE => (Zero, Alpha),
        PictOp::OUT => (Rest, Zero),
        PictOp::OUT_REVERSE => (Zero, Rest),
        PictOp::ATOP => (Alpha, Rest),
        PictOp::ATOP_REVERSE => (Rest, Alpha),
        PictOp::XOR => (Rest, Rest),
        PictOp::ADD | PictOp::SATURATE => (One, One),
        _ => return None,
    })
}

/// Put one pixel on another. The mask has a value for each component.
fn blend(op: PictOp, (keep_s, keep_d): (Part, Part), s: u32, mask: Option<u32>, d: u32) -> u32 {
    let da = d >> 24;
    let Some(m) = mask else {
        let sa = s >> 24;
        if op == PictOp::OVER {
            return if sa == 255 { s } else { add(s, scale(d, 255 - sa)) };
        }
        let mut s = s;
        if op == PictOp::SATURATE && sa > 255 - da {
            let by = ((255 - da) * 255 + sa / 2) / sa;
            s = scale(s, by.min(255));
        }
        return add(scale(s, keep_s.of(da)), scale(d, keep_d.of(sa)));
    };
    let sa = s >> 24;
    each(|shift| {
        let (s, m, d) = (s >> shift & 255, m >> shift & 255, d >> shift & 255);
        let (s, sa) = (mul(s, m), mul(sa, m));
        mul(s, keep_s.of(da)) + mul(d, keep_d.of(sa))
    })
}

/// A place to read pixels from.
enum Reader {
    Solid(u32),
    Pixels { surface: Shared, x: i32, y: i32, w: i32, h: i32, format: u32, repeat: Repeat, how: How },
    Gradient(Rc<Gradient>, Repeat, Option<[i64; 9]>),
}

enum How {
    Direct,
    Near([i64; 9]),
    Smooth([i64; 9]),
}

/// Where the middle of a pixel comes from, in 1/65536.
fn transformed(m: &[i64; 9], x: i32, y: i32) -> Option<(i64, i64)> {
    let (x, y) = (((x as i128) << 16) + 0x8000, ((y as i128) << 16) + 0x8000);
    let row = |i: usize| m[i] as i128 * x + m[i + 1] as i128 * y + m[i + 2] as i128 * 65536;
    let limit = |v: i128| ((v + 0x8000) >> 16).clamp(-1 << 40, 1 << 40) as i64;
    let w = row(6);
    if w == 1 << 32 {
        return Some((limit(row(0)), limit(row(3))));
    }
    if w == 0 {
        return None;
    }
    let part = |v: i128| ((v as f64 / w as f64) * 65536.0).round().clamp(-1e12, 1e12) as i64;
    Some((part(row(0)), part(row(3))))
}

/// Which pixel to use for one that may be outside.
fn wrap(v: i64, size: i32, repeat: Repeat) -> Option<i32> {
    let n = size as i64;
    if (0..n).contains(&v) {
        return Some(v as i32);
    }
    let v = match repeat {
        Repeat::NORMAL => v.rem_euclid(n),
        Repeat::PAD => v.clamp(0, n - 1),
        Repeat::REFLECT => {
            let v = v.rem_euclid(2 * n);
            if v < n {
                v
            } else {
                2 * n - 1 - v
            }
        }
        _ => return None,
    };
    Some(v as i32)
}

impl Reader {
    fn is_opaque(&self) -> bool {
        matches!(self, Reader::Solid(c) if c >> 24 == 255)
    }

    /// Read a row of pixels.
    fn read(&self, x: i32, y: i32, out: &mut [u32]) {
        match self {
            Reader::Solid(c) => out.fill(*c),
            Reader::Pixels { surface, x: left, y: top, w, h, format, repeat, how } => {
                let s = surface.borrow();
                let get = |x: i64, y: i64| match (wrap(x, *w, *repeat), wrap(y, *h, *repeat)) {
                    (Some(x), Some(y)) => load(s.row(top + y)[(left + x) as usize], *format),
                    _ => 0,
                };
                match how {
                    How::Direct => {
                        let Some(y) = wrap(y as i64, *h, *repeat) else { return out.fill(0) };
                        let row = &s.row(top + y)[*left as usize..(left + w) as usize];
                        if x >= 0 && x as usize + out.len() <= row.len() {
                            let from = &row[x as usize..][..out.len()];
                            return out.iter_mut().zip(from).for_each(|(o, p)| *o = load(*p, *format));
                        }
                        for (i, o) in out.iter_mut().enumerate() {
                            *o = wrap(x as i64 + i as i64, *w, *repeat).map_or(0, |x| load(row[x as usize], *format));
                        }
                    }
                    How::Near(m) => {
                        for (i, o) in out.iter_mut().enumerate() {
                            let at = transformed(m, x + i as i32, y);
                            *o = at.map_or(0, |(x, y)| get((x - 1) >> 16, (y - 1) >> 16));
                        }
                    }
                    How::Smooth(m) => {
                        for (i, o) in out.iter_mut().enumerate() {
                            let Some((x, y)) = transformed(m, x + i as i32, y) else {
                                *o = 0;
                                continue;
                            };
                            let (x, y) = (x - 0x8000, y - 0x8000);
                            // Seven bits, as others do.
                            let part = |v: i64| ((v >> 9 & 127) << 1) as u32;
                            let (dx, dy, x, y) = (part(x), part(y), x >> 16, y >> 16);
                            let (a, b, c, d) = (get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1));
                            *o = each(|s| {
                                let v = |p: u32| p >> s & 255;
                                let (nx, ny) = (256 - dx, 256 - dy);
                                (v(a) * nx * ny + v(b) * dx * ny + v(c) * nx * dy + v(d) * dx * dy) >> 16
                            });
                        }
                    }
                }
            }
            Reader::Gradient(g, repeat, m) => {
                for (i, o) in out.iter_mut().enumerate() {
                    let one = [65536, 0, 0, 0, 65536, 0, 0, 0, 65536];
                    let at = transformed(m.as_ref().unwrap_or(&one), x + i as i32, y);
                    let at = at.and_then(|(x, y)| g.position(x as f64 / 65536.0, y as f64 / 65536.0, *repeat));
                    *o = at.map_or(0, |t| g.color(t, *repeat));
                }
            }
        }
    }
}

impl Gradient {
    fn position(&self, x: f64, y: f64, repeat: Repeat) -> Option<f64> {
        match self.shape {
            Shape::Linear(a, b) => {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let length = dx * dx + dy * dy;
                Some(if length == 0.0 { 0.0 } else { ((x - a[0]) * dx + (y - a[1]) * dy) / length })
            }
            Shape::Radial(a, b) => {
                // The largest t where a circle between the two goes through
                // this point.
                let (dx, dy, dr) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
                let (px, py) = (x - a[0], y - a[1]);
                let qa = dx * dx + dy * dy - dr * dr;
                let qb = px * dx + py * dy + a[2] * dr;
                let qc = px * px + py * py - a[2] * a[2];
                let good = |t: f64| {
                    (a[2] + t * dr >= 0.0 && (repeat != Repeat::NONE || (0.0..=1.0).contains(&t))).then_some(t)
                };
                if qa == 0.0 {
                    return if qb == 0.0 { None } else { good(qc / (2.0 * qb)) };
                }
                let root = qb * qb - qa * qc;
                if root < 0.0 {
                    return None;
                }
                let (t0, t1) = ((qb + root.sqrt()) / qa, (qb - root.sqrt()) / qa);
                good(t0.max(t1)).or_else(|| good(t0.min(t1)))
            }
            Shape::Conical(c, angle) => {
                let turn = (y - c[1]).atan2(x - c[0]) / std::f64::consts::TAU + angle / 360.0;
                Some(1.0 - turn.rem_euclid(1.0))
            }
        }
    }

    fn color(&self, t: f64, repeat: Repeat) -> u32 {
        let t = match repeat {
            Repeat::NORMAL => t.rem_euclid(1.0),
            Repeat::REFLECT => {
                let t = t.rem_euclid(2.0);
                if t > 1.0 {
                    2.0 - t
                } else {
                    t
                }
            }
            Repeat::PAD => t,
            _ if !(0.0..=1.0).contains(&t) => return 0,
            _ => t,
        } as f32;
        let i = self.stops.partition_point(|s| s.0 <= t);
        let c = match (i.checked_sub(1).map(|i| &self.stops[i]), self.stops.get(i)) {
            (Some(a), Some(b)) => {
                let part = (t - a.0) / (b.0 - a.0);
                std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * part)
            }
            (Some(s), None) | (None, Some(s)) => s.1,
            (None, None) => return 0,
        };
        let byte = |v: f32| (v * 255.0 + 0.5) as u32;
        byte(c[3]) << 24 | byte(c[0] * c[3]) << 16 | byte(c[1] * c[3]) << 8 | byte(c[2] * c[3])
    }
}

/// Everything about one drawing operation, with positions of the source and the
/// mask that go with the corner of `area`.
struct Job<'a> {
    op: PictOp,
    source: (&'a Reader, i32, i32),
    mask: Option<(&'a Reader, i32, i32)>,
    by_component: bool,
    /// On the surface.
    area: Rect,
}

fn composite(to: &mut Surface, format: u32, clip: &Region, job: &Job) -> Res {
    let Some(parts) = parts(job.op) else { return Err(Fail(BAD_OP, u8::from(job.op) as u32)) };
    let (mut source, mut mask) = (vec![], vec![]);
    for r in clip.within(&job.area).rects() {
        let n = r.w() as usize;
        source.resize(n, 0);
        mask.resize(n, 0);
        let (dx, dy) = (r.x0 - job.area.x0, r.y0 - job.area.y0);
        let (reader, x, y) = job.source;
        let fixed = matches!(reader, Reader::Solid(_));
        if fixed {
            reader.read(0, 0, &mut source);
        }
        let plain =
            job.mask.is_none() && (job.op == PictOp::SRC || job.op == PictOp::OVER && reader.is_opaque() && fixed);
        for i in 0..r.h() {
            if !fixed {
                reader.read(x + dx, y + dy + i, &mut source);
            }
            if let Some((reader, x, y)) = job.mask {
                reader.read(x + dx, y + dy + i, &mut mask);
            }
            let row = &mut to.row_mut(r.y0 + i)[r.x0 as usize..r.x1 as usize];
            if plain {
                row.iter_mut().zip(&source).for_each(|(d, s)| *d = store(*s, format));
                continue;
            }
            for ((d, s), m) in row.iter_mut().zip(&source).zip(&mask) {
                let old = load(*d, format);
                let new = match (&job.mask, job.by_component) {
                    (None, _) => blend(job.op, parts, *s, None, old),
                    // Nothing happens there, and there is a lot of that.
                    (Some(_), _) if *m == 0 && parts.1.of(0) == 255 && job.op != PictOp::SATURATE => continue,
                    (Some(_), true) => blend(job.op, parts, *s, Some(*m), old),
                    (Some(_), false) => blend(job.op, parts, scale(*s, m >> 24), None, old),
                };
                *d = store(new, format);
            }
        }
    }
    Ok(())
}

// Shapes with smooth edges. Each pixel is 15 lines of 17 points.

const LINES: i64 = 15;
const POINTS: i64 = 17;
const LINE: i64 = 65536 / LINES;
const FIRST_LINE: i64 = (65536 - (LINES - 1) * LINE) / 2;
const POINT: i64 = 65536 / POINTS;
const FIRST_POINT: i64 = (65536 - (POINTS - 1) * POINT) / 2;

type Line = [i64; 4];

/// Where a line is at a height, rounded away from its start.
fn cross(l: &Line, y: i64) -> i64 {
    let (dx, dy) = (l[2] - l[0], l[3] - l[1]);
    if dy <= 0 {
        return l[0];
    }
    let far = (dx.abs() as i128 * (y - l[1]) as i128 + dy as i128 - 1).div_euclid(dy as i128);
    // Far beyond anything that can be drawn on.
    l[0] + dx.signum() * far.clamp(-1 << 40, 1 << 40) as i64
}

fn downward(l: Line) -> Line {
    if l[1] > l[3] {
        [l[2], l[3], l[0], l[1]]
    } else {
        l
    }
}

/// Add the area between two lines to a mask, whose corner is at `at`.
fn add_trapezoid(mask: &mut Surface, at: (i32, i32), top: i64, bottom: i64, left: Line, right: Line) {
    let (left, right) = (downward(left), downward(right));
    let first = top.max((at.1 as i64) << 16) >> 16;
    let last = ((bottom - 1) >> 16).min(at.1 as i64 + mask.h as i64 - 1);
    let start = (at.0 as i64) << 16;
    let end = start + ((mask.w as i64) << 16);
    let points = |v: i64| ((v & 0xffff) + FIRST_POINT) / POINT;
    for row in first..=last {
        let pixels = mask.row_mut((row - at.1 as i64) as i32);
        for i in 0..LINES {
            let y = (row << 16) + FIRST_LINE + i * LINE;
            if y < top || y >= bottom {
                continue;
            }
            let (x0, x1) = (cross(&left, y).clamp(start, end), cross(&right, y).clamp(start, end));
            if x1 <= x0 {
                continue;
            }
            let (p0, p1) = (((x0 - start) >> 16) as usize, ((x1 - start) >> 16) as usize);
            let mut more = |p: usize, n: i64| {
                if let Some(v) = pixels.get_mut(p) {
                    *v = (*v + n as u32).min(255);
                }
            };
            if p0 == p1 {
                more(p0, points(x1) - points(x0));
                continue;
            }
            more(p0, POINTS - points(x0));
            (p0 + 1..p1).for_each(|p| more(p, POINTS));
            more(p1, points(x1));
        }
    }
}

/// Where a trapezoid can have pixels.
fn trapezoid_bounds(t: &Trapezoid) -> Rect {
    let floor = |v: i64| (v >> 16).clamp(-40_000, 40_000) as i32;
    let lines = [line(&t.left), line(&t.right)];
    let xs = lines.map(|l| [cross(&downward(l), t.top as i64), cross(&downward(l), t.bottom as i64)]).concat();
    let (x0, x1) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
    Rect { x0: floor(x0), y0: floor(t.top as i64), x1: floor(x1) + 1, y1: floor(t.bottom as i64) + 1 }
}

fn line(l: &Linefix) -> Line {
    [l.p1.x, l.p1.y, l.p2.x, l.p2.y].map(|v| v as i64)
}

/// A triangle as two trapezoids.
fn halves(t: &Triangle) -> Vec<Trapezoid> {
    let mut p = [t.p1, t.p2, t.p3];
    p.sort_by_key(|p| (p.y, p.x));
    let [a, b, c] = p;
    let long = Linefix { p1: a, p2: c };
    // Which side the middle one is on.
    let by = |v: Fixed, w: Fixed| v as i128 - w as i128;
    let side = by(c.x, a.x) * by(b.y, a.y) - by(c.y, a.y) * by(b.x, a.x);
    let half = |p1: Pointfix, p2: Pointfix| {
        let short = Linefix { p1, p2 };
        let (left, right) = if side > 0 { (short, long) } else { (long, short) };
        Trapezoid { top: p1.y, bottom: p2.y, left, right }
    };
    [half(a, b), half(b, c)].into_iter().filter(|t| t.bottom > t.top).collect()
}

fn solid(c: Color) -> u32 {
    let b = |v: u16| (v >> 8) as u32;
    b(c.alpha) << 24 | b(c.red) << 16 | b(c.green) << 8 | b(c.blue)
}

fn plain(source: Source, format: u32) -> Picture {
    Picture {
        source,
        format,
        repeat: Repeat::NONE,
        transform: None,
        smooth: false,
        by_component: false,
        inferiors: false,
        clip: None,
        clip_at: (0, 0),
    }
}

fn mask_reader(mask: Surface, format: u32) -> Reader {
    let (w, h) = (mask.w, mask.h);
    let surface = Rc::new(RefCell::new(mask));
    Reader::Pixels { surface, x: 0, y: 0, w, h, format, repeat: Repeat::NONE, how: How::Direct }
}

impl Server {
    pub fn picture(&self, id: u32) -> Res<&Picture> {
        match self.things.get(&id) {
            Some(Thing::Picture(p)) => Ok(p),
            _ => Err(Fail(BAD_PICTURE, id)),
        }
    }

    pub fn picture_mut(&mut self, id: u32) -> Res<&mut Picture> {
        match self.things.get_mut(&id) {
            Some(Thing::Picture(p)) => Ok(p),
            _ => Err(Fail(BAD_PICTURE, id)),
        }
    }

    pub fn set_picture_clip(&mut self, id: u32, clip: Option<Region>, x: i32, y: i32) -> Res {
        let p = self.picture_mut(id)?;
        (p.clip, p.clip_at) = (clip, (x, y));
        Ok(())
    }

    /// Prepare reading from a picture. `to` is what is drawn on at the same
    /// time.
    fn reader(&self, c: u32, id: u32, to: &Shared) -> Res<Reader> {
        let p = self.picture(id)?;
        let (surface, x, y, w, h) = match &p.source {
            Source::Solid(color) => return Ok(Reader::Solid(*color)),
            Source::Gradient(g) => return Ok(Reader::Gradient(g.clone(), p.repeat, p.transform)),
            Source::Pixmap(s) => {
                crate::gpu::pulled(s);
                let (w, h) = (s.borrow().w, s.borrow().h);
                (s.clone(), 0, 0, w, h)
            }
            Source::Drawable(id) => {
                let w = self.windows.get(id).ok_or(Fail(BAD_DRAWABLE, *id))?;
                if !self.may_watch(c, *id) {
                    return Err(Fail(BAD_ACCESS, *id));
                }
                let t = self.target(*id, true)?;
                // Only what is inside of the pixels of the top.
                let area = Rect::new(t.x, t.y, w.w, w.h);
                if t.surface.borrow().bounds().meet(&area) != area {
                    // Windows can be far larger than the one they are in.
                    if w.w as i64 * w.h as i64 > 32 << 20 {
                        return Err(Fail(BAD_ALLOC, *id));
                    }
                    let mut part = Surface::new(w.w, w.h, w.depth);
                    let all = part.bounds().into();
                    crate::surface::copy(&mut part, &all, &t.surface.borrow(), -t.x, -t.y, crate::surface::Mode::COPY);
                    (Rc::new(RefCell::new(part)), 0, 0, w.w, w.h)
                } else {
                    (t.surface, t.x, t.y, w.w, w.h)
                }
            }
        };
        if w == 1 && h == 1 && p.repeat != Repeat::NONE {
            return Ok(Reader::Solid(load(surface.borrow().get(x, y), p.format)));
        }
        let surface = if Rc::ptr_eq(&surface, to) {
            let s = surface.borrow();
            Rc::new(RefCell::new(s.part(s.bounds())))
        } else {
            surface
        };
        let how = match p.transform {
            None => How::Direct,
            Some(m) if p.smooth => How::Smooth(m),
            Some(m) => How::Near(m),
        };
        Ok(Reader::Pixels { surface, x, y, w, h, format: p.format, repeat: p.repeat, how })
    }

    /// Where to draw for a picture.
    fn picture_target(&self, id: u32) -> Res<(Target, u32)> {
        let p = self.picture(id)?;
        let mut t = match &p.source {
            Source::Drawable(d) => self.target(*d, p.inferiors)?,
            Source::Pixmap(s) => {
                let clip = s.borrow().bounds().into();
                Target { surface: s.clone(), x: 0, y: 0, clip, depth: s.borrow().depth, top: None }
            }
            _ => return Err(Fail(BAD_DRAWABLE, id)),
        };
        if let Some(c) = &p.clip {
            t.clip = t.clip.meet(&c.moved(t.x + p.clip_at.0, t.y + p.clip_at.1));
        }
        Ok((t, p.format))
    }

    fn check_op(op: PictOp) -> Res {
        parts(op).map(drop).ok_or(Fail(BAD_OP, u8::from(op) as u32))
    }

    fn composite(&mut self, c: u32, r: CompositeRequest) -> Res {
        let (t, format) = self.picture_target(r.dst)?;
        let source = self.reader(c, r.src, &t.surface)?;
        let mask = if r.mask == 0 { None } else { Some(self.reader(c, r.mask, &t.surface)?) };
        let by_component = r.mask != 0 && self.picture(r.mask)?.by_component;
        let job = Job {
            op: r.op,
            source: (&source, r.src_x as i32, r.src_y as i32),
            mask: mask.as_ref().map(|m| (m, r.mask_x as i32, r.mask_y as i32)),
            by_component,
            area: Rect::new(t.x + r.dst_x as i32, t.y + r.dst_y as i32, r.width as i32, r.height as i32),
        };
        composite(&mut t.surface.borrow_mut(), format, &t.clip, &job)?;
        let area = job.area;
        self.drew(&t, &area);
        Ok(())
    }

    fn fill_picture(&mut self, r: FillRectanglesRequest) -> Res {
        let (t, format) = self.picture_target(r.dst)?;
        let source = Reader::Solid(solid(r.color));
        for q in r.rects.iter() {
            let area = Rect::new(t.x + q.x as i32, t.y + q.y as i32, q.width as i32, q.height as i32);
            let job = Job { op: r.op, source: (&source, 0, 0), mask: None, by_component: false, area };
            composite(&mut t.surface.borrow_mut(), format, &t.clip, &job)?;
        }
        self.drew(&t, &t.clip.bounds());
        Ok(())
    }

    /// Draw a source through shapes. Its corner goes with `first`.
    #[allow(clippy::too_many_arguments)]
    fn shapes(
        &mut self,
        c: u32,
        op: PictOp,
        src: u32,
        dst: u32,
        mask_format: u32,
        (src_x, src_y): (i16, i16),
        first: Pointfix,
        shapes: Vec<Vec<Trapezoid>>,
    ) -> Res {
        Self::check_op(op)?;
        let (t, format) = self.picture_target(dst)?;
        let source = self.reader(c, src, &t.surface)?;
        let from = (src_x as i32 - (first.x >> 16), src_y as i32 - (first.y >> 16));
        let sharp = mask_format == A1;
        // With a mask they are all added up first.
        let groups = if mask_format == 0 { shapes } else { vec![shapes.concat()] };
        let visible = t.clip.bounds().moved(-t.x, -t.y);
        for traps in groups {
            let good = |t: &&Trapezoid| t.bottom > t.top && t.left.p1.y != t.left.p2.y && t.right.p1.y != t.right.p2.y;
            let traps: Vec<&Trapezoid> = traps.iter().filter(good).collect();
            let bounds = traps.iter().map(|t| trapezoid_bounds(t)).reduce(|a, b| Rect {
                x0: a.x0.min(b.x0),
                y0: a.y0.min(b.y0),
                x1: a.x1.max(b.x1),
                y1: a.y1.max(b.y1),
            });
            let area = bounds.unwrap_or_default().meet(&visible);
            if area.is_empty() {
                continue;
            }
            let mut mask = Surface::new(area.w(), area.h(), 8);
            for t in traps {
                add_trapezoid(
                    &mut mask,
                    (area.x0, area.y0),
                    t.top as i64,
                    t.bottom as i64,
                    line(&t.left),
                    line(&t.right),
                );
            }
            if sharp {
                mask.pixels.iter_mut().for_each(|p| *p = if *p > 127 { 255 } else { 0 });
            }
            let mask = mask_reader(mask, A8);
            let job = Job {
                op,
                source: (&source, from.0 + area.x0, from.1 + area.y0),
                mask: Some((&mask, 0, 0)),
                by_component: false,
                area: area.moved(t.x, t.y),
            };
            composite(&mut t.surface.borrow_mut(), format, &t.clip, &job)?;
        }
        self.drew(&t, &t.clip.bounds());
        Ok(())
    }

    // Glyphs.

    fn glyph_set(&self, id: u32) -> Res<Rc<RefCell<GlyphSet>>> {
        match self.things.get(&id) {
            Some(Thing::GlyphSet(g)) => Ok(g.clone()),
            _ => Err(Fail(BAD_GLYPHSET, id)),
        }
    }

    fn add_glyphs(&mut self, r: AddGlyphsRequest) -> Res {
        let set = self.glyph_set(r.glyphset)?;
        let mut set = set.borrow_mut();
        let depth = depth_of(set.format)?;
        let mut data = &r.data[..];
        for (id, info) in r.glyphids.iter().zip(r.glyphs.iter()) {
            let (w, h) = (info.width as usize, info.height as usize);
            let size = crate::surface::stride(w, crate::surface::bits_per_pixel(depth)) * h;
            let image = data.get(..size).and_then(|d| read_image(d, w, h, 0, depth));
            let image = Rc::new(image.ok_or(Fail(BAD_LENGTH, 0))?);
            data = &data[size..];
            set.pixels += w * h;
            if set.pixels > MAX_GLYPHS {
                return Err(Fail(BAD_ALLOC, 0));
            }
            if let Some(old) = set.glyphs.insert(*id, Glyph { info: *info, image }) {
                set.pixels -= old.image.pixels.len();
            }
        }
        Ok(())
    }

    fn free_glyphs(&mut self, r: FreeGlyphsRequest) -> Res {
        let set = self.glyph_set(r.glyphset)?;
        let mut set = set.borrow_mut();
        for id in r.glyphs.iter() {
            let old = set.glyphs.remove(id).ok_or(Fail(BAD_GLYPH, *id))?;
            set.pixels -= old.image.pixels.len();
        }
        Ok(())
    }

    /// `size` is how many bytes there are for each glyph.
    fn composite_glyphs(&mut self, c: u32, r: CompositeGlyphs32Request, size: usize) -> Res {
        Self::check_op(r.op)?;
        let (t, format) = self.picture_target(r.dst)?;
        let source = self.reader(c, r.src, &t.surface)?;
        let mut set = self.glyph_set(r.glyphset)?;
        // The images to draw, and where.
        let mut all: Vec<(Rc<Surface>, i32, i32, u32)> = vec![];
        let (mut x, mut y, mut first) = (0i32, 0i32, None);
        let mut rest = &r.glyphcmds[..];
        while let Some(head) = rest.get(..8) {
            rest = &rest[8..];
            let n = head[0] as usize;
            if n == 255 {
                set = self.glyph_set(u32::from_le_bytes(head[4..8].try_into().unwrap()))?;
                continue;
            }
            let short = |i: usize| i16::from_le_bytes([head[i], head[i + 1]]) as i32;
            (x, y) = (x.wrapping_add(short(4)), y.wrapping_add(short(6)));
            first.get_or_insert((x, y));
            let Some(ids) = rest.get(..n * size) else { return Err(Fail(BAD_LENGTH, 0)) };
            rest = &rest[(n * size).next_multiple_of(4).min(rest.len())..];
            let set = set.borrow();
            for id in ids.chunks_exact(size) {
                let id = id.iter().rev().fold(0, |n, b| n << 8 | *b as u32);
                // Others skip those that are missing too.
                let Some(g) = set.glyphs.get(&id) else { continue };
                let at = (x.wrapping_sub(g.info.x as i32), y.wrapping_sub(g.info.y as i32));
                if !g.image.pixels.is_empty() && at.0.abs() < 100_000 && at.1.abs() < 100_000 {
                    all.push((g.image.clone(), at.0, at.1, set.format));
                }
                (x, y) = (x.wrapping_add(g.info.x_off as i32), y.wrapping_add(g.info.y_off as i32));
            }
        }
        let first = first.unwrap_or((0, 0));
        let from = ((r.src_x as i32).wrapping_sub(first.0), (r.src_y as i32).wrapping_sub(first.1));
        let visible = t.clip.bounds().moved(-t.x, -t.y);
        let draw = |mask: Reader, by_component: bool, area: Rect, skip: (i32, i32)| {
            let job = Job {
                op: r.op,
                source: (&source, from.0.wrapping_add(area.x0), from.1.wrapping_add(area.y0)),
                mask: Some((&mask, skip.0, skip.1)),
                by_component,
                area: area.moved(t.x, t.y),
            };
            composite(&mut t.surface.borrow_mut(), format, &t.clip, &job)
        };
        if r.mask_format == 0 {
            for (image, x, y, format) in all {
                let area = Rect::new(x, y, image.w, image.h).meet(&visible);
                if !area.is_empty() {
                    let part = image.part(area.moved(-x, -y));
                    draw(mask_reader(part, format), format == ARGB, area, (0, 0))?;
                }
            }
        } else {
            depth_of(r.mask_format)?;
            // All in one mask, so that glyphs may overlap.
            let area = all.iter().map(|(i, x, y, _)| Rect::new(*x, *y, i.w, i.h).meet(&visible));
            let area = area.filter(|r| !r.is_empty()).reduce(|a, b| Rect {
                x0: a.x0.min(b.x0),
                y0: a.y0.min(b.y0),
                x1: a.x1.max(b.x1),
                y1: a.y1.max(b.y1),
            });
            if let Some(area) = area {
                let by_component = r.mask_format == ARGB;
                let mut mask = Surface::new(area.w(), area.h(), 32);
                for (image, x, y, format) in all {
                    let part = Rect::new(x, y, image.w, image.h).meet(&area);
                    if part.is_empty() {
                        continue;
                    }
                    for row in part.y0..part.y1 {
                        let from = &image.row(row - y)[(part.x0 - x) as usize..(part.x1 - x) as usize];
                        let to = &mut mask.row_mut(row - area.y0)[(part.x0 - area.x0) as usize..];
                        to.iter_mut().zip(from).for_each(|(m, p)| *m = add(*m, load(*p, format)));
                    }
                }
                draw(mask_reader(mask, ARGB), by_component, area, (0, 0))?;
            }
        }
        self.drew(&t, &t.clip.bounds());
        Ok(())
    }

    // Pictures.

    fn create_picture(&mut self, c: u32, r: CreatePictureRequest) -> Res {
        let depth = self.drawable_depth(r.drawable)?;
        if depth_of(r.format)? != depth {
            return Err(Fail(BAD_MATCH, r.format));
        }
        let source = match self.windows.contains_key(&r.drawable) {
            true => Source::Drawable(r.drawable),
            false => Source::Pixmap(self.pixmap(r.drawable)?),
        };
        let a = &r.value_list;
        let change = ChangePictureAux {
            repeat: a.repeat,
            clipxorigin: a.clipxorigin,
            clipyorigin: a.clipyorigin,
            clipmask: a.clipmask,
            subwindowmode: a.subwindowmode,
            componentalpha: a.componentalpha,
            ..Default::default()
        };
        let p = self.changed_picture(plain(source, r.format), &change)?;
        self.insert(c, r.pid, Thing::Picture(Box::new(p)))
    }

    fn changed_picture(&self, mut p: Picture, a: &ChangePictureAux) -> Res<Picture> {
        if let Some(r) = a.repeat {
            if u32::from(r) > 3 {
                return Err(Fail(BAD_VALUE, r.into()));
            }
            p.repeat = r;
        }
        let short = |v: i32| v as i16 as i32;
        p.clip_at.0 = a.clipxorigin.map_or(p.clip_at.0, short);
        p.clip_at.1 = a.clipyorigin.map_or(p.clip_at.1, short);
        p.inferiors = a.subwindowmode.map_or(p.inferiors, |m| m == xproto::SubwindowMode::INCLUDE_INFERIORS);
        p.by_component = a.componentalpha.map_or(p.by_component, |c| c != 0);
        match a.clipmask {
            Some(0) => p.clip = None,
            Some(m) => p.clip = Some(crate::draw::bitmap_region(&self.pixmap(m)?.borrow())),
            None => {}
        }
        Ok(p)
    }

    fn gradient(&mut self, c: u32, id: u32, shape: Shape, stops: &[Fixed], colors: &[Color]) -> Res {
        let sorted = stops.windows(2).all(|p| p[0] <= p[1]);
        if stops.is_empty() || stops.len() != colors.len() || !sorted {
            return Err(Fail(BAD_VALUE, stops.len() as u32));
        }
        let color = |c: &Color| [c.red, c.green, c.blue, c.alpha].map(|v| v as f32 / 65535.0);
        let stops = stops.iter().zip(colors).map(|(s, c)| (*s as f32 / 65536.0, color(c))).collect();
        let source = Source::Gradient(Rc::new(Gradient { shape, stops }));
        self.insert(c, id, Thing::Picture(Box::new(plain(source, ARGB))))
    }

    pub fn render(&mut self, c: u32, request: R) -> Res {
        let point = |p: Pointfix| [p.x as f64 / 65536.0, p.y as f64 / 65536.0];
        match request {
            R::RenderQueryVersion(_) => {
                self.reply(c, QueryVersionReply { sequence: 0, length: 0, major_version: 0, minor_version: 10 });
                Ok(())
            }
            R::RenderQueryPictFormats(_) => {
                self.reply(c, formats());
                Ok(())
            }
            R::RenderCreatePicture(r) => self.create_picture(c, r),
            R::RenderChangePicture(r) => {
                let new = self.changed_picture(self.picture(r.picture)?.clone(), &r.value_list)?;
                *self.picture_mut(r.picture)? = new;
                Ok(())
            }
            R::RenderSetPictureClipRectangles(r) => {
                let clip = Self::region_of(&r.rectangles)?;
                self.set_picture_clip(r.picture, Some(clip), r.clip_x_origin as i32, r.clip_y_origin as i32)
            }
            R::RenderFreePicture(r) => self.free(r.picture, BAD_PICTURE, |t| matches!(t, Thing::Picture(_))),
            R::RenderSetPictureTransform(r) => {
                let t = r.transform;
                let m = [
                    t.matrix11, t.matrix12, t.matrix13, t.matrix21, t.matrix22, t.matrix23, t.matrix31, t.matrix32,
                    t.matrix33,
                ];
                let m = m.map(|v| v as i64);
                let same = m == [65536, 0, 0, 0, 65536, 0, 0, 0, 65536];
                self.picture_mut(r.picture)?.transform = (!same).then_some(m);
                Ok(())
            }
            R::RenderSetPictureFilter(r) => {
                self.picture_mut(r.picture)?.smooth = match &*r.filter {
                    b"nearest" | b"fast" => false,
                    b"bilinear" | b"good" | b"best" => true,
                    _ => return Err(Fail(BAD_NAME, 0)),
                };
                Ok(())
            }
            R::RenderQueryFilters(r) => {
                self.drawable_depth(r.drawable)?;
                let names = ["nearest", "bilinear", "fast", "good", "best"];
                let filters = names.map(|n| xproto::Str { name: n.into() }).to_vec();
                // The last ones are other names for the first.
                let aliases = vec![0xffff, 0xffff, 0, 1, 1];
                self.reply(c, QueryFiltersReply { sequence: 0, length: 0, aliases, filters });
                Ok(())
            }
            R::RenderComposite(r) => self.composite(c, r),
            R::RenderFillRectangles(r) => self.fill_picture(r),
            R::RenderCreateSolidFill(r) => {
                let source = Source::Solid(solid(r.color));
                self.insert(c, r.picture, Thing::Picture(Box::new(plain(source, ARGB))))
            }
            R::RenderCreateLinearGradient(r) => {
                self.gradient(c, r.picture, Shape::Linear(point(r.p1), point(r.p2)), &r.stops, &r.colors)
            }
            R::RenderCreateRadialGradient(r) => {
                let circle = |p: Pointfix, r: Fixed| [point(p)[0], point(p)[1], r as f64 / 65536.0];
                let shape = Shape::Radial(circle(r.inner, r.inner_radius), circle(r.outer, r.outer_radius));
                self.gradient(c, r.picture, shape, &r.stops, &r.colors)
            }
            R::RenderCreateConicalGradient(r) => {
                let shape = Shape::Conical(point(r.center), r.angle as f64 / 65536.0);
                self.gradient(c, r.picture, shape, &r.stops, &r.colors)
            }
            R::RenderTrapezoids(r) => {
                let Some(first) = r.traps.first().map(|t| t.left.p1) else { return Ok(()) };
                let shapes = r.traps.iter().map(|t| vec![*t]).collect();
                self.shapes(c, r.op, r.src, r.dst, r.mask_format, (r.src_x, r.src_y), first, shapes)
            }
            R::RenderTriangles(r) => {
                let Some(first) = r.triangles.first().map(|t| t.p1) else { return Ok(()) };
                let shapes = r.triangles.iter().map(halves).collect();
                self.shapes(c, r.op, r.src, r.dst, r.mask_format, (r.src_x, r.src_y), first, shapes)
            }
            R::RenderTriStrip(r) => {
                let Some(first) = r.points.first().copied() else { return Ok(()) };
                let shape = |p: &[Pointfix]| halves(&Triangle { p1: p[0], p2: p[1], p3: p[2] });
                let shapes = r.points.windows(3).map(shape).collect();
                self.shapes(c, r.op, r.src, r.dst, r.mask_format, (r.src_x, r.src_y), first, shapes)
            }
            R::RenderTriFan(r) => {
                let Some(first) = r.points.first().copied() else { return Ok(()) };
                let shape = |p: &[Pointfix]| halves(&Triangle { p1: first, p2: p[0], p3: p[1] });
                let shapes = r.points[1..].windows(2).map(shape).collect();
                self.shapes(c, r.op, r.src, r.dst, r.mask_format, (r.src_x, r.src_y), first, shapes)
            }
            R::RenderAddTraps(r) => {
                let (t, format) = self.picture_target(r.picture)?;
                if format != A8 {
                    return Err(Fail(BAD_MATCH, r.picture));
                }
                for q in r.traps.iter() {
                    let side = |a: Fixed, b: Fixed| [a as i64, q.top.y as i64, b as i64, q.bot.y as i64];
                    let at = (-(r.x_off as i32), -(r.y_off as i32));
                    let (left, right) = (side(q.top.l, q.bot.l), side(q.top.r, q.bot.r));
                    let to = &mut t.surface.borrow_mut();
                    add_trapezoid(to, at, q.top.y as i64, q.bot.y as i64, left, right);
                }
                Ok(())
            }
            R::RenderCreateGlyphSet(r) => {
                depth_of(r.format)?;
                let set = GlyphSet { format: r.format, glyphs: HashMap::new(), pixels: 0 };
                self.insert(c, r.gsid, Thing::GlyphSet(Rc::new(RefCell::new(set))))
            }
            R::RenderReferenceGlyphSet(r) => {
                let set = self.glyph_set(r.existing)?;
                self.insert(c, r.gsid, Thing::GlyphSet(set))
            }
            R::RenderFreeGlyphSet(r) => self.free(r.glyphset, BAD_GLYPHSET, |t| matches!(t, Thing::GlyphSet(_))),
            R::RenderAddGlyphs(r) => self.add_glyphs(r),
            R::RenderFreeGlyphs(r) => self.free_glyphs(r),
            R::RenderCompositeGlyphs8(r) => {
                let r = CompositeGlyphs32Request {
                    op: r.op,
                    src: r.src,
                    dst: r.dst,
                    mask_format: r.mask_format,
                    glyphset: r.glyphset,
                    src_x: r.src_x,
                    src_y: r.src_y,
                    glyphcmds: r.glyphcmds,
                };
                self.composite_glyphs(c, r, 1)
            }
            R::RenderCompositeGlyphs16(r) => {
                let r = CompositeGlyphs32Request {
                    op: r.op,
                    src: r.src,
                    dst: r.dst,
                    mask_format: r.mask_format,
                    glyphset: r.glyphset,
                    src_x: r.src_x,
                    src_y: r.src_y,
                    glyphcmds: r.glyphcmds,
                };
                self.composite_glyphs(c, r, 2)
            }
            R::RenderCompositeGlyphs32(r) => self.composite_glyphs(c, r, 4),
            R::RenderCreateCursor(r) => {
                let p = self.picture(r.source)?;
                let format = p.format;
                let from = match &p.source {
                    Source::Pixmap(s) => s.clone(),
                    Source::Drawable(d) => self.pixmap(*d)?,
                    _ => return Err(Fail(BAD_MATCH, r.source)),
                };
                let bounds = from.borrow().bounds();
                let mut s = from.borrow().part(bounds);
                s.pixels.iter_mut().for_each(|p| *p = load(*p, format));
                self.insert_cursor(c, r.cid, crate::cursor::image(&s, (r.x as i32, r.y as i32)))
            }
            // It stays at the first picture.
            R::RenderCreateAnimCursor(r) => {
                let first = r.cursors.first().ok_or(Fail(BAD_VALUE, 0))?.cursor;
                let look = self.cursor(first)?.borrow().clone();
                self.insert_cursor(c, r.cid, look)
            }
            // No format has colors by number.
            R::RenderQueryPictIndexValues(r) => Err(Fail(BAD_MATCH, r.format)),
            other => self.xinput(c, other),
        }
    }
}

fn formats() -> QueryPictFormatsReply {
    let format = |id: u32, depth: u8, color: u16, alpha: (u16, u16)| Pictforminfo {
        id,
        type_: PictType::DIRECT,
        depth,
        direct: Directformat {
            red_shift: if color > 0 { 16 } else { 0 },
            red_mask: color,
            green_shift: if color > 0 { 8 } else { 0 },
            green_mask: color,
            blue_shift: 0,
            blue_mask: color,
            alpha_shift: alpha.0,
            alpha_mask: alpha.1,
        },
        colormap: 0,
    };
    let formats = vec![
        format(ARGB, 32, 255, (24, 255)),
        format(RGB, 24, 255, (0, 0)),
        format(A8, 8, 0, (0, 255)),
        format(A4, 4, 0, (0, 15)),
        format(A1, 1, 0, (0, 1)),
    ];
    let depth = |depth: u8, visuals: &[(u32, u32)]| Pictdepth {
        depth,
        visuals: visuals.iter().map(|(visual, format)| Pictvisual { visual: *visual, format: *format }).collect(),
    };
    let depths = vec![
        depth(24, &[(VISUAL, RGB), (VISUAL_SINGLE, RGB)]),
        depth(1, &[]),
        depth(4, &[]),
        depth(8, &[]),
        depth(16, &[]),
        depth(32, &[(VISUAL_ALPHA, ARGB)]),
    ];
    QueryPictFormatsReply {
        sequence: 0,
        length: 0,
        num_depths: depths.len() as u32,
        num_visuals: 3,
        formats,
        screens: vec![Pictscreen { fallback: RGB, depths }],
        subpixels: vec![SubPixel::UNKNOWN],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic() {
        let slow = |a: u32, b: u32| each(|s| mul(a >> s & 255, b));
        for (p, by) in [(0xff80_4001, 128), (0x1234_5678, 254), (0xffff_ffff, 1), (0x8000_00ff, 0)] {
            assert_eq!(scale(p, by), slow(p, by));
        }
        assert_eq!(add(0x80ff_0180, 0x8001_02ff), 0xffff_03ff);
        let over = |s, d| blend(PictOp::OVER, parts(PictOp::OVER).unwrap(), s, None, d);
        assert_eq!((over(0xff12_3456, 0xffff_ffff), over(0, 0x1234_5678)), (0xff12_3456, 0x1234_5678));
        assert_eq!(over(0x8080_0000, 0xff00_00ff), 0xff80_007f);
    }

    #[test]
    fn coverage() {
        let f = |v: f64| (v * 65536.0) as i64;
        let mut m = Surface::new(3, 2, 8);
        // Half a pixel in from the left, and one and a half down.
        let line = |x: f64| [f(x), 0, f(x), f(2.0)];
        add_trapezoid(&mut m, (0, 0), 0, f(1.5), line(0.5), line(2.0));
        assert_eq!((m.get(1, 0), m.get(2, 0)), (255, 0));
        assert!((m.get(0, 0) as i32 - 127).abs() < 9 && (m.get(1, 1) as i32 - 127).abs() < 9);
        // A triangle covers half of its square.
        let p = |x: f64, y: f64| Pointfix { x: f(x) as i32, y: f(y) as i32 };
        let mut m = Surface::new(8, 8, 8);
        for t in halves(&Triangle { p1: p(8.0, 0.0), p2: p(0.0, 8.0), p3: p(0.0, 0.0) }) {
            add_trapezoid(&mut m, (0, 0), t.top as i64, t.bottom as i64, super::line(&t.left), super::line(&t.right));
        }
        let sum: u32 = m.pixels.iter().sum();
        assert!((sum as i32 - 32 * 255).abs() < 300, "{sum}");
    }
}
