// SPDX-License-Identifier: MIT
//! The values in PipeWire's messages: a size, a type and the bytes, filled up to a multiple of 8.
use std::collections::BTreeMap;

const INT: u32 = 4;
const TEXT: u32 = 8;
const STRUCT: u32 = 14;
/// Lists in lists. Messages that we read have two at most.
const DEEPEST: usize = 8;

pub type Dict = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Pod {
    /// Also a yes or no, and what PipeWire calls an id
    Number(i64),
    Text(String),
    List(Vec<Pod>),
    /// Nothing, or what we have no use for
    Other,
}

impl Pod {
    /// The first value in there. More may follow, such as what PipeWire adds to a message.
    pub fn read(bytes: &[u8]) -> Option<Pod> {
        Pod::next(&mut &*bytes, 0)
    }

    fn next(rest: &mut &[u8], depth: usize) -> Option<Pod> {
        let (size, r) = rest.split_first_chunk()?;
        let (kind, r) = r.split_first_chunk()?;
        let size = u32::from_ne_bytes(*size) as usize;
        let (body, r) = r.split_at_checked(size)?;
        // The last one may lack what fills it up.
        *rest = r.get(size.next_multiple_of(8) - size..).unwrap_or_default();
        Some(match u32::from_ne_bytes(*kind) {
            2..=INT => Pod::Number(i32::from_ne_bytes(*body.first_chunk()?).into()),
            5 => Pod::Number(i64::from_ne_bytes(*body.first_chunk()?)),
            TEXT => Pod::Text(String::from_utf8_lossy(body.split(|b| *b == 0).next()?).into()),
            STRUCT if depth < DEEPEST => {
                let (mut list, mut inner) = (vec![], body);
                while !inner.is_empty() {
                    list.push(Pod::next(&mut inner, depth + 1)?);
                }
                Pod::List(list)
            }
            _ => Pod::Other,
        })
    }

    /// A part of a list. Whatever isn't there is nothing.
    pub fn at(&self, i: usize) -> &Pod {
        match self {
            Pod::List(l) => l.get(i).unwrap_or(&Pod::Other),
            _ => &Pod::Other,
        }
    }

    pub fn number(&self) -> Option<i64> {
        match self {
            Pod::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Of an object, or a set of bits. These use all 32 bits, but are sent as numbers with a sign.
    pub fn id(&self) -> Option<u32> {
        self.number().map(|n| n as u32)
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Pod::Text(t) => Some(t),
            _ => None,
        }
    }

    /// The parts of a list that come after a number, which is how many there are.
    pub fn counted(&self, from: usize) -> &[Pod] {
        match self {
            Pod::List(l) => l.get(from + 1..).unwrap_or_default(),
            _ => &[],
        }
    }

    pub fn dict(&self) -> Dict {
        let one = |p: &[Pod]| Some((p[0].text()?.into(), p[1].text()?.into()));
        self.counted(0).chunks_exact(2).filter_map(one).collect()
    }
}

/// Writes a list.
#[derive(Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    fn value(mut self, kind: u32, body: &[u8]) -> Self {
        self.0.extend((body.len() as u32).to_ne_bytes());
        self.0.extend(kind.to_ne_bytes());
        self.0.extend(body);
        self.0.resize(self.0.len().next_multiple_of(8), 0);
        self
    }

    pub fn number(self, n: u32) -> Self {
        self.value(INT, &n.to_ne_bytes())
    }

    pub fn text(self, t: &str) -> Self {
        self.value(TEXT, &[t.as_bytes(), &[0]].concat())
    }

    /// None is nothing, which isn't the same as an empty text.
    pub fn maybe(self, t: Option<&str>) -> Self {
        match t {
            Some(t) => self.text(t),
            None => self.value(1, &[]),
        }
    }

    pub fn dict(self, all: &[(&str, &str)]) -> Self {
        let count = Writer::default().number(all.len() as u32);
        let inner = all.iter().fold(count, |w, (k, v)| w.text(k).text(v));
        self.value(STRUCT, &inner.0)
    }

    pub fn done(self) -> Vec<u8> {
        Writer::default().value(STRUCT, &self.0).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let bytes =
            Writer::default().number(u32::MAX).text("hey").maybe(None).dict(&[("a", "b"), ("c", "longer than 8")]);
        let p = Pod::read(&[bytes.done(), vec![1, 2, 3]].concat()).unwrap();
        assert_eq!((p.at(0).id(), p.at(1).text(), p.at(2)), (Some(u32::MAX), Some("hey"), &Pod::Other));
        assert_eq!(p.at(3).dict(), Dict::from([("a".into(), "b".into()), ("c".into(), "longer than 8".into())]));
        assert_eq!(p.at(9).at(1), &Pod::Other);
    }

    #[test]
    fn survives_nonsense() {
        let good = Writer::default().number(1).dict(&[("a", "b")]).done();
        for end in 0..good.len() {
            Pod::read(&good[..end]);
            for wrong in [0, 14, 255] {
                let mut bad = good.clone();
                bad[end] = wrong;
                Pod::read(&bad).map(|p| p.at(1).dict());
            }
        }
        let mut deep = vec![];
        for _ in 0..100_000 / 8 {
            let size = 100_000 - deep.len() as u32 - 8;
            deep.extend([size.to_ne_bytes(), STRUCT.to_ne_bytes()].concat());
        }
        Pod::read(&deep);
    }
}
