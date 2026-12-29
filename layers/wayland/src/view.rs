// SPDX-License-Identifier: MIT
//! Which part of a buffer a surface shows, and at what size: viewporter and
//! fractional-scale. Also buffers of a single color, which apps stretch with that.
use crate::earlier::Globals;
use crate::surface::{shrink, transform_pixels, turned, BufferInfo, Surface};
use crate::{Id, State};
use bw_abi::keep;
use bwwm::MAX_SIZE;
use std::borrow::Cow;
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::single_pixel_buffer::v1::server::wp_single_pixel_buffer_manager_v1::{
    self, WpSinglePixelBufferManagerV1,
};
use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_server::protocol::wl_output::Transform;
use wayland_server::protocol::wl_surface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// Our screens have scale 1, which counts in parts of 120 here.
const SCALE: u32 = 120;

/// What an app asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    /// Position and size of the part to show, after the scale and transform of the buffer.
    source: Option<(f64, f64, f64, f64)>,
    /// The size to show it at.
    to: Option<(i32, i32)>,
}
keep!(struct View { source, to });

/// What an app may have done wrong with that.
#[derive(Debug, PartialEq)]
pub enum Wrong {
    Scale,
    Fraction,
    Outside,
    TooLarge,
}

/// How to get from a buffer to what a surface shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Making {
    pub buffer: (i32, i32),
    pub scale: i32,
    pub transform: Transform,
    pub view: View,
    /// The part to show, also if the app didn't say.
    source: (f64, f64, f64, f64),
    pub size: (i32, i32),
}
keep!(struct Making { buffer, scale, transform with turned, view, source, size });

impl Making {
    pub fn new(buffer: (i32, i32), scale: i32, transform: Transform, view: View) -> Result<Making, Wrong> {
        if buffer.0 % scale != 0 || buffer.1 % scale != 0 {
            return Err(Wrong::Scale);
        }
        let (w, h) = turned_size((buffer.0 / scale, buffer.1 / scale), transform);
        let source = view.source.unwrap_or((0.0, 0.0, w as f64, h as f64));
        if source.0 + source.2 > w as f64 || source.1 + source.3 > h as f64 {
            return Err(Wrong::Outside);
        }
        let size = match view.to {
            Some(size) => size,
            None if source.2.fract() != 0.0 || source.3.fract() != 0.0 => return Err(Wrong::Fraction),
            None => (source.2 as i32, source.3 as i32),
        };
        // As with buffers.
        if size.0.max(size.1) > MAX_SIZE as i32 {
            return Err(Wrong::TooLarge);
        }
        Ok(Making { buffer, scale, transform, view, source, size })
    }

    /// The buffer is shown as it is.
    pub fn is_plain(&self) -> bool {
        let (w, h) = self.buffer;
        self.scale == 1
            && self.transform == Transform::Normal
            && self.source == (0.0, 0.0, w as f64, h as f64)
            && self.size == self.buffer
    }

    pub fn make(&self, raw: &[u32]) -> Vec<u32> {
        let (w, h) = (self.buffer.0 as usize, self.buffer.1 as usize);
        let scale = self.scale as usize;
        let mut pixels = Cow::Borrowed(raw);
        if scale > 1 {
            pixels = shrink(raw.to_vec(), w, h, w, scale).into();
        }
        let (w, h) = (w / scale, h / scale);
        if self.transform != Transform::Normal {
            pixels = transform_pixels(&pixels, w, h, inverse(self.transform)).into();
        }
        let (w, _) = turned_size((w as i32, h as i32), self.transform);
        stretch(&pixels, w as usize, self.source, (self.size.0 as usize, self.size.1 as usize))
    }
}

/// A client says it already applied this transform. The compositor must undo it.
fn inverse(transform: Transform) -> Transform {
    match transform {
        Transform::_90 => Transform::_270,
        Transform::_270 => Transform::_90,
        same => same,
    }
}

fn turned_size((w, h): (i32, i32), transform: Transform) -> (i32, i32) {
    match transform {
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270 => (h, w),
        _ => (w, h),
    }
}

/// Weights of pixels, out of this.
const ONE: u32 = 256;

/// For each of `count` pixels: the first one that it is made of, and how much of each from there on.
fn weights(start: f64, size: f64, count: usize) -> Vec<(usize, Vec<u32>)> {
    let step = size / count as f64;
    // Others are not part of the picture.
    let (first, last) = (start.floor() as usize, (start + size).ceil() as usize - 1);
    let one = |i: usize| {
        let from = start + step * i as f64;
        if step <= 1.0 {
            // Between the two nearest ones.
            let middle = (from + step / 2.0 - 0.5).clamp(first as f64, last as f64);
            let part = (middle.fract() * ONE as f64).round() as u32;
            let at = middle as usize;
            return (at, if part == 0 { vec![ONE] } else { vec![ONE - part, part] });
        }
        // All that it covers.
        let to = from + step;
        let (a, b) = (from.floor() as usize, (to.ceil() as usize - 1).min(last));
        let until = |p: usize| (((p as f64 - from) / step).clamp(0.0, 1.0) * ONE as f64).round() as u32;
        let mut list: Vec<u32> = (a..=b).map(|p| until(p + 1) - until(p)).collect();
        // What rounding lost at the end.
        let sum: u32 = list.iter().sum();
        *list.last_mut().unwrap() += ONE - sum;
        (a, list)
    };
    (0..count).map(one).collect()
}

/// Two channels of a pixel, with room between them.
const PAIR: u32 = 0x00ff_00ff;

fn add(to: &mut [u32; 2], pixel: u32, weight: u32) {
    to[0] += (pixel & PAIR) * weight;
    to[1] += (pixel >> 8 & PAIR) * weight;
}

fn done([a, b]: [u32; 2]) -> u32 {
    const HALF: u32 = 0x0080_0080;
    ((a + HALF) >> 8 & PAIR) | ((b + HALF) & PAIR << 8)
}

/// A part of a picture that is `width` wide, at another size.
fn stretch(from: &[u32], width: usize, (x, y, w, h): (f64, f64, f64, f64), (to_w, to_h): (usize, usize)) -> Vec<u32> {
    if from.len() == 1 {
        return vec![from[0]; to_w * to_h];
    }
    if (w, h) == (to_w as f64, to_h as f64) && x.fract() == 0.0 && y.fract() == 0.0 {
        let (x, y) = (x as usize, y as usize);
        return (y..y + to_h).flat_map(|y| &from[y * width + x..][..to_w]).copied().collect();
    }
    let columns = weights(x, w, to_w);
    let line = |y: usize| -> Vec<u32> {
        let from = &from[y * width..][..width];
        let one = |(at, list): &(usize, Vec<u32>)| match list[..] {
            [_] => from[*at],
            _ => {
                let mut sum = [0; 2];
                list.iter().zip(&from[*at..]).for_each(|(weight, p)| add(&mut sum, *p, *weight));
                done(sum)
            }
        };
        columns.iter().map(one).collect()
    };
    // The last two lines, as the next one mostly needs one of them again.
    let mut lines: [(usize, Vec<u32>); 2] = [(usize::MAX, vec![]), (usize::MAX, vec![])];
    let mut out = Vec::with_capacity(to_w * to_h);
    for (at, list) in weights(y, h, to_h) {
        let mut sums = vec![[0; 2]; to_w];
        for (y, weight) in (at..).zip(list).filter(|(_, weight)| *weight > 0) {
            if lines.iter().all(|l| l.0 != y) {
                lines.swap(0, 1);
                lines[1] = (y, line(y));
            }
            let line = &lines.iter().find(|l| l.0 == y).unwrap().1;
            sums.iter_mut().zip(line).for_each(|(sum, p)| add(sum, *p, weight));
        }
        out.extend(sums.into_iter().map(done));
    }
    out
}

impl Surface {
    /// Tell the app what it did wrong.
    pub fn complain(&self, wrong: Wrong) {
        let viewport = |error, why: &str| {
            if let Some(v) = &self.viewport {
                v.post_error(error, why);
            }
        };
        match wrong {
            Wrong::Scale => {
                let why = "buffer size is not a multiple of its scale";
                self.resource.post_error(wl_surface::Error::InvalidSize, why);
            }
            Wrong::Fraction => viewport(wp_viewport::Error::BadSize, "size is not a whole number"),
            Wrong::Outside => viewport(wp_viewport::Error::OutOfBuffer, "source is not within the buffer"),
            Wrong::TooLarge => viewport(wp_viewport::Error::BadValue, "destination is too large"),
        }
    }
}

pub const GLOBALS: Globals = &[
    ("wp_viewporter", |d, _| d.create_global::<State, WpViewporter, ()>(1, ())),
    ("wp_fractional_scale_manager_v1", |d, _| d.create_global::<State, WpFractionalScaleManagerV1, ()>(1, ())),
    ("wp_single_pixel_buffer_manager_v1", |d, _| d.create_global::<State, WpSinglePixelBufferManagerV1, ()>(1, ())),
];

macro_rules! managers {
    ($($kind:ident)*) => {
        $(impl GlobalDispatch<$kind, ()> for State {
            fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<$kind>, _: &(), init: &mut DataInit<'_, Self>) {
                init.init(new, ());
            }
        })*
    };
}
managers!(WpViewporter WpFractionalScaleManagerV1 WpSinglePixelBufferManagerV1);

impl Dispatch<WpViewporter, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wp_viewporter::Request::GetViewport { id, surface } = request else { return };
        let n = surface.data::<Id>().copied().unwrap_or(0);
        let viewport = init.init(id, n);
        let Some(s) = state.surfaces.get_mut(&n) else { return };
        if s.viewport.as_ref().is_some_and(|v| v.is_alive()) {
            return resource.post_error(wp_viewporter::Error::ViewportExists, "surface has a viewport already");
        }
        s.viewport = Some(viewport);
    }
}

impl Dispatch<WpViewport, Id> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpViewport,
        request: wp_viewport::Request,
        id: &Id,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(s) = state.surfaces.get_mut(id) else {
            if !matches!(request, wp_viewport::Request::Destroy) {
                resource.post_error(wp_viewport::Error::NoSurface, "the surface is gone");
            }
            return;
        };
        let bad = || resource.post_error(wp_viewport::Error::BadValue, "not a rectangle");
        match request {
            wp_viewport::Request::SetSource { x, y, width: w, height: h } => {
                s.next_view.source = match (x, y, w, h) {
                    (-1.0, -1.0, -1.0, -1.0) => None,
                    _ if x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 => return bad(),
                    some => Some(some),
                };
            }
            wp_viewport::Request::SetDestination { width: w, height: h } => {
                s.next_view.to = match (w, h) {
                    (-1, -1) => None,
                    _ if w < 1 || h < 1 => return bad(),
                    some => Some(some),
                };
            }
            wp_viewport::Request::Destroy => (s.viewport, s.next_view) = (None, View::default()),
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, surface } = request else { return };
        let scale = init.init(id, ());
        let Some(s) = surface.data::<Id>().and_then(|n| state.surfaces.get_mut(n)) else { return };
        if s.fractional.as_ref().is_some_and(|f| f.is_alive()) {
            let error = wp_fractional_scale_manager_v1::Error::FractionalScaleExists;
            return resource.post_error(error, "surface has a scale already");
        }
        scale.preferred_scale(SCALE);
        s.fractional = Some(scale);
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpFractionalScaleV1,
        _: wp_fractional_scale_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<WpSinglePixelBufferManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpSinglePixelBufferManagerV1,
        request: wp_single_pixel_buffer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_single_pixel_buffer_manager_v1::Request::CreateU32RgbaBuffer { id, r, g, b, a } = request {
            let color = [a, r, g, b].iter().fold(0, |color, c| color << 8 | c >> 24);
            init.init(id, BufferInfo::of_color(color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: View = View { source: None, to: None };

    fn making(view: View) -> Result<Making, Wrong> {
        Making::new((4, 2), 1, Transform::Normal, view)
    }

    #[test]
    fn sizes() {
        assert!(making(ALL).unwrap().is_plain());
        assert!(making(View { to: Some((4, 2)), ..ALL }).unwrap().is_plain());
        assert!(!making(View { to: Some((2, 4)), ..ALL }).unwrap().is_plain());
        assert_eq!(making(View { source: Some((1.0, 0.0, 2.0, 1.0)), ..ALL }).unwrap().size, (2, 1));
        assert_eq!(making(View { source: Some((1.0, 0.0, 1.5, 1.0)), ..ALL }), Err(Wrong::Fraction));
        assert_eq!(making(View { source: Some((3.0, 0.0, 1.5, 1.0)), to: Some((1, 1)) }), Err(Wrong::Outside));
        assert_eq!(making(View { to: Some((i32::MAX, 1)), ..ALL }), Err(Wrong::TooLarge));
        assert_eq!(Making::new((4, 2), 2, Transform::_90, ALL).unwrap().size, (1, 2));
        assert_eq!(Making::new((4, 2), 3, Transform::Normal, ALL), Err(Wrong::Scale));
    }

    #[test]
    fn pictures() {
        let from = [1, 2, 3, 4, 5, 6, 7, 8].map(|n| n * 0x1010_1010);
        let make = |source, to| making(View { source, to }).unwrap().make(&from);
        assert_eq!(make(None, None), from);
        assert_eq!(make(Some((1.0, 1.0, 2.0, 1.0)), None), from[5..7]);
        // Each is the middle of four.
        assert_eq!(make(None, Some((2, 1))), [0x3838_3838, 0x5858_5858]);
        // Nothing from beyond the part shown.
        assert_eq!(make(Some((1.0, 0.0, 1.0, 1.0)), Some((3, 2))), [from[1]; 6]);
        assert_eq!(
            make(Some((0.0, 0.0, 2.0, 1.0)), Some((4, 1))),
            [0x1010_1010, 0x1414_1414, 0x1c1c_1c1c, 0x2020_2020]
        );
    }

    #[test]
    fn weights_are_whole() {
        for (start, size, count) in
            [(0.0f64, 7.0f64, 3), (0.25, 9.5, 4), (3.0, 1000.0, 1), (0.5, 0.25, 9), (0.0, 3.0, 1000)]
        {
            let last = (start + size).ceil() as usize;
            for (at, list) in weights(start, size, count) {
                assert_eq!(list.iter().sum::<u32>(), ONE);
                assert!(at >= start as usize && at + list.len() <= last, "{at} {list:?} of {start} {size}");
            }
        }
    }

    #[test]
    fn white_stays_white() {
        let white = vec![u32::MAX; 35];
        assert!(stretch(&white, 7, (0.3, 0.1, 6.1, 4.2), (23, 3)).iter().all(|p| *p == u32::MAX));
    }
}
