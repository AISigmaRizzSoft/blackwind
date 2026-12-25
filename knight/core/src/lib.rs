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
//! let mut ui = Ui::new(Fonts::installed().unwrap(), "Example");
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
pub use types::*;

use std::path::Path;

/// Copies share the same fonts, so that a program's windows don't each load
/// them.
pub struct Fonts {
    /// In the shared library
    raw: *mut (),
}

impl Fonts {
    /// All fonts installed on this system, or None if there are none. Slow, so
    /// do it once per program.
    pub fn installed() -> Option<Fonts> {
        Fonts::some((abi::functions().fonts_installed)())
    }

    /// Only the fonts in a folder. The result looks the same everywhere.
    pub fn in_folder(folder: &Path) -> Option<Fonts> {
        // Names of folders don't have to be text.
        let name = folder.as_os_str().as_encoded_bytes();
        Fonts::some((abi::functions().fonts_in_folder)(name.into()))
    }

    /// Give them to another of our libraries.
    #[doc(hidden)]
    pub fn into_raw(self) -> *mut () {
        std::mem::ManuallyDrop::new(self).raw
    }

    /// # Safety
    /// The pointer has to come from [`Fonts::into_raw`], and be used once.
    #[doc(hidden)]
    pub unsafe fn from_raw(raw: *mut ()) -> Fonts {
        Fonts { raw }
    }

    fn some(raw: *mut ()) -> Option<Fonts> {
        (!raw.is_null()).then_some(Fonts { raw })
    }
}

impl Clone for Fonts {
    fn clone(&self) -> Fonts {
        Fonts { raw: (abi::functions().fonts_share)(self.raw) }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        (abi::functions().fonts_drop)(self.raw)
    }
}

/// A window with its widgets
pub struct Ui {
    /// In the shared library
    raw: *mut (),
}

impl Ui {
    /// A window with a vertical box in it.
    pub fn new(fonts: Fonts, title: &str) -> Ui {
        Ui { raw: (abi::functions().ui_new)(fonts.raw, title.into()) }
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
