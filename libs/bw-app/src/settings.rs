// SPDX-License-Identifier: MIT
//! What the user chose for all of BlackWind's own windows.
//!
//! Kept in `blackwind/settings.yaml` in the configuration folder. A file
//! `theme.css` next to it can change anything else about the look, on top of
//! the theme that was chosen.
use crate::panels::{self, Panel};
use crate::themes;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use yaml_rust2::{Yaml, YamlLoader};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dark: bool,
    /// One of [`ACCENTS`].
    pub accent: String,
    /// Font size in pixels, one of [`TEXT_SIZES`].
    pub text_size: i64,
    /// Type Japanese kana with Latin letters.
    pub kana: bool,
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

const LIGHT: &str = "
    @define-color window_bg #f7f5fc;
    @define-color window_fg #231e33;
    @define-color view_bg #ffffff;
    @define-color headerbar_bg #ece8f6;
";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            dark: true,
            accent: "violet".into(),
            text_size: 15,
            kana: false,
            wallpaper: String::new(),
            desktop: vec![],
            panels: panels::standard(),
            theme: String::new(),
        }
    }
}

impl Settings {
    /// Unknown or wrong entries are ignored, so that old and new versions can
    /// share a file.
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        let docs = YamlLoader::load_from_str(text).unwrap_or_default();
        let Some(y) = docs.first() else { return s };
        s.read_look(y);
        s.kana = y["kana"].as_bool().unwrap_or(s.kana);
        s.wallpaper = y["wallpaper"].as_str().unwrap_or_default().into();
        let apps = y["desktop"].as_vec().map(Vec::as_slice).unwrap_or_default();
        s.desktop = apps.iter().filter_map(|a| Some(a.as_str()?.to_string())).collect();
        s.text_size = y["text-size"].as_i64().filter(|t| TEXT_SIZES.contains(t)).unwrap_or(s.text_size);
        s.theme = y["theme"].as_str().unwrap_or_default().into();
        s
    }

    /// The part that themes have too.
    pub(crate) fn read_look(&mut self, y: &Yaml) {
        self.dark = y["dark"].as_bool().unwrap_or(self.dark);
        if let Some(a) = y["accent"].as_str().filter(|a| ACCENTS.iter().any(|(n, _)| n == a)) {
            self.accent = a.into();
        }
        if let Some(p) = panels::parse(&y["panels"]) {
            self.panels = p;
        }
    }

    fn write(&self) -> String {
        let Settings { dark, accent, text_size, kana, wallpaper, desktop, panels, theme } = self;
        let desktop: Vec<String> = desktop.iter().map(|a| quote(a)).collect();
        format!(
            "dark: {dark}\naccent: {accent}\ntext-size: {text_size}\nkana: {kana}\n\
             wallpaper: {}\ndesktop: [{}]\ntheme: {}\n{}",
            quote(wallpaper),
            desktop.join(", "),
            quote(theme),
            panels::write(panels)
        )
    }

    pub fn load() -> Settings {
        let text = folder().and_then(|f| std::fs::read_to_string(f.join("settings.yaml")).ok());
        Settings::parse(&text.unwrap_or_default())
    }

    pub fn save(&self) -> Result<()> {
        self.save_in(&folder().ok_or_else(|| Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?)
    }

    fn save_in(&self, folder: &Path) -> Result<()> {
        std::fs::create_dir_all(folder)?;
        // Replaced in one step, so nobody reads half a file.
        let new = folder.join(format!("settings.yaml.{}", std::process::id()));
        std::fs::write(&new, self.write())?;
        std::fs::rename(&new, folder.join("settings.yaml"))
    }

    /// Style sheets of the theme and of the user.
    pub fn theme_css(&self) -> String {
        let own = folder().and_then(|f| std::fs::read_to_string(f.join("theme.css")).ok()).unwrap_or_default();
        let theme = themes::css(&self.theme);
        if theme.is_empty() || own.is_empty() {
            return theme + &own;
        }
        format!("{theme}\n{own}")
    }

    /// Colors and text size as a style sheet.
    pub fn css(&self) -> String {
        let accent = ACCENTS.iter().find(|(n, _)| *n == self.accent).unwrap_or(&ACCENTS[0]).1;
        let colors = if self.dark { "" } else { LIGHT };
        format!("{colors}@define-color accent {accent};\nwindow {{ font-size: {}px }}\n", self.text_size)
    }
}

/// Text as YAML, whatever is in it.
pub(crate) fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

pub(crate) fn folder() -> Option<PathBuf> {
    let var = |n| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?.join("blackwind"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::{Edge, Part};

    #[test]
    fn files() {
        let s = Settings { dark: false, accent: "green".into(), text_size: 20, kana: true, ..Default::default() };
        let s = Settings { wallpaper: "/a \"b\"\\: é\n#".into(), desktop: vec!["x y".into(), "yes".into()], ..s };
        let parts = vec![Part::Space, Part::App("a: \"b\"".into()), Part::Session];
        let panels =
            vec![Panel { edge: Edge::Left, full: false, parts }, Panel { edge: Edge::Top, full: true, parts: vec![] }];
        let s = Settings { theme: "My: own".into(), panels, ..s };
        assert_eq!(Settings::parse(&s.write()), s);
        assert_eq!(Settings::parse("text-size: 999\naccent: [1]\nfuture: 1"), Settings::default());
        for broken in ["", ": : :", "- 1", "\"", "dark: maybe"] {
            assert_eq!(Settings::parse(broken), Settings::default(), "{broken}");
        }
        let none = Settings { panels: vec![], ..Default::default() };
        assert_eq!(Settings::parse(&none.write()), none);
        let some = "panels: [5, {edge: up}, {edge: top, parts: [clock, future, {app: 1}, {app: x}]}]";
        let parts = vec![Part::Clock, Part::App("x".into())];
        assert_eq!(Settings::parse(some).panels, [Panel { edge: Edge::Top, full: true, parts }]);
        let dir = std::env::temp_dir().join(format!("bw-settings-{}", std::process::id()));
        s.save_in(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
