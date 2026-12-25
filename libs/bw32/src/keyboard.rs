// SPDX-License-Identifier: MIT
//! What keys type, for win32's functions that translate them.
use crate::wire::{Reader, Writer};

const MAX_KEYS: usize = 256;
/// Marks an accent that waits for the letter to put it on.
pub const DEAD: u32 = 1 << 31;

/// A key that types something.
#[stabby::stabby]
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
#[stabby::stabby]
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
        for_char(self, c as u32)
    }

    /// Translate a key. `accent` is one typed before, which this uses up.
    pub fn type_key(&self, key: u32, held: Held, accent: &mut Option<char>) -> Typed {
        let t = translate(self, key, held, accent.map(u32::from));
        *accent = t.accent();
        t.typed()
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! key_functions {
    ([$($then:tt)*] $($from:ident)?) => {
        $($then)*! {
        $($from,)? KeyFunctions, $crate::abi::functions().keys;
        /// See [`Keys::for_char`].
        fn for_char(keys: $crate::Keys, c: u32) -> Option<(u32, u32)>;
        /// See [`Keys::type_key`].
        fn translate(keys: $crate::Keys, key: u32, held: $crate::Held, accent: Option<u32>)
            -> $crate::abi::Translated;
        }
    };
}
key_functions!([bw_abi::functions]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let k = KeyInfo { scan: 13, key: 0xdd, types: [1, 2 | DEAD, 0, 0], caps: false };
        let keys = Keys { keys: vec![k, KeyInfo { caps: true, ..k }], altgr: true };
        let mut w = Writer::default();
        keys.pack(&mut w);
        assert_eq!(Keys::read(&mut Reader::new(&w.done())), Some(keys));
    }
}
