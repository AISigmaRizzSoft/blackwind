// SPDX-License-Identifier: MIT
//! What is in a folder, in which order, and what the words of the user mean.
use std::cmp::Ordering;
use std::io::Result;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Nobody looks through more than this, and it has to end.
const MAX_ITEMS: usize = 100_000;
/// How the names of pictures end that we can show.
const PICTURES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub is_folder: bool,
    /// Not something like a pipe, which could keep a reader waiting for ever.
    pub is_plain: bool,
    pub size: u64,
    pub changed: Option<SystemTime>,
}

impl Item {
    pub fn is_picture(&self) -> bool {
        let ending = Path::new(&self.name).extension().and_then(|e| e.to_str());
        self.is_plain && ending.is_some_and(|e| PICTURES.iter().any(|p| e.eq_ignore_ascii_case(p)))
    }
}

/// All there is. Names that aren't text can't be passed on, so they are left out, and so are links that lead nowhere.
pub fn read(folder: &Path) -> Result<Vec<Item>> {
    let mut all = vec![];
    for entry in std::fs::read_dir(folder)?.take(MAX_ITEMS).flatten() {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Ok(about) = std::fs::metadata(entry.path()) else { continue };
        let (is_folder, is_plain) = (about.is_dir(), about.is_file());
        all.push(Item { name, is_folder, is_plain, size: about.len(), changed: about.modified().ok() });
    }
    Ok(all)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Size,
    Changed,
}

/// Compares numbers in names by what they are worth, so that 10 comes after 9.
fn compare_names(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (&a[..], &b[..]);
    loop {
        let number = |t: &str| t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (n, m) = (number(x), number(y));
        let order = if n > 0 && m > 0 {
            let (p, q) = (x[..n].trim_start_matches('0'), y[..m].trim_start_matches('0'));
            (x, y) = (&x[n..], &y[m..]);
            p.len().cmp(&q.len()).then(p.cmp(q))
        } else {
            let (mut p, mut q) = (x.chars(), y.chars());
            let order = p.next().cmp(&q.next());
            if x.is_empty() || y.is_empty() {
                return order;
            }
            (x, y) = (p.as_str(), q.as_str());
            order
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// Folders come first in any case.
pub fn sort(all: &mut [Item], by: Column, backwards: bool) {
    all.sort_by(|a, b| {
        let names = || compare_names(&a.name, &b.name).then_with(|| a.name.cmp(&b.name));
        let order = match by {
            Column::Name => names(),
            Column::Size if a.is_folder => names(),
            Column::Size => a.size.cmp(&b.size).then_with(names),
            Column::Changed => a.changed.cmp(&b.changed).then_with(names),
        };
        b.is_folder.cmp(&a.is_folder).then(if backwards { order.reverse() } else { order })
    });
}

/// Whether a name is like this: `*` is anything, `?` any letter, and `[ab]` one of these. Large and small letters are
/// the same.
pub fn is_like(name: &str, pattern: &str) -> bool {
    let name: Vec<char> = name.to_lowercase().chars().collect();
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let (mut n, mut p) = (0, 0);
    // After the last `*`, and how far it reached.
    let mut again: Option<(usize, usize)> = None;
    while n < name.len() {
        let step = match pattern.get(p) {
            Some('*') => {
                p += 1;
                again = Some((p, n));
                continue;
            }
            Some('?') => Some(1),
            Some('[') => match one_of(&pattern[p + 1..], name[n]) {
                Some((true, length)) => Some(length + 1),
                Some((false, _)) => None,
                None => (name[n] == '[').then_some(1),
            },
            Some(c) => (*c == name[n]).then_some(1),
            None => None,
        };
        match (step, &mut again) {
            (Some(length), _) => (n, p) = (n + 1, p + length),
            (None, Some((after, reached))) => {
                *reached += 1;
                (n, p) = (*reached, *after);
            }
            (None, None) => return false,
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Whether a letter is one of those up to `]`, and how long that is. None if it doesn't end.
fn one_of(set: &[char], letter: char) -> Option<(bool, usize)> {
    let not = matches!(set.first(), Some('!' | '^'));
    let start = not as usize;
    let end = start + 1 + set.get(start + 1..)?.iter().position(|c| *c == ']')?;
    let (mut i, mut found) = (start, false);
    while i < end {
        if i + 2 < end && set[i + 1] == '-' {
            found |= (set[i]..=set[i + 2]).contains(&letter);
            i += 3;
        } else {
            found |= set[i] == letter;
            i += 1;
        }
    }
    Some((found != not, end + 1))
}

/// Whether to show a name while the user types this.
pub fn is_wanted(name: &str, typed: &str) -> bool {
    match typed.contains(['*', '?']) {
        true => is_like(name, typed),
        false => name.to_lowercase().contains(&typed.to_lowercase()),
    }
}

/// Without `.` and `..`, and without following links.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(out.pop()),
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The path that the user means in this folder.
pub fn meant(typed: &str, folder: &Path, home: Option<&Path>) -> PathBuf {
    let path = match (typed.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => folder.join(typed),
    };
    tidy(&path)
}

/// Several names stand in quotation marks.
pub fn names(typed: &str) -> Vec<String> {
    let typed = typed.trim();
    if !(typed.starts_with('"') && typed.ends_with('"') && typed.len() > 1) {
        return (!typed.is_empty()).then(|| typed.into()).into_iter().collect();
    }
    typed.split('"').skip(1).step_by(2).filter(|n| !n.is_empty()).map(String::from).collect()
}

pub fn quoted(names: &[&str]) -> String {
    match names {
        [one] => one.to_string(),
        all => all.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(" "),
    }
}

/// The ending that a pattern such as `*.png` asks for, with its dot.
pub fn ending(pattern: &str) -> Option<&str> {
    let ending = pattern.strip_prefix('*')?;
    let is_plain = ending.len() > 1 && ending.starts_with('.') && !ending.contains(['*', '?', '[']);
    is_plain.then_some(ending)
}

pub fn size_text(size: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if size < 1024 {
        return format!("{size} B");
    }
    let mut value = size as f64 / 1024.0;
    let mut unit = 0;
    // What would be rounded to 1024 is one of the next.
    while value >= 1023.5 && unit + 1 < UNITS.len() {
        (value, unit) = (value / 1024.0, unit + 1);
    }
    let digits = (value < 9.95) as usize;
    format!("{value:.digits$} {}", UNITS[unit])
}

pub fn time_text(when: SystemTime) -> String {
    let t = bwos::local_time_at(when);
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month + 1, t.day, t.hour, t.minute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert!(is_like("Photo.PNG", "*.png") && is_like("a.png", "*.[pP][nN][gG]") && is_like("a.tar.gz", "*.gz"));
        assert!(is_like("abcabd", "*abd") && is_like("", "*") && is_like("x1", "x[0-9]") && is_like("ü", "?"));
        assert!(!is_like("a.png.txt", "*.png") && !is_like("xa", "x[!a-c]") && !is_like("", "?"));
        assert!(is_like("a[1", "a[1") && is_like("a]", "a[]]") && !is_like("ab", "a"));
        assert!(is_wanted("My notes.txt", "NOTE") && is_wanted("a.txt", "*.txt") && !is_wanted("a.txt", "b"));
    }

    #[test]
    fn order() {
        let item = |name: &str, is_folder, size| {
            let name = name.into();
            Item { name, is_folder, is_plain: !is_folder, size, changed: None }
        };
        let mut all = vec![item("b10", false, 1), item("B9", false, 3), item("z", true, 9), item("a", false, 2)];
        let mut names = |by, backwards| {
            sort(&mut all, by, backwards);
            all.iter().map(|i| i.name.clone()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(names(Column::Name, false), "z a B9 b10");
        assert_eq!(names(Column::Name, true), "z b10 B9 a");
        assert_eq!(names(Column::Size, true), "z B9 a b10");
        assert_eq!(compare_names("a", "a1"), Ordering::Less);
        assert_eq!(compare_names("007", "7"), Ordering::Equal);
    }

    #[test]
    fn words() {
        let at = |typed| meant(typed, Path::new("/a/b"), Some(Path::new("/home/me")));
        assert_eq!(at("c.txt"), Path::new("/a/b/c.txt"));
        assert_eq!(at("../c"), Path::new("/a/c"));
        assert_eq!(at("../../../.."), Path::new("/"));
        assert_eq!(at("~"), Path::new("/home/me"));
        assert_eq!(at("~/x"), Path::new("/home/me/x"));
        assert_eq!(at("~x"), Path::new("/a/b/~x"));
        assert_eq!(at("/etc"), Path::new("/etc"));
        assert_eq!(names(" a b "), ["a b"]);
        assert_eq!(names(&quoted(&["a b", "c"])), ["a b", "c"]);
        assert_eq!(names("\""), ["\""]);
        assert!(names(" ").is_empty());
        assert_eq!((ending("*.tar.gz"), ending("*"), ending("*.[a]")), (Some(".tar.gz"), None, None));
    }

    #[test]
    fn numbers() {
        let texts = [0, 1023, 1024, 10_188, 1_048_575, 5 << 30].map(size_text);
        assert_eq!(texts, ["0 B", "1023 B", "1.0 KB", "9.9 KB", "1.0 MB", "5.0 GB"]);
    }
}
