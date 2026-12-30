// SPDX-License-Identifier: MIT
//! The folder with the user's themes. Each is in a folder with its id as the name.
use crate::manifest::{check as check_theme, single, In};
use crate::unpack::{unpack, MAX_BYTES, MAX_FILES};
use crate::{bad, wallpapers as walls};
use interface::{Checked, Pack, Theme, Wallpaper, GLOBAL, WALLPAPERS};
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// Themes that aren't installed yet, and those that were a moment ago. Ids never begin with a dot.
const WAITING: &str = ".new-";
const REPLACED: &str = ".old-";
/// Which parts of global themes are disabled: a line `GLOBAL_THEME/THEME` for each. Themes themselves have no room for it.
const DISABLED: &str = ".disabled";
/// What is older was left by a program that didn't get to its end.
const DAY: Duration = Duration::from_secs(24 * 3600);

fn root() -> Result<PathBuf> {
    Ok(bwos::data_folder().ok_or_else(|| bad("neither XDG_DATA_HOME nor HOME is set"))?.join("themes"))
}

/// A name that nothing has yet
fn fresh(root: &Path, start: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    root.join(format!("{start}{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)))
}

fn is_ours(name: &str) -> bool {
    name.starts_with(WAITING) || name.starts_with(REPLACED)
}

fn clean(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let age = || e.metadata().ok()?.modified().ok()?.elapsed().ok();
        if e.file_name().to_str().is_some_and(is_ours) && age().is_some_and(|a| a > DAY) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

pub fn check(from: &str) -> Result<Checked> {
    check_in(&root()?, Path::new(from))
}

fn check_in(root: &Path, from: &Path) -> Result<Checked> {
    std::fs::create_dir_all(root)?;
    clean(root);
    let place = fresh(root, WAITING);
    // From another program that had the same number
    let _ = std::fs::remove_dir_all(&place);
    std::fs::create_dir(&place)?;
    let look = || -> Result<Checked> {
        let new = check_theme(&unpack(from, &place)?, In::Any)?;
        let old = root.join(&new.theme.id);
        let old = old.symlink_metadata().is_ok().then(|| load(&old));
        Ok(Checked { new, old, place: place.to_str().ok_or_else(|| bad("its path isn't UTF-8"))?.into() })
    };
    look().inspect_err(|_| drop(std::fs::remove_dir_all(&place)))
}

/// Whether it is one that waits, so that nothing else can be moved or removed.
fn waits(root: &Path, place: &Path) -> bool {
    place.parent() == Some(root) && place.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(WAITING))
}

fn disabled(root: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(DISABLED)).unwrap_or_default();
    text.lines().map(String::from).collect()
}

fn is_of(line: &str, global: &str) -> bool {
    line.split('/').next() == Some(global)
}

fn save_disabled(root: &Path, all: &[String]) -> Result<()> {
    let new = root.join(format!("{DISABLED}-{}", std::process::id()));
    std::fs::write(&new, all.iter().map(|l| format!("{l}\n")).collect::<String>())?;
    std::fs::rename(new, root.join(DISABLED))
}

/// Make these the disabled parts of a theme.
fn set_disabled(root: &Path, global: &str, parts: &[String]) -> Result<()> {
    let old = disabled(root);
    let mut all: Vec<String> = old.iter().filter(|l| !is_of(l, global)).cloned().collect();
    all.extend(parts.iter().map(|p| format!("{global}/{p}")));
    if all == old {
        return Ok(());
    }
    save_disabled(root, &all)
}

pub fn disable(global: &str, part: &str, disabled: bool) -> Result<()> {
    disable_in(&root()?, global, part, disabled)
}

fn disable_in(root: &Path, global: &str, part: &str, disabled: bool) -> Result<()> {
    let pack = installed_in(root).into_iter().find(|p| p.theme.id == global);
    let parts = pack.ok_or_else(|| bad("no such theme is installed"))?.parts;
    let one = parts.iter().find(|p| p.id == part).ok_or_else(|| bad("the theme has no such part"))?;
    if !disabled && !one.problem.is_empty() {
        return Err(bad(one.problem.clone()));
    }
    let is_off = |p: &&Theme| if p.id == part { disabled } else { p.disabled };
    set_disabled(root, global, &parts.iter().filter(is_off).map(|p| p.id.clone()).collect::<Vec<_>>())
}

pub fn install(place: &str, disabled: &[String]) -> Result<()> {
    install_in(&root()?, Path::new(place), disabled)
}

fn install_in(root: &Path, place: &Path, disabled: &[String]) -> Result<()> {
    if !waits(root, place) {
        return Err(bad("no such theme waits"));
    }
    let top = place.join(crate::manifest::FILE).is_file();
    let folder = match top {
        true => place.to_path_buf(),
        false => std::fs::read_dir(place)?.next().ok_or_else(|| bad("the theme is gone"))??.path(),
    };
    let pack = check_theme(&folder, In::Any)?;
    let to = root.join(&pack.theme.id);
    let old = fresh(root, REPLACED);
    let _ = std::fs::remove_dir_all(&old);
    let replaces = match std::fs::rename(&to, &old) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if let Err(e) = std::fs::rename(&folder, &to) {
        if replaces {
            let _ = std::fs::rename(&old, &to);
        }
        return Err(e);
    }
    // It is installed, whatever happens to these.
    for rest in [old, place.to_path_buf()] {
        let _ = std::fs::remove_dir_all(rest);
    }
    let parts = pack.parts.iter().map(|p| p.id.clone()).filter(|id| disabled.contains(id));
    set_disabled(root, &pack.theme.id, &parts.collect::<Vec<_>>())
}

pub fn forget(place: &str) {
    let place = Path::new(place);
    if root().is_ok_and(|r| waits(&r, place)) {
        let _ = std::fs::remove_dir_all(place);
    }
}

pub fn remove(id: &str) -> Result<()> {
    remove_in(&root()?, id)
}

fn remove_in(root: &Path, id: &str) -> Result<()> {
    if !names(root).iter().any(|n| n == id) {
        return Err(bad("no such theme is installed"));
    }
    // It is gone at once, or not at all.
    let old = fresh(root, REPLACED);
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(root.join(id), &old)?;
    std::fs::remove_dir_all(old)?;
    set_disabled(root, id, &[])
}

/// The names of all folders with themes. Users can put some there by themselves.
fn names(root: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(root).into_iter().flatten().flatten();
    let folders = entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    folders.filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect()
}

/// Themes must only have regular files, and someone may have put others there since.
fn regular(folder: &Path, files: &mut usize, bytes: &mut u64) -> Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        *files = files.checked_sub(1).ok_or_else(|| bad("it has more than 10 000 files"))?;
        if kind.is_dir() {
            regular(&entry.path(), files, bytes)?;
        } else if !kind.is_file() {
            let name = entry.file_name();
            return Err(bad(format!("{} is neither a regular file nor a folder", name.to_string_lossy())));
        } else {
            let size = entry.metadata()?.len();
            *bytes = bytes.checked_sub(size).ok_or_else(|| bad("it is larger than 1 GiB"))?;
        }
    }
    Ok(())
}

fn load(folder: &Path) -> Pack {
    let regular = regular(folder, &mut MAX_FILES.clone(), &mut MAX_BYTES.clone());
    let mut pack = regular.and_then(|()| check_theme(folder, In::Installed));
    if let (Ok(pack), Some(root)) = (&mut pack, folder.parent()) {
        let disabled = disabled(root);
        for part in &mut pack.parts {
            part.disabled = disabled.contains(&format!("{}/{}", pack.theme.id, part.id));
        }
    }
    pack.unwrap_or_else(|e| {
        let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Pack { theme: Theme { name: id.clone(), id, problem: e.to_string(), ..Default::default() }, parts: vec![] }
    })
}

pub fn installed() -> Vec<Pack> {
    root().map(|r| installed_in(&r)).unwrap_or_default()
}

fn installed_in(root: &Path) -> Vec<Pack> {
    let mut all: Vec<Pack> = names(root).iter().map(|n| load(&root.join(n))).collect();
    all.sort_by_cached_key(|p| (p.theme.name.to_lowercase(), p.theme.id.clone()));
    all
}

pub fn wallpapers() -> Vec<Wallpaper> {
    root().map(|r| wallpapers_in(&r)).unwrap_or_default()
}

fn wallpapers_in(root: &Path) -> Vec<Wallpaper> {
    installed_in(root).iter().flat_map(wallpapers_of).collect()
}

fn wallpapers_of(pack: &Pack) -> Vec<Wallpaper> {
    let (before, place) = match pack.theme.kind == GLOBAL {
        true => (format!("{}/", pack.theme.id), In::Global),
        false => (String::new(), In::Installed),
    };
    let themes = std::iter::once(&pack.theme).chain(&pack.parts);
    let themes = themes.filter(|t| t.problem.is_empty() && !t.disabled && t.kind == WALLPAPERS);
    let read = |t: &Theme| single(Path::new(&t.folder), place).and_then(|(t, y)| walls::read(&t, &y, &before));
    themes.flat_map(|t| read(t).unwrap_or_default()).collect()
}

pub fn wallpaper(reference: &str) -> Result<Wallpaper> {
    wallpaper_in(&root()?, reference)
}

fn wallpaper_in(root: &Path, reference: &str) -> Result<Wallpaper> {
    let id = reference.split('/').next().unwrap_or_default();
    if !names(root).iter().any(|n| n == id) {
        return Err(bad(format!("the theme {id} isn't installed")));
    }
    let pack = load(&root.join(id));
    if !pack.theme.problem.is_empty() {
        return Err(bad(format!("the theme {id} can't be used: {}", pack.theme.problem)));
    }
    let found = wallpapers_of(&pack).into_iter().find(|w| w.reference == reference);
    found.ok_or_else(|| bad(format!("the theme {id} has no wallpaper {reference}")))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
