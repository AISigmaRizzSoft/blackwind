// SPDX-License-Identifier: MIT
//! What the user chose for all of BlackWind's own windows.
//!
//! Kept in `blackwind/settings.yaml` in the configuration folder. A file
//! `theme.css` next to it can change anything else about the look, on top of
//! the theme that was chosen.
use crate::panels::{self, Panel};
use std::io::Result;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dark: bool,
    /// One of [`ACCENTS`].
    pub accent: String,
    /// Font size in pixels, one of [`TEXT_SIZES`].
    pub text_size: i64,
    /// Type Japanese kana with Latin letters.
    pub kana: bool,
    /// Linux apps get the stand-ins for their toolkits that draw with libknight.
    pub front_ends: bool,
    /// PNG file to show behind everything. Empty for the theme's background.
    pub wallpaper: String,
    /// Ids of the apps with an icon on the desktop.
    pub desktop: Vec<String>,
    pub panels: Vec<Panel>,
    /// The theme that was chosen last. Empty for none.
    pub theme: String,
}

/// Names and colors to choose from.
pub const ACCENTS: [(&str, &str); 4] =
    [("violet", "#8b6cff"), ("blue", "#3b82f6"), ("green", "#22a06b"), ("orange", "#e8710a")];

pub const TEXT_SIZES: std::ops::RangeInclusive<i64> = 11..=22;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            dark: true,
            accent: "violet".into(),
            text_size: 15,
            kana: false,
            front_ends: false,
            wallpaper: String::new(),
            desktop: vec![],
            panels: panels::standard(),
            theme: String::new(),
        }
    }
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
