// SPDX-License-Identifier: MIT
//! A small input method: Latin letters to Japanese kana.
//!
//! It can't write kanji, which takes a dictionary; that is a job for a real
//! input method such as Mozc. This one exists so that there is something to
//! test the engine with.
use knight::{Event, Key};

const TABLE: &str = "a あ i い u う e え o お ka か ki き ku く ke け ko こ sa さ si し shi し su す se せ so そ \
    ta た ti ち chi ち tu つ tsu つ te て to と na な ni に nu ぬ ne ね no の ha は hi ひ hu ふ fu ふ he へ ho ほ \
    ma ま mi み mu む me め mo も ya や yu ゆ yo よ ra ら ri り ru る re れ ro ろ wa わ wo を nn ん \
    ga が gi ぎ gu ぐ ge げ go ご za ざ zi じ ji じ zu ず ze ぜ zo ぞ da だ di ぢ du づ de で do ど \
    ba ば bi び bu ぶ be べ bo ぼ pa ぱ pi ぴ pu ぷ pe ぺ po ぽ vu ゔ fa ふぁ fi ふぃ fe ふぇ fo ふぉ \
    kya きゃ kyu きゅ kyo きょ sya しゃ syu しゅ syo しょ sha しゃ shu しゅ sho しょ tya ちゃ tyu ちゅ tyo ちょ \
    cha ちゃ chu ちゅ cho ちょ nya にゃ nyu にゅ nyo にょ hya ひゃ hyu ひゅ hyo ひょ mya みゃ myu みゅ myo みょ \
    rya りゃ ryu りゅ ryo りょ gya ぎゃ gyu ぎゅ gyo ぎょ ja じゃ ju じゅ jo じょ zya じゃ zyu じゅ zyo じょ \
    bya びゃ byu びゅ byo びょ pya ぴゃ pyu ぴゅ pyo ぴょ xtu っ xa ぁ xi ぃ xu ぅ xe ぇ xo ぉ - ー , 、 . 。";

fn lookup(latin: &str) -> Option<&'static str> {
    let mut words = TABLE.split_whitespace();
    while let (Some(from), Some(to)) = (words.next(), words.next()) {
        if from == latin {
            return Some(to);
        }
    }
    None
}

/// Convert as much as possible. At the end of the text a lone n is ん.
fn to_kana(latin: &str, end: bool) -> String {
    let (mut out, mut rest) = (String::new(), latin);
    while let Some(first) = rest.chars().next() {
        let second = rest.chars().nth(1);
        let found = (1..=3).rev().filter_map(|n| Some((n, lookup(rest.get(..n)?)?))).next();
        let vowel = |c| matches!(c, 'a' | 'i' | 'u' | 'e' | 'o' | 'y' | 'n');
        let (used, kana) = match found {
            Some((n, kana)) => (n, kana),
            None if first == 'n' && second.map_or(end, |c| !vowel(c)) => (1, "ん"),
            None if first.is_ascii_lowercase() && first != 'n' && second == Some(first) => (1, "っ"),
            None => {
                out.push(first);
                rest = &rest[first.len_utf8()..];
                continue;
            }
        };
        out += kana;
        rest = &rest[used..];
    }
    out
}

fn katakana(text: &str) -> String {
    let shift = |c| if ('ぁ'..='ゖ').contains(&c) { char::from_u32(c as u32 + 0x60).unwrap_or(c) } else { c };
    text.chars().map(shift).collect()
}

#[derive(Default)]
pub struct Kana {
    typed: String,
    katakana: bool,
}

impl Kana {
    fn preedit(&self) -> Event {
        let text = to_kana(&self.typed, false);
        let text = if self.katakana { katakana(&text) } else { text };
        let end = text.len();
        Event::Preedit(text, end)
    }

    /// Finish what was typed so far.
    pub fn finish(&mut self) -> Option<Event> {
        let done = std::mem::take(self);
        let text = to_kana(&done.typed, true);
        (!text.is_empty()).then(|| Event::Text(if done.katakana { katakana(&text) } else { text }))
    }

    /// Look at a key before the window does. None means it isn't for us.
    pub fn key(&mut self, key: Option<Key>, text: &str) -> Option<Event> {
        let idle = self.typed.is_empty();
        match key {
            Some(Key::Enter) if !idle => return self.finish(),
            Some(Key::Escape) if !idle => *self = Kana::default(),
            // Switches between the two kinds of kana.
            Some(Key::Space) if !idle => self.katakana = !self.katakana,
            Some(Key::Backspace) if !idle => drop(self.typed.pop()),
            _ => match text.chars().next() {
                Some(c @ ('a'..='z' | '-' | ',' | '.')) => self.typed.push(c),
                _ => return None,
            },
        }
        Some(self.preedit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion() {
        for (latin, kana) in [
            ("konnnichiha", "こんにちは"),
            ("nihongo", "にほんご"),
            ("kitte", "きって"),
            ("kyou", "きょう"),
            ("hon", "ほん"),
            ("ra-men", "らーめん"),
            ("xq", "xq"),
        ] {
            assert_eq!(to_kana(latin, true), kana, "{latin}");
        }
        assert_eq!((to_kana("n", false), to_kana("k", false)), ("n".into(), "k".into()));
    }

    #[test]
    fn typing() {
        let mut k = Kana::default();
        assert_eq!(k.key(Some(Key::Enter), "\r"), None);
        assert_eq!(k.key(Some(Key::Space), " "), None);
        let mut last = None;
        "kana".chars().for_each(|c| last = k.key(None, &c.to_string()));
        assert_eq!(last, Some(Event::Preedit("かな".into(), 6)));
        assert_eq!(k.key(Some(Key::Space), " "), Some(Event::Preedit("カナ".into(), 6)));
        assert_eq!(k.key(None, "A"), None);
        assert_eq!(k.finish(), Some(Event::Text("カナ".into())));
        assert_eq!(k.finish(), None);
    }
}
