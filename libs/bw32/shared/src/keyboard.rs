// SPDX-License-Identifier: MIT
//! What keys type, for win32's functions that translate them.
use interface::abi::Translated;
use interface::keyboard::DEAD;
use interface::{Held, Keys, Typed};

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

pub fn for_char(keys: &Keys, c: u32) -> Option<(u32, u32)> {
    (0..4).find_map(|i| {
        let k = keys.keys.iter().find(|k| k.types[i] == c)?;
        Some((k.key, [0, 1, 6, 7][i]))
    })
}

pub fn type_key(keys: &Keys, key: u32, held: Held, accent: &mut Option<char>) -> Typed {
    let Some(k) = keys.by_key(key) else {
        // A space on its own is just the accent.
        let accent = accent.take_if(|_| key == 0x20 && !held.ctrl);
        return accent.map_or(Typed::Unknown, |a| Typed::Text(a.into()));
    };
    let gr = held.ctrl && held.alt && keys.altgr;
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

pub fn translate(keys: &Keys, key: u32, held: Held, accent: Option<u32>) -> Translated {
    let mut accent = accent.and_then(char::from_u32);
    let typed = type_key(keys, key, held, &mut accent);
    Translated::new(typed, accent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use interface::keyboard::KeyInfo;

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
        let mut ty = |key: u32, held| type_key(&keys, key, held, &mut accent);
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
        assert_eq!(
            (for_char(&keys, '€' as u32), for_char(&keys, 'E' as u32), for_char(&keys, 'x' as u32)),
            (Some((69, 6)), Some((69, 1)), None)
        );
    }
}
