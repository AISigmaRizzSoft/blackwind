// SPDX-License-Identifier: MIT
//! `libbwtext.so`: the only file that reads fonts. Programs use it through the crate `bwtext`.
mod draw;
mod fallback;
mod fonts;
mod truetype;

use bw_abi::export;
use fonts::{Fonts, Text};
use interface::abi::{Fitting, Functions, Letters, Made, Marked, Part, Widths};
use interface::{Font, Ink, Line, Motion, Span};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

export!(
    Functions,
    Functions {
        fonts_installed,
        fonts_in_folder,
        fonts_built_in,
        fonts_share,
        fonts_drop,
        widths,
        line_height,
        lay_out,
        text_share,
        text_drop,
        hit,
        cursor,
        between,
        moved,
        marks,
        draw,
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

type Inside = Mutex<fonts::Loaded>;

fn fonts<'a>(raw: *mut ()) -> &'a Inside {
    unsafe { &*raw.cast() }
}

fn text<'a>(raw: *mut ()) -> &'a Text {
    unsafe { &*raw.cast() }
}

fn out(f: Fonts) -> *mut () {
    Arc::into_raw(f).cast_mut().cast()
}

fn shared(raw: *mut ()) -> Fonts {
    unsafe {
        Arc::increment_strong_count(raw.cast::<Inside>());
        Arc::from_raw(raw.cast())
    }
}

extern "C" fn fonts_installed() -> *mut () {
    out(fonts::installed())
}

extern "C" fn fonts_in_folder(name: SVec<u8>) -> *mut () {
    // SAFETY: the name comes from such a text in a program of the same version.
    let name = unsafe { OsStr::from_encoded_bytes_unchecked(&name) };
    out(fonts::in_folder(Path::new(name)))
}

extern "C" fn fonts_built_in() -> *mut () {
    out(fonts::built_in())
}

extern "C" fn fonts_share(raw: *mut ()) -> *mut () {
    out(shared(raw))
}

extern "C" fn fonts_drop(raw: *mut ()) {
    drop(unsafe { Arc::from_raw(raw.cast::<Inside>()) })
}

fn spans(parts: &SVec<Part>) -> Vec<Span> {
    parts.iter().map(Span::from).collect()
}

extern "C" fn widths(raw: *mut (), text: SString, parts: SVec<Part>, font: Letters) -> Widths {
    let (word, whole) = fonts::lock(fonts(raw)).widths(&text, &spans(&parts), &Font::from(&font));
    Widths { word, whole }
}

extern "C" fn line_height(raw: *mut (), font: Letters) -> f32 {
    let font = Font::from(&font);
    fonts::lock(fonts(raw)).lines_of(&font)(font.size)
}

extern "C" fn lay_out(raw: *mut (), text: SString, parts: SVec<Part>, font: Letters, fit: Fitting) -> Made {
    let (width, fit) = fit.get();
    let buffer = fonts::lock(fonts(raw)).lay_out(&text, &spans(&parts), &Font::from(&font), width, fit);
    let line =
        |r: cosmic_text::LayoutRun| Line { top: r.line_top, height: r.line_height, base: r.line_y, width: r.line_w };
    let lines = buffer.layout_runs().map(line).collect();
    let from_right = buffer.is_rtl(0) == Some(true) && buffer.size().0.is_none();
    let made = Rc::new(Text::new(buffer, shared(raw)));
    Made { raw: Rc::into_raw(made).cast_mut().cast(), lines, from_right }
}

extern "C" fn text_share(raw: *mut ()) -> *mut () {
    unsafe { Rc::increment_strong_count(raw.cast::<Text>()) };
    raw
}

extern "C" fn text_drop(raw: *mut ()) {
    drop(unsafe { Rc::from_raw(raw.cast::<Text>()) })
}

extern "C" fn hit(raw: *mut (), x: f32, y: f32) -> SVec<[u64; 2]> {
    text(raw).hit(x, y).map(|(line, at)| [line as u64, at as u64]).into_iter().collect()
}

extern "C" fn cursor(raw: *mut (), at: u64) -> f32 {
    text(raw).cursor(at as usize)
}

extern "C" fn between(raw: *mut (), from: u64, to: u64) -> SVec<[f32; 2]> {
    text(raw).between(from as usize, to as usize).into_iter().collect()
}

extern "C" fn moved(raw: *mut (), from: u64, motion: Motion) -> u64 {
    text(raw).moved(from as usize, motion) as u64
}

extern "C" fn marks(raw: *mut ()) -> SVec<Marked> {
    text(raw).marks().into_iter().map(Marked::from).collect()
}

extern "C" fn draw(raw: *mut (), pixels: *mut (), length: u64, width: u64, ink: Ink, left: SVec<f32>) {
    let pixels = unsafe { std::slice::from_raw_parts_mut(pixels.cast::<u32>(), length as usize) };
    text(raw).draw(pixels, width as usize, &ink, &left)
}
