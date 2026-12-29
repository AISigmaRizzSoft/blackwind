// SPDX-License-Identifier: MIT
//! D-Bus messages, for the programs that connect apps with it.
//!
//! This crate is only the interface. What reads and checks them is in `libbw_dbus.so`, from the folder `shared`.
pub mod abi;

use std::os::fd::OwnedFd;
use std::rc::Rc;

/// Largest message. The specification allows 128 MiB, which nobody needs.
pub const MAX_MESSAGE: usize = 16 << 20;

pub const CALL: u8 = 1;
pub const REPLY: u8 = 2;
pub const ERROR: u8 = 3;
pub const SIGNAL: u8 = 4;
pub const NO_REPLY: u8 = 1;
pub const NO_AUTO_START: u8 = 2;

/// The bus itself
pub const DRIVER: &str = "org.freedesktop.DBus";
pub const DRIVER_PATH: &str = "/org/freedesktop/DBus";

#[derive(Debug)]
pub struct Invalid;

/// File descriptors that go along with a message.
#[derive(Clone, Debug, Default)]
pub struct Handles(pub Rc<Vec<OwnedFd>>);

impl bw_abi::Keep for Handles {
    fn write(&self, out: &mut bw_abi::Out) -> bw_abi::State {
        self.0.write(out)
    }
    fn read(state: &bw_abi::State, from: &mut bw_abi::In) -> Result<Self, String> {
        bw_abi::Keep::read(state, from).map(Handles)
    }
}

/// They are only numbers, and different ones in each program.
impl PartialEq for Handles {
    fn eq(&self, other: &Handles) -> bool {
        self.0.len() == other.0.len()
    }
}

bw_abi::keep!(struct Message {
    big_endian, kind, flags, serial, path, interface, member, error, reply_to, destination, sender, signature, body,
    expects, handles
});

/// An empty text means that there is no such field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub big_endian: bool,
    pub kind: u8,
    pub flags: u8,
    pub serial: u32,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub error: String,
    pub reply_to: u32,
    pub destination: String,
    pub sender: String,
    pub signature: String,
    pub body: Vec<u8>,
    /// How many handles there have to be.
    pub expects: u32,
    pub handles: Handles,
}

pub fn is_path(p: &str) -> bool {
    abi::is_path(p)
}

/// Names of programs, not including unique ones like `:1.5`.
pub fn is_bus_name(n: &str) -> bool {
    abi::is_bus_name(n)
}

impl Message {
    /// How long the message is that starts here, once enough of it has come to tell.
    pub fn length(bytes: &[u8]) -> Result<Option<usize>, Invalid> {
        match abi::message_length(&bytes[..bytes.len().min(16)]) {
            ..0 => Err(Invalid),
            0 => Ok(None),
            n => Ok(Some(n as usize)),
        }
    }

    /// From exactly the bytes of one message.
    pub fn parse(bytes: &[u8]) -> Result<Message, Invalid> {
        abi::parse(bytes).ok_or(Invalid)
    }

    /// Take the first message out of what has come, if it is there already.
    pub fn next(input: &mut Vec<u8>) -> Result<Option<Message>, Invalid> {
        let Some(n) = Message::length(input)?.filter(|n| *n <= input.len()) else { return Ok(None) };
        let m = Message::parse(&input[..n])?;
        input.drain(..n);
        Ok(Some(m))
    }

    /// Without its handles.
    pub fn encode(&self) -> Vec<u8> {
        abi::encode(self)
    }

    /// One of the arguments. None if there is no such one, or far too much in it.
    pub fn argument(&self, number: usize) -> Option<Any> {
        abi::argument(&self.signature, &self.body, self.big_endian, self.expects, number as u32)
    }

    /// The arguments that are text, up to the first that isn't there.
    pub fn texts(&self) -> Vec<Option<String>> {
        abi::texts(&self.signature, &self.body, self.big_endian, self.expects)
    }

    /// One of those, or nothing.
    pub fn text(&self, number: usize) -> String {
        self.texts().into_iter().nth(number).flatten().unwrap_or_default()
    }
}

/// A value, without what we have no use for.
#[derive(Clone, Debug, PartialEq)]
pub enum Any {
    Number(i64),
    Text(String),
    Bytes(Vec<u8>),
    /// A structure too, and a dictionary is a list of names with values. What is
    /// in a variant takes its place.
    List(Vec<Any>),
    Other,
}

impl Any {
    pub fn number(&self) -> Option<i64> {
        match self {
            Any::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Any::Text(t) => t,
            _ => "",
        }
    }

    pub fn list(&self) -> &[Any] {
        match self {
            Any::List(l) => l,
            _ => &[],
        }
    }

    /// From a dictionary, by name.
    pub fn get(&self, name: &str) -> &Any {
        let pair = |p: &'_ Any| p.list().first().is_some_and(|n| n.text() == name);
        self.list().iter().find(|p| pair(p)).and_then(|p| p.list().get(1)).unwrap_or(&Any::Other)
    }
}

/// Puts together the body of a message, one argument after the other.
#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    fn align(&mut self, to: usize) {
        self.bytes.resize(self.bytes.len().next_multiple_of(to), 0);
    }

    pub fn u32(mut self, v: u32) -> Self {
        self.put_u32(v);
        self
    }

    pub fn u64(mut self, v: u64) -> Self {
        self.align(8);
        self.bytes.extend(v.to_le_bytes());
        self
    }

    pub fn f64(mut self, v: f64) -> Self {
        self.align(8);
        self.bytes.extend(v.to_le_bytes());
        self
    }

    pub fn string(mut self, s: &str) -> Self {
        self.put_string(s);
        self
    }

    pub fn strings<'s>(self, list: impl Iterator<Item = &'s str>) -> Self {
        self.array('s', |w| list.fold(w, Writer::string))
    }

    /// A list of values that begin with this type.
    pub fn array(mut self, of: char, fill: impl FnOnce(Self) -> Self) -> Self {
        self.put_u32(0);
        let length_at = self.bytes.len() - 4;
        self.align(if matches!(of, 'x' | 't' | 'd' | '(' | '{') { 8 } else { 1 });
        let start = self.bytes.len();
        let mut w = fill(self);
        let n = (w.bytes.len() - start) as u32;
        w.bytes[length_at..length_at + 4].copy_from_slice(&n.to_le_bytes());
        w
    }

    pub fn byte(mut self, b: u8) -> Self {
        self.bytes.push(b);
        self
    }

    /// The type of a variant. Its value follows.
    pub fn signature(mut self, s: &str) -> Self {
        self.bytes.push(s.len() as u8);
        self.bytes.extend(s.as_bytes());
        self.bytes.push(0);
        self
    }

    /// The name in an entry of `a{sv}`, and the type of the value that follows.
    pub fn entry(self, name: &str, kind: &str) -> Self {
        self.structure().string(name).signature(kind)
    }

    /// The parts of a structure follow.
    pub fn structure(mut self) -> Self {
        self.align(8);
        self
    }

    /// Names with numbers, as `a{sv}`.
    pub fn numbers(self, list: &[(&str, u32)]) -> Self {
        self.array('{', |w| list.iter().fold(w, |w, (name, v)| w.entry(name, "u").u32(*v)))
    }

    fn put_u32(&mut self, v: u32) {
        self.align(4);
        self.bytes.extend(v.to_le_bytes());
    }

    fn put_string(&mut self, s: &str) {
        self.put_u32(s.len() as u32);
        self.bytes.extend(s.as_bytes());
        self.bytes.push(0);
    }

    pub fn done(self) -> Vec<u8> {
        self.bytes
    }
}
