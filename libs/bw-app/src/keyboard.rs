// SPDX-License-Identifier: MIT
//! From physical keys to what they mean and type.
use crate::abi;
use knight::{Key, Modifiers};
use std::io::Result;

pub struct Keyboard {
    /// In the shared library
    pub(crate) raw: *mut (),
}

/// A key press.
#[derive(Debug, PartialEq, Default)]
pub struct Stroke {
    pub key: Option<Key>,
    pub modifiers: Modifiers,
    /// What it types. Empty for shortcuts.
    pub text: String,
    /// The X11 number of the symbol on it.
    pub symbol: u32,
}

#[doc(hidden)]
#[macro_export]
macro_rules! keyboard_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? KeyboardFunctions, Keyboard, $crate::abi::functions().keyboard;
        /// All keys are up, as far as this window knows.
        fn reset[&mut]() -> ();
        fn update[&mut](code: u32, pressed: bool) -> ();
        /// Someone else keeps track of modifiers: held, latched, locked, and the layout.
        fn set[&mut](held: u32, latched: u32, locked: u32, layout: u32) -> ();
        /// Which locks are on, as in [`bw_native::Event::Locks`].
        fn set_locks[&mut](on: u32) -> ();
        /// The key of one of these locks, or zero.
        fn lock_key[&](lock: u32) -> u32;
        /// Modifiers as X11 has them: shift 1, caps lock 2, ctrl 4, alt 8, super 64.
        fn mask[&]() -> u32;
        /// Whether holding this key repeats it.
        fn repeats[&](code: u32) -> bool;
        /// What is on a key, for when it goes up.
        fn plain[&](code: u32) -> $crate::keyboard::Stroke;
        /// What pressing a key means now.
        fn stroke[&mut](code: u32) -> $crate::keyboard::Stroke;
        }
    };
}
keyboard_functions!([bw_abi::table]);

impl Drop for Keyboard {
    fn drop(&mut self) {
        (abi::functions().drop_keyboard)(self.raw)
    }
}

impl Keyboard {
    /// The layout comes from the `XKB_DEFAULT_*` variables, or else is US.
    pub fn new() -> Result<Keyboard> {
        Ok(Keyboard { raw: (abi::functions().new_keyboard)().result()? })
    }

    /// With a layout in xkbcommon's own format.
    pub fn from_text(layout: String) -> Result<Keyboard> {
        Ok(Keyboard { raw: (abi::functions().keyboard_from_text)(layout.as_str().into()).result()? })
    }
}
