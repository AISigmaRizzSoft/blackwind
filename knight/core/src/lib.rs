// SPDX-License-Identifier: MIT
//! libknight for our own programs: a tree of widgets, styled with CSS, laid out, drawn, and driven by input events.
//!
//! It knows nothing about windows or operating systems. Whoever embeds it passes in events and shows the pixels.
//!
//! This crate is only the interface. The engine is in `libknight.so`, from the folders `engine` and `shared`, and is
//! loaded when it's first used. Toolkits in other languages use `knight/layers/c/knight.h` instead.
//!
//! ```no_run
//! use knight::*;
//! let mut ui = Ui::new(Fonts::installed(), "Example");
//! let button = ui.button("Press me");
//! ui.add(ui.root(), button);
//! ui.layout(200.0, 100.0);
//! let r = ui.rect(button);
//! for pressed in [true, false] {
//!     ui.event(Event::Button { button: 1, pressed, x: r.x + 5.0, y: r.y + 5.0 });
//! }
//! assert_eq!(ui.take_actions(), [Action::Clicked(button)]);
//! ```
#![recursion_limit = "512"]
pub mod abi;
mod types;
pub use bwtext::Fonts;
pub use types::*;

/// A window with its widgets
pub struct Ui {
    /// In the shared library
    raw: *mut (),
}

impl Ui {
    /// A window with a vertical box in it.
    pub fn new(fonts: Fonts, title: &str) -> Ui {
        Ui { raw: (abi::functions().ui_new)(fonts.into_raw(), title.into()) }
    }

    /// For a program to use a window that another of our libraries has.
    #[doc(hidden)]
    pub fn raw(&self) -> *mut () {
        self.raw
    }

    /// # Safety
    /// The pointer has to come from [`Ui::raw`], and that one has to stay for as long.
    #[doc(hidden)]
    pub unsafe fn borrowed(raw: *mut ()) -> std::mem::ManuallyDrop<Ui> {
        std::mem::ManuallyDrop::new(Ui { raw })
    }

    /// The text of a label or entry.
    pub fn text_of(&self, id: Id) -> &str {
        let t = (abi::functions().text_of)(self.raw, id.number());
        // SAFETY: it is a str in there, and nothing can change that while this is borrowed.
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(t.at.cast(), t.length as usize)) }
    }

    /// Draw the window into `width` pixels per row, 0xAARRGGBB with colors
    /// premultiplied. `scale` is the number of pixels per layout unit.
    pub fn paint(&mut self, pixels: &mut [u32], width: usize, scale: f32) {
        (abi::functions().paint)(self.raw, pixels.as_mut_ptr().cast(), pixels.len() as u64, width as u64, scale)
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        (abi::functions().ui_drop)(self.raw)
    }
}
