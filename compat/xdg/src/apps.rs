// SPDX-License-Identifier: MIT
//! The connection to apps, through `bw-dbus`.
//!
//! That one gives us the names of our services, and keeps them for us if we have to start again.
use bwbus::{map, Bus, Value};
use bwos::unix::Watch;
use bwos::{wait, Handle, Wait};
use dbus_messages::{Any, Message, Writer, CALL, DRIVER, DRIVER_PATH, ERROR, NO_REPLY, REPLY, SIGNAL};
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Its name on systemb's bus.
const DBUS: &str = "dbus";
const RETRY: Duration = Duration::from_millis(200);

/// Apps are known by the numbers in their names, such as 5 for `:1.5`.
pub struct Apps {
    stream: Watch<UnixStream>,
    input: Vec<u8>,
    output: Vec<u8>,
    serial: u32,
    /// Who has which name. Everyone has at least the one with the number.
    names: BTreeMap<String, u32>,
    /// Calls to our services, with who made them.
    pub calls: Vec<(u32, Message)>,
    /// What came back for our own calls, by their numbers.
    pub answers: Vec<(u32, Message)>,
    /// Signals with an interface that we listen to, and who sent them.
    pub heard: Vec<(u32, Message)>,
}

bw_abi::keep!(struct Apps { stream, input, output, serial, names, calls, answers, heard });

fn number(name: &str) -> Option<u32> {
    name.strip_prefix(":1.")?.parse().ok()
}

fn left() -> Error {
    Error::new(ErrorKind::ConnectionReset, "bw-dbus has left")
}

impl Apps {
    /// Provide services with these names, and hear signals with these interfaces. This waits until it's possible: the
    /// version of `bw-dbus` before this one had such services of its own, and says nothing about a connection.
    pub fn connect(bus: &mut Bus, services: &[&str], listen: &[&str]) -> Result<Apps> {
        let stream = loop {
            let (ours, theirs) = UnixStream::pair()?;
            let names = Value::List(services.iter().map(|s| (*s).into()).collect());
            let theirs = Handle::from(OwnedFd::from(theirs));
            match bus.call(DBUS, "connect", map([("names", names)]), &[&theirs]) {
                Ok((v, _)) if v.get("connected").is_some() => break ours,
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Other => {}
                Err(e) => return Err(e),
            }
            std::thread::sleep(RETRY);
        };
        Apps::over(stream, listen)
    }

    fn over(stream: UnixStream, listen: &[&str]) -> Result<Apps> {
        stream.set_nonblocking(true)?;
        let mut a = Apps {
            stream: Watch(stream),
            input: vec![],
            output: vec![],
            serial: 0,
            names: BTreeMap::new(),
            calls: vec![],
            answers: vec![],
            heard: vec![],
        };
        // What changes from now on, and then what there is.
        let changes = format!("type='signal',sender='{DRIVER}',member='NameOwnerChanged'");
        a.ask("AddMatch", &changes)?;
        for interface in listen {
            a.ask("AddMatch", &format!("type='signal',interface='{interface}'"))?;
        }
        let all = a.ask("ListNames", "")?;
        let all = all.argument(0).unwrap_or(Any::Other);
        for name in all.list().iter().map(Any::text) {
            let owner = match number(name) {
                Some(n) => Some(n),
                // It may be gone already.
                None => number(&a.ask("GetNameOwner", name)?.text(0)),
            };
            a.names.extend(owner.map(|n| (name.to_string(), n)));
        }
        Ok(a)
    }

    /// Ask the bus itself something, and wait for the answer. It always answers at once.
    fn ask(&mut self, member: &str, name: &str) -> Result<Message> {
        let (signature, body) = match name {
            "" => ("", vec![]),
            _ => ("s", Writer::default().string(name).done()),
        };
        self.request(member, signature, body)
    }

    fn request(&mut self, member: &str, signature: &str, body: Vec<u8>) -> Result<Message> {
        let m = Message {
            kind: CALL,
            path: DRIVER_PATH.into(),
            interface: DRIVER.into(),
            member: member.into(),
            destination: DRIVER.into(),
            signature: signature.into(),
            body,
            ..Default::default()
        };
        let serial = self.send(m);
        loop {
            self.flush()?;
            if let Some(at) = self.answers.iter().position(|(n, _)| *n == serial) {
                return Ok(self.answers.remove(at).1);
            }
            wait(&[self.wait()], None)?;
            self.receive()?;
        }
    }

    /// Get those of these names that we don't have yet.
    pub fn add_names(&mut self, services: &[&str]) -> Result<()> {
        let missing: Vec<&str> = services.iter().copied().filter(|s| !self.names.contains_key(*s)).collect();
        for name in missing {
            // Take it if its owner lets us, and don't wait for it otherwise.
            self.request("RequestName", "su", Writer::default().string(name).u32(2 | 4).done())?;
        }
        Ok(())
    }

    /// What to wait for before calling [`Apps::receive`].
    pub fn wait(&self) -> Wait<'_> {
        Wait { source: &self.stream, readable: true, writable: !self.output.is_empty() }
    }

    /// Take in what has come.
    pub fn receive(&mut self) -> Result<()> {
        let mut part = [0; 65536];
        match (&self.stream.0).read(&mut part) {
            Ok(0) => return Err(left()),
            Ok(n) => self.input.extend(&part[..n]),
            Err(e) if [ErrorKind::WouldBlock, ErrorKind::Interrupted].contains(&e.kind()) => {}
            Err(e) => return Err(e),
        }
        while let Some(m) = Message::next(&mut self.input).map_err(|_| Error::other("bw-dbus sent nonsense"))? {
            self.sort(m);
        }
        Ok(())
    }

    fn sort(&mut self, m: Message) {
        let from = number(&m.sender).unwrap_or(0);
        match m.kind {
            CALL => self.calls.push((from, m)),
            REPLY | ERROR => self.answers.push((m.reply_to, m)),
            SIGNAL if m.sender == DRIVER => {
                if m.member == "NameOwnerChanged" {
                    let name = m.text(0);
                    match number(&m.text(2)) {
                        Some(owner) => drop(self.names.insert(name, owner)),
                        None => drop(self.names.remove(&name)),
                    }
                }
            }
            SIGNAL => self.heard.push((from, m)),
            _ => {}
        }
    }

    /// Send as much as `bw-dbus` takes now.
    pub fn flush(&mut self) -> Result<()> {
        while !self.output.is_empty() {
            match (&self.stream.0).write(&self.output) {
                Ok(n) => drop(self.output.drain(..n)),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::BrokenPipe => return Err(left()),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    // Who is there.

    /// Who has this name, or is called that.
    pub fn find(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }

    pub fn is_here(&self, app: u32) -> bool {
        self.names.contains_key(&format!(":1.{app}"))
    }

    /// The process of an app, or 0.
    pub fn process(&mut self, app: u32) -> Result<u32> {
        let answer = self.ask("GetConnectionUnixProcessID", &format!(":1.{app}"))?;
        Ok(answer.argument(0).and_then(|n| n.number()).unwrap_or(0) as u32)
    }

    // Sending.

    fn send(&mut self, m: Message) -> u32 {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        self.output.extend(Message { serial: self.serial, ..m }.encode());
        self.serial
    }

    /// Call an app. The answer comes to `answers` with the number that this
    /// returns, sooner or later: apps can take as long as they want.
    pub fn call(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>) -> u32 {
        self.tell(to, path, method, signature, body, 0)
    }

    /// Call an app that doesn't have to answer.
    pub fn post(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>) {
        self.tell(to, path, method, signature, body, NO_REPLY);
    }

    /// The same for a service with this name, which starts if it isn't there.
    pub fn call_service(
        &mut self,
        name: &str,
        path: &str,
        method: (&str, &str),
        signature: &str,
        body: Vec<u8>,
    ) -> u32 {
        self.send(Message {
            kind: CALL,
            path: path.into(),
            interface: method.0.into(),
            member: method.1.into(),
            destination: name.into(),
            signature: signature.into(),
            body,
            ..Default::default()
        })
    }

    fn tell(&mut self, to: u32, path: &str, method: (&str, &str), signature: &str, body: Vec<u8>, flags: u8) -> u32 {
        self.send(Message {
            kind: CALL,
            flags,
            path: path.into(),
            interface: method.0.into(),
            member: method.1.into(),
            destination: format!(":1.{to}"),
            signature: signature.into(),
            body,
            ..Default::default()
        })
    }

    pub fn answer(&mut self, to: u32, call: &Message, signature: &str, body: Vec<u8>) {
        self.respond(to, call, Message { kind: REPLY, signature: signature.into(), body, ..Default::default() });
    }

    pub fn fail(&mut self, to: u32, call: &Message, text: &str) {
        self.refuse(to, call, "Failed", text);
    }

    pub fn unknown_method(&mut self, to: u32, call: &Message) {
        let text = format!("There is no method {} in {} at {}", call.member, call.interface, call.path);
        self.refuse(to, call, "UnknownMethod", &text);
    }

    fn refuse(&mut self, to: u32, call: &Message, error: &str, text: &str) {
        let (error, body) = (format!("{DRIVER}.Error.{error}"), Writer::default().string(text).done());
        self.respond(to, call, Message { kind: ERROR, error, signature: "s".into(), body, ..Default::default() });
    }

    fn respond(&mut self, to: u32, call: &Message, m: Message) {
        if call.flags & NO_REPLY == 0 {
            self.send(Message { reply_to: call.serial, destination: format!(":1.{to}"), flags: NO_REPLY, ..m });
        }
    }

    /// A signal from one of our services.
    pub fn emit(&mut self, path: &str, interface: &str, member: &str, signature: &str, body: Vec<u8>) {
        self.signal(String::new(), path, (interface, member), signature, body);
    }

    /// A signal that is only for this app.
    pub fn emit_to(&mut self, to: u32, path: &str, signal: (&str, &str), signature: &str, body: Vec<u8>) {
        self.signal(format!(":1.{to}"), path, signal, signature, body);
    }

    fn signal(&mut self, destination: String, path: &str, signal: (&str, &str), signature: &str, body: Vec<u8>) {
        self.send(Message {
            kind: SIGNAL,
            flags: NO_REPLY,
            path: path.into(),
            interface: signal.0.into(),
            member: signal.1.into(),
            destination,
            signature: signature.into(),
            body,
            ..Default::default()
        });
    }
}
