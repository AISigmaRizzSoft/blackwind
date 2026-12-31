// SPDX-License-Identifier: MIT
//! `libbwbus.so`: connections to systemb, and what messages look like on the way.
mod value;

use bw_abi::Outcome;
use bwos::{pipe, wait, Channel, Handle, Pipe, Received, Wait};
use interface::abi::{unflatten, Answer, Functions, Node, Packet};
use interface::{Kind, Message, Value};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Result};
use std::mem::ManuallyDrop;

bw_abi::export!(
    Functions,
    Functions {
        connect,
        adopt,
        close,
        source,
        call,
        post,
        next_call,
        reply,
        encode: pack,
        decode: unpack,
        keep,
        resume
    }
);

fn encode(m: &Message) -> Vec<u8> {
    let fields = Value::List(vec![
        Value::Int(m.kind as i64),
        Value::Int(m.serial as i64),
        m.peer.as_str().into(),
        m.member.as_str().into(),
        Value::List(m.grants.iter().map(|g| g.as_str().into()).collect()),
        m.body.clone(),
    ]);
    value::encode(&fields)
}

fn decode(bytes: &[u8]) -> Option<Message> {
    let Value::List(fields) = value::decode(bytes)? else { return None };
    let [Value::Int(kind), Value::Int(serial), Value::Str(peer), Value::Str(member), Value::List(grants), body]: [Value;
        6] = fields.try_into().ok()?
    else {
        return None;
    };
    Some(Message {
        kind: match kind {
            0 => Kind::Call,
            1 => Kind::Reply,
            2 => Kind::Error,
            _ => return None,
        },
        serial: serial.try_into().ok()?,
        peer,
        member,
        grants: grants
            .into_iter()
            .map(|g| if let Value::Str(s) = g { Some(s) } else { None })
            .collect::<Option<_>>()?,
        body,
    })
}

struct Bus {
    channel: Channel,
    serial: u32,
    calls: VecDeque<(Message, Vec<Handle>)>,
    /// Always has something to read. To wait for while there are calls that came during one of ours: they aren't in the
    /// channel any more, and whoever waits has to get to them.
    ready: Option<(Pipe, Pipe)>,
}

impl Bus {
    /// Send a call. Its answer is dropped unless someone waits for this number.
    fn post(&mut self, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<u32> {
        self.serial = self.serial.wrapping_add(1);
        self.send(Kind::Call, self.serial, to, member, body, handles)?;
        Ok(self.serial)
    }

    /// Call another program and wait for its answer. A refusal is an error of
    /// kind `Other` holding the other side's text.
    fn call(&mut self, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<(Value, Vec<Handle>)> {
        let serial = self.post(to, member, body, handles)?;
        loop {
            let Some((m, handles)) = self.receive()? else {
                wait(&[Wait::read(&self.channel)], None)?;
                continue;
            };
            match m.kind {
                Kind::Call => self.queue(m, handles),
                _ if m.serial != serial => {}
                Kind::Reply => return Ok((m.body, handles)),
                Kind::Error => return Err(Error::other(m.body.str().unwrap_or("unspecified error").to_string())),
            }
        }
    }

    /// The next waiting call, if any. Call until it returns None before
    /// waiting on [`Bus::source`].
    fn next_call(&mut self) -> Result<Option<(Message, Vec<Handle>)>> {
        while self.calls.is_empty() {
            match self.receive()? {
                Some((m, handles)) if m.kind == Kind::Call => self.queue(m, handles),
                Some(_) => {}
                None => return Ok(None),
            }
        }
        Ok(self.calls.pop_front())
    }

    fn reply(&self, m: Message, handles: &[&Handle]) -> Result<()> {
        match self.send(m.kind, m.serial, &m.peer, "", m.body, handles) {
            Err(e) if e.kind() == ErrorKind::InvalidInput && m.kind == Kind::Reply => {
                self.send(Kind::Error, m.serial, &m.peer, "", "answer too large".into(), &[])
            }
            r => r,
        }
    }

    fn send(&self, kind: Kind, serial: u32, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<()> {
        let m = Message { kind, serial, peer: to.into(), member: member.into(), grants: vec![], body };
        self.channel.send(&encode(&m), handles)
    }

    fn receive(&mut self) -> Result<Option<(Message, Vec<Handle>)>> {
        match self.channel.recv()? {
            Received::Message(bytes, handles) => {
                let m = decode(&bytes).ok_or(Error::new(ErrorKind::InvalidData, "bad bus message"))?;
                Ok(Some((m, handles)))
            }
            Received::Empty => Ok(None),
            Received::Closed => Err(Error::new(ErrorKind::BrokenPipe, "session ended")),
        }
    }

    fn source(&mut self) -> i64 {
        if !self.calls.is_empty() && self.ready.is_none() {
            self.ready = pipe().and_then(|(from, to)| to.write(&[1]).map(|_| (from, to))).ok();
        }
        let ready = self.ready.as_ref().filter(|_| !self.calls.is_empty());
        ready.map_or_else(|| bwos::number_of(&self.channel), |(from, _)| bwos::number_of(from))
    }

    fn queue(&mut self, m: Message, handles: Vec<Handle>) {
        self.calls.push_back((m, handles));
    }
}

fn boxed(channel: Channel, serial: u32) -> *mut () {
    Box::into_raw(Box::new(Bus { channel, serial, calls: VecDeque::new(), ready: None })).cast()
}

/// # Safety
/// The interface crate only passes on what `boxed` made, until it closes that.
unsafe fn bus<'a>(raw: *mut ()) -> &'a mut Bus {
    unsafe { &mut *raw.cast() }
}

fn answer(r: Result<Answer>) -> Outcome<Answer> {
    r.into()
}

fn damaged() -> Error {
    Error::new(ErrorKind::InvalidInput, "bad bus message")
}

/// Handles of the caller, who keeps them.
fn borrow(numbers: &[i64]) -> Vec<ManuallyDrop<Handle>> {
    // SAFETY: the caller keeps them open for as long as it waits for us.
    numbers.iter().map(|n| unsafe { Handle::borrowed(*n) }).collect()
}

extern "C" fn connect() -> Outcome<*mut ()> {
    Channel::inherited().map(|c| boxed(c, 0)).into()
}

extern "C" fn adopt(channel: i64) -> *mut () {
    // SAFETY: the interface crate gives it away.
    boxed(Channel::from_handle(unsafe { Handle::from_number(channel) }), 0)
}

extern "C" fn keep(raw: *mut ()) -> SVec<i64> {
    let bus = unsafe { bus(raw) };
    [bwos::number_of(&bus.channel), bus.serial.into()].as_slice().into()
}

extern "C" fn resume(numbers: SVec<i64>) -> *mut () {
    // SAFETY: as above.
    boxed(Channel::from_handle(unsafe { Handle::from_number(numbers[0]) }), numbers[1] as u32)
}

extern "C" fn close(raw: *mut ()) {
    // SAFETY: as for `bus`, and it isn't used again.
    drop(unsafe { Box::<Bus>::from_raw(raw.cast()) })
}

extern "C" fn source(raw: *mut ()) -> i64 {
    unsafe { bus(raw) }.source()
}

extern "C" fn call(
    raw: *mut (),
    to: SString,
    member: SString,
    body: SVec<Node>,
    handles: SVec<i64>,
) -> Outcome<Answer> {
    let handles = borrow(&handles);
    let handles: Vec<&Handle> = handles.iter().map(|h| &**h).collect();
    answer(unflatten(&body).ok_or_else(damaged).and_then(|body| {
        let (body, handles) = unsafe { bus(raw) }.call(&to, &member, body, &handles)?;
        let (peer, member) = (String::new(), String::new());
        Ok(Answer::new(Message { kind: Kind::Reply, serial: 0, peer, member, grants: vec![], body }, handles))
    }))
}

extern "C" fn post(raw: *mut (), to: SString, member: SString, body: SVec<Node>) -> Outcome<Answer> {
    let sent = unflatten(&body).ok_or_else(damaged).and_then(|b| unsafe { bus(raw) }.post(&to, &member, b, &[]));
    answer(sent.map(|_| Answer::nothing()))
}

extern "C" fn next_call(raw: *mut ()) -> Outcome<Answer> {
    answer(unsafe { bus(raw) }.next_call().map(|c| c.map_or_else(Answer::nothing, |(m, h)| Answer::new(m, h))))
}

extern "C" fn reply(raw: *mut (), packet: Packet, handles: SVec<i64>) -> Outcome<Answer> {
    let handles = borrow(&handles);
    let handles: Vec<&Handle> = handles.iter().map(|h| &**h).collect();
    let sent = packet.message().ok_or_else(damaged).and_then(|m| unsafe { bus(raw) }.reply(m, &handles));
    answer(sent.map(|_| Answer::nothing()))
}

extern "C" fn pack(packet: Packet) -> SVec<u8> {
    packet.message().map(|m| encode(&m)).unwrap_or_default().as_slice().into()
}

extern "C" fn unpack(bytes: SVec<u8>) -> Outcome<Packet> {
    let m = decode(&bytes).ok_or_else(damaged);
    m.map(|m| Packet::new(m.kind, m.serial, &m.peer, &m.member, &m.grants, &m.body)).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use interface::map;

    #[test]
    fn a_call_during_ours_is_not_forgotten() {
        let (ours, theirs) = Channel::pair().unwrap();
        let send = |kind, serial| {
            let m = Message { kind, serial, peer: "a".into(), member: "b".into(), grants: vec![], body: map([]) };
            theirs.send(&encode(&m), &[]).unwrap();
        };
        let mut bus = Bus { channel: ours, serial: 0, calls: VecDeque::new(), ready: None };
        let is_ready = |bus: &mut Bus| {
            let source = bwos::Elsewhere::new(bus.source());
            wait(&[Wait::read(&source)], Some(std::time::Duration::ZERO)).unwrap()[0]
        };
        send(Kind::Call, 7);
        send(Kind::Reply, 1);
        bus.call("a", "c", map([]), &[]).unwrap();
        assert!(is_ready(&mut bus));
        assert_eq!(bus.next_call().unwrap().unwrap().0.serial, 7);
        assert!(!is_ready(&mut bus));
        send(Kind::Call, 8);
        assert!(is_ready(&mut bus));
    }

    #[test]
    fn message_round_trip_and_damage() {
        let m = Message {
            kind: Kind::Reply,
            serial: 9,
            peer: "shell".into(),
            member: "open".into(),
            grants: vec!["layer".into()],
            body: map([("ok", true.into())]),
        };
        let bytes = encode(&m);
        assert_eq!(decode(&bytes), Some(m));
        for i in 0..bytes.len() {
            assert_eq!(decode(&bytes[..i]), None);
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = bytes.clone();
                b[i] = v;
                let _ = decode(&b); // must not panic
            }
        }
    }
}
