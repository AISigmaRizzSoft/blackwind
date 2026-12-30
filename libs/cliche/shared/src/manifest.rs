// SPDX-License-Identifier: MIT
//! Reads `manifest.yml` and checks a theme, by the rules of section 1.1 and in their order.
use crate::{bad, wallpapers};
use interface::{Pack, Theme, GLOBAL, WALLPAPERS};
use std::io::Result;
use std::path::{Component, Path, PathBuf};
use yaml_rust2::parser::{Event, EventReceiver, Parser};
use yaml_rust2::{Yaml, YamlLoader};

pub const FILE: &str = "manifest.yml";
const FORMAT: i64 = 0;
const MAX_BYTES: u64 = 1 << 20;
const MAX_NAME: usize = 128;
/// Fields that any theme can have. The first ones must be there.
const FIELDS: [&str; 9] = [
    "theme_kind",
    "theme_name",
    "theme_id",
    "theme_author",
    "theme_version",
    "theme_license",
    "theme_intended_product",
    "theme_thumbnail",
    "theme_suggested_accent",
];
const REQUIRED: usize = 3;
const ACCENT: usize = 8;

/// Where a theme is, or is going to be
#[derive(Clone, Copy, PartialEq)]
pub enum In {
    /// On its own, its folder can have any name.
    Any,
    /// The folder has its id as its name.
    Installed,
    Global,
}

/// Anchors and aliases can make a few lines fill all memory.
fn parse(text: &str) -> Result<Yaml> {
    #[derive(Default)]
    struct Look {
        anchors: bool,
        documents: usize,
    }
    impl EventReceiver for Look {
        fn on_event(&mut self, e: Event) {
            self.documents += matches!(e, Event::DocumentStart) as usize;
            self.anchors |= match e {
                Event::Alias(_) => true,
                Event::Scalar(_, _, a, _) | Event::SequenceStart(a, _) | Event::MappingStart(a, _) => a != 0,
                _ => false,
            };
        }
    }
    let wrong = |e: &dyn std::fmt::Display| bad(format!("{FILE} isn't valid: {e}"));
    let mut look = Look::default();
    Parser::new_from_str(text).load(&mut look, true).map_err(|e| wrong(&e))?;
    if look.anchors {
        return Err(wrong(&"anchors and aliases can't be used"));
    }
    if look.documents > 1 {
        return Err(wrong(&"it has more than one document"));
    }
    let docs = YamlLoader::load_from_str(text).map_err(|e| wrong(&e))?;
    match docs.into_iter().next() {
        Some(y @ Yaml::Hash(_)) => Ok(y),
        _ => Err(wrong(&"it has no fields")),
    }
}

/// A string from someone else's file, fit to be shown
pub fn text(v: &Yaml, field: &str) -> Result<String> {
    match v {
        Yaml::String(s) => Ok(s.chars().filter(|c| !c.is_control()).collect()),
        Yaml::Integer(_) | Yaml::Real(_) | Yaml::Boolean(_) => {
            Err(bad(format!("{field} has to be text, so it needs quotes")))
        }
        _ => Err(bad(format!("{field} has to be text"))),
    }
}

/// The same with a limit
pub fn name(v: &Yaml, field: &str) -> Result<String> {
    let name = text(v, field)?;
    match name.chars().count() {
        0 => Err(bad(format!("{field} is empty"))),
        1..=MAX_NAME => Ok(name),
        _ => Err(bad(format!("{field} is longer than {MAX_NAME} characters"))),
    }
}

/// Where a path leads from the theme's folder. There are no links in themes, so the names are all that counts.
pub fn inside(path: &str) -> Option<PathBuf> {
    let mut to = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => to.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !to.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!path.contains('\0')).then_some(to)
}

/// A field with the path of a file in the theme
pub fn file(folder: &Path, v: &Yaml, field: &str) -> Result<PathBuf> {
    let Yaml::String(path) = v else { return text(v, field).map(PathBuf::from) };
    let to = inside(path).filter(|p| p.to_str().is_some_and(|p| !p.is_empty()));
    Ok(folder.join(to.ok_or_else(|| bad(format!("{field} leads out of the theme")))?))
}

fn check_id(id: &str) -> std::result::Result<(), &'static str> {
    let is_plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let parts: Vec<&str> = id.split('.').collect();
    match () {
        _ if !id.bytes().all(|b| is_plain(b) || b == b'.') => {
            Err("can only have lowercase letters, digits, dots and dashes")
        }
        _ if !id.starts_with(|c: char| c.is_ascii_lowercase()) => Err("has to begin with a letter"),
        _ if id.len() > MAX_NAME => Err("is longer than 128 characters"),
        _ if parts.len() < 3 => Err("has to be like org.example.theme, with two dots or more"),
        _ if parts.iter().any(|p| p.is_empty() || p.len() > 63 || p.starts_with('-') || p.ends_with('-')) => {
            Err("has a part that is empty, too long, or begins or ends with a dash")
        }
        _ => Ok(()),
    }
}

/// `#rrggbb`
fn color(text: &str) -> Option<String> {
    let digits = text.strip_prefix('#')?;
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_lowercase())
}

/// Read a theme that has only regular files and folders, which is for whoever put it there to see to.
fn read(folder: &Path, place: In) -> Result<(Theme, Yaml)> {
    let path = folder.join(FILE);
    let about = std::fs::symlink_metadata(&path).ok().filter(|a| a.is_file());
    let about = about.ok_or_else(|| bad(format!("there is no {FILE}, so it isn't a theme")))?;
    if about.len() > MAX_BYTES {
        return Err(bad(format!("{FILE} is larger than 1 MiB")));
    }
    let bytes = std::fs::read(&path)?;
    let y = parse(std::str::from_utf8(&bytes).map_err(|_| bad(format!("{FILE} isn't UTF-8")))?)?;

    match &y["theme_format"] {
        Yaml::Integer(FORMAT) => {}
        Yaml::Integer(n) => {
            return Err(bad(format!("it is for version {n} of the format, but only {FORMAT} is known")))
        }
        Yaml::BadValue => return Err(bad("theme_format is missing")),
        _ => return Err(bad("theme_format has to be a whole number")),
    }

    let mut fields: [String; FIELDS.len()] = Default::default();
    for (i, field) in FIELDS.into_iter().enumerate() {
        fields[i] = match (&y[field], field) {
            (Yaml::BadValue, _) if i < REQUIRED => return Err(bad(format!("{field} is missing"))),
            (Yaml::BadValue, _) => continue,
            (v, "theme_name" | "theme_author" | "theme_intended_product") => name(v, field)?,
            // It is looked at below.
            (v, "theme_thumbnail") => file(folder, v, field)?.to_string_lossy().into(),
            (v, _) => text(v, field)?,
        };
    }
    let is_global = fields[0] == GLOBAL;
    let accent = std::mem::take(&mut fields[ACCENT]);
    let [kind, name, id, author, version, license, product, thumbnail, _] = fields;
    let or = |text: String, other: &str| if text.is_empty() { other.to_string() } else { text };
    let mut theme = Theme {
        id,
        kind,
        name,
        author: or(author, "Unknown"),
        version,
        license: or(license, "All Rights Reserved"),
        product,
        thumbnail,
        folder: folder.to_str().ok_or_else(|| bad("its path isn't UTF-8"))?.into(),
        ..Default::default()
    };
    if is_global && !accent.is_empty() {
        theme.accent = color(&accent).ok_or_else(|| bad("theme_suggested_accent has to be like #8b6cff"))?;
    }

    if ![GLOBAL, WALLPAPERS].contains(&&*theme.kind) {
        return Err(bad(match theme.product.is_empty() {
            true => format!("BlackWind doesn't know its kind, {}", theme.kind),
            false => format!("BlackWind doesn't know its kind, {}. It is for {}", theme.kind, theme.product),
        }));
    }
    check_id(&theme.id).map_err(|why| bad(format!("theme_id {why}")))?;
    let folder_name = folder.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if place == In::Global && is_global {
        return Err(bad("a global theme can't be in another one"));
    }
    if place != In::Any && folder_name != theme.id {
        return Err(bad(format!("its folder is called {folder_name}, but its theme_id is {}", theme.id)));
    }

    if !theme.thumbnail.is_empty() && !Path::new(&theme.thumbnail).is_file() {
        theme.warnings.push("The file of theme_thumbnail is missing".into());
        theme.thumbnail.clear();
    }
    for key in y.as_hash().into_iter().flat_map(|h| h.keys()) {
        let known = key.as_str().is_some_and(|k| {
            k == "theme_format"
                || FIELDS[..ACCENT].contains(&k)
                || k == FIELDS[ACCENT] && is_global
                || k == wallpapers::FIELD && theme.kind == WALLPAPERS
        });
        if !known {
            let key = text(key, "").unwrap_or("one that isn't text".into());
            theme.warnings.push(format!("Unknown field: {}", key.chars().take(MAX_NAME).collect::<String>()));
        }
    }
    // A thousand of them help nobody.
    theme.warnings.truncate(10);
    Ok((theme, y))
}

/// The manifest of a theme that isn't a global one, if all of it is fine
pub fn single(folder: &Path, place: In) -> Result<(Theme, Yaml)> {
    let (theme, y) = read(folder, place)?;
    if theme.kind == WALLPAPERS {
        wallpapers::read(&theme, &y, "")?;
    }
    Ok((theme, y))
}

/// Check a theme with all that is in it. Problems of a part only count for that part.
pub fn check(folder: &Path, place: In) -> Result<Pack> {
    let (theme, _) = single(folder, place)?;
    if theme.kind != GLOBAL {
        return Ok(Pack { theme, parts: vec![] });
    }
    let thumbnail = Path::new(&theme.thumbnail);
    if !theme.thumbnail.is_empty() && thumbnail.parent() != Some(folder) {
        return Err(bad("theme_thumbnail of a global theme has to be at the top"));
    }
    let mut parts: Vec<Theme> = vec![];
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_dir() {
            let broken = |e: std::io::Error| Theme { id: name, problem: e.to_string(), ..Default::default() };
            parts.push(single(&path, In::Global).map_or_else(broken, |(t, _)| t));
        } else if name != FILE && path != thumbnail {
            return Err(bad(format!("a global theme can't have other files, but this one has {name}")));
        }
    }
    parts.sort_by(|a, b| a.id.cmp(&b.id));
    for (i, part) in parts.iter().enumerate().filter(|(_, p)| p.problem.is_empty()) {
        if parts[..i].iter().any(|p| p.problem.is_empty() && p.kind == part.kind) {
            return Err(bad(format!("it has more than one theme of the kind {}", part.kind)));
        }
    }
    Ok(Pack { theme, parts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        for (path, to) in [("a/b.png", "a/b.png"), ("./a/../b", "b"), ("a//b/", "a/b"), ("", "")] {
            assert_eq!(inside(path).unwrap(), Path::new(to), "{path}");
        }
        for path in ["/etc/passwd", "..", "a/../../b", "../theme/a", "a\0b"] {
            assert_eq!(inside(path), None, "{path:?}");
        }
    }

    #[test]
    fn ids() {
        for good in ["org.example.theme", "a.b.c", "x1.a-b.2.d"] {
            assert_eq!(check_id(good), Ok(()), "{good}");
        }
        let long = format!("a.b.{}", "c".repeat(64));
        let longer = format!("a.{}", ["b"; 70].join("."));
        for bad in ["", "a.b", "1.b.c", "A.b.c", "a..c", "a.b.", ".a.b", "a.-b.c", "a.b-.c", "a/b.c.d", &long, &longer]
        {
            assert!(check_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hostile_yaml() {
        for (text, why) in [
            ("a: &a [1]\nb: *a", "anchors"),
            ("a: &a 1", "anchors"),
            ("a: 1\na: 2", "duplicate"),
            ("a: 1\n---\nb: 2", "more than one"),
            ("- a", "no fields"),
            ("", "no fields"),
        ] {
            let e = parse(text).unwrap_err().to_string();
            assert!(e.contains(why), "{text}: {e}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err() && parse(&"{a: ".repeat(100_000)).is_err());
    }
}
