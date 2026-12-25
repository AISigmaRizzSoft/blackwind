// SPDX-License-Identifier: MIT
//! What crosses between `libknight.so` and `libknight_wayland.so`.
use crate::Windows;
use bw_abi::Outcome;
use bwos::Handle;
use stabby::string::String as SString;
use std::io::{Error, Result};
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! window_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? WindowFunctions, Windows, $crate::abi::functions().windows;
        /// 0 if there is no such window, 1 for a normal one, 2 for a popup, 3 for a picture next to the pointer.
        fn kind[&](window: i32) -> i32;
        fn window[&mut](title: str) -> i32;
        /// None if it can't be opened.
        fn popup[&mut](parent: i32, place: $crate::Place, width: i32, height: i32) -> Option<i32>;
        /// Gives an open popup another place and size, unless it has to be opened again for that.
        fn move_popup[&mut](window: i32, place: $crate::Place, width: i32, height: i32) -> bool;
        fn close[&mut](window: i32) -> ();
        fn set_title[&](window: i32, title: str) -> ();
        fn set_parent[&](window: i32, parent: i32) -> ();
        fn set_limits[&](window: i32, least: (i32, i32), most: (i32, i32)) -> ();
        fn set_state[&](window: i32, state: i32, on: bool) -> ();
        fn minimize[&](window: i32) -> ();
        fn start_move[&](window: i32) -> ();
        fn start_resize[&](window: i32, sides: i32) -> ();
        fn set_cursor[&mut](name: str) -> ();
        /// Whether it can have another picture now.
        fn is_ready[&](window: i32) -> bool;
        fn want_frame[&mut](window: i32) -> ();
        fn next[&mut]() -> Option<$crate::Event>;
        fn flush[&mut]() -> ();
        /// The number of what to wait for. See [`Windows::watch`].
        fn source[&]() -> i64;
        /// How long to wait at most, in milliseconds
        fn timeout[&]() -> Option<i32>;
        fn copy[&mut](formats: Vec<String>) -> ();
        fn screens[&]() -> Vec<$crate::Screen>;
        fn formats[&]() -> Vec<String>;
        /// Where what was copied can be read, once the other app has sent it.
        fn paste[&mut](format: str) -> Option<Handle>;
        /// Something to draw what is dragged in.
        fn icon[&mut](x: i32, y: i32) -> i32;
        fn set_hotspot[&mut](icon: i32, x: i32, y: i32) -> ();
        /// Only while a button is down, and the pointer isn't ours until it is dropped.
        fn drag[&mut](from: i32, icon: i32, formats: Vec<String>, actions: u32) -> bool;
        fn drag_formats[&]() -> Vec<String>;
        /// Whether what is over a window could be dropped there, and what for.
        fn drag_answer[&](format: Option<String>, actions: u32, best: u32) -> ();
        fn drag_read[&mut](format: str) -> Option<Handle>;
        /// Everything that was dropped has been read, or it isn't wanted.
        fn drag_finish[&mut](taken: bool) -> ();
        }
    };
}
window_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    pub open: extern "C" fn(SString) -> Outcome<*mut ()>,
    pub close: extern "C" fn(*mut ()),
    /// The window, width, height, pixels and how many
    pub show: extern "C" fn(*mut (), i32, u32, u32, *const (), u64) -> Outcome<bool>,
    pub windows: WindowFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "knight_wayland";
    const MAJOR: u32 = 1;
}

pub(crate) fn try_functions() -> Result<&'static Functions> {
    static LOADED: OnceLock<std::result::Result<&'static Functions, String>> = OnceLock::new();
    LOADED.get_or_init(bw_abi::try_load).clone().map_err(Error::other)
}

pub(crate) fn functions() -> &'static Functions {
    try_functions().expect("there are only windows with the library")
}

/// Something that happened. The fields mean what they do in `KnEvent`, and those that a kind doesn't have are 0.
#[stabby::stabby]
#[derive(Default)]
pub struct Event {
    pub text: SString,
    pub x: f64,
    pub y: f64,
    /// It belongs to whoever gets the event. -1 if there is none.
    pub handle: i64,
    pub kind: i32,
    pub window: i32,
    pub time: u32,
    pub modifiers: u32,
    pub button: i32,
    pub down: i32,
    pub precise: i32,
    pub code: i32,
    pub symbol: i32,
    pub key: i32,
    pub width: i32,
    pub height: i32,
    pub state: i32,
}

/// Where a popup goes, as in `KnPlace`
#[stabby::stabby]
#[derive(Clone, Copy)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub anchor: i32,
    pub gravity: i32,
    pub dx: i32,
    pub dy: i32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub grab: bool,
}

/// Where it is and how large in what positions are in, in millimetres, in thousandths of a hertz, and its name
#[stabby::stabby]
#[derive(Clone, Default)]
pub struct Screen {
    pub name: SString,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub real_width: i32,
    pub real_height: i32,
    pub rate: i32,
    pub scale: i32,
}

bw_abi::as_they_are!(Event Place Screen);
bw_abi::lent_as_copies!(Place);
