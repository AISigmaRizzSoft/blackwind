// SPDX-License-Identifier: MIT
//! What was copied, newest first. It is never written anywhere.
use crate::thumbnail::Thumbnail;
use std::rc::Rc;

/// How many are kept.
const KEEP: usize = 50;
/// How many bytes all of them may take together. Older ones are dropped for that.
const ROOM: usize = 64 << 20;
/// How much of a text shows in the list, in characters.
const SHOWN: usize = 60;

/// A text, or a PNG with a small version of it.
#[derive(Clone)]
pub struct Entry {
    pub data: Rc<Vec<u8>>,
    pub picture: Option<Rc<Thumbnail>>,
}

impl Entry {
    /// What shows of a text.
    pub fn preview(&self) -> String {
        preview(&String::from_utf8_lossy(&self.data))
    }
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
}

impl History {
    pub fn add_text(&mut self, text: &[u8]) {
        if !String::from_utf8_lossy(text).trim().is_empty() {
            self.add(Entry { data: Rc::new(text.to_vec()), picture: None });
        }
    }

    /// Ignored if it can't be read, since it couldn't be shown.
    pub fn add_picture(&mut self, png: Vec<u8>) {
        if let Some(picture) = Thumbnail::of(&png) {
            self.add(Entry { data: Rc::new(png), picture: Some(Rc::new(picture)) });
        }
    }

    /// In front, and only there.
    pub fn add(&mut self, entry: Entry) {
        self.entries.retain(|e| e.data != entry.data || e.picture.is_some() != entry.picture.is_some());
        self.entries.insert(0, entry);
        self.entries.truncate(KEEP);
        let mut used = 0;
        let fit = self.entries.iter().take_while(|e| {
            used += e.data.len();
            used <= ROOM
        });
        let fit = fit.count().max(1);
        self.entries.truncate(fit);
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// One line that stands for the whole text.
fn preview(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let mut line: String = first.chars().map(|c| if c.is_control() { ' ' } else { c }).take(SHOWN).collect();
    if first.chars().count() > SHOWN || lines.next().is_some() {
        line.push('…');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(h: &History) -> Vec<String> {
        h.entries().iter().map(Entry::preview).collect()
    }

    #[test]
    fn newest_first_and_once() {
        let mut h = History::default();
        ["a", "b", "  ", "a"].iter().for_each(|t| h.add_text(t.as_bytes()));
        assert_eq!(texts(&h), ["a", "b"]);
        (0..100).for_each(|i| h.add_text(i.to_string().as_bytes()));
        assert_eq!((texts(&h).len(), &*texts(&h)[0]), (KEEP, "99"));
    }

    #[test]
    fn large_ones_push_older_ones_out() {
        let mut h = History::default();
        h.add_text(b"old");
        h.add_text(&vec![b'x'; ROOM - 1]);
        assert_eq!(h.entries().len(), 1);
    }

    #[test]
    fn previews() {
        assert_eq!(preview("\n  one\ttwo  \nthree"), "one two…");
        assert_eq!(preview("short\n"), "short");
        assert_eq!(preview(&"é".repeat(70)), format!("{}…", "é".repeat(SHOWN)));
    }
}
