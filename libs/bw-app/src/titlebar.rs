// SPDX-License-Identifier: MIT
//! Title bars for apps that don't draw their own, for interface layers.
use crate::abi;
use knight::Fonts;

/// How title bars look.
pub struct Look {
    /// In the shared library
    raw: *mut (),
}

impl Look {
    pub fn new(fonts: Fonts) -> Look {
        Look { raw: (abi::functions().new_look)(fonts.into_raw()) }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        (abi::functions().drop_look)(self.raw)
    }
}

#[stabby::stabby]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Minimize, Button::Maximize, Button::Close];
}

/// What the user did with a title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Used {
    Button(Button),
    /// Pressed the bar itself, to drag the window.
    Move,
    /// Double-clicked it.
    Twice,
}

pub struct TitleBar {
    /// In the shared library
    raw: *mut (),
    pub height: i32,
}

#[doc(hidden)]
#[macro_export]
macro_rules! title_bar_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? TitleBarFunctions, TitleBar, $crate::abi::functions().title_bar;
        fn set_title[&mut](title: str) -> ();
        fn set_maximized[&mut](on: bool) -> ();
        /// The pointer is here, or somewhere else.
        fn point[&mut](at: Option<(i32, i32)>) -> ();
        /// Whether a point is on one of the buttons.
        fn is_button[&](x: i32, y: i32) -> bool;
        fn press[&mut](button: u32, pressed: bool, x: i32, y: i32) -> Vec<$crate::titlebar::Used>;
        /// Whether the button that is down went down here.
        fn holds[&]() -> bool;
        fn set_holds[&mut](on: bool) -> ();
        /// Whether [`TitleBar::draw`] would draw something different from last time.
        fn needs_paint[&]() -> bool;
        /// Draw at this width, `width * height` pixels.
        fn draw[&mut](width: i32, active: bool) -> bw_abi::Pixels;
        }
    };
}
title_bar_functions!([bw_abi::table]);

impl TitleBar {
    /// With these buttons, and as high as given, or as it wants to be.
    pub fn new(look: &Look, title: &str, buttons: &[Button], height: Option<i32>) -> TitleBar {
        // Zero for as it wants, since a bar has at least one line.
        let height = height.map_or(0, |h| h.max(1));
        let new = (abi::functions().new_title_bar)(look.raw, title.into(), buttons.into(), height);
        TitleBar { raw: new.raw, height: new.height }
    }
}

impl Drop for TitleBar {
    fn drop(&mut self) {
        (abi::functions().drop_title_bar)(self.raw)
    }
}
