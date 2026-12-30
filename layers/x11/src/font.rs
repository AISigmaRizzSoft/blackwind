// SPDX-License-Identifier: MIT
//! The one font for apps that let the server draw text.
//!
//! Current apps bring their own. The rest, such as xterm when it isn't told
//! otherwise, want a font called `fixed`. This is the traditional one, a 6 by 13
//! bitmap font that is in the public domain. Our own text uses it too if no fonts are installed.
use std::collections::HashMap;

pub const WIDTH: i32 = 6;
pub const ASCENT: i32 = 11;
pub const DESCENT: i32 = 2;
const ROWS: usize = 13;

const NAME: &str = "-misc-fixed-medium-r-semicondensed--13-120-75-75-c-60-iso";
const CHARSETS: [&str; 2] = ["10646-1", "8859-1"];

pub struct Glyphs(HashMap<u16, [u8; ROWS]>);

impl Glyphs {
    pub fn load() -> Glyphs {
        let entries = include_bytes!("../../../libs/bwtext/shared/src/fixed.bin").as_chunks::<{ ROWS + 2 }>().0;
        Glyphs(entries.iter().map(|e| (u16::from_le_bytes([e[0], e[1]]), e[2..].try_into().unwrap())).collect())
    }

    /// Rows from the top. The highest bit is the leftmost pixel.
    pub fn get(&self, code: u16) -> &[u8; ROWS] {
        self.0.get(&code).or(self.0.get(&0)).unwrap_or(&[0; ROWS])
    }
}

/// Match with `*` and `?`, in lower case.
fn fits(pattern: &[u8], name: &[u8]) -> bool {
    // Where to go on after the last star, if this doesn't work out.
    let (mut p, mut n, mut retry) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                p += 1;
                retry = Some((p, n));
            }
            Some(c) if *c == b'?' || *c == name[n] => (p, n) = (p + 1, n + 1),
            _ => {
                let Some((rp, rn)) = retry else { return false };
                (p, n) = (rp, rn + 1);
                retry = Some((rp, rn + 1));
            }
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

/// Names of ours that match a pattern.
pub fn list(pattern: &[u8]) -> Vec<String> {
    let pattern = pattern.to_ascii_lowercase();
    let names = ["fixed".into(), "6x13".into()].into_iter().chain(CHARSETS.iter().map(|c| format!("{NAME}{c}")));
    names.filter(|n: &String| fits(&pattern, n.as_bytes())).collect()
}

/// Whether to open a font by this name. The one with cursors has nothing in it,
/// but apps need it to exist.
pub fn exists(name: &[u8]) -> bool {
    name.eq_ignore_ascii_case(b"cursor") || !list(name).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(list(b"*").len(), 4);
        assert_eq!(list(b"-*-Fixed-medium-?-*-*-13-*-iso8859-1").len(), 1);
        assert!(exists(b"fixed") && exists(b"cursor") && !exists(b"-adobe-*") && !exists(b""));
        assert!(fits(b"a*b*c", b"aXbXbXc") && !fits(b"a*b", b"aXbX") && !fits(b"a", b"ab"));
        assert_eq!(Glyphs::load().get('I' as u16)[2], 0b01110000);
    }
}
