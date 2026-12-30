// SPDX-License-Identifier: MIT
//! Themes in the Cliché format, which `cliche/core.md` describes: checking, installing and finding them. They are only
//! data here, and nothing in one is ever run.
//!
//! Besides global themes there is one more kind, `blackwind.wallpapers`. It is an experiment, for finding out what a
//! specification for wallpapers needs:
//!
//! ```yaml
//! wallpapers:
//!   - id: hills
//!     name: Hills
//!     author: Someone                     # Whoever made the theme if missing
//!     images: [hills.png, hills-tall.png] # The same one in several shapes or sizes
//! ```
//!
//! Settings refer to a wallpaper as `THEME/ID`, or `GLOBAL_THEME/THEME/ID` if it belongs to a global theme.
pub mod abi;

pub const GLOBAL: &str = "cliche.global";
pub const WALLPAPERS: &str = "blackwind.wallpapers";
/// Images in themes must not be wider or higher, except for SVG.
pub const MAX_SIDE: u32 = 8192;

/// What a manifest says
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Theme {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub author: String,
    /// Empty if it has none, as are the ones below
    pub version: String,
    pub license: String,
    pub product: String,
    /// The path of an image
    pub thumbnail: String,
    /// `#rrggbb`
    pub accent: String,
    pub folder: String,
    /// Why it can't be used. The id is that of its folder then, and the rest may be missing.
    pub problem: String,
    pub warnings: Vec<String>,
    /// The user doesn't want this part of a global theme.
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pack {
    pub theme: Theme,
    /// What a global theme consists of
    pub parts: Vec<Theme>,
}

/// A theme that could be installed. See [`install`] and [`forget`].
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub new: Pack,
    /// The one that is installed under the same id
    pub old: Option<Pack>,
    /// Where it waits
    pub place: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wallpaper {
    /// What the settings call it
    pub reference: String,
    pub name: String,
    pub author: String,
    /// The paths of its images. There is at least one.
    pub images: Vec<String>,
}

#[doc(hidden)]
#[macro_export]
macro_rules! theme_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? ThemeFunctions, $crate::abi::functions().themes;
        /// Read a theme from a folder, ZIP or TAR file, and see whether it could be installed. It takes a while for
        /// large ones.
        fn check(from: str) -> std::io::Result<$crate::Checked>;
        /// Install a theme that was checked, with these of its parts disabled. It replaces the one with the same id.
        fn install(place: str, disabled: [String]) -> std::io::Result<()>;
        /// Disable a part of an installed global theme, or enable it again.
        fn disable(global: str, part: str, disabled: bool) -> std::io::Result<()>;
        /// Don't install it after all.
        fn forget(place: str) -> ();
        fn remove(id: str) -> std::io::Result<()>;
        /// All that are installed, sorted by name. Some may have a problem.
        fn installed() -> Vec<$crate::Pack>;
        /// Those of all installed themes
        fn wallpapers() -> Vec<$crate::Wallpaper>;
        fn wallpaper(reference: str) -> std::io::Result<$crate::Wallpaper>;
        }
    };
}
theme_functions!([bw_abi::functions]);
