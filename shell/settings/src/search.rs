// SPDX-License-Identifier: MIT
//! Finds settings by what they are called and what is said about them.
use crate::spec::{Page, Section, TAGS};
use bw_app::{Id, Ui};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// How many to show at most
const MOST: usize = 40;

thread_local! {
    /// The name of each line and title, and what is said about it. Some of them may be gone.
    static LINES: RefCell<BTreeMap<(u32, u32), (String, String)>> = const { RefCell::new(BTreeMap::new()) };
}

/// Let this widget be found.
pub fn note(id: Id, name: &str, about: &str) {
    LINES.with_borrow_mut(|l| l.insert((id.index, id.age), (name.into(), about.into())));
}

/// What a line was noted with
pub fn name_of(id: Id) -> String {
    LINES.with_borrow(|l| l.get(&(id.index, id.age)).map(|l| l.0.clone()).unwrap_or_default())
}

/// Where a result leads
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Page(Page),
    /// A section by its id, and maybe a line in it
    Section(String, Option<Id>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    /// Where it is
    pub place: String,
    pub to: To,
}

/// How well a text goes with the words that the user typed. Less is better, and None is not at all.
fn rank(words: &[String], name: &str, about: &str, title: &str) -> Option<u8> {
    let [name, about, title] = [name, about, title].map(str::to_lowercase);
    if !words.iter().all(|w| name.contains(w) || about.contains(w) || title.contains(w)) {
        return None;
    }
    let starts = |w: &String| name.split(|c: char| !c.is_alphanumeric()).any(|n| n.starts_with(w.as_str()));
    match words {
        // Not all that is in a section with such a title
        _ if !words.iter().any(|w| name.contains(w) || about.contains(w)) => None,
        [first, ..] if name.starts_with(first) && words.iter().all(|w| name.contains(w)) => Some(0),
        _ if words.iter().all(starts) => Some(1),
        _ if words.iter().all(|w| name.contains(w)) => Some(2),
        _ => Some(3),
    }
}

/// The lines and titles in a widget that can be seen when it can
fn lines(ui: &Ui, id: Id, found: &mut Vec<(Id, String, String)>) {
    LINES.with_borrow(|l| {
        if let Some((name, about)) = l.get(&(id.index, id.age)) {
            found.push((id, name.clone(), about.clone()));
        }
    });
    for child in ui.children(id).into_iter().filter(|c| ui.is_visible(*c)) {
        lines(ui, child, found);
    }
}

fn title_of<'a>(page: &Page, sections: &'a [(Section, Id)]) -> &'a str {
    match page {
        Page::Tag(tag) => TAGS.iter().find(|t| t.0 == *tag).map_or("", |t| t.1),
        Page::Sub(id) => sections.iter().find(|(s, _)| s.id == *id).map_or("", |(s, _)| &s.title),
        Page::Group(_) => "",
    }
}

pub fn find(ui: &Ui, sections: &[(Section, Id)], typed: &str) -> Vec<Hit> {
    let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    // They may be gone since the last time.
    LINES.with_borrow_mut(|l| l.retain(|(index, age), _| ui.exists(Id { index: *index, age: *age })));
    let mut hits = vec![];
    let mut add = |name: &str, about: &str, title: &str, place: String, to: To| {
        if let Some(rank) = rank(&words, name, about, title) {
            hits.push((rank, Hit { name: name.into(), place, to }));
        }
    };
    for (tag, name) in TAGS {
        if sections.iter().any(|(s, _)| s.on.contains(&Page::Tag(tag))) {
            add(name, "", "", "Page".into(), To::Page(Page::Tag(tag)));
        }
    }
    for (section, holder) in sections {
        let Some(page) = section.on.first() else { continue };
        let page = title_of(page, sections);
        let is_page = section.on.iter().any(|p| title_of(p, sections) == section.title);
        if !is_page {
            add(&section.title, "", "", page.into(), To::Section(section.id.clone(), None));
        }
        let place = if is_page { page.to_string() } else { format!("{page} › {}", section.title) };
        let mut all = vec![];
        lines(ui, *holder, &mut all);
        for (id, name, about) in all.into_iter().filter(|l| l.1 != section.title) {
            add(&name, &about, &section.title, place.clone(), To::Section(section.id.clone(), Some(id)));
        }
    }
    hits.sort_by_key(|h| h.0);
    hits.into_iter().map(|h| h.1).take(MOST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks() {
        let rank = |typed: &str, name, about, title| {
            rank(&typed.split(' ').map(String::from).collect::<Vec<_>>(), name, about, title)
        };
        assert_eq!(rank("te", "Text size", "", "Style"), Some(0));
        assert_eq!(rank("si", "Text size", "", "Style"), Some(1));
        assert_eq!(rank("ext", "Text size", "", "Style"), Some(2));
        assert_eq!(rank("enter", "Kana input", "Enter accepts", "Typing"), Some(3));
        assert_eq!(rank("caps logging", "Caps Lock", "After logging in", "Lock modifier startup state"), Some(3));
        assert_eq!(rank("style", "Text size", "", "Style"), None);
        assert_eq!(rank("text color", "Text size", "", "Style"), None);
        assert_eq!(rank("über", "Über", "", ""), Some(0));
    }
}
