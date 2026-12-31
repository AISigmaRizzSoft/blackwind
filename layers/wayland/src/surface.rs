// SPDX-License-Identifier: MIT
//! Surfaces: what apps draw on. A window can consist of several, stacked as
//! subsurfaces; they are put together here so that the compositor only sees
//! whole windows.
//!
//! Pixels are copied out of the app's memory as soon as they are committed.
//! After that the app can do what it likes with its buffer.
use crate::earlier::{attached, maybe, object, objects, Globals};
use crate::gpu::{buffer_gone, Card, Pixels};
use crate::presentation::discard;
use crate::view::{Making, View};
use crate::{App, Id, State};
use bw_abi::keep;
use bwos::unix::AppMemory;
use bwwm::MAX_SIZE;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use wayland_protocols::wp::fractional_scale::v1::server::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback;
use wayland_protocols::wp::viewporter::server::wp_viewport::WpViewport;
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::{self, WlCompositor},
    wl_output::Transform,
    wl_region::{self, WlRegion},
    wl_shm::{self, Format, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_subcompositor::{self, WlSubcompositor},
    wl_subsurface::{self, WlSubsurface},
    wl_surface::{self, WlSurface},
};
use wayland_server::{
    backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

/// How deep subsurfaces may be nested. Limits recursion.
const MAX_DEPTH: usize = 16;
const MAX_SUBSURFACES: usize = 256;
const MAX_RECTS: usize = 1024;
/// Pixels one app may have in all its surfaces: 1 GiB.
const MAX_PIXELS: usize = 256 << 20;
const TOO_MANY: &str = "too many pixels in use";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
keep!(struct Rect { x, y, w, h });

impl Rect {
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        let (r, b) = (self.right().max(o.right()), self.bottom().max(o.bottom()));
        Rect { x, y, w: r.saturating_sub(x), h: b.saturating_sub(y) }
    }
    pub fn overlap(&self, o: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (r > x && b > y).then(|| Rect { x, y, w: r - x, h: b - y })
    }
}

const MAX_REGION_PIECES: usize = 8192;

fn outside(rect: Rect, cut: Rect) -> Vec<Rect> {
    let Some(overlap) = rect.overlap(&cut) else { return vec![rect] };
    let mut pieces = Vec::with_capacity(4);
    let mut add = |x, y, w, h| {
        if w > 0 && h > 0 {
            pieces.push(Rect { x, y, w, h });
        }
    };
    add(rect.x, rect.y, rect.w, overlap.y.saturating_sub(rect.y));
    add(rect.x, overlap.bottom(), rect.w, rect.bottom().saturating_sub(overlap.bottom()));
    add(rect.x, overlap.y, overlap.x.saturating_sub(rect.x), overlap.h);
    add(overlap.right(), overlap.y, rect.right().saturating_sub(overlap.right()), overlap.h);
    pieces
}

/// Bounds of an ordered add/subtract region, clipped to the surface content.
/// If a hostile region fragments into too many pieces, return a conservative
/// positive-rectangle bound rather than spend unbounded time or memory.
pub fn region_bounds(region: &Region, clip: Rect) -> Option<Rect> {
    let mut effective = Vec::<Rect>::new();
    for (add, rect) in region {
        let Some(rect) = rect.overlap(&clip) else { continue };
        if *add {
            let mut fresh = vec![rect];
            for existing in &effective {
                fresh = fresh.into_iter().flat_map(|part| outside(part, *existing)).collect();
                if fresh.len() + effective.len() > MAX_REGION_PIECES {
                    return region
                        .iter()
                        .filter(|(add, _)| *add)
                        .filter_map(|(_, r)| r.overlap(&clip))
                        .reduce(|a, b| a.union(&b));
                }
            }
            effective.extend(fresh);
        } else {
            effective = effective.into_iter().flat_map(|part| outside(part, rect)).collect();
            if effective.len() > MAX_REGION_PIECES {
                return region
                    .iter()
                    .filter(|(add, _)| *add)
                    .filter_map(|(_, r)| r.overlap(&clip))
                    .reduce(|a, b| a.union(&b));
            }
        }
    }
    effective.into_iter().reduce(|a, b| a.union(&b))
}

/// Rectangles added (true) or removed (false), in order.
pub type Region = Vec<(bool, Rect)>;

/// What a surface shows.
#[derive(Clone)]
pub struct Content {
    pub w: i32,
    pub h: i32,
    /// The client transform represented by `pixels`.
    transform: Transform,
    scale: i32,
    view: View,
    buffer_w: i32,
    buffer_h: i32,
    /// Full-resolution buffer pixels retained so a commit of only a
    /// scale, transform or view can reinterpret the current contents after the client releases it.
    raw: Option<Rc<Pixels>>,
    /// Ignore the top byte of each pixel.
    pub opaque: bool,
    pub pixels: Rc<Pixels>,
}
keep!(struct Content { w, h, transform with turned, scale, buffer_w, buffer_h, raw, opaque, pixels, view = View::default() });

pub mod turned {
    use super::Transform;
    use bw_abi::{In, Keep, Out, State};

    pub fn write(t: &Transform, out: &mut Out) -> State {
        (*t as u32).write(out)
    }
    pub fn read(state: &State, from: &mut In) -> Result<Transform, String> {
        Transform::try_from(u32::read(state, from)?).map_err(|_| "not a transform".into())
    }
}

impl Content {
    /// One line of pixels, with their transparency.
    pub fn row(&self, y: i32) -> Vec<u32> {
        let row = &self.pixels.get()[(y * self.w) as usize..][..self.w as usize];
        row.iter().map(|p| if self.opaque { p | 0xff000000 } else { *p }).collect()
    }
}

/// Changes that take effect together.
#[derive(Default)]
pub struct Changes {
    content: Option<Option<Content>>,
    input: Option<Option<Region>>,
    /// Pixels the client promises are opaque, in surface coordinates.
    opaque: Option<Option<Region>>,
    /// Buffer origin in surface-local coordinates.
    offset: Option<(i32, i32)>,
    frames: Vec<WlCallback>,
    pub feedback: Vec<WpPresentationFeedback>,
}
keep!(struct Changes { content, input, opaque, offset, frames with objects, feedback with objects = vec![] });

impl Changes {
    fn add(&mut self, newer: Changes) {
        self.content = newer.content.or(self.content.take());
        self.input = newer.input.or(self.input.take());
        self.opaque = newer.opaque.or(self.opaque.take());
        self.offset = newer.offset.or(self.offset.take());
        self.frames.extend(newer.frames);
        self.feedback.extend(newer.feedback);
    }
}

#[derive(Default, PartialEq)]
pub enum Role {
    #[default]
    None,
    Cursor,
    /// Has an entry in `State::windows`.
    Window,
    Sub {
        parent: Id,
        sync: bool,
    },
}
keep!(enum Role { None, Cursor, Window, Sub { parent, sync } });

pub struct Surface {
    pub resource: WlSurface,
    pub role: Role,
    pub content: Option<Content>,
    /// None takes input everywhere.
    input: Option<Region>,
    /// None means no pixels are known opaque. Otherwise the ordered region is
    /// applied in surface coordinates.
    opaque: Option<Region>,
    /// Where the current buffer begins in surface-local coordinates.
    content_at: (i32, i32),
    pub frames: Vec<WlCallback>,
    /// Asks when the content that is there now is on screen.
    pub feedback: Vec<WpPresentationFeedback>,
    /// A picture was replaced before the graphics card had finished it.
    pub hurry: bool,
    /// Subsurfaces from back to front, with their positions. Includes the
    /// surface itself, at zero.
    stack: Vec<(Id, i32, i32)>,
    /// The same, to take effect on the next commit.
    next_stack: Option<Vec<(Id, i32, i32)>>,

    // Not committed yet:
    buffer: Option<Option<WlBuffer>>,
    /// Location delta to apply when the pending state is committed.
    pending_offset: Option<(i32, i32)>,
    /// Where the buffer has new pixels, if the app says so.
    damage: Option<Rect>,
    next_scale: i32,
    next_transform: Transform,
    pub next_view: View,
    pub pending: Changes,
    /// Committed, but waiting for the parent's commit.
    cached: Option<Changes>,
    pub viewport: Option<WpViewport>,
    pub fractional: Option<WpFractionalScaleV1>,
}
keep!(
    struct Surface {
        resource with object, role, content, input, opaque, content_at, frames with objects, hurry, stack, next_stack,
        buffer with attached, pending_offset, damage, next_scale, next_transform with turned, pending, cached,
        feedback with objects = vec![], next_view = View::default(), viewport with maybe = None,
        fractional with maybe = None,
    }
);

pub struct Pool {
    memory: AppMemory,
    size: Mutex<i32>,
}
keep!(struct Pool { memory, size });

pub struct BufferInfo {
    from: Origin,
    w: i32,
    h: i32,
    opaque: bool,
}
keep!(struct BufferInfo { from, w, h, opaque });

enum Origin {
    /// Shared memory, with the offset and the stride.
    Pool(Arc<Pool>, i32, i32),
    /// What `Card` knows by this number.
    Card(u32),
    /// A single pixel
    Color(u32),
}
keep!(
    enum Origin {
        Pool(pool, offset, stride),
        Card(number),
        Color(color),
    }
);

/// Take the pixels out of memory with `stride` of them from line to line. Our
/// screen has scale 1. For others, taking every nth pixel will do.
pub fn shrink(mut all: Vec<u32>, w: usize, h: usize, stride: usize, scale: usize) -> Vec<u32> {
    if scale > 1 {
        let row = |y: usize| &all[y * scale * stride..][..w];
        return (0..h / scale).flat_map(|y| row(y).iter().step_by(scale).take(w / scale).copied()).collect();
    }
    if stride > w {
        for y in 1..h {
            all.copy_within(y * stride..y * stride + w, y * w);
        }
        all.truncate(w * h);
    }
    all
}

impl BufferInfo {
    pub fn on_card(number: u32, w: i32, h: i32, opaque: bool) -> BufferInfo {
        BufferInfo { from: Origin::Card(number), w, h, opaque }
    }

    pub fn of_color(color: u32) -> BufferInfo {
        BufferInfo { from: Origin::Color(color), w: 1, h: 1, opaque: color >> 24 == 255 }
    }

    /// Bring what a surface shows up to date where it has changed, and return
    /// where that was. None if this needs everything.
    fn read_part(
        &self,
        buffer: &WlBuffer,
        old: &mut Content,
        damage: Rect,
        making: &Making,
    ) -> std::io::Result<Option<Rect>> {
        let Origin::Pool(pool, offset, stride) = &self.from else { return Ok(None) };
        let whole = Rect { x: 0, y: 0, w: self.w, h: self.h };
        if !making.is_plain()
            || old.raw.is_some()
            || (old.buffer_w, old.buffer_h) != (self.w, self.h)
            || (old.w, old.h, old.opaque) != (self.w, self.h, self.opaque)
        {
            return Ok(None);
        }
        let (Some(pixels), Some(r)) = (Rc::get_mut(&mut old.pixels).and_then(Pixels::get_mut), damage.overlap(&whole))
        else {
            return Ok(None);
        };
        let line = *stride as usize / 4;
        let mut new = vec![0; line * (r.h as usize - 1) + r.w as usize];
        pool.memory.read(*offset as u64 + (r.y as u64 * line as u64 + r.x as u64) * 4, &mut new)?;
        buffer.release();
        for (y, from) in (r.y..).zip(new.chunks(line)) {
            let to = (y * self.w + r.x) as usize;
            pixels[to..][..r.w as usize].copy_from_slice(&from[..r.w as usize]);
        }
        Ok(Some(r))
    }

    /// Its side if it is a square in shared memory.
    pub fn square(&self) -> Option<i32> {
        (self.w == self.h && matches!(self.from, Origin::Pool(..))).then_some(self.w)
    }

    /// Those of a buffer in shared memory, without giving it back.
    pub fn pixels(&self) -> std::io::Result<Vec<u32>> {
        let Origin::Pool(pool, offset, stride) = &self.from else { return Err(std::io::ErrorKind::Unsupported.into()) };
        let (w, h, stride) = (self.w as usize, self.h as usize, *stride as usize / 4);
        let mut all = vec![0; stride * (h - 1) + w];
        pool.memory.read(*offset as u64, &mut all)?;
        let mut pixels = shrink(all, w, h, stride, 1);
        if self.opaque {
            pixels.iter_mut().for_each(|p| *p |= 0xff00_0000);
        }
        Ok(pixels)
    }

    /// Shared memory is copied at once, and given back.
    fn read(&self, buffer: &WlBuffer, card: Option<&Card>, making: Making) -> std::io::Result<Content> {
        let (w, h) = (self.w as usize, self.h as usize);
        let raw = match &self.from {
            Origin::Pool(pool, offset, stride) => {
                let stride = *stride as usize / 4;
                let mut all = vec![0; stride * (h - 1) + w];
                pool.memory.read(*offset as u64, &mut all)?;
                buffer.release();
                Rc::new(Pixels::here(shrink(all, w, h, stride, 1)))
            }
            Origin::Color(color) => {
                buffer.release();
                Rc::new(Pixels::here(vec![*color]))
            }
            Origin::Card(n) => {
                let memory = card.and_then(|c| c.lend(*n, buffer)).ok_or(std::io::ErrorKind::NotFound)?;
                Rc::new(Pixels::lent(memory))
            }
        };
        Ok(present(raw, making, self.opaque))
    }
}

pub fn transform_pixels(source: &[u32], width: usize, height: usize, transform: Transform) -> Vec<u32> {
    let swaps = matches!(transform, Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270);
    let (to_width, to_height) = if swaps { (height, width) } else { (width, height) };
    let mut to = vec![0; to_width * to_height];
    for y in 0..height {
        for x in 0..width {
            let (tx, ty) = match transform {
                Transform::Normal => (x, y),
                Transform::_90 => (y, width - 1 - x),
                Transform::_180 => (width - 1 - x, height - 1 - y),
                Transform::_270 => (height - 1 - y, x),
                Transform::Flipped => (width - 1 - x, y),
                Transform::Flipped90 => (y, x),
                Transform::Flipped180 => (x, height - 1 - y),
                Transform::Flipped270 => (height - 1 - y, width - 1 - x),
                _ => (x, y),
            };
            to[ty * to_width + tx] = source[y * width + x];
        }
    }
    to
}

/// The pixels are only made once they are needed.
fn present(raw: Rc<Pixels>, making: Making, opaque: bool) -> Content {
    let ((buffer_w, buffer_h), (w, h)) = (making.buffer, making.size);
    let (transform, scale, view) = (making.transform, making.scale, making.view);
    let (pixels, raw) = match making.is_plain() {
        true => (raw, None),
        false => (Rc::new(Pixels::made(raw.clone(), making)), Some(raw)),
    };
    Content { w, h, transform, scale, view, buffer_w, buffer_h, raw, opaque, pixels }
}

impl Content {
    /// How much an app uses for this.
    fn used(&self) -> usize {
        let buffer = self.buffer_w as usize * self.buffer_h as usize;
        buffer + if self.raw.is_some() { self.w as usize * self.h as usize } else { 0 }
    }
}

/// Put one premultiplied color over another.
fn over(top: u32, under: u32) -> u32 {
    let a = 255 - (top >> 24);
    let channel = |s: u32| ((top >> s & 255) + ((under >> s & 255) * a + 127) / 255).min(255) << s;
    channel(24) | channel(16) | channel(8) | channel(0)
}

/// Draw one surface into a picture covering `area`.
fn blend(content: &Content, opaque: Option<&Region>, offset: (i32, i32), x: i32, y: i32, area: Rect, to: &mut [u32]) {
    let Some(r) = area.overlap(&Rect { x, y, w: content.w, h: content.h }) else { return };
    let pixels = content.pixels.get();
    for line in r.y..r.bottom() {
        let from = &pixels[((line - y) * content.w + r.x - x) as usize..][..r.w as usize];
        let to = &mut to[((line - area.y) * area.w + r.x - area.x) as usize..][..r.w as usize];
        let opaque_line = opaque.map(|region| {
            let mut mask = vec![false; r.w as usize];
            for (add, rect) in region {
                let surface_y = line - y + offset.1;
                if !(rect.y <= surface_y && surface_y < rect.bottom()) {
                    continue;
                }
                let surface_x = r.x - x + offset.0;
                let left = rect.x.saturating_sub(surface_x).max(0).min(r.w) as usize;
                let right = rect.right().saturating_sub(surface_x).max(0).min(r.w) as usize;
                mask[left..right].fill(*add);
            }
            mask
        });
        for (column, (t, f)) in to.iter_mut().zip(from).enumerate() {
            let is_opaque = content.opaque || opaque_line.as_ref().is_some_and(|mask| mask[column]);
            *t = match f >> 24 {
                _ if is_opaque => f | 0xff000000,
                255 => *f,
                0 if *f == 0 => *t,
                _ => over(*f, *t),
            };
        }
    }
}

impl Surface {
    /// There, or to be there with the next commit
    pub fn has_buffer(&self) -> bool {
        self.buffer.as_ref().map_or(self.content.is_some(), |b| b.is_some())
    }
}

impl State {
    /// The surface at the bottom of a pile of subsurfaces.
    pub fn root(&self, mut id: Id) -> Id {
        // `get_subsurface` limits the depth and refuses loops.
        while let Some(Surface { role: Role::Sub { parent, .. }, .. }) = self.surfaces.get(&id) {
            id = *parent;
        }
        id
    }

    fn depth_above(&self, id: Id) -> usize {
        let stack = self.surfaces.get(&id).map_or(&[][..], |s| s.next_stack.as_ref().unwrap_or(&s.stack));
        1 + stack.iter().filter(|(c, ..)| *c != id).map(|(c, ..)| self.depth_above(*c)).max().unwrap_or(0)
    }

    fn depth_below(&self, mut id: Id) -> usize {
        let mut n = 1;
        while let Some(Surface { role: Role::Sub { parent, .. }, .. }) = self.surfaces.get(&id) {
            id = *parent;
            n += 1;
        }
        n
    }

    /// All visible parts of a window from back to front, with positions
    /// relative to the main surface.
    pub fn parts(&self, id: Id) -> Vec<(Id, i32, i32)> {
        fn add(s: &State, id: Id, x: i32, y: i32, to: &mut Vec<(Id, i32, i32)>) {
            // A surface with nothing to show hides everything on it.
            let Some(surface) = s.surfaces.get(&id).filter(|s| s.content.is_some()) else { return };
            for (child, dx, dy) in &surface.stack {
                if *child == id {
                    to.push((id, x.saturating_add(surface.content_at.0), y.saturating_add(surface.content_at.1)));
                } else {
                    add(s, *child, x.saturating_add(*dx), y.saturating_add(*dy), to);
                }
            }
        }
        let mut list = vec![];
        add(self, id, 0, 0, &mut list);
        list
    }

    /// Area covered by a window's surfaces.
    pub fn bounds(&self, parts: &[(Id, i32, i32)]) -> Option<Rect> {
        let main = parts.iter().find(|(id, ..)| self.surfaces[id].role == Role::Window)?;
        let rect = |&(id, x, y): &(Id, i32, i32)| {
            let c = self.surfaces[&id].content.as_ref()?;
            Some(Rect { x, y, w: c.w, h: c.h })
        };
        let all = parts.iter().filter_map(rect).reduce(|a, b| a.union(&b))?;
        // Cut off what makes the window too large, but keep the main surface.
        let max = MAX_SIZE as i32;
        let main = rect(main)?;
        let limit = Rect { x: main.right() - max, y: main.bottom() - max, w: 2 * max - main.w, h: 2 * max - main.h };
        let mut all = all.overlap(&limit)?;
        (all.w, all.h) = (all.w.min(max), all.h.min(max));
        Some(all)
    }

    /// Put a window together, and perhaps something of ours at some place. The result is `area.w * area.h` pixels, and
    /// whether any of it is see-through.
    pub fn compose(&self, parts: &[(Id, i32, i32)], area: Rect, ours: Option<(&[u32], Rect)>) -> (Vec<u32>, bool) {
        let mut out = vec![0; (area.w * area.h) as usize];
        for (id, x, y) in parts {
            if let Some(c) = &self.surfaces[id].content {
                blend(c, self.surfaces[id].opaque.as_ref(), self.surfaces[id].content_at, *x, *y, area, &mut out);
            }
        }
        if let Some((pixels, at, r)) = ours.and_then(|(pixels, at)| Some((pixels, at, at.overlap(&area)?))) {
            for y in r.y..r.bottom() {
                let from = &pixels[((y - at.y) * at.w + r.x - at.x) as usize..][..r.w as usize];
                out[((y - area.y) * area.w + r.x - area.x) as usize..][..r.w as usize].copy_from_slice(from);
            }
        }
        let alpha = out.iter().fold(u32::MAX, |a, p| a & p) >> 24 != 255;
        (out, alpha)
    }

    /// Whether a surface takes input at a point within it.
    pub fn takes(&self, id: Id, x: i32, y: i32) -> bool {
        let Some(s) = self.surfaces.get(&id) else { return false };
        let inside = s
            .content
            .as_ref()
            .is_some_and(|c| Rect { x: s.content_at.0, y: s.content_at.1, w: c.w, h: c.h }.contains(x, y));
        inside
            && match &s.input {
                None => true,
                Some(r) => r.iter().rev().find(|(_, r)| r.contains(x, y)).is_some_and(|(add, _)| *add),
            }
    }

    pub fn content_offset(&self, id: Id) -> (i32, i32) {
        self.surfaces.get(&id).map_or((0, 0), |s| s.content_at)
    }

    /// Smallest rectangle around everything that takes input.
    pub fn input_bounds(&self, parts: &[(Id, i32, i32)]) -> Option<Rect> {
        let mut all: Option<Rect> = None;
        for (id, x, y) in parts {
            let s = &self.surfaces[id];
            let Some(c) = &s.content else { continue };
            let whole = Rect { x: s.content_at.0, y: s.content_at.1, w: c.w, h: c.h };
            let rects: Vec<Rect> = match &s.input {
                None => vec![whole],
                Some(region) => region_bounds(region, whole).into_iter().collect(),
            };
            for r in rects {
                let surface_x = x.saturating_sub(s.content_at.0);
                let surface_y = y.saturating_sub(s.content_at.1);
                let r = Rect { x: r.x.saturating_add(surface_x), y: r.y.saturating_add(surface_y), ..r };
                all = Some(all.map_or(r, |a| a.union(&r)));
            }
        }
        all
    }

    fn waits_for_parent(&self, mut id: Id) -> bool {
        while let Some(Surface { role: Role::Sub { parent, sync }, .. }) = self.surfaces.get(&id) {
            if *sync {
                return true;
            }
            id = *parent;
        }
        false
    }

    /// Pixels that the app of a surface has in all of its surfaces.
    fn used_by(&self, id: Id) -> usize {
        let owner = App::of(&self.surfaces[&id].resource);
        let theirs = self.surfaces.values().filter(|s| App::of(&s.resource) == owner);
        let held = |s: &'_ Surface| {
            let cached = s.cached.as_ref().and_then(|c| c.content.as_ref()?.as_ref());
            s.content.iter().chain(cached).map(Content::used).sum::<usize>()
        };
        theirs.map(held).sum()
    }

    fn commit(&mut self, id: Id) {
        self.constraints_committed(id);
        let Some(s) = self.surfaces.get_mut(&id) else { return };
        let mut changes = std::mem::take(&mut s.pending);
        let (scale, transform, view) = (s.next_scale, s.next_transform, s.next_view);
        let offset = s.pending_offset.take();
        let has_buffer = s.buffer.is_some();
        if has_buffer || offset.is_some() {
            let base = s.cached.as_ref().and_then(|c| c.offset).unwrap_or(s.content_at);
            let (dx, dy) = offset.unwrap_or_default();
            changes.offset = Some((base.0.saturating_add(dx), base.1.saturating_add(dy)));
        }
        let damage = s.damage.take();
        let mut painted = None;
        match s.buffer.take() {
            None => {
                let current = match s.cached.as_ref().and_then(|c| c.content.as_ref()) {
                    Some(content) => content.as_ref(),
                    None => s.content.as_ref(),
                };
                let differs = |c: &&Content| (c.transform, c.scale, c.view) != (transform, scale, view);
                if let Some(c) = current.filter(differs) {
                    let making = match Making::new((c.buffer_w, c.buffer_h), scale, transform, view) {
                        Ok(making) => making,
                        Err(wrong) => return s.complain(wrong),
                    };
                    let new = present(c.raw.clone().unwrap_or_else(|| c.pixels.clone()), making, c.opaque);
                    if self.used_by(id) + new.used() > MAX_PIXELS {
                        return self.surfaces[&id].resource.post_error(wl_shm::Error::InvalidFd, TOO_MANY);
                    }
                    changes.content = Some(Some(new));
                }
            }
            Some(None) => changes.content = Some(None),
            Some(Some(buffer)) => {
                let Some(info) = buffer.data::<BufferInfo>() else { return };
                let making = match Making::new((info.w, info.h), scale, transform, view) {
                    Ok(making) => making,
                    Err(wrong) => return s.complain(wrong),
                };
                let extra = if making.is_plain() { 0 } else { making.size.0 as usize * making.size.1 as usize };
                if self.used_by(id) + info.w as usize * info.h as usize + extra > MAX_PIXELS {
                    return buffer.post_error(wl_shm::Error::InvalidFd, TOO_MANY);
                }
                // Damage rectangles can be patched directly only when surface
                // and buffer coordinates are the same. Other
                // buffers take the full-read path, which is correct regardless
                // of the coordinate space used by the damage request.
                let at_once = making.is_plain() && !self.waits_for_parent(id);
                let s = self.surfaces.get_mut(&id).unwrap();
                let content = s.content.as_mut().filter(|_| at_once && s.cached.is_none());
                let result = match (content, damage) {
                    (Some(c), Some(d)) => info.read_part(&buffer, c, d, &making),
                    _ => Ok(None),
                };
                let result = result.and_then(|part| match part {
                    Some(_) => Ok((part, None)),
                    None => Ok((None, Some(Some(info.read(&buffer, self.card.as_ref(), making)?)))),
                });
                match result {
                    Ok(new) => (painted, changes.content) = new,
                    Err(e) => return buffer.post_error(wl_shm::Error::InvalidFd, format!("can't read buffer: {e}")),
                }
            }
        }
        if self.waits_for_parent(id) {
            let s = self.surfaces.get_mut(&id).unwrap();
            let cached = s.cached.get_or_insert_default();
            discard(&mut cached.feedback);
            cached.add(changes);
            return;
        }
        let redraw = self.apply(id, changes);
        if let Some(part) = painted {
            self.window_painted(self.root(id), id, part);
        }
        // The pointer is always drawn as a whole.
        let is_pointer = self.cursor.is_some_and(|c| c.0 == id);
        self.committed(id, redraw || painted.is_some() && is_pointer);
    }

    /// Put changes into effect, along with those of subsurfaces that waited for
    /// them. Returns whether there is anything new to see.
    fn apply(&mut self, id: Id, changes: Changes) -> bool {
        let Some(s) = self.surfaces.get_mut(&id) else { return false };
        let mut earlier = s.cached.take().unwrap_or_default();
        earlier.add(changes);
        let mut redraw = earlier.content.is_some()
            || earlier.input.is_some()
            || earlier.opaque.is_some()
            || earlier.offset.is_some();
        if let Some(c) = earlier.content {
            s.hurry |= s.content.as_ref().is_some_and(|c| c.pixels.unfinished().is_some());
            s.content = c;
        }
        if let Some(i) = earlier.input {
            s.input = i;
        }
        if let Some(o) = earlier.opaque {
            s.opaque = o;
        }
        if let Some(offset) = earlier.offset {
            s.content_at = offset;
        }
        s.frames.extend(earlier.frames);
        discard(&mut s.feedback);
        s.feedback = earlier.feedback;
        if let Some(stack) = s.next_stack.take() {
            redraw |= stack != s.stack;
            s.stack = stack;
        }
        let children: Vec<Id> = s.stack.iter().map(|(c, ..)| *c).filter(|c| *c != id).collect();
        for c in children {
            if self.surfaces.get(&c).is_some_and(|s| s.cached.is_some()) {
                redraw |= self.apply(c, Changes::default());
            }
        }
        redraw
    }

    /// Tell whatever a surface belongs to that it changed.
    fn committed(&mut self, id: Id, redraw: bool) {
        let root = self.root(id);
        if self.windows.contains_key(&root) {
            self.window_changed(root, redraw);
        } else if let Some(s) = self.surfaces.get_mut(&id) {
            self.later.append(&mut s.frames);
            discard(&mut s.feedback);
            if redraw && self.cursor.is_some_and(|c| c.0 == id) {
                self.draw_cursor();
            }
        }
    }

    fn edit_stack(&mut self, parent: Id, edit: impl FnOnce(&mut Vec<(Id, i32, i32)>)) {
        if let Some(p) = self.surfaces.get_mut(&parent) {
            edit(p.next_stack.get_or_insert_with(|| p.stack.clone()));
        }
    }

    fn set_sync(&mut self, id: Id, on: bool) {
        if let Some(Role::Sub { sync, .. }) = self.surfaces.get_mut(&id).map(|s| &mut s.role) {
            *sync = on;
        }
    }

    /// Take a subsurface off its parent, at once.
    fn detach(&mut self, id: Id) {
        let Some(s) = self.surfaces.get_mut(&id) else { return };
        let Role::Sub { parent, .. } = std::mem::take(&mut s.role) else { return };
        if let Some(p) = self.surfaces.get_mut(&parent) {
            p.stack.retain(|(c, ..)| *c != id);
            if let Some(n) = &mut p.next_stack {
                n.retain(|(c, ..)| *c != id);
            }
            self.committed(parent, true);
        }
    }

    fn remove_surface(&mut self, id: Id) {
        self.remove_window(id);
        self.cursor.take_if(|c| c.0 == id);
        self.detach(id);
        if let Some(mut s) = self.surfaces.remove(&id) {
            discard(&mut s.feedback);
            discard(&mut s.pending.feedback);
            s.cached.iter_mut().for_each(|c| discard(&mut c.feedback));
            // Its subsurfaces are on their own now, and invisible.
            for (child, ..) in s.stack.iter().chain(s.next_stack.iter().flatten()) {
                if let Some(c) = self.surfaces.get_mut(child) {
                    c.role = Role::None;
                }
            }
        }
        self.surface_gone(id);
        self.constraints_gone(id);
    }
}

pub const GLOBALS: Globals = &[
    ("wl_compositor", |d, _| d.create_global::<State, WlCompositor, ()>(5, ())),
    ("wl_subcompositor", |d, _| d.create_global::<State, WlSubcompositor, ()>(1, ())),
    ("wl_shm", |d, _| d.create_global::<State, WlShm, ()>(1, ())),
];

impl GlobalDispatch<WlCompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlCompositor>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<WlCompositor, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                state.last_id += 1;
                let n = state.last_id;
                let surface = Surface {
                    resource: init.init(id, n),
                    role: Role::None,
                    content: None,
                    input: None,
                    opaque: None,
                    content_at: (0, 0),
                    frames: vec![],
                    hurry: false,
                    stack: vec![(n, 0, 0)],
                    next_stack: None,
                    buffer: None,
                    pending_offset: None,
                    damage: None,
                    next_scale: 1,
                    next_transform: Transform::Normal,
                    next_view: View::default(),
                    pending: Changes::default(),
                    cached: None,
                    feedback: vec![],
                    viewport: None,
                    fractional: None,
                };
                state.surfaces.insert(n, surface);
            }
            wl_compositor::Request::CreateRegion { id } => drop(init.init(id, Mutex::default())),
            _ => {}
        }
    }
}

impl Dispatch<WlRegion, Mutex<Region>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlRegion,
        request: wl_region::Request,
        region: &Mutex<Region>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let (add, r) = match request {
            wl_region::Request::Add { x, y, width: w, height: h } => (true, Rect { x, y, w, h }),
            wl_region::Request::Subtract { x, y, width: w, height: h } => (false, Rect { x, y, w, h }),
            _ => return,
        };
        let mut region = region.lock().unwrap();
        if r.w > 0 && r.h > 0 && region.len() < MAX_RECTS {
            region.push((add, r));
        }
    }
}

impl Dispatch<WlSurface, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WlSurface,
        request: wl_surface::Request,
        id: &Id,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let too_early = state.is_too_early(*id);
        let Some(s) = state.surfaces.get_mut(id) else { return };
        match request {
            wl_surface::Request::Attach { buffer, x, y } => {
                if resource.version() >= 5 && (x != 0 || y != 0) {
                    resource.post_error(wl_surface::Error::InvalidOffset, "attach offsets require wl_surface.offset");
                } else if buffer.is_some() && too_early {
                    state.complain_early(*id);
                } else {
                    s.buffer = Some(buffer);
                    if resource.version() < 5 {
                        s.pending_offset = Some((x, y));
                    }
                }
            }
            wl_surface::Request::Frame { callback } => s.pending.frames.push(init.init(callback, ())),
            wl_surface::Request::SetInputRegion { region } => {
                let copy = region.and_then(|r| Some(r.data::<Mutex<Region>>()?.lock().unwrap().clone()));
                s.pending.input = Some(copy);
            }
            wl_surface::Request::SetOpaqueRegion { region } => {
                let copy = region.and_then(|r| Some(r.data::<Mutex<Region>>()?.lock().unwrap().clone()));
                s.pending.opaque = Some(copy);
            }
            wl_surface::Request::SetBufferScale { scale } => {
                if scale < 1 {
                    resource.post_error(wl_surface::Error::InvalidScale, "scale must be positive");
                } else {
                    s.next_scale = scale;
                }
            }
            wl_surface::Request::SetBufferTransform { transform } => match transform.into_result() {
                Ok(transform) => s.next_transform = transform,
                Err(_) => resource.post_error(wl_surface::Error::InvalidTransform, "unknown buffer transform"),
            },
            wl_surface::Request::Offset { x, y } => s.pending_offset = Some((x, y)),
            // Only used at scale 1, where both are the same.
            wl_surface::Request::Damage { x, y, width: w, height: h }
            | wl_surface::Request::DamageBuffer { x, y, width: w, height: h } => {
                let r = Rect { x, y, w, h };
                if w > 0 && h > 0 {
                    s.damage = Some(s.damage.map_or(r, |d| d.union(&r)));
                }
            }
            wl_surface::Request::Commit => state.commit(*id),
            // Opaque regions and buffer offsets are handled above.
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WlSurface, id: &Id) {
        state.remove_surface(*id);
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlCallback,
        _: wl_callback::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl GlobalDispatch<WlSubcompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlSubcompositor>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<WlSubcompositor, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WlSubcompositor,
        request: wl_subcompositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_subcompositor::Request::GetSubsurface { id, surface, parent } = request else { return };
        let (Some(&child), Some(&parent)) = (surface.data::<Id>(), parent.data::<Id>()) else { return };
        init.init(id, child);
        let fail = |why: &str| resource.post_error(wl_subcompositor::Error::BadSurface, why);
        if state.surfaces.get(&child).is_none_or(|s| s.role != Role::None) {
            return fail("surface already has a role");
        }
        if state.root(parent) == child {
            return fail("surface can't be on itself");
        }
        if state.depth_below(parent) + state.depth_above(child) > MAX_DEPTH {
            return fail("subsurfaces are nested too deeply");
        }
        let mut full = false;
        state.edit_stack(parent, |s| {
            full = s.len() > MAX_SUBSURFACES;
            s.push((child, 0, 0));
        });
        if let Some(s) = state.surfaces.get_mut(&child) {
            s.role = Role::Sub { parent, sync: true };
        }
        if full {
            fail("too many subsurfaces");
        }
    }
}

impl Dispatch<WlSubsurface, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WlSubsurface,
        request: wl_subsurface::Request,
        id: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(&Role::Sub { parent, .. }) = state.surfaces.get(id).map(|s| &s.role) else { return };
        let restack = |state: &mut State, sibling: WlSurface, above: usize| {
            let sibling = sibling.data::<Id>().copied().unwrap_or(0);
            let mut found = false;
            state.edit_stack(parent, |s| {
                found = sibling != *id && s.iter().any(|(c, ..)| *c == sibling);
                if let Some(i) = s.iter().position(|(c, ..)| c == id).filter(|_| found) {
                    let me = s.remove(i);
                    let at = s.iter().position(|(c, ..)| *c == sibling).unwrap();
                    s.insert(at + above, me);
                }
            });
            if !found {
                resource.post_error(wl_subsurface::Error::BadSurface, "not a sibling or the parent");
            }
        };
        match request {
            wl_subsurface::Request::SetPosition { x, y } => state.edit_stack(parent, |s| {
                if let Some(me) = s.iter_mut().find(|(c, ..)| c == id) {
                    *me = (*id, x, y);
                }
            }),
            wl_subsurface::Request::PlaceAbove { sibling } => restack(state, sibling, 1),
            wl_subsurface::Request::PlaceBelow { sibling } => restack(state, sibling, 0),
            wl_subsurface::Request::SetSync => state.set_sync(*id, true),
            wl_subsurface::Request::SetDesync => {
                state.set_sync(*id, false);
                // What was held back may go now.
                if !state.waits_for_parent(*id) && state.surfaces[id].cached.is_some() {
                    let redraw = state.apply(*id, Changes::default());
                    state.committed(*id, redraw);
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WlSubsurface, id: &Id) {
        state.detach(*id);
    }
}

impl GlobalDispatch<WlShm, ()> for State {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WlShm>, _: &(), init: &mut DataInit<'_, Self>) {
        let shm = init.init(new, ());
        shm.format(Format::Argb8888);
        shm.format(Format::Xrgb8888);
    }
}

impl Dispatch<WlShm, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        shm: &WlShm,
        request: wl_shm::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_shm::Request::CreatePool { id, fd, size } = request else { return };
        match AppMemory::new(fd) {
            Ok(memory) if size > 0 => drop(init.init(id, Arc::new(Pool { memory, size: Mutex::new(size) }))),
            Ok(_) => shm.post_error(wl_shm::Error::InvalidStride, "size must be positive"),
            Err(e) => shm.post_error(wl_shm::Error::InvalidFd, e.to_string()),
        }
    }
}

impl Dispatch<WlShmPool, Arc<Pool>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &WlShmPool,
        request: wl_shm_pool::Request,
        pool: &Arc<Pool>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let mut limit = pool.size.lock().unwrap();
        match request {
            wl_shm_pool::Request::CreateBuffer { id, offset, width: w, height: h, stride, format } => {
                let opaque = match format {
                    WEnum::Value(Format::Argb8888) => false,
                    WEnum::Value(Format::Xrgb8888) => true,
                    _ => return resource.post_error(wl_shm::Error::InvalidFormat, "unsupported pixel format"),
                };
                let max = MAX_SIZE as i32;
                let size = offset as i64 + stride as i64 * h as i64;
                let good = (1..=max).contains(&w)
                    && (1..=max).contains(&h)
                    && offset >= 0
                    && stride % 4 == 0
                    && (w * 4..=max * 16).contains(&stride)
                    && size <= *limit as i64;
                if !good {
                    return resource.post_error(wl_shm::Error::InvalidStride, "buffer doesn't fit");
                }
                init.init(id, BufferInfo { from: Origin::Pool(pool.clone(), offset, stride), w, h, opaque });
            }
            wl_shm_pool::Request::Resize { size } => {
                if size < *limit {
                    return resource.post_error(wl_shm::Error::InvalidFd, "pools can't shrink");
                }
                *limit = size;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, BufferInfo> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlBuffer,
        _: wl_buffer::Request,
        _: &BufferInfo,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, client: ClientId, _: &WlBuffer, info: &BufferInfo) {
        if let Origin::Card(n) = info.from {
            buffer_gone(state, client, n);
        }
    }
}
