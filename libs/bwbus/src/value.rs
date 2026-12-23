// SPDX-License-Identifier: MIT
use std::collections::BTreeMap;

/// The data model shared by the bus and the session files.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Str(String),
    List(Vec<Value>),
    Map(BTreeMap<String, Value>),
}

const MAX_DEPTH: usize = 16;

pub fn map<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Map(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_string())
    }
}

impl Value {
    /// A map entry; None for anything that isn't a map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        if let Value::Map(m) = self {
            m.get(key)
        } else {
            None
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let Value::Str(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn int(&self) -> Option<i64> {
        if let Value::Int(i) = self {
            Some(*i)
        } else {
            None
        }
    }
    pub fn bool(&self) -> Option<bool> {
        if let Value::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    pub fn list(&self) -> Option<&[Value]> {
        if let Value::List(l) = self {
            Some(l)
        } else {
            None
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        let text = |out: &mut Vec<u8>, s: &str| {
            out.extend((s.len() as u32).to_le_bytes());
            out.extend(s.as_bytes());
        };
        match self {
            Value::Bool(b) => out.extend([0, *b as u8]),
            Value::Int(i) => {
                out.push(1);
                out.extend(i.to_le_bytes());
            }
            Value::Str(s) => {
                out.push(2);
                text(out, s);
            }
            Value::List(l) => {
                out.push(3);
                out.extend((l.len() as u32).to_le_bytes());
                l.iter().for_each(|v| v.write(out));
            }
            Value::Map(m) => {
                out.push(4);
                out.extend((m.len() as u32).to_le_bytes());
                for (k, v) in m {
                    text(out, k);
                    v.write(out);
                }
            }
        }
    }

    /// Safe on hostile input: never panics, and allocates no more than a small
    /// multiple of the input.
    pub fn decode(bytes: &[u8]) -> Option<Value> {
        let mut rest = bytes;
        let v = read(&mut rest, 0)?;
        rest.is_empty().then_some(v)
    }
}

fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = rest.split_first_chunk()?;
    *rest = tail;
    Some(*head)
}

fn size(rest: &mut &[u8]) -> Option<usize> {
    // Every item takes at least a byte, so a larger count is a lie.
    Some(u32::from_le_bytes(take(rest)?) as usize).filter(|n| *n <= rest.len())
}

fn text(rest: &mut &[u8]) -> Option<String> {
    let n = size(rest)?;
    let (head, tail) = rest.split_at(n);
    *rest = tail;
    Some(std::str::from_utf8(head).ok()?.to_string())
}

fn read(rest: &mut &[u8], depth: usize) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    Some(match take::<1>(rest)?[0] {
        0 => Value::Bool(match take::<1>(rest)?[0] {
            0 => false,
            1 => true,
            _ => return None,
        }),
        1 => Value::Int(i64::from_le_bytes(take(rest)?)),
        2 => Value::Str(text(rest)?),
        3 => {
            let n = size(rest)?;
            Value::List((0..n).map(|_| read(rest, depth + 1)).collect::<Option<_>>()?)
        }
        4 => {
            let n = size(rest)?;
            let mut m = BTreeMap::new();
            for _ in 0..n {
                let k = text(rest)?;
                if m.insert(k, read(rest, depth + 1)?).is_some() {
                    return None;
                }
            }
            Value::Map(m)
        }
        _ => return None,
    })
}
