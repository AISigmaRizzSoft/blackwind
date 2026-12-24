// SPDX-License-Identifier: MIT
//! What keys type, for win32's functions that translate them.
use crate::wire::{Reader, Writer};

const MAX_KEYS: usize = 256;
/// Marks an accent that waits for the letter to put it on.
pub const DEAD: u32 = 1 << 31;

/// A key that types something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyInfo {
    pub scan: u32,
    /// The virtual key.
    pub key: u32,
    /// Alone, with Shift, with AltGr, and with both. Zero for nothing.
    pub types: [u32; 4],
    /// Caps Lock does the same as Shift.
    pub caps: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub keys: Vec<KeyInfo>,
    /// The right Alt key is AltGr, which win32 sees as Ctrl and Alt.
    pub altgr: bool,
}

/// Which modifiers are on while a key is translated.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub caps: bool,
}

/// What a key typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Text(String),
    /// An accent that goes on the next letter.
    Dead(char),
    Nothing,
    /// Not a key from the table, so the usual rules apply.
    Unknown,
}

/// Accents, and what they do to letters.
const ACCENTS: [(char, &str, &str); 13] = [
    ('`', "AEIOUaeiouNn", "ÀÈÌÒÙàèìòùǸǹ"),
    ('´', "AEIOUYaeiouyCcLlNnRrSsZz", "ÁÉÍÓÚÝáéíóúýĆćĹĺŃńŔŕŚśŹź"),
    ('^', "AEIOUaeiouCcGgHhJjSsWwYy", "ÂÊÎÔÛâêîôûĈĉĜĝĤĥĴĵŜŝŴŵŶŷ"),
    ('~', "ANOanoIiUu", "ÃÑÕãñõĨĩŨũ"),
    ('¯', "AEIOUaeiou", "ĀĒĪŌŪāēīōū"),
    ('˘', "AEGIOUaegiou", "ĂĔĞĬŎŬăĕğĭŏŭ"),
    ('˙', "CEGIZcegz", "ĊĖĠİŻċėġż"),
    ('¨', "AEIOUYaeiouy", "ÄËÏÖÜŸäëïöüÿ"),
    ('˚', "AUau", "ÅŮåů"),
    ('˝', "OUou", "ŐŰőű"),
    ('ˇ', "CDENRSTZLcdenrstzl", "ČĎĚŇŘŠŤŽĽčďěňřšťžľ"),
    ('¸', "CGKLNRSTcgklnrst", "ÇĢĶĻŅŖŞŢçģķļņŗşţ"),
    ('˛', "AEIUaeiu", "ĄĘĮŲąęįų"),
];

fn put_on(accent: char, letter: char) -> Option<char> {
    let (_, from, to) = ACCENTS.iter().find(|a| a.0 == accent)?;
    to.chars().nth(from.chars().position(|c| c == letter)?)
}

impl Keys {
    pub(crate) fn pack(&self, w: &mut Writer) {
        w.words(&[self.altgr as u32, self.keys.len().min(MAX_KEYS) as u32]);
        for k in self.keys.iter().take(MAX_KEYS) {
            w.words(&[k.scan, k.key, k.caps as u32]);
            w.words(&k.types);
        }
    }

    pub(crate) fn read(r: &mut Reader) -> Option<Keys> {
        let (altgr, n) = (r.word()? != 0, r.word()? as usize);
        let mut keys = vec![];
        for _ in 0..n.min(MAX_KEYS) {
            let (scan, key, caps) = (r.word()?, r.word()?, r.word()? != 0);
            keys.push(KeyInfo { scan, key, caps, types: [r.word()?, r.word()?, r.word()?, r.word()?] });
        }
        Some(Keys { keys, altgr })
    }

    pub fn by_key(&self, key: u32) -> Option<&KeyInfo> {
        self.keys.iter().find(|k| k.key == key)
    }

    pub fn by_scan(&self, scan: u32) -> Option<&KeyInfo> {
        self.keys.iter().find(|k| k.scan == scan)
    }

    /// The key for a character, and which modifiers: 1 for Shift, and 6 for
    /// AltGr. An accent that waits doesn't count.
    pub fn for_char(&self, c: char) -> Option<(u32, u32)> {
        (0..4).find_map(|i| {
            let k = self.keys.iter().find(|k| k.types[i] == c as u32)?;
            Some((k.key, [0, 1, 6, 7][i]))
        })
    }

    /// Translate a key. `accent` is one typed before, which this uses up.
    pub fn type_key(&self, key: u32, held: Held, accent: &mut Option<char>) -> Typed {
        let Some(k) = self.by_key(key) else {
            // A space on its own is just the accent.
            let accent = accent.take_if(|_| key == 0x20 && !held.ctrl);
            return accent.map_or(Typed::Unknown, |a| Typed::Text(a.into()));
        };
        let gr = held.ctrl && held.alt && self.altgr;
        if held.ctrl && !gr {
            return match char::from_u32(k.key) {
                Some(c @ 'A'..='Z') if !held.alt => Typed::Text(((c as u8 - b'A' + 1) as char).into()),
                _ if held.alt => Typed::Nothing,
                _ => Typed::Unknown,
            };
        }
        let shift = held.shift != (held.caps && k.caps);
        let typed = k.types[shift as usize + if gr { 2 } else { 0 }];
        let Some(c) = char::from_u32(typed & !DEAD).filter(|_| typed != 0) else { return Typed::Nothing };
        match accent.take() {
            // The same twice, or one after the other, are just themselves.
            Some(a) if typed & DEAD != 0 => Typed::Text([a, c].iter().collect()),
            Some(a) => Typed::Text(put_on(a, c).map_or_else(|| [a, c].iter().collect(), String::from)),
            None if typed & DEAD != 0 => {
                *accent = Some(c);
                Typed::Dead(c)
            }
            None => Typed::Text(c.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing() {
        assert!(ACCENTS.iter().all(|(_, a, b)| a.chars().count() == b.chars().count()));
        let c = |c: char| c as u32;
        let keys = Keys {
            keys: vec![
                KeyInfo { scan: 16, key: c('Q'), types: [c('q'), c('Q'), c('@'), 0], caps: true },
                KeyInfo { scan: 18, key: c('E'), types: [c('e'), c('E'), c('€'), 0], caps: true },
                KeyInfo { scan: 13, key: 0xdd, types: [c('´') | DEAD, c('`') | DEAD, 0, 0], caps: false },
            ],
            altgr: true,
        };
        let (mut accent, none) = (None, Held::default());
        let shift = Held { shift: true, ..none };
        let caps = Held { caps: true, ..none };
        let gr = Held { ctrl: true, alt: true, ..none };
        let mut ty = |key: u32, held| keys.type_key(key, held, &mut accent);
        let text = |t: &str| Typed::Text(t.into());
        assert_eq!(ty(c('Q'), none), text("q"));
        assert_eq!(ty(c('Q'), caps), text("Q"));
        assert_eq!(ty(c('Q'), Held { caps: true, ..shift }), text("q"));
        assert_eq!(ty(c('Q'), gr), text("@"));
        assert_eq!(ty(c('Q'), Held { ctrl: true, ..none }), text("\x11"));
        assert_eq!(ty(0xdd, none), Typed::Dead('´'));
        assert_eq!(ty(c('E'), none), text("é"));
        assert_eq!(ty(0xdd, shift), Typed::Dead('`'));
        assert_eq!(ty(c('Q'), none), text("`q"));
        assert_eq!((ty(0xdd, none), ty(0x20, none), ty(0x20, none)), (Typed::Dead('´'), text("´"), Typed::Unknown));
        assert_eq!(ty(0x70, none), Typed::Unknown);
        assert_eq!((keys.for_char('€'), keys.for_char('E'), keys.for_char('x')), (Some((69, 6)), Some((69, 1)), None));
        let mut w = Writer::default();
        keys.pack(&mut w);
        assert_eq!(Keys::read(&mut Reader::new(&w.done())), Some(keys));
    }
}
