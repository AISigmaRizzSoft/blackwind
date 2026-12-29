// SPDX-License-Identifier: MIT
//! What was copied, newest first. It is never written anywhere.
use crate::thumbnail::Thumbnail;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How many are kept.
const KEEP: usize = 50;
/// How many bytes all of them may take together. Older ones are dropped for that.
const ROOM: usize = 64 << 20;
/// How much of a text shows in the list, in characters.
const SHOWN: usize = 60;
/// How long a secret stays at most. A password manager that clears the clipboard does so only while its password still
/// is on it, so that nothing says when one goes that something else was copied over.
pub const SECRET_FOR: Duration = Duration::from_secs(30);

/// A text, or a PNG with a small version of it.
#[derive(Clone)]
pub struct Entry {
    pub data: Rc<Vec<u8>>,
    pub picture: Option<Rc<Thumbnail>>,
    /// Set for a password manager's text, which doesn't show and is gone at this time.
    pub secret: Option<Instant>,
}

impl Entry {
    /// What shows of a text.
    pub fn preview(&self) -> String {
        // Always as many, so that the length doesn't show either.
        if self.secret.is_some() {
            return "••••••••".to_string();
        }
        preview(&String::from_utf8_lossy(&self.data))
    }
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
}

impl History {
    pub fn add_text(&mut self, text: &[u8], secret: bool) {
        let secret = secret.then(|| Instant::now() + SECRET_FOR);
        if !String::from_utf8_lossy(text).trim().is_empty() {
            self.add(Entry { data: Rc::new(text.to_vec()), picture: None, secret });
        }
    }

    /// Ignored if it can't be read, since it couldn't be shown.
    pub fn add_picture(&mut self, png: Vec<u8>) {
        if let Some(picture) = Thumbnail::of(&png) {
            self.add(Entry { data: Rc::new(png), picture: Some(Rc::new(picture)), secret: None });
        }
    }

    /// In front, and only there. What was secret once stays so.
    pub fn add(&mut self, mut entry: Entry) {
        self.entries.retain(|e| {
            let same = e.data == entry.data && e.picture.is_some() == entry.picture.is_some();
            if same {
                entry.secret = entry.secret.or(e.secret);
            }
            !same
        });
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

    pub fn remove(&mut self, at: usize) {
        if at < self.entries.len() {
            self.entries.remove(at);
        }
    }

    /// Drop the secrets that are due by then, or all of them. Whether there was one.
    pub fn forget_secrets(&mut self, by: Option<Instant>) -> bool {
        let had = self.entries.len();
        self.entries.retain(|e| !e.secret.is_some_and(|until| by.is_none_or(|by| until <= by)));
        self.entries.len() != had
    }

    /// When the next one is due.
    pub fn due(&self) -> Option<Instant> {
        self.entries.iter().filter_map(|e| e.secret).min()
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
        ["a", "b", "  ", "a"].iter().for_each(|t| h.add_text(t.as_bytes(), false));
        assert_eq!(texts(&h), ["a", "b"]);
        (0..100).for_each(|i| h.add_text(i.to_string().as_bytes(), false));
        assert_eq!((texts(&h).len(), &*texts(&h)[0]), (KEEP, "99"));
    }

    #[test]
    fn large_ones_push_older_ones_out() {
        let mut h = History::default();
        h.add_text(b"old", false);
        h.add_text(&vec![b'x'; ROOM - 1], false);
        assert_eq!(h.entries().len(), 1);
    }

    #[test]
    fn secrets_stay_secret() {
        let mut h = History::default();
        h.add_text(b"hunter2", true);
        h.add_text(b"other", false);
        h.add_text(b"hunter2", false);
        assert_eq!(texts(&h), ["••••••••", "other"]);
        h.remove(0);
        h.remove(5);
        assert_eq!(texts(&h), ["other"]);
    }

    #[test]
    fn secrets_go() {
        let mut h = History::default();
        h.add_text(b"hunter2", true);
        h.add_text(b"other", false);
        assert!(!h.forget_secrets(Some(Instant::now())));
        assert!(h.forget_secrets(h.due()));
        assert_eq!((texts(&h), h.due()), (vec!["other".to_string()], None));
        h.add_text(b"hunter2", true);
        assert!(h.forget_secrets(None));
        assert_eq!(texts(&h), ["other"]);
    }

    #[test]
    fn previews() {
        assert_eq!(preview("\n  one\ttwo  \nthree"), "one two…");
        assert_eq!(preview("short\n"), "short");
        assert_eq!(preview(&"é".repeat(70)), format!("{}…", "é".repeat(SHOWN)));
    }
}
