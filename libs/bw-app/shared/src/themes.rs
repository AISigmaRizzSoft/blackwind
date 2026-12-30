// SPDX-License-Identifier: MIT
//! Themes in files. The interface crate says what they look like.
use crate::pictures::TYPES;
use crate::settings::{folder, quote, read_look, theme_css, write_layout, VERSION};
use interface::Settings;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use yaml_rust2::parser::{Event, EventReceiver, Parser};
use yaml_rust2::{Yaml, YamlLoader};

/// Text files in a theme are never this large.
const MAX_TEXT: u64 = 256 << 10;

/// Layouts that come with BlackWind. They leave colors and wallpaper alone.
const BUILT_IN: [(&str, &str); 3] = [
    ("Classic", "panels: [{edge: bottom, parts: [launcher, windows, tray, audio, clock, quick-settings]}]"),
    (
        "Dock",
        "panels:
          - {edge: top, parts: [session, space, clock, space, tray, audio, quick-settings]}
          - {edge: bottom, length: fit, parts: [launcher, windows]}",
    ),
    ("Sidebar", "panels: [{edge: left, parts: [launcher, windows, tray, audio, clock, quick-settings]}]"),
];

fn themes() -> Result<PathBuf> {
    let folder = folder().ok_or_else(|| Error::other("neither XDG_CONFIG_HOME nor HOME is set"))?;
    Ok(folder.join("themes"))
}

/// Names become folders, so they must not lead anywhere else.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.trim() == name
        && !name.starts_with('.')
        && !name.contains(|c: char| c == '/' || c == '\\' || c.is_control())
}

fn folder_of(name: &str) -> Option<PathBuf> {
    Some(themes().ok()?.join(is_name(name).then_some(name)?))
}

/// All there are: those that come with BlackWind, then the user's.
pub fn list() -> Vec<String> {
    let entries = themes().ok().and_then(|t| std::fs::read_dir(t).ok());
    let mut own: Vec<String> = entries
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| is_name(n) && !is_built_in(n) && folder_of(n).is_some_and(|f| f.join("theme.yaml").is_file()))
        .collect();
    own.sort_by_key(|n| n.to_lowercase());
    BUILT_IN.iter().map(|(n, _)| n.to_string()).chain(own).collect()
}

fn is_built_in(name: &str) -> bool {
    BUILT_IN.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
}

/// Read a text file made by someone else.
fn read(path: &Path) -> Result<String> {
    // Anything but a file could keep us waiting forever.
    let about = std::fs::metadata(path)?;
    if !about.is_file() || about.len() > MAX_TEXT {
        return Err(Error::other(format!("{} is not a small file", path.display())));
    }
    std::fs::read_to_string(path)
}

/// Aliases in YAML can make a few lines fill all memory.
fn parse(text: &str) -> Result<Yaml> {
    struct Aliases(bool);
    impl EventReceiver for Aliases {
        fn on_event(&mut self, e: Event) {
            self.0 |= matches!(e, Event::Alias(_));
        }
    }
    let bad = |e: &dyn std::fmt::Display| Error::other(format!("theme.yaml: {e}"));
    let mut aliases = Aliases(false);
    Parser::new_from_str(text).load(&mut aliases, true).map_err(|e| bad(&e))?;
    if aliases.0 {
        return Err(bad(&"aliases can't be used here"));
    }
    let docs = YamlLoader::load_from_str(text).map_err(|e| bad(&e))?;
    Ok(docs.into_iter().next().unwrap_or(Yaml::Null))
}

/// The style sheet of a theme, if it has one.
pub fn css(name: &str) -> String {
    folder_of(name).and_then(|f| read(&f.join("theme.css")).ok()).unwrap_or_default()
}

/// The settings with this theme. What it doesn't say stays as it is.
pub fn apply(name: &str, old: &Settings) -> Result<Settings> {
    let mut new = Settings { theme: name.into(), ..old.clone() };
    // Pictures belong to their theme. The user's own stays.
    if themes().is_ok_and(|t| Path::new(&old.wallpaper).starts_with(t)) {
        new.wallpaper.clear();
    }
    let text = match BUILT_IN.iter().find(|(n, _)| *n == name) {
        Some((_, text)) => text.to_string(),
        None => {
            let folder = folder_of(name).ok_or_else(|| Error::other("no such theme"))?;
            let pictures = TYPES.map(|t| folder.join(format!("wallpaper.{t}")));
            if let Some(picture) = pictures.iter().find(|p| p.is_file()) {
                new.wallpaper = picture.to_string_lossy().into();
            }
            read(&folder.join("theme.yaml"))?
        }
    };
    read_look(&mut new, &parse(&text)?);
    Ok(new)
}

/// Make a theme from how everything looks now. Returns its folder.
pub fn save_as(name: &str, look: &Settings) -> Result<Vec<u8>> {
    save_in(&themes()?, name, look).map(|p| p.into_os_string().into_encoded_bytes())
}

fn save_in(themes: &Path, name: &str, look: &Settings) -> Result<PathBuf> {
    if !is_name(name) {
        return Err(Error::other("this can't be a name"));
    }
    let to = themes.join(name);
    if is_built_in(name) || to.symlink_metadata().is_ok() {
        return Err(Error::new(ErrorKind::AlreadyExists, "there is one with this name"));
    }
    // Complete before it gets its name.
    let new = themes.join(format!(".new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new)?;
    let write = || -> Result<()> {
        let accent = &look.accent;
        let text =
            format!("version: {VERSION}\ndark: {}\naccent: {}\n{}", look.dark, quote(accent), write_layout(look));
        std::fs::write(new.join("theme.yaml"), text)?;
        let css = theme_css(look);
        if !css.is_empty() {
            std::fs::write(new.join("theme.css"), css)?;
        }
        if !look.wallpaper.is_empty() {
            let picture = match look.wallpaper.starts_with('/') {
                true => look.wallpaper.clone(),
                // Of a theme that others may not have
                false => cliche::wallpaper(&look.wallpaper)?.images.swap_remove(0),
            };
            let end = Path::new(&picture).extension().and_then(|e| e.to_str()).unwrap_or_default();
            // What is in it says what it really is.
            let end = TYPES.into_iter().find(|t| end.eq_ignore_ascii_case(t)).unwrap_or(TYPES[0]);
            std::fs::copy(&picture, new.join(format!("wallpaper.{end}")))
                .map_err(|e| Error::new(e.kind(), format!("the wallpaper: {e}")))?;
        }
        std::fs::rename(&new, &to)
    };
    write().inspect_err(|_| drop(std::fs::remove_dir_all(&new)))?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for bad in ["", ".", "..", "../x", "a/b", "/etc", ".hidden", " a", "a\n"] {
            assert!(!is_name(bad), "{bad:?}");
            assert!(folder_of(bad).is_none(), "{bad:?}");
        }
        assert!(is_name("Été 2027"));
    }

    #[test]
    fn hostile() {
        let bomb = "a: &a [1,1]\nb: &b [*a,*a]\npanels: [*b,*b]";
        assert!(parse(bomb).unwrap_err().to_string().contains("aliases"));
        assert!(parse("[").is_err() && parse(&"[".repeat(100_000)).is_err());
        assert!(read(Path::new("/dev/zero")).is_err() && read(Path::new("/")).is_err());
        assert_eq!(parse("").unwrap(), Yaml::Null);
    }

    #[test]
    fn built_in() {
        let own = Settings { dark: false, wallpaper: "/mine.png".into(), ..Default::default() };
        for (name, _) in BUILT_IN {
            let s = apply(name, &own).unwrap();
            assert!(!s.panels.is_empty() && !s.dark && s.wallpaper == own.wallpaper, "{name}");
        }
        assert_eq!(apply("Classic", &own).unwrap().panels, interface::panels::standard());
    }

    #[test]
    fn saving() {
        let dir = std::env::temp_dir().join(format!("bw-themes-{}", std::process::id()));
        let look = Settings { panels: apply("Dock", &Settings::default()).unwrap().panels, ..Default::default() };
        let folder = save_in(&dir, "Mine", &look).unwrap();
        let text = std::fs::read_to_string(folder.join("theme.yaml")).unwrap();
        let mut read = Settings { dark: false, ..Default::default() };
        read_look(&mut read, &parse(&text).unwrap());
        assert!(read.dark && read.panels == look.panels);
        assert!(save_in(&dir, "Mine", &look).is_err());
        // A picture keeps its kind.
        for (file, to) in [("a.JPG", "wallpaper.jpg"), ("b.webp", "wallpaper.webp"), ("c", "wallpaper.png")] {
            let file = std::env::temp_dir().join(format!("bw-themes-{}-{file}", std::process::id()));
            std::fs::write(&file, "x").unwrap();
            let look = Settings { wallpaper: file.to_str().unwrap().into(), ..look.clone() };
            let folder = save_in(&dir, "With a picture", &look).unwrap();
            assert!(folder.join(to).is_file(), "{to}");
            std::fs::remove_dir_all(folder).unwrap();
            std::fs::remove_file(file).unwrap();
        }
        assert!(save_in(&dir, "dock", &look).is_err());
        // Leaves nothing behind if it can't be done.
        assert!(save_in(&dir, "Other", &Settings { wallpaper: "/no/such.png".into(), ..look }).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
