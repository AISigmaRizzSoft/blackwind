// SPDX-License-Identifier: MIT
//! The systemb bus: values, messages, and the client side.
//!
//! Every program has one channel to systemb, which routes calls by program name.
//! systemb fills in who sent a message and what the session file granted them,
//! so a receiver can trust [`Call::from`] and [`Call::granted`].
//!
//! This crate is only the interface. What it calls is in `libbwbus.so`, from the folder `shared`.
pub mod abi;
mod permits;
pub mod shortcuts;
mod value;
pub use permits::{May, Permits};
pub use value::{map, Value};

use bw_abi::{In, Keep, Out, State};
use bwos::{Channel, Elsewhere, Handle, Source};
use std::io::{ErrorKind, Result};

/// The call by which systemb asks a program to become the version at the path `program`.
pub const HAND_OVER: &str = "hand-over";
/// In the answer to that. Some programs answer anything.
pub const TOOK_OVER: &str = "took-over";

/// Or this, with the reason: it goes on as it is, and starting it again would do harm.
pub const STAYS: &str = "stays";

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
        let m = self.clone();
        (abi::functions().encode)(abi::Packet::new(m.kind, m.serial, &m.peer, &m.member, &m.grants, &m.body)).to_vec()
    }

    /// Safe on hostile input: never panics, and allocates no more than a small multiple of the input.
    pub fn decode(bytes: &[u8]) -> Option<Message> {
        (abi::functions().decode)(bytes.into()).result().ok()?.message()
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
    pub(crate) grants: Vec<String>,
    pub(crate) serial: u32,
}

impl Call {
    pub fn granted(&self, grant: &str) -> bool {
        self.grants.iter().any(|g| g == grant)
    }
}

/// A program's connection to the bus. Programs must exit when it closes: that
/// is how a session ends.
pub struct Bus {
    /// In the shared library
    raw: *mut (),
    source: Elsewhere,
}

// SAFETY: only one thread at a time can have it, and nothing in it is tied to one.
unsafe impl Send for Bus {}

impl Drop for Bus {
    fn drop(&mut self) {
        (abi::functions().close)(self.raw)
    }
}

fn numbers<'a>(handles: impl IntoIterator<Item = &'a Handle>) -> stabby::vec::Vec<i64> {
    handles.into_iter().map(Handle::number).collect()
}

impl Bus {
    /// Connect to the systemb that started this program.
    pub fn connect() -> Result<Bus> {
        let raw = (abi::functions().connect)().result()?;
        Ok(Bus::from_raw(raw))
    }

    pub fn new(channel: Channel) -> Bus {
        Bus::from_raw((abi::functions().adopt)(channel.into_handle().into_number()))
    }

    fn from_raw(raw: *mut ()) -> Bus {
        Bus { raw, source: Elsewhere::new((abi::functions().source)(raw)) }
    }

    /// Go on as the version of this program that is installed at the path in this call, which is the one for that. The
    /// new version gets the state, with this in it, and the call, which it answers with [`Bus::took_over`].
    ///
    /// No other call may be waiting, so this comes after [`Bus::next_call`] had none. It only returns if it isn't
    /// possible, and has told whoever asked.
    pub fn hand_over(&self, call: &Call, state: &impl Keep) -> Result<()> {
        let program = call.body.get("program").and_then(Value::str).unwrap_or_default();
        let why = bw_abi::hand_over(program.as_ref(), state);
        self.reply(call, Ok((map([(STAYS, why.to_string().as_str().into())]), vec![])))
    }

    /// The new version runs.
    pub fn took_over(&self, call: &Call) -> Result<()> {
        self.reply(call, Ok((map([(TOOK_OVER, true.into())]), vec![])))
    }

    /// What to wait on before calling [`Bus::next_call`] again.
    pub fn source(&self) -> &dyn Source {
        &self.source
    }

    /// Tell systemb this program is up, so programs waiting for it can start.
    pub fn ready(&mut self) -> Result<()> {
        self.call(SYSTEMB, "ready", map([]), &[]).map(|_| ())
    }

    /// Call another program and wait for its answer. A refusal is an error of
    /// kind `Other` holding the other side's text.
    pub fn call(&mut self, to: &str, member: &str, body: Value, handles: &[&Handle]) -> Result<(Value, Vec<Handle>)> {
        let handles = numbers(handles.iter().copied());
        let a = (abi::functions().call)(self.raw, to.into(), member.into(), abi::flatten(&body), handles).result()?;
        let handles = a.handles();
        Ok((a.packet.message().ok_or_else(abi::damaged)?.body, handles))
    }

    /// Call another program without waiting. Whether that worked, or what it answered, remains unknown. For telling
    /// something to a program that may be busy, or that may be calling us right now.
    pub fn post(&mut self, to: &str, member: &str, body: Value) -> Result<()> {
        (abi::functions().post)(self.raw, to.into(), member.into(), abi::flatten(&body)).result().map(|_| ())
    }

    /// The next waiting call, if any. Call until it returns None before
    /// waiting on [`Bus::source`].
    pub fn next_call(&mut self) -> Result<Option<Call>> {
        let a = (abi::functions().next_call)(self.raw).result()?;
        if a.nothing {
            return Ok(None);
        }
        a.call().map(Some)
    }

    pub fn reply(&self, call: &Call, result: std::result::Result<(Value, Vec<Handle>), String>) -> Result<()> {
        // Handles are closed at the end of this, after they were sent.
        let (kind, body, handles) = match result {
            Ok((body, handles)) => (Kind::Reply, body, handles),
            Err(text) => (Kind::Error, text.as_str().into(), vec![]),
        };
        let packet = abi::Packet::new(kind, call.serial, &call.from, "", &[], &body);
        (abi::functions().reply)(self.raw, packet, numbers(&handles)).result().map(|_| ())
    }
}

/// No call may be waiting.
impl Keep for Bus {
    fn write(&self, out: &mut Out) -> State {
        let n = (abi::functions().keep)(self.raw);
        State::List(vec![out.handle(n[0]), State::Number(n[1])])
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let [channel, serial] = state.list()? else { return Err("not a bus".into()) };
        let numbers = [from.handle(channel)?.into_number(), serial.number()?];
        Ok(Bus::from_raw((abi::functions().resume)(numbers.as_slice().into())))
    }
}

/// Enough to answer it.
impl Keep for Call {
    fn write(&self, out: &mut Out) -> State {
        (self.from.clone(), self.member.clone(), self.serial).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let (from, member, serial) = Keep::read(state, from)?;
        Ok(Call { from, member, serial, body: map([]), handles: vec![], grants: vec![] })
    }
}
