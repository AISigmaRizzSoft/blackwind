// SPDX-License-Identifier: MIT
//! The systemb bus: values, messages, and the client side.
//!
//! Every program has one channel to systemb, which routes calls by program name.
//! systemb fills in who sent a message and what the session file granted them,
//! so a receiver can trust [`Call::from`] and [`Call::granted`].
mod value;
pub use value::{map, Value};

use bwos::{wait, Channel, Handle, Received, Source, Wait};
use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Result};

/// The broker's own name on the bus.
pub const SYSTEMB: &str = "systemb";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Call,
    Reply,
    Error,
}

/// What travels between a program and systemb.
#[derive(Clone, PartialEq, Debug)]
pub struct Message {
    pub kind: Kind,
    /// Chosen by the caller; a reply repeats it.
    pub serial: u32,
    /// Destination on the way to systemb, sender on the way from it.
    pub peer: String,
    /// Method name. Empty in replies.
    pub member: String,
    /// What the sender may do. Set by systemb; ignored when sent to it.
    pub grants: Vec<String>,
    /// Arguments, result, or error text.
    pub body: Value,
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        Value::List(vec![
            Value::Int(self.kind as i64),
            Value::Int(self.serial as i64),
            self.peer.as_str().into(),
            self.member.as_str().into(),
            Value::List(self.grants.iter().map(|g| g.as_str().into()).collect()),
            self.body.clone(),
        ])
        .encode()
    }

    pub fn decode(bytes: &[u8]) -> Option<Message> {
        let Value::List(fields) = Value::decode(bytes)? else { return None };
        let [Value::Int(kind), Value::Int(serial), Value::Str(peer), Value::Str(member), Value::List(grants), body]: [Value; 6] =
            fields.try_into().ok()?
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
}

/// Turn the error that means "the session is over" into success. For the end of
/// `main`, since that is the normal way for a program to finish.
pub fn until_session_ends(result: Result<()>) -> Result<()> {
    match result {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        r => r,
    }
}

/// A request from another program. Answer it with [`Bus::reply`].
pub struct Call {
    pub from: String,
    pub member: String,
    pub body: Value,
    pub handles: Vec<Handle>,
    grants: Vec<String>,
    serial: u32,
}

impl Call {
    pub fn granted(&self, grant: &str) -> bool {
        self.grants.iter().any(|g| g == grant)
    }
}

/// A program's connection to the bus. Programs must exit when it closes: that
/// is how a session ends.
pub struct Bus {
    channel: Channel,
    serial: u32,
    calls: VecDeque<Call>,
}

impl Bus {
    /// Connect to the systemb that started this program.
    pub fn connect() -> Result<Bus> {
        Ok(Bus::new(Channel::inherited()?))
    }

    pub fn new(channel: Channel) -> Bus {
        Bus { channel, serial: 0, calls: VecDeque::new() }
    }

    /// What to wait on before calling [`Bus::next_call`] again.
    pub fn source(&self) -> &dyn Source {
        &self.channel
    }

    /// Tell systemb this program is up, so programs waiting for it can start.
    pub fn ready(&mut self) -> Result<()> {
        self.call(SYSTEMB, "ready", map([]), &[]).map(|_| ())
    }

    /// Call another program and wait for its answer. A refusal is an error of
    /// kind `Other` holding the other side's text.
    pub fn call(&mut self, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<(Value, Vec<Handle>)> {
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        self.send(Kind::Call, serial, to, member, body, handles)?;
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
    pub fn next_call(&mut self) -> Result<Option<Call>> {
        while self.calls.is_empty() {
            match self.receive()? {
                Some((m, handles)) if m.kind == Kind::Call => self.queue(m, handles),
                Some(_) => {}
                None => return Ok(None),
            }
        }
        Ok(self.calls.pop_front())
    }

    pub fn reply(&self, call: &Call, result: std::result::Result<(Value, Vec<Handle>), String>) -> Result<()> {
        match result {
            Ok((body, handles)) => {
                let handles: Vec<&Handle> = handles.iter().collect();
                match self.send(Kind::Reply, call.serial, &call.from, "", body, &handles) {
                    Err(e) if e.kind() == ErrorKind::InvalidInput => self.reply(call, Err("answer too large".into())),
                    r => r,
                }
            }
            Err(text) => self.send(Kind::Error, call.serial, &call.from, "", text.as_str().into(), &[]),
        }
    }

    fn send(&self, kind: Kind, serial: u32, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<()> {
        let m = Message { kind, serial, peer: to.into(), member: member.into(), grants: vec![], body };
        self.channel.send(&m.encode(), handles)
    }

    fn receive(&mut self) -> Result<Option<(Message, Vec<Handle>)>> {
        match self.channel.recv()? {
            Received::Message(bytes, handles) => {
                let m = Message::decode(&bytes).ok_or(Error::new(ErrorKind::InvalidData, "bad bus message"))?;
                Ok(Some((m, handles)))
            }
            Received::Empty => Ok(None),
            Received::Closed => Err(Error::new(ErrorKind::BrokenPipe, "session ended")),
        }
    }

    fn queue(&mut self, m: Message, handles: Vec<Handle>) {
        let Message { serial, peer, member, grants, body, .. } = m;
        self.calls.push_back(Call { from: peer, member, body, handles, grants, serial });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let bytes = m.encode();
        assert_eq!(Message::decode(&bytes), Some(m));
        for i in 0..bytes.len() {
            assert_eq!(Message::decode(&bytes[..i]), None);
            for v in [0, 1, 0x7f, 0xff] {
                let mut b = bytes.clone();
                b[i] = v;
                let _ = Message::decode(&b); // must not panic
            }
        }
    }
}
