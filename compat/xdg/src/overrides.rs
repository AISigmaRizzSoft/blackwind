// SPDX-License-Identifier: MIT
//! Whether a Flatpak gets to the sound service at all. It is in a file for each app that the user has changed something
//! for, and counts from the next start of the app.
//!
//! Flatpak only knows this for playing and recording together. So it is only taken away from apps that may do neither.
use std::collections::BTreeSet;
use std::io::{ErrorKind, Result};
use std::path::{Path, PathBuf};

const GROUP: &str = "[Context]";
const KEY: &str = "sockets";
const YES: &str = "pulseaudio";
const NO: &str = "!pulseaudio";

/// The words for sockets, with the line that they are in.
fn sockets(lines: &[String]) -> Option<(usize, Vec<String>)> {
    let start = lines.iter().position(|l| l.trim() == GROUP)? + 1;
    let inside = lines[start..].iter().take_while(|l| !l.starts_with('['));
    let (i, list) = inside.enumerate().find_map(|(i, l)| {
        let (key, list) = l.split_once('=')?;
        (key.trim() == KEY).then_some((i, list))
    })?;
    Some((start + i, list.split(';').map(str::trim).filter(|w| !w.is_empty()).map(String::from).collect()))
}

/// The text with another word about sound, or none, and the word that was there.
fn change(text: &str, to: Option<&str>) -> (String, Option<String>) {
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let (place, mut words) = sockets(&lines).map_or((None, vec![]), |(i, w)| (Some(i), w));
    let is_ours = |w: &String| w == YES || w == NO;
    let before = words.iter().find(|w| is_ours(w)).cloned();
    words.retain(|w| !is_ours(w));
    words.extend(to.map(String::from));
    let line = format!("{KEY}={};", words.join(";"));
    match (place, words.is_empty()) {
        (Some(i), false) => lines[i] = line,
        (Some(i), true) => {
            lines.remove(i);
            // Without anything in it, the group goes too.
            if lines[i - 1].trim() == GROUP && lines.get(i).is_none_or(|l| l.starts_with('[')) {
                lines.remove(i - 1);
            }
        }
        (None, false) => match lines.iter().position(|l| l.trim() == GROUP) {
            Some(g) => lines.insert(g + 1, line),
            None => lines.extend([GROUP.into(), line]),
        },
        (None, true) => {}
    }
    (lines.iter().map(|l| format!("{l}\n")).collect(), before)
}

fn replace(file: &Path, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    // In one step, so that nobody reads half of it.
    let new = file.with_file_name(format!(".blackwind-{}", std::process::id()));
    std::fs::write(&new, text)?;
    std::fs::rename(new, file)
}

fn read(file: &Path) -> Result<String> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Keep these apps from the sound service, and give it back to others that we had kept from it. `folder` is the user's
/// one for Flatpak, and `memory` a file with the apps and what was there before.
pub fn apply(silent: &BTreeSet<String>, folder: &Path, memory: &Path) -> Result<()> {
    let known = read(memory)?;
    let mut ours: Vec<(String, String)> =
        known.lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.into(), b.into())).collect();
    let place = |app: &str| -> PathBuf { folder.join("overrides").join(app) };
    let save = |ours: &[(String, String)]| {
        replace(memory, &ours.iter().map(|(app, before)| format!("{app}\t{before}\n")).collect::<String>())
    };
    for app in silent.iter().filter(|a| !ours.iter().any(|(o, _)| o == *a)).cloned().collect::<Vec<_>>() {
        let (text, before) = change(&read(&place(&app))?, Some(NO));
        if before.as_deref() == Some(NO) {
            // It was somebody else, so it isn't ours to take back.
            continue;
        }
        // First of all, so that we never forget what was there.
        ours.push((app.clone(), before.unwrap_or_default()));
        save(&ours)?;
        replace(&place(&app), &text)?;
    }
    while let Some(i) = ours.iter().position(|(app, _)| !silent.contains(app)) {
        let (app, before) = &ours[i];
        let now = read(&place(app))?;
        let (text, is) = change(&now, Some(before.as_str()).filter(|b| !b.is_empty()));
        // If somebody has changed it since, it stays.
        if is.as_deref() == Some(NO) {
            replace(&place(app), &text)?;
        }
        ours.remove(i);
        save(&ours)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_one_word() {
        assert_eq!(change("", Some(NO)), ("[Context]\nsockets=!pulseaudio;\n".into(), None));
        assert_eq!(change("[Context]\nsockets=!pulseaudio;\n", None), ("".into(), Some(NO.into())));
        let more = "[Environment]\nA=b\n\n[Context]\nshared=!network;\nsockets=x11;pulseaudio;\n[Other]\nsockets=no\n";
        let (less, before) = change(more, Some(NO));
        assert_eq!(less, more.replace(";pulseaudio", ";!pulseaudio"));
        assert_eq!(change(&less, before.as_deref()).0, more);
        assert_eq!(change("[Context]\n[A]\nb=c\n", Some(NO)).0, "[Context]\nsockets=!pulseaudio;\n[A]\nb=c\n");
    }

    #[test]
    fn gives_back_what_it_took() {
        let folder = std::env::temp_dir().join(format!("bw-overrides-{}", std::process::id()));
        let file = |app: &str| folder.join("overrides").join(app);
        let text = |app: &str| std::fs::read_to_string(file(app)).unwrap_or_default();
        std::fs::create_dir_all(folder.join("overrides")).unwrap();
        std::fs::write(file("a.b"), "[Context]\nsockets=pulseaudio;\n").unwrap();
        std::fs::write(file("a.theirs"), "[Context]\nsockets=!pulseaudio;\n").unwrap();
        let memory = folder.join("memory");
        let all = |l: &[&str]| l.iter().map(|a| a.to_string()).collect();
        for _ in 0..2 {
            apply(&all(&["a.b", "a.new", "a.theirs"]), &folder, &memory).unwrap();
            for app in ["a.b", "a.new", "a.theirs"] {
                assert_eq!(text(app), "[Context]\nsockets=!pulseaudio;\n", "{app}");
            }
        }
        apply(&all(&[]), &folder, &memory).unwrap();
        assert_eq!((text("a.b").as_str(), file("a.new").exists()), ("[Context]\nsockets=pulseaudio;\n", false));
        assert_eq!((text("a.theirs").as_str(), memory.exists()), ("[Context]\nsockets=!pulseaudio;\n", false));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
