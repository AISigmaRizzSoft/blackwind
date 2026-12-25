// SPDX-License-Identifier: MIT
//! What values are like in messages.
use interface::Value;
use std::collections::BTreeMap;

const MAX_DEPTH: usize = 16;

pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(v, &mut out);
    out
}

fn write(v: &Value, out: &mut Vec<u8>) {
    let text = |out: &mut Vec<u8>, s: &str| {
        out.extend((s.len() as u32).to_le_bytes());
        out.extend(s.as_bytes());
    };
    match v {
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
            l.iter().for_each(|v| write(v, out));
        }
        Value::Map(m) => {
            out.push(4);
            out.extend((m.len() as u32).to_le_bytes());
            for (k, v) in m {
                text(out, k);
                write(v, out);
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
