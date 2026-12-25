// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbwbus.so`. Programs use the rest of this crate instead.
use crate::{Call, Kind, Message, Value};
use bw_abi::{Lent, Outcome, Wired};
use bwos::Handle;
use stabby::{string::String as SString, vec::Vec as SVec};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind};
use std::sync::OnceLock;

type Bus = *mut ();
type Answered = Outcome<Answer>;

#[stabby::stabby]
pub struct Functions {
    pub connect: extern "C" fn() -> Outcome<*mut ()>,
    /// Takes the handle of a channel.
    pub adopt: extern "C" fn(i64) -> Bus,
    pub close: extern "C" fn(Bus),
    pub source: extern "C" fn(Bus) -> i64,
    /// Handles that go in are only borrowed.
    pub call: extern "C" fn(Bus, SString, SString, SVec<Node>, SVec<i64>) -> Answered,
    /// The same without waiting. The answer is nothing.
    pub post: extern "C" fn(Bus, SString, SString, SVec<Node>) -> Answered,
    pub next_call: extern "C" fn(Bus) -> Answered,
    pub reply: extern "C" fn(Bus, Packet, SVec<i64>) -> Answered,
    pub encode: extern "C" fn(Packet) -> SVec<u8>,
    pub decode: extern "C" fn(SVec<u8>) -> Outcome<Packet>,
    /// The number of its handle, and the number of the last call.
    pub keep: extern "C" fn(Bus) -> SVec<i64>,
    /// The same again. The handle belongs to the library then.
    pub resume: extern "C" fn(SVec<i64>) -> Bus,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bwbus";
    const MAJOR: u32 = 3;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

pub(crate) fn damaged() -> Error {
    Error::new(ErrorKind::InvalidData, "bad bus message")
}

/// Values contain values, which stable types can't. So they cross as a list, each followed by what is in it.
#[stabby::stabby]
pub struct Node {
    /// Its name in the map that it is in
    key: SString,
    text: SString,
    number: i64,
    /// How many values are in it
    count: u32,
    kind: u8,
}

pub fn flatten(v: &Value) -> SVec<Node> {
    fn add(v: &Value, key: &str, out: &mut SVec<Node>) {
        let (kind, number, count, text) = match v {
            Value::Bool(b) => (0, *b as i64, 0, ""),
            Value::Int(i) => (1, *i, 0, ""),
            Value::Str(s) => (2, 0, 0, s.as_str()),
            Value::List(l) => (3, 0, l.len() as u32, ""),
            Value::Map(m) => (4, 0, m.len() as u32, ""),
        };
        out.push(Node { kind, number, count, key: key.into(), text: text.into() });
        match v {
            Value::List(l) => l.iter().for_each(|v| add(v, "", out)),
            Value::Map(m) => m.iter().for_each(|(k, v)| add(v, k, out)),
            _ => {}
        }
    }
    let mut out = SVec::new();
    add(v, "", &mut out);
    out
}

pub fn unflatten(nodes: &[Node]) -> Option<Value> {
    fn next(rest: &mut std::slice::Iter<Node>) -> Option<(String, Value)> {
        let n = rest.next()?;
        let value = match n.kind {
            0 => Value::Bool(n.number != 0),
            1 => Value::Int(n.number),
            2 => Value::Str(n.text.to_string()),
            3 => Value::List((0..n.count).map(|_| next(rest).map(|n| n.1)).collect::<Option<_>>()?),
            4 => Value::Map((0..n.count).map(|_| next(rest)).collect::<Option<BTreeMap<_, _>>>()?),
            _ => return None,
        };
        Some((n.key.to_string(), value))
    }
    let mut rest = nodes.iter();
    let (_, v) = next(&mut rest)?;
    rest.next().is_none().then_some(v)
}

/// A [`Message`]
#[stabby::stabby]
pub struct Packet {
    peer: SString,
    member: SString,
    grants: SVec<SString>,
    body: SVec<Node>,
    serial: u32,
    kind: u8,
}

impl Packet {
    pub fn new(kind: Kind, serial: u32, peer: &str, member: &str, grants: &[String], body: &Value) -> Packet {
        Packet {
            kind: kind as u8,
            serial,
            peer: peer.into(),
            member: member.into(),
            grants: grants.iter().map(|g| SString::from(g.as_str())).collect(),
            body: flatten(body),
        }
    }

    pub fn message(&self) -> Option<Message> {
        Some(Message {
            kind: [Kind::Call, Kind::Reply, Kind::Error].into_iter().find(|k| *k as u8 == self.kind)?,
            serial: self.serial,
            peer: self.peer.to_string(),
            member: self.member.to_string(),
            grants: self.grants.iter().map(|g| g.to_string()).collect(),
            body: unflatten(&self.body)?,
        })
    }
}

#[stabby::stabby]
pub struct Answer {
    pub packet: Packet,
    /// Whoever gets this has to close them.
    handles: SVec<i64>,
    /// There was no call. The rest means nothing then.
    pub nothing: bool,
}

impl Answer {
    pub fn new(m: Message, handles: Vec<Handle>) -> Answer {
        let packet = Packet::new(m.kind, m.serial, &m.peer, &m.member, &m.grants, &m.body);
        Answer { nothing: false, packet, handles: handles.into_iter().map(Handle::into_number).collect() }
    }

    pub fn nothing() -> Answer {
        let packet = Packet::new(Kind::Reply, 0, "", "", &[], &Value::Bool(false));
        Answer { nothing: true, packet, handles: SVec::new() }
    }

    pub(crate) fn call(self) -> std::io::Result<Call> {
        let handles = self.handles();
        let Message { serial, peer, member, grants, body, .. } = self.packet.message().ok_or_else(damaged)?;
        Ok(Call { from: peer, member, body, handles, grants, serial })
    }

    pub(crate) fn handles(&self) -> Vec<Handle> {
        // SAFETY: they were made by `new`, and this is called once for each answer.
        self.handles.iter().map(|n| unsafe { Handle::from_number(*n) }).collect()
    }
}

// For libraries that pass these on.

impl Wired for Value {
    type Wire = SVec<Node>;
    type Kept = Value;
    type Rust<'a> = &'a Value;
    fn give(v: &Value) -> SVec<Node> {
        flatten(v)
    }
    fn keep(w: SVec<Node>) -> Value {
        unflatten(&w).expect("a value from a library is one")
    }
}
impl Lent for Value {
    fn lend(kept: &Value) -> &Value {
        kept
    }
}

/// For good, with its handles
impl Wired for Call {
    type Wire = Answer;
    type Kept = Call;
    type Rust<'a> = Call;
    fn give(c: Call) -> Answer {
        let packet = Packet::new(Kind::Call, c.serial, &c.from, &c.member, &c.grants, &c.body);
        Answer { nothing: false, packet, handles: c.handles.into_iter().map(Handle::into_number).collect() }
    }
    fn keep(w: Answer) -> Call {
        w.call().expect("a call from a library is one")
    }
}

/// Just to say which one is answered
pub struct Asked;

impl Wired for Asked {
    type Wire = Packet;
    type Kept = Call;
    type Rust<'a> = &'a Call;
    fn give(c: &Call) -> Packet {
        Packet::new(Kind::Call, c.serial, &c.from, &c.member, &[], &Value::Bool(false))
    }
    fn keep(w: Packet) -> Call {
        let nothing = SVec::new();
        Call::keep(Answer { nothing: false, packet: w, handles: nothing })
    }
}
impl Lent for Asked {
    fn lend(kept: &Call) -> &Call {
        kept
    }
}

/// What another program answered
pub struct Replied;

impl Wired for Replied {
    type Wire = Answer;
    type Kept = (Value, Vec<Handle>);
    type Rust<'a> = (Value, Vec<Handle>);
    fn give((v, handles): (Value, Vec<Handle>)) -> Answer {
        let packet = Packet::new(Kind::Reply, 0, "", "", &[], &v);
        Answer { nothing: false, packet, handles: handles.into_iter().map(Handle::into_number).collect() }
    }
    fn keep(w: Answer) -> (Value, Vec<Handle>) {
        let handles = w.handles();
        (w.packet.message().expect("an answer from a library is one").body, handles)
    }
}
