// SPDX-License-Identifier: MIT
//! Messages are 32-bit words, and texts with their length in front.
use crate::{Rect, MAX_TEXT};

#[derive(Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    pub fn word(&mut self, w: u32) {
        self.0.extend(w.to_le_bytes());
    }

    pub fn words(&mut self, words: &[u32]) {
        words.iter().for_each(|w| self.word(*w));
    }

    pub fn rect(&mut self, r: &Rect) {
        self.words(&[r.left, r.top, r.right, r.bottom].map(|v| v as u32));
    }

    /// Longer ones are cut off.
    pub fn text(&mut self, text: &str) {
        let mut n = text.len().min(MAX_TEXT);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.word(n as u32);
        self.0.extend(&text.as_bytes()[..n]);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
    }

    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader(bytes)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(first)
    }

    pub fn word(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }

    pub fn int(&mut self) -> Option<i32> {
        self.word().map(|w| w as i32)
    }

    pub fn rect(&mut self) -> Option<Rect> {
        Some(Rect { left: self.int()?, top: self.int()?, right: self.int()?, bottom: self.int()? })
    }

    pub fn text(&mut self) -> Option<String> {
        let n = self.word()? as usize;
        if n > MAX_TEXT {
            return None;
        }
        let bytes = self.take(n.next_multiple_of(4))?;
        String::from_utf8(bytes[..n].to_vec()).ok()
    }
}
