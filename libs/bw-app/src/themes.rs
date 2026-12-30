// SPDX-License-Identifier: MIT
//! A whole look as one folder, to give to others. Provisional: a specification
//! for themes will replace this format, so it should stay small. It can have:
//!
//! - `theme.yaml`: `dark`, `accent` and `panels`, as in the settings
//! - `theme.css`: anything else about the look
//! - `wallpaper.png`, `.jpg`, `.jpeg`, `.webp`, `.gif` or `.svg`
//!
//! They are in `blackwind/themes` in the configuration folder, and are only
//! data. Nothing in one is ever run.
use crate::Settings;
use std::ffi::OsString;
use std::io::Result;
use std::path::PathBuf;

#[doc(hidden)]
#[macro_export]
macro_rules! theme_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? ThemeFunctions, $crate::abi::functions().themes;
        /// All there are: those that come with BlackWind, then the user's.
        fn list() -> Vec<String>;
        /// The settings with this theme. What it doesn't say stays as it is.
        fn apply(name: str, old: $crate::Settings) -> std::io::Result<$crate::abi::NewSettings>;
        /// See [`save`].
        fn save_as(name: str, look: $crate::Settings) -> std::io::Result<bw_abi::Bytes>;
        }
    };
}
theme_functions!([bw_abi::functions]);

/// Make a theme from how everything looks now. Returns its folder.
pub fn save(name: &str, look: &Settings) -> Result<PathBuf> {
    // SAFETY: a program of the same version made them from such a name.
    save_as(name, look).map(|path| unsafe { OsString::from_encoded_bytes_unchecked(path) }.into())
}
