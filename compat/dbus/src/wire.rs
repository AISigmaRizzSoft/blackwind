// SPDX-License-Identifier: MIT
//! D-Bus messages as bytes.
//!
//! Everything is checked, including the body: apps' D-Bus libraries disconnect
//! when they get an invalid message, so passing one on would let any app cut off
//! any other.
use std::os::fd::OwnedFd;
use std::rc::Rc;

/// Largest message. The specification allows 128 MiB, which nobody needs.
pub const MAX_MESSAGE: usize = 16 << 20;
const MAX_FIELDS: usize = 64 << 10;
/// Most handles in one message.
const MAX_HANDLES: u32 = 16;
/// How deep values may be nested.
const MAX_DEPTH: usize = 64;

pub const CALL: u8 = 1;
pub const REPLY: u8 = 2;
pub const ERROR: u8 = 3;
pub const SIGNAL: u8 = 4;
pub const NO_REPLY: u8 = 1;
pub const NO_AUTO_START: u8 = 2;

#[derive(Debug)]
pub struct Invalid;
type Res<T> = Result<T, Invalid>;

fn ensure(good: bool) -> Res<()> {
    if good {
        Ok(())
    } else {
        Err(Invalid)
    }
}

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

fn pad(n: usize, to: usize) -> usize {
    n.next_multiple_of(to)
}

/// Length of the first complete type in a signature.
fn type_length(s: &[u8], depth: usize) -> Res<usize> {
    ensure(depth < MAX_DEPTH)?;
    match s.first().ok_or(Invalid)? {
        b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b'h' | b's' | b'o' | b'g' | b'v' => Ok(1),
        b'a' if s.get(1) == Some(&b'{') => {
            ensure(s.get(2).is_some_and(|k| b"ybnqiuxtdhsog".contains(k)))?;
            let end = 3 + type_length(&s[3..], depth + 1)?;
            ensure(s.get(end) == Some(&b'}'))?;
            Ok(end + 1)
        }
        b'a' => Ok(1 + type_length(&s[1..], depth + 1)?),
        b'(' => {
            let mut at = 1;
            while s.get(at) != Some(&b')') {
                at += type_length(s.get(at..).ok_or(Invalid)?, depth + 1)?;
            }
            ensure(at > 1)?;
            Ok(at + 1)
        }
        _ => Err(Invalid),
    }
}

fn alignment(kind: u8) -> usize {
    match kind {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 4,
    }
}

pub fn is_path(p: &str) -> bool {
    let good = |c: char| c.is_ascii_alphanumeric() || c == '_';
    p == "/" || p.strip_prefix('/').is_some_and(|r| r.split('/').all(|e| !e.is_empty() && e.chars().all(good)))
}

/// Names of programs, not including unique ones like `:1.5`.
pub fn is_bus_name(n: &str) -> bool {
    let good = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let part = |e: &str| e.starts_with(|c: char| !c.is_ascii_digit()) && e.chars().all(good);
    n.len() <= 255 && n.contains('.') && n.split('.').all(part)
}

fn is_member(n: &str) -> bool {
    n.len() <= 255
        && n.starts_with(|c: char| !c.is_ascii_digit())
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_interface(n: &str) -> bool {
    n.len() <= 255 && n.contains('.') && n.split('.').all(is_member)
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    big: bool,
    /// How many handles came along.
    handles: u32,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], big: bool) -> Self {
        Reader { bytes, at: 0, big, handles: 0 }
    }

    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let part = self.bytes.get(self.at..).and_then(|b| b.get(..n)).ok_or(Invalid)?;
        self.at += n;
        Ok(part)
    }

    fn align(&mut self, to: usize) -> Res<()> {
        let padding = self.take(pad(self.at, to) - self.at)?;
        ensure(padding.iter().all(|b| *b == 0))
    }

    pub fn u32(&mut self) -> Res<u32> {
        self.align(4)?;
        let b = self.take(4)?.try_into().unwrap();
        Ok(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    fn text(&mut self, length: usize) -> Res<&'a str> {
        let bytes = self.take(length)?;
        ensure(self.take(1)? == [0] && !bytes.contains(&0))?;
        std::str::from_utf8(bytes).map_err(|_| Invalid)
    }

    pub fn string(&mut self) -> Res<&'a str> {
        let n = self.u32()?;
        self.text(n as usize)
    }

    fn signature(&mut self) -> Res<&'a str> {
        let n = self.take(1)?[0];
        let s = self.text(n as usize)?;
        let mut at = 0;
        while at < s.len() {
            at += type_length(&s.as_bytes()[at..], 0)?;
        }
        Ok(s)
    }

    fn i32(&mut self) -> Res<i64> {
        self.u32().map(|v| v as i32 as i64)
    }

    /// Read any value. `left` is how many more there may be.
    pub fn any(&mut self, kind: &str, left: &mut usize) -> Res<Any> {
        *left = left.checked_sub(1).ok_or(Invalid)?;
        let start = kind.as_bytes()[0];
        self.align(alignment(start))?;
        Ok(match start {
            b'b' | b'u' => Any::Number(self.u32()?.into()),
            b'i' => Any::Number(self.i32()?),
            b's' | b'o' => Any::Text(self.string()?.into()),
            b'v' => {
                let kind = self.signature()?;
                self.any(kind, left)?
            }
            b'a' => {
                let n = self.u32()? as usize;
                let inner = &kind[1..];
                self.align(alignment(inner.as_bytes()[0]))?;
                if inner == "y" {
                    return Ok(Any::Bytes(self.take(n)?.to_vec()));
                }
                let (end, mut list) = (self.at + n, vec![]);
                while self.at < end {
                    list.push(self.any(inner, left)?);
                }
                Any::List(list)
            }
            b'(' | b'{' => {
                let (mut rest, mut list) = (&kind[1..kind.len() - 1], vec![]);
                while !rest.is_empty() {
                    let n = type_length(rest.as_bytes(), 0)?;
                    list.push(self.any(&rest[..n], left)?);
                    rest = &rest[n..];
                }
                Any::List(list)
            }
            _ => {
                self.skip(kind)?;
                Any::Other
            }
        })
    }

    /// Go past a value, checking it.
    fn value(&mut self, kind: &[u8], depth: usize) -> Res<()> {
        ensure(depth < MAX_DEPTH)?;
        self.align(alignment(kind[0]))?;
        match kind[0] {
            b'y' => self.take(1).map(drop),
            b'n' | b'q' => self.take(2).map(drop),
            b'i' | b'u' => self.take(4).map(drop),
            b'x' | b't' | b'd' => self.take(8).map(drop),
            b'b' => ensure(self.u32()? <= 1),
            b's' => self.string().map(drop),
            b'o' => ensure(is_path(self.string()?)),
            b'g' => self.signature().map(drop),
            b'v' => {
                let s = self.signature()?.as_bytes();
                ensure(!s.is_empty() && type_length(s, 0)? == s.len())?;
                self.value(s, depth + 1)
            }
            b'a' => {
                let n = self.u32()? as usize;
                let inner = &kind[1..];
                self.align(alignment(inner[0]))?;
                let end = self.at.checked_add(n).filter(|e| *e <= self.bytes.len()).ok_or(Invalid)?;
                if inner == b"y" {
                    self.at = end;
                }
                while self.at < end {
                    self.value(inner, depth + 1)?;
                }
                ensure(self.at == end)
            }
            b'(' | b'{' => {
                let mut rest = &kind[1..kind.len() - 1];
                while !rest.is_empty() {
                    let n = type_length(rest, 0)?;
                    self.value(&rest[..n], depth + 1)?;
                    rest = &rest[n..];
                }
                Ok(())
            }
            b'h' => ensure(self.u32()? < self.handles),
            _ => Err(Invalid),
        }
    }

    pub fn skip(&mut self, kind: &str) -> Res<()> {
        self.value(kind.as_bytes(), 0)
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

#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
    big: bool,
}

impl Writer {
    fn align(&mut self, to: usize) {
        self.bytes.resize(pad(self.bytes.len(), to), 0);
    }

    pub fn u32(mut self, v: u32) -> Self {
        self.put_u32(v);
        self
    }

    pub fn f64(mut self, v: f64) -> Self {
        self.align(8);
        self.bytes.extend(if self.big { v.to_be_bytes() } else { v.to_le_bytes() });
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
        self.align(alignment(of as u8));
        let start = self.bytes.len();
        let mut w = fill(self);
        let n = (w.bytes.len() - start) as u32;
        w.bytes[length_at..length_at + 4].copy_from_slice(&n.to_le_bytes());
        w
    }

    #[cfg_attr(not(test), allow(dead_code))] // For tests here and elsewhere.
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
        self.bytes.extend(if self.big { v.to_be_bytes() } else { v.to_le_bytes() });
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

impl Message {
    /// How long the message is that starts here, once enough of it has come to
    /// tell.
    pub fn length(bytes: &[u8]) -> Res<Option<usize>> {
        let Some(head) = bytes.get(..16) else { return Ok(None) };
        let big = head[0] == b'B';
        ensure((big || head[0] == b'l') && head[3] == 1)?;
        let mut r = Reader { at: 4, ..Reader::new(head, big) };
        let body = r.u32()? as usize;
        r.at = 12;
        let fields = r.u32()? as usize;
        ensure(fields <= MAX_FIELDS && body <= MAX_MESSAGE)?;
        Ok(Some(pad(16 + fields, 8) + body))
    }

    /// From exactly the bytes of one message.
    pub fn parse(bytes: &[u8]) -> Res<Message> {
        ensure(Message::length(bytes)? == Some(bytes.len()))?;
        let mut r = Reader { at: 4, ..Reader::new(bytes, bytes[0] == b'B') };
        let body = r.u32()? as usize;
        let mut m =
            Message { big_endian: r.big, kind: bytes[1], flags: bytes[2], serial: r.u32()?, ..Default::default() };
        let end = r.u32()? as usize + 16;
        while r.at < end {
            r.align(8)?;
            let code = r.take(1)?[0];
            let kind = r.signature()?;
            let wanted = match code {
                1 => "o",
                2 | 3 | 4 | 6 | 7 => "s",
                5 | 9 => "u",
                8 => "g",
                _ => {
                    ensure(!kind.is_empty() && type_length(kind.as_bytes(), 0)? == kind.len())?;
                    r.skip(kind)?;
                    continue;
                }
            };
            ensure(kind == wanted)?;
            match code {
                5 => m.reply_to = r.u32()?,
                9 => m.expects = r.u32()?,
                8 => m.signature = r.signature()?.into(),
                _ => {
                    let text = r.string()?.to_string();
                    ensure(match code {
                        1 => is_path(&text),
                        2 | 4 => is_interface(&text),
                        3 => is_member(&text),
                        _ => is_bus_name(&text) || text.starts_with(':') && text.len() <= 255,
                    })?;
                    *match code {
                        1 => &mut m.path,
                        2 => &mut m.interface,
                        3 => &mut m.member,
                        4 => &mut m.error,
                        6 => &mut m.destination,
                        _ => &mut m.sender,
                    } = text;
                }
            }
        }
        ensure(r.at == end)?;
        r.align(8)?;
        m.body = r.take(body)?.to_vec();
        ensure(m.serial != 0 && m.expects <= MAX_HANDLES)?;
        ensure(match m.kind {
            CALL => !m.path.is_empty() && !m.member.is_empty(),
            REPLY => m.reply_to != 0,
            ERROR => m.reply_to != 0 && !m.error.is_empty(),
            SIGNAL => !m.path.is_empty() && !m.member.is_empty() && !m.interface.is_empty(),
            k => k != 0,
        })?;
        let (mut r, mut rest) = (m.arguments(), m.signature.as_str());
        while !rest.is_empty() {
            let n = type_length(rest.as_bytes(), 0)?;
            r.skip(&rest[..n])?;
            rest = &rest[n..];
        }
        ensure(r.at == m.body.len())?;
        Ok(m)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer { big: self.big_endian, ..Default::default() };
        w.bytes.extend([if self.big_endian { b'B' } else { b'l' }, self.kind, self.flags, 1]);
        w.put_u32(self.body.len() as u32);
        w.put_u32(self.serial);
        w.put_u32(0);
        let texts = [
            (1, b'o', &self.path),
            (2, b's', &self.interface),
            (3, b's', &self.member),
            (4, b's', &self.error),
            (6, b's', &self.destination),
            (7, b's', &self.sender),
        ];
        for (code, kind, text) in texts {
            if !text.is_empty() {
                w.align(8);
                w.bytes.extend([code, 1, kind, 0]);
                w.put_string(text);
            }
        }
        for (code, number) in [(5, self.reply_to), (9, self.expects)].into_iter().filter(|(_, n)| *n != 0) {
            w.align(8);
            w.bytes.extend([code, 1, b'u', 0]);
            w.put_u32(number);
        }
        if !self.signature.is_empty() {
            w.align(8);
            w.bytes.extend([8, 1, b'g', 0, self.signature.len() as u8]);
            w.bytes.extend(self.signature.as_bytes());
            w.bytes.push(0);
        }
        let n = (w.bytes.len() - 16) as u32;
        w.bytes[12..16].copy_from_slice(&if self.big_endian { n.to_be_bytes() } else { n.to_le_bytes() });
        w.align(8);
        w.bytes.extend(&self.body);
        w.bytes
    }

    pub fn arguments(&self) -> Reader<'_> {
        Reader { handles: self.expects, ..Reader::new(&self.body, self.big_endian) }
    }

    /// One of the arguments. None if there is no such one, or far too much in it.
    pub fn argument(&self, number: usize) -> Option<Any> {
        let (mut r, mut rest, mut left) = (self.arguments(), self.signature.as_str(), 50_000);
        for i in 0.. {
            let n = type_length(rest.as_bytes(), 0).ok()?;
            let value = r.any(&rest[..n], &mut left).ok()?;
            if i == number {
                return Some(value);
            }
            rest = &rest[n..];
        }
        None
    }

    /// The arguments that are text, up to the first that isn't there.
    pub fn texts(&self) -> Vec<Option<&str>> {
        let (mut r, mut rest, mut out) = (self.arguments(), self.signature.as_str(), vec![]);
        while let Ok(n) = type_length(rest.as_bytes(), 0) {
            let text = matches!(&rest[..n], "s" | "o").then(|| r.string().ok()).flatten();
            if text.is_none() && r.skip(&rest[..n]).is_err() {
                break;
            }
            out.push(text);
            rest = &rest[n..];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(big_endian: bool) -> Message {
        // Notify's signature, with an empty list of actions and one hint.
        let mut w = Writer { big: big_endian, ..Default::default() };
        w.put_string("app");
        w.put_u32(7);
        w.put_u32(0);
        w.align(8);
        Message {
            big_endian,
            kind: CALL,
            serial: 9,
            path: "/a/b".into(),
            interface: "a.b".into(),
            member: "Do".into(),
            destination: "x.y".into(),
            signature: "sua{sv}".into(),
            body: w.done(),
            ..Default::default()
        }
    }

    #[test]
    fn any_value() {
        let w = Writer::default().u32(5).array('{', |w| {
            w.entry("n", "i")
                .u32(-1i32 as u32)
                .entry("s", "s")
                .string("é")
                .entry("d", "g")
                .signature("s")
                .entry("p", "a(iay)")
                .array('(', |w| w.u32(3).array('y', |w| w.byte(7).byte(8)))
        });
        let m = Message {
            kind: SIGNAL,
            serial: 1,
            path: "/a".into(),
            interface: "a.b".into(),
            member: "C".into(),
            signature: "ua{sv}".into(),
            body: w.done(),
            ..Default::default()
        };
        let m = Message::parse(&m.encode()).unwrap();
        let v = m.argument(1).unwrap();
        assert_eq!((v.get("n").number(), v.get("s").text(), v.get("d")), (Some(-1), "é", &Any::Other));
        assert_eq!(v.get("p").list()[0].list(), [Any::Number(3), Any::Bytes(vec![7, 8])]);
        assert_eq!((m.argument(0), m.argument(2)), (Some(Any::Number(5)), None));
        let mut left = 3;
        let mut r = m.arguments();
        r.u32().unwrap();
        assert!(r.any("a{sv}", &mut left).is_err());
    }

    #[test]
    fn there_and_back() {
        for big in [false, true] {
            let m = sample(big);
            let bytes = m.encode();
            assert_eq!(Message::length(&bytes).unwrap(), Some(bytes.len()));
            assert_eq!(Message::parse(&bytes).unwrap(), m);
            assert_eq!(m.texts(), [Some("app"), None, None]);
        }
        assert!(matches!(Message::length(b"l\x01"), Ok(None)));
        let hints = Message {
            signature: "a{sv}as".into(),
            body: Writer::default().numbers(&[("a", 1), ("bcd", 2)]).strings(["x", "yz"].into_iter()).done(),
            ..sample(false)
        };
        assert_eq!(Message::parse(&hints.encode()).unwrap(), hints);
    }

    #[test]
    fn handles() {
        let with = |expects, index| Message {
            signature: "h".into(),
            body: Writer::default().u32(index).done(),
            expects,
            ..sample(false)
        };
        let m = with(2, 1);
        assert_eq!(Message::parse(&m.encode()).unwrap(), m);
        for (expects, index) in [(0, 0), (2, 2), (17, 0)] {
            assert!(Message::parse(&with(expects, index).encode()).is_err());
        }
    }

    #[test]
    fn signatures() {
        let good = |s: &str| type_length(s.as_bytes(), 0).ok() == Some(s.len());
        assert!(["s", "as", "a{sv}", "(ia(ss))", "aa{oas}", "v"].into_iter().all(good));
        assert!(!["", "a", "()", "(i", "{sv}", "a{vs}", "a{s}", "a{sss}", "z", "ss", ")"].into_iter().any(good));
        assert!(!good(&"a".repeat(200)));
        assert!(!good(&"(".repeat(200)));
    }

    #[test]
    fn names() {
        assert!(
            is_path("/") && is_path("/a/B_1") && !is_path("/a/") && !is_path("a") && !is_path("//") && !is_path("")
        );
        assert!(is_bus_name("a.b-c") && !is_bus_name("a") && !is_bus_name("a.1b") && !is_bus_name("a..b"));
    }

    /// Whatever bytes come, parsing must end without a panic, and anything it
    /// accepts must survive being passed on.
    #[test]
    fn noise() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut random = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let mut accepted = 0;
        for i in 0..200_000 {
            let mut bytes = sample(i % 2 == 0).encode();
            for _ in 0..1 + random(3) {
                let at = random(bytes.len());
                bytes[at] = [random(256), random(8), b"asv(){}/."[random(9)] as usize][random(3)] as u8;
            }
            if let Ok(m) = Message::parse(&bytes) {
                accepted += 1;
                m.texts();
                assert_eq!(Message::parse(&m.encode()).unwrap(), m);
            }
        }
        assert!(accepted > 1000);
    }
}
