// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbw_dbus.so`. Programs use the rest of this crate instead.
use crate::{Any, Message};
use bw_abi::{Lent, Wired};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! message_functions {
    ([$($then:tt)*] $($real:ident)?) => {
        $($then)*! {
        $($real,)? Functions, $crate::abi::functions();
        /// 0 if more has to come, and less if it isn't one.
        fn message_length(start: [u8]) -> i64;
        fn parse(bytes: [u8]) -> Option<$crate::abi::Parsed>;
        fn encode(m: $crate::Message) -> bw_abi::Bytes;
        /// What comes after the signature and the body is about both: whether numbers are big-endian, and how many
        /// handles there are.
        fn argument(signature: str, body: [u8], big: bool, handles: u32, number: u32) -> Option<$crate::Any>;
        fn texts(signature: str, body: [u8], big: bool, handles: u32) -> Vec<Option<String>>;
        fn is_path(text: str) -> bool;
        fn is_bus_name(text: str) -> bool;
        }
    };
}
message_functions!([bw_abi::functions]);

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bw_dbus";
    const MAJOR: u32 = 1;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

/// A [`Message`] without its handles, which stay where they are.
#[stabby::stabby]
pub struct Packet {
    path: SString,
    interface: SString,
    member: SString,
    error: SString,
    destination: SString,
    sender: SString,
    signature: SString,
    body: SVec<u8>,
    serial: u32,
    reply_to: u32,
    expects: u32,
    kind: u8,
    flags: u8,
    big_endian: bool,
}

impl From<&Message> for Packet {
    fn from(m: &Message) -> Packet {
        Packet {
            path: m.path.as_str().into(),
            interface: m.interface.as_str().into(),
            member: m.member.as_str().into(),
            error: m.error.as_str().into(),
            destination: m.destination.as_str().into(),
            sender: m.sender.as_str().into(),
            signature: m.signature.as_str().into(),
            body: m.body.as_slice().into(),
            serial: m.serial,
            reply_to: m.reply_to,
            expects: m.expects,
            kind: m.kind,
            flags: m.flags,
            big_endian: m.big_endian,
        }
    }
}

impl From<Packet> for Message {
    fn from(p: Packet) -> Message {
        Message {
            path: p.path.to_string(),
            interface: p.interface.to_string(),
            member: p.member.to_string(),
            error: p.error.to_string(),
            destination: p.destination.to_string(),
            sender: p.sender.to_string(),
            signature: p.signature.to_string(),
            body: p.body.to_vec(),
            serial: p.serial,
            reply_to: p.reply_to,
            expects: p.expects,
            kind: p.kind,
            flags: p.flags,
            big_endian: p.big_endian,
            handles: Default::default(),
        }
    }
}

impl Wired for Message {
    type Wire = Packet;
    type Kept = Message;
    type Rust<'a> = &'a Message;
    fn give(m: &Message) -> Packet {
        m.into()
    }
    fn keep(p: Packet) -> Message {
        p.into()
    }
}
impl Lent for Message {
    fn lend(kept: &Message) -> &Message {
        kept
    }
}

/// The same as a result, for good
pub struct Parsed;

impl Wired for Parsed {
    type Wire = Packet;
    type Kept = Message;
    type Rust<'a> = Message;
    fn give(m: Message) -> Packet {
        (&m).into()
    }
    fn keep(p: Packet) -> Message {
        p.into()
    }
}

/// Values contain values, which stable types can't. So they cross as a list, each followed by what is in it.
#[stabby::stabby]
pub struct Node {
    text: SString,
    bytes: SVec<u8>,
    number: i64,
    /// How many values are in it
    count: u32,
    kind: u8,
}

fn flatten(v: &Any, out: &mut SVec<Node>) {
    let (kind, number, count, text, bytes) = match v {
        Any::Number(n) => (0, *n, 0, "", &[][..]),
        Any::Text(t) => (1, 0, 0, t.as_str(), &[][..]),
        Any::Bytes(b) => (2, 0, 0, "", b.as_slice()),
        Any::List(l) => (3, 0, l.len() as u32, "", &[][..]),
        Any::Other => (4, 0, 0, "", &[][..]),
    };
    out.push(Node { kind, number, count, text: text.into(), bytes: bytes.into() });
    v.list().iter().for_each(|v| flatten(v, out));
}

fn unflatten(rest: &mut std::slice::Iter<Node>) -> Any {
    let Some(n) = rest.next() else { return Any::Other };
    match n.kind {
        0 => Any::Number(n.number),
        1 => Any::Text(n.text.to_string()),
        2 => Any::Bytes(n.bytes.to_vec()),
        3 => Any::List((0..n.count).map(|_| unflatten(rest)).collect()),
        _ => Any::Other,
    }
}

impl Wired for Any {
    type Wire = SVec<Node>;
    type Kept = Any;
    type Rust<'a> = Any;
    fn give(v: Any) -> SVec<Node> {
        let mut out = SVec::new();
        flatten(&v, &mut out);
        out
    }
    fn keep(w: SVec<Node>) -> Any {
        unflatten(&mut w.iter())
    }
}
