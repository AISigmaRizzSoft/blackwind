// SPDX-License-Identifier: MIT
//! The kind `blackwind.wallpapers`, as the interface crate describes it. What images are like isn't looked at here.
use crate::bad;
use crate::manifest::{file, name, text};
use interface::{Theme, Wallpaper};
use std::io::Result;
use std::path::Path;
use yaml_rust2::Yaml;

pub const FIELD: &str = "wallpapers";
const MOST: usize = 1000;
const MOST_IMAGES: usize = 32;
const MAX_ID: usize = 64;

/// What is in a theme. References begin with this and the theme's id.
pub fn read(theme: &Theme, y: &Yaml, before: &str) -> Result<Vec<Wallpaper>> {
    let list = y[FIELD].as_vec().filter(|l| !l.is_empty()).ok_or_else(|| bad("it has no list of wallpapers"))?;
    if list.len() > MOST {
        return Err(bad(format!("it has more than {MOST} wallpapers")));
    }
    let mut all: Vec<Wallpaper> = vec![];
    for (i, w) in list.iter().enumerate() {
        let one = one(theme, w, before).map_err(|e| bad(format!("wallpaper {}: {e}", i + 1)))?;
        if all.iter().any(|o| o.reference == one.reference) {
            return Err(bad(format!("wallpaper {}: another one has the same id", i + 1)));
        }
        all.push(one);
    }
    Ok(all)
}

fn one(theme: &Theme, w: &Yaml, before: &str) -> Result<Wallpaper> {
    let id = text(&w["id"], "id")?;
    let is_plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if id.is_empty() || id.len() > MAX_ID || !id.bytes().all(is_plain) {
        return Err(bad(format!("id can only have up to {MAX_ID} lowercase letters, digits and dashes")));
    }
    let author = match &w["author"] {
        Yaml::BadValue => theme.author.clone(),
        v => name(v, "author")?,
    };
    let images = w["images"].as_vec().filter(|l| (1..=MOST_IMAGES).contains(&l.len()));
    let images = images.ok_or_else(|| bad(format!("images has to be a list of 1 to {MOST_IMAGES} files")))?;
    let image = |v: &Yaml| {
        let path = file(Path::new(&theme.folder), v, "images")?;
        match path.is_file() {
            true => Ok(path.to_string_lossy().into_owned()),
            false => Err(bad(format!("{} is missing", v.as_str().unwrap_or_default()))),
        }
    };
    Ok(Wallpaper {
        reference: format!("{before}{}/{id}", theme.id),
        name: name(&w["name"], "name")?,
        author,
        images: images.iter().map(image).collect::<Result<_>>()?,
    })
}
