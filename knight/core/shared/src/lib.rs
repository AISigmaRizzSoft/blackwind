// SPDX-License-Identifier: MIT
//! `libknight.so`: the only file with the engine in it. Our own programs use it through the crate `knight`, and
//! toolkits in other languages through the C functions in `knight/layers/c`.
#![recursion_limit = "512"]
use bw_abi::Wired;
use interface::abi::{Functions, Picture, Text, UiFunctions};
use interface::{Action, Align, Event, Id, Image, Origin, Press, Problem, Rect, TextInput};
// For its C functions.
use knight_c as _;
use knight_engine::{Fonts, Ui};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::ffi::OsStr;
use std::path::Path;

bw_abi::export!(
    Functions,
    Functions {
        fonts_installed,
        fonts_in_folder,
        fonts_share,
        fonts_drop,
        ui_new,
        ui_drop,
        text_of,
        paint,
        cover,
        ui: interface::ui_functions!([bw_abi::serve] Ui),
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

fn boxed<T>(v: T) -> *mut () {
    Box::into_raw(Box::new(v)).cast()
}

extern "C" fn fonts_installed() -> *mut () {
    Fonts::installed().map_or(std::ptr::null_mut(), boxed)
}

extern "C" fn fonts_in_folder(name: SVec<u8>) -> *mut () {
    // SAFETY: the name comes from such a text in a program of the same version.
    let name = unsafe { OsStr::from_encoded_bytes_unchecked(&name) };
    Fonts::in_folder(Path::new(name)).map_or(std::ptr::null_mut(), boxed)
}

extern "C" fn fonts_share(fonts: *mut ()) -> *mut () {
    boxed(unsafe { &*fonts.cast::<Fonts>() }.clone())
}

extern "C" fn fonts_drop(fonts: *mut ()) {
    drop(unsafe { Box::<Fonts>::from_raw(fonts.cast()) })
}

extern "C" fn ui_new(fonts: *mut (), title: SString) -> *mut () {
    boxed(Ui::new(unsafe { &*fonts.cast::<Fonts>() }.clone(), &title))
}

extern "C" fn ui_drop(ui: *mut ()) {
    drop(unsafe { Box::<Ui>::from_raw(ui.cast()) })
}

extern "C" fn text_of(ui: *mut (), id: u64) -> Text {
    let text = unsafe { &*ui.cast::<Ui>() }.text_of(Id::keep(id));
    Text { at: text.as_ptr().cast(), length: text.len() as u64 }
}

extern "C" fn paint(ui: *mut (), pixels: *mut (), length: u64, width: u64, scale: f32) {
    let (ui, pixels) =
        unsafe { (&mut *ui.cast::<Ui>(), std::slice::from_raw_parts_mut(pixels.cast::<u32>(), length as usize)) };
    ui.paint(pixels, width as usize, scale)
}

extern "C" fn cover(picture: Picture, width: u64, height: u64) -> Picture {
    Image::give(knight_engine::cover(&Image::keep(picture), width as usize, height as usize))
}
