// SPDX-License-Identifier: MIT
//! What the user chose for all of BlackWind's own windows.
//!
//! Kept in `blackwind/settings.yaml` in the configuration folder. A file
//! `theme.css` next to it can change anything else about the look, on top of
//! the theme that was chosen.
use crate::panels::{self, Panel};
use crate::widgets::{self, Placed, Widget};
use bwbus::shortcuts::Chosen;
use std::io::Result;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dark: bool,
    /// One of [`ACCENTS`].
    pub accent: String,
    /// Font size in pixels, one of [`TEXT_SIZES`].
    pub text_size: i64,
    /// Type Japanese kana with Latin letters.
    pub kana: bool,
    /// Caps Lock and Escape change places, in all apps.
    pub swap_escape: bool,
    /// Whether these are on after logging in.
    pub caps_lock: bool,
    pub num_lock: bool,
    pub scroll_lock: bool,
    /// The pointer selects windows without a click.
    pub hover: bool,
    /// After this many ms, one of [`HOVER_DELAYS`].
    pub hover_delay: i64,
    /// Not this close to an edge, in pixels, one of [`HOVER_MARGINS`].
    pub hover_margin: i64,
    /// Lock the screen after so many minutes without input, one of [`LOCK_AFTER`]. Zero for never.
    pub lock_after: i64,
    /// Lock it when the computer wakes up.
    pub lock_asleep: bool,
    /// Windows are tiles on workspaces that are used for the first time.
    pub tiling: bool,
    /// Apps that were open when the last session ended open again.
    pub reopen: bool,
    /// The app that Super+Enter starts, by its id or name in the launcher. Empty for one that is there.
    pub terminal: String,
    /// Which keys do something everywhere, where the user wants others than the usual ones. See [`bwbus::shortcuts`].
    pub shortcuts: Chosen,
    /// Linux apps get the stand-ins for their toolkits that draw with libknight.
    pub front_ends: bool,
    /// Windows programs that run in Wine get our driver, if it fits.
    pub wine_driver: bool,
    /// The launcher has the Linux apps that are installed.
    pub xdg_apps: bool,
    /// PNG, JPEG or WebP file to show behind everything. Empty for the theme's background.
    pub wallpaper: String,
    /// Ids of the apps with an icon on the desktop.
    pub desktop: Vec<String>,
    /// Where those are shown.
    pub desktop_icons: DesktopIcons,
    pub panels: Vec<Panel>,
    /// What is in the quick settings. The small ones are three across.
    pub hub: Vec<Widget>,
    /// On the desktop
    pub loose: Vec<Placed>,
    /// On the lock screen. The password is always among them.
    pub lock: Vec<Placed>,
    /// The theme that was chosen last. Empty for none.
    pub theme: String,
}

/// On which monitors the desktop has its icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopIcons {
    Nowhere,
    Main,
    All,
}

impl DesktopIcons {
    /// With their names in files.
    pub const ALL: [(DesktopIcons, &str); 3] =
        [(DesktopIcons::Nowhere, "nowhere"), (DesktopIcons::Main, "main"), (DesktopIcons::All, "all")];
}

/// Names and colors to choose from.
pub const ACCENTS: [(&str, &str); 4] =
    [("violet", "#8b6cff"), ("blue", "#3b82f6"), ("green", "#22a06b"), ("orange", "#e8710a")];

/// Normalize a six-digit custom accent color.
pub fn custom_accent(text: &str) -> Option<String> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{digits}").to_ascii_uppercase())
}

pub const TEXT_SIZES: std::ops::RangeInclusive<i64> = 11..=22;

pub const HOVER_DELAYS: std::ops::RangeInclusive<i64> = 0..=1000;
pub const HOVER_MARGINS: std::ops::RangeInclusive<i64> = 0..=60;
pub const LOCK_AFTER: std::ops::RangeInclusive<i64> = 0..=60;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            dark: true,
            accent: "violet".into(),
            text_size: 15,
            kana: false,
            swap_escape: false,
            caps_lock: false,
            num_lock: false,
            scroll_lock: false,
            hover: false,
            hover_delay: 200,
            hover_margin: 12,
            lock_after: 0,
            lock_asleep: true,
            tiling: false,
            reopen: true,
            terminal: String::new(),
            shortcuts: Chosen::new(),
            front_ends: false,
            wine_driver: false,
            xdg_apps: true,
            wallpaper: String::new(),
            desktop: vec![],
            desktop_icons: DesktopIcons::Main,
            panels: panels::standard(),
            hub: widgets::standard_hub(),
            loose: vec![],
            lock: widgets::standard_lock(),
            theme: String::new(),
        }
    }
}

/// The folder of something that isn't always installed, such as `front-ends`. It is next to the programs, or in `lib`.
pub fn add_on(name: &str) -> Option<PathBuf> {
    let programs = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let places = [programs.join(name), programs.with_file_name(name), programs.with_file_name("lib").join(name)];
    places.into_iter().find(|p| p.is_dir())
}

#[doc(hidden)]
#[macro_export]
macro_rules! settings_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? SettingsFunctions, $crate::abi::functions().settings;
        fn load() -> $crate::abi::NewSettings;
        fn save(settings: $crate::Settings) -> std::io::Result<()>;
        fn css(settings: $crate::Settings) -> String;
        fn theme_css(settings: $crate::Settings) -> String;
        }
    };
}
settings_functions!([bw_abi::functions]);

impl Settings {
    /// Unknown or wrong entries are ignored, so that old and new versions can
    /// share a file.
    pub fn load() -> Settings {
        load()
    }

    pub fn save(&self) -> Result<()> {
        save(self)
    }

    /// Style sheets of the theme and of the user.
    pub fn theme_css(&self) -> String {
        theme_css(self)
    }

    /// Colors and text size as a style sheet.
    pub fn css(&self) -> String {
        css(self)
    }
}
