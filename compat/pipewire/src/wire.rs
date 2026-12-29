// SPDX-License-Identifier: MIT
//! The connection to PipeWire: messages about objects, which have a number on each connection.
use crate::pod::{Pod, Writer};
use bwos::unix::Watch;
use bwos::Wait;
use std::collections::BTreeSet;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// These are there from the beginning.
pub const CORE: u32 = 0;
const SELF: u32 = 1;
pub const REGISTRY: u32 = 2;

const HELLO: u8 = 1;
const PONG: u8 = 3;
const GET_REGISTRY: u8 = 5;
const UPDATE_PROPERTIES: u8 = 2;
pub const BIND: u8 = 1;

const PING: u8 = 2;
const ERROR: u8 = 3;
const REMOVE_ID: u8 = 4;

const HEADER: usize = 16;

pub struct Event {
    pub object: u32,
    pub what: u8,
    pub body: Pod,
}

pub struct Wire {
    stream: Watch<UnixStream>,
    input: Vec<u8>,
    output: Vec<u8>,
    sequence: u32,
    /// The numbers of our objects. PipeWire says when we can use one again.
    objects: BTreeSet<u32>,
}

bw_abi::keep!(struct Wire { stream, input, output, sequence, objects });

fn left() -> Error {
    Error::new(ErrorKind::BrokenPipe, "PipeWire has left")
}

impl Wire {
    /// Where PipeWire would be. In a session in a window, that is the one of the desktop around it.
    fn path() -> Option<PathBuf> {
        let folder = ["PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR"].iter().find_map(std::env::var_os)?;
        Some(PathBuf::from(folder).join("pipewire-0"))
    }

    pub fn connect() -> Result<Wire> {
        let stream = UnixStream::connect(Wire::path().ok_or(ErrorKind::NotFound)?)?;
        stream.set_nonblocking(true)?;
        let objects = BTreeSet::from([CORE, SELF, REGISTRY]);
        let mut w = Wire { stream: Watch(stream), input: vec![], output: vec![], sequence: 0, objects };
        let new = Writer::default;
        w.send(CORE, HELLO, new().number(3));
        // It is for managing others, not for sound of its own.
        let about = [("application.name", "BlackWind"), ("media.category", "Manager")];
        w.send(SELF, UPDATE_PROPERTIES, new().dict(&about));
        w.send(CORE, GET_REGISTRY, new().number(3).number(REGISTRY));
        Ok(w)
    }

    pub fn wait(&self) -> Wait<'_> {
        Wait { source: &self.stream, readable: true, writable: !self.output.is_empty() }
    }

    /// The number for a new object. PipeWire only takes the lowest that is free.
    pub fn new_object(&mut self) -> u32 {
        let id = (0..).find(|n| !self.objects.contains(n)).expect("there are more numbers than objects");
        self.objects.insert(id);
        id
    }

    pub fn send(&mut self, object: u32, what: u8, body: Writer) {
        let body = body.done();
        let kind = u32::from(what) << 24 | body.len() as u32;
        // The last is how many file descriptors there are.
        for n in [object, kind, self.sequence, 0] {
            self.output.extend(n.to_ne_bytes());
        }
        self.output.extend(body);
        self.sequence = (self.sequence + 1) & 0x3fff_ffff;
    }

    pub fn flush(&mut self) -> Result<()> {
        while !self.output.is_empty() {
            match (&self.stream.0).write(&self.output) {
                Ok(n) => drop(self.output.drain(..n)),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return Err(left()),
            }
        }
        Ok(())
    }

    /// Take in what has come. File descriptors would go lost, but we ask for nothing that has some.
    pub fn receive(&mut self) -> Result<Vec<Event>> {
        let mut part = [0; 65536];
        match (&self.stream.0).read(&mut part) {
            Ok(0) => return Err(left()),
            Ok(n) => self.input.extend(&part[..n]),
            Err(e) if [ErrorKind::WouldBlock, ErrorKind::Interrupted].contains(&e.kind()) => {}
            Err(_) => return Err(left()),
        }
        let mut events = vec![];
        let mut rest = &self.input[..];
        while let Some((header, r)) = rest.split_first_chunk::<HEADER>() {
            let word = |i: usize| u32::from_ne_bytes(std::array::from_fn(|b| header[i * 4 + b]));
            let Some((body, r)) = r.split_at_checked(word(1) as usize & 0xff_ffff) else { break };
            events.push(Event {
                object: word(0),
                what: (word(1) >> 24) as u8,
                body: Pod::read(body).unwrap_or(Pod::Other),
            });
            rest = r;
        }
        self.input = rest.to_vec();
        for e in events.iter().filter(|e| e.object == CORE) {
            let number = |i| e.body.at(i).id().unwrap_or(0);
            match e.what {
                PING => self.send(CORE, PONG, Writer::default().number(number(0)).number(number(1))),
                REMOVE_ID => drop(self.objects.remove(&number(0))),
                // Something was gone before our message about it came.
                ERROR if e.body.at(2).number() == Some(-2) => {}
                ERROR => eprintln!("pipewire: {}", e.body.at(3).text().unwrap_or("it refuses something")),
                _ => {}
            }
        }
        Ok(events)
    }
}
