// SPDX-License-Identifier: MIT
//! Shared memory protocol between the compositor and interface layers.
//!
//! Each layer gets its own two memories and a channel:
//!
//! - **records**, written by the layer: one record per window, holding the
//!   state the layer wants. The compositor only reads it.
//! - **events**, written by the compositor and read-only for the layer: a ring
//!   of input and notifications.
//! - the **channel** wakes the other side, and carries pixel buffer handles.
//!
//! A layer can't see or touch another layer's memory. The compositor treats
//! everything a layer writes as hostile: it copies a record once, then checks
//! the copy.
use bwos::{Access, Channel, Handle, Received, SharedMemory, Source};
use std::io::{Error, ErrorKind, Result};

pub const VERSION: u32 = 1;
pub const MAX_WINDOWS: usize = 64;
pub const MAX_SIZE: u32 = 8192;
const MAGIC: u32 = 0x4d57_5742;
const HEADER: usize = 8;
const RECORD: usize = 32;
const TITLE_AT: usize = 8;
const TITLE_BYTES: usize = 64;
const EVENTS: u32 = 256;
const EVENT: usize = 8;

/// State of one window, as its layer wants it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Record {
    pub width: u32,
    pub height: u32,
    /// Buffer to show: `width * height` pixels, 0xRRGGBB.
    pub buffer: u32,
    /// Changes whenever there is something new to show.
    pub serial: u32,
    /// At most 64 bytes are kept.
    pub title: String,
}

/// Coordinates are relative to the window. `window` is the record's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The content with this serial is on screen. Buffers it doesn't use are
    /// free to draw into.
    Presented {
        window: u32,
        serial: u32,
    },
    PointerMove {
        window: u32,
        x: i32,
        y: i32,
    },
    /// Button 1 is left, 2 middle, 3 right.
    Button {
        window: u32,
        button: u32,
        pressed: bool,
        x: i32,
        y: i32,
    },
    /// A physical key, by evdev code.
    Key {
        window: u32,
        code: u32,
        pressed: bool,
    },
    Focus {
        window: u32,
        focused: bool,
    },
    /// The user wants the window closed.
    Close {
        window: u32,
    },
}

impl Event {
    fn pack(self) -> [u32; 6] {
        match self {
            Event::Presented { window, serial } => [1, window, serial, 0, 0, 0],
            Event::PointerMove { window, x, y } => [2, window, x as u32, y as u32, 0, 0],
            Event::Button { window, button, pressed, x, y } => [3, window, x as u32, y as u32, button, pressed as u32],
            Event::Key { window, code, pressed } => [4, window, code, pressed as u32, 0, 0],
            Event::Focus { window, focused } => [5, window, focused as u32, 0, 0, 0],
            Event::Close { window } => [6, window, 0, 0, 0, 0],
        }
    }

    fn unpack([kind, window, a, b, c, d]: [u32; 6]) -> Option<Event> {
        Some(match kind {
            1 => Event::Presented { window, serial: a },
            2 => Event::PointerMove { window, x: a as i32, y: b as i32 },
            3 => Event::Button { window, button: c, pressed: d != 0, x: a as i32, y: b as i32 },
            4 => Event::Key { window, code: a, pressed: b != 0 },
            5 => Event::Focus { window, focused: a != 0 },
            6 => Event::Close { window },
            _ => return None,
        })
    }
}

/// What a layer says over the channel.
pub enum Request {
    /// Records changed.
    Commit,
    Attach {
        buffer: u32,
        memory: SharedMemory,
    },
    Detach {
        buffer: u32,
    },
}

const COMMIT: u32 = 1;
const ATTACH: u32 = 2;
const DETACH: u32 = 3;

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn request_bytes(kind: u32, buffer: u32) -> Vec<u8> {
    [kind, buffer].iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Reading a window record.
#[derive(Debug, PartialEq, Eq)]
pub enum Slot {
    Unused,
    /// The layer is writing it right now. Another commit will follow.
    Busy,
    Used(Record),
}

/// The compositor's end of one layer.
pub struct Server {
    records: SharedMemory,
    events: SharedMemory,
    channel: Channel,
    head: u32,
    unsent_wake: bool,
}

impl Server {
    /// Create the memories, and the handles to give to the layer.
    pub fn new() -> Result<(Server, Vec<Handle>)> {
        let records = SharedMemory::create((HEADER + MAX_WINDOWS * RECORD) * 4)?;
        let events = SharedMemory::create((HEADER + EVENTS as usize * EVENT) * 4)?;
        for m in [&records, &events] {
            m.store(0, MAGIC);
            m.store(1, VERSION);
        }
        events.restrict_writes()?;
        let (channel, theirs) = Channel::pair()?;
        let handles = vec![records.handle()?, events.handle()?, theirs.into_handle()];
        Ok((Server { records, events, channel, head: 0, unsent_wake: false }, handles))
    }

    pub fn source(&self) -> &dyn Source {
        &self.channel
    }

    /// The next request. An error means the layer is gone or misbehaving, and
    /// should be dropped.
    pub fn next_request(&self) -> Result<Option<Request>> {
        let (bytes, mut handles) = match self.channel.recv()? {
            Received::Message(b, h) => (b, h),
            Received::Empty => return Ok(None),
            Received::Closed => return Err(Error::new(ErrorKind::BrokenPipe, "disconnected")),
        };
        let [kind, buffer] = words(&bytes)[..] else { return Err(invalid("bad request")) };
        Ok(Some(match (kind, handles.len()) {
            (COMMIT, 0) => Request::Commit,
            (ATTACH, 1) => Request::Attach { buffer, memory: SharedMemory::open(handles.remove(0), Access::ReadOnly)? },
            (DETACH, 0) => Request::Detach { buffer },
            _ => return Err(invalid("bad request")),
        }))
    }

    /// Copy one record out. The contents are consistent but not checked.
    pub fn read(&self, window: usize) -> Slot {
        let at = HEADER + window * RECORD;
        for _ in 0..8 {
            let before = self.records.load(at);
            let copy: [u32; RECORD] = std::array::from_fn(|i| self.records.load(at + i));
            // Odd means a write is in progress.
            if before % 2 == 1 || self.records.load(at) != before {
                std::hint::spin_loop();
                continue;
            }
            if copy[1] == 0 {
                return Slot::Unused;
            }
            let title: Vec<u8> = copy[TITLE_AT..][..TITLE_BYTES / 4].iter().flat_map(|w| w.to_le_bytes()).collect();
            let title = &title[..(copy[6] as usize).min(TITLE_BYTES)];
            return Slot::Used(Record {
                width: copy[2],
                height: copy[3],
                buffer: copy[4],
                serial: copy[5],
                title: String::from_utf8_lossy(title).into_owned(),
            });
        }
        Slot::Busy
    }

    /// Queue an event. False means the layer has stopped reading.
    ///
    /// Pointer movement is dropped once the ring is half full, so a slow layer
    /// still has room for events that matter.
    #[must_use]
    pub fn push(&mut self, event: Event) -> bool {
        // The layer writes its position, so it may be nonsense.
        let waiting = self.head.wrapping_sub(self.records.load(2));
        if waiting >= EVENTS {
            return false;
        }
        if waiting >= EVENTS / 2 && matches!(event, Event::PointerMove { .. }) {
            return true;
        }
        let at = HEADER + (self.head % EVENTS) as usize * EVENT;
        for (i, w) in event.pack().into_iter().enumerate() {
            self.events.store(at + i, w);
        }
        self.head = self.head.wrapping_add(1);
        self.events.store(2, self.head);
        self.unsent_wake = true;
        true
    }

    /// Wake the layer if events were queued since the last call.
    pub fn flush(&mut self) {
        if std::mem::take(&mut self.unsent_wake) {
            // Full means earlier wakes are still unread, which is just as good.
            // Closed shows up in `next_request`.
            let _ = self.channel.try_send(&[1], &[]);
        }
    }
}

/// A layer's end.
pub struct Client {
    records: SharedMemory,
    events: SharedMemory,
    channel: Channel,
    tail: u32,
}

impl Client {
    pub fn new(handles: Vec<Handle>) -> Result<Client> {
        let [records, events, channel]: [Handle; 3] =
            handles.try_into().map_err(|_| invalid("expected three handles"))?;
        let records = SharedMemory::open(records, Access::ReadWrite)?;
        let events = SharedMemory::open(events, Access::ReadOnly)?;
        for m in [&records, &events] {
            if m.load(0) != MAGIC || m.load(1) != VERSION {
                return Err(invalid("compositor speaks a different protocol version"));
            }
        }
        Ok(Client { records, events, channel: Channel::from_handle(channel), tail: 0 })
    }

    pub fn source(&self) -> &dyn Source {
        &self.channel
    }

    pub fn attach(&self, buffer: u32, memory: &SharedMemory) -> Result<()> {
        self.channel.send(&request_bytes(ATTACH, buffer), &[&memory.handle()?])
    }

    pub fn detach(&self, buffer: u32) -> Result<()> {
        self.channel.send(&request_bytes(DETACH, buffer), &[])
    }

    /// Set a window's state, or None to remove it. Shown after [`Client::commit`].
    pub fn write(&self, window: usize, record: Option<&Record>) {
        let at = HEADER + window * RECORD;
        let seq = self.records.load(at);
        self.records.store(at, seq.wrapping_add(1) | 1);
        self.records.store(at + 1, record.is_some() as u32);
        if let Some(r) = record {
            // Cut at a character boundary.
            let mut n = r.title.len().min(TITLE_BYTES);
            while !r.title.is_char_boundary(n) {
                n -= 1;
            }
            let mut title = [0; TITLE_BYTES];
            title[..n].copy_from_slice(&r.title.as_bytes()[..n]);
            for (i, w) in [r.width, r.height, r.buffer, r.serial, n as u32].into_iter().enumerate() {
                self.records.store(at + 2 + i, w);
            }
            for (i, w) in words(&title).into_iter().enumerate() {
                self.records.store(at + TITLE_AT + i, w);
            }
        }
        self.records.store(at, (seq.wrapping_add(1) | 1).wrapping_add(1));
    }

    pub fn commit(&self) -> Result<()> {
        self.channel.send(&request_bytes(COMMIT, 0), &[])
    }

    /// The next event. Call until None before waiting on [`Client::source`].
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            match self.channel.recv()? {
                Received::Message(..) => {}
                Received::Empty => break,
                Received::Closed => return Err(Error::new(ErrorKind::BrokenPipe, "compositor closed the connection")),
            }
        }
        while self.tail != self.events.load(2) {
            let at = HEADER + (self.tail % EVENTS) as usize * EVENT;
            let event = Event::unpack(std::array::from_fn(|i| self.events.load(at + i)));
            self.tail = self.tail.wrapping_add(1);
            self.records.store(2, self.tail);
            // Skip kinds added by a newer compositor.
            if event.is_some() {
                return Ok(event);
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Server, Client) {
        let (s, h) = Server::new().unwrap();
        (s, Client::new(h).unwrap())
    }

    #[test]
    fn records_round_trip() {
        let (s, c) = pair();
        assert_eq!(s.read(5), Slot::Unused);
        let r = Record { width: 3, height: 4, buffer: 5, serial: 6, title: "Hé".into() };
        c.write(5, Some(&r));
        c.commit().unwrap();
        assert!(matches!(s.next_request().unwrap(), Some(Request::Commit)));
        assert_eq!(s.read(5), Slot::Used(r));
        c.write(5, None);
        assert_eq!(s.read(5), Slot::Unused);
    }

    #[test]
    fn long_titles_are_cut_between_characters() {
        let (s, c) = pair();
        c.write(0, Some(&Record { title: "é".repeat(40), ..Default::default() }));
        assert!(matches!(s.read(0), Slot::Used(r) if r.title == "é".repeat(32)));
        c.write(0, Some(&Record { title: format!("a{}", "é".repeat(40)), ..Default::default() }));
        assert!(matches!(s.read(0), Slot::Used(r) if r.title == format!("a{}", "é".repeat(31))));
    }

    #[test]
    fn half_written_records_are_never_seen() {
        let (s, c) = pair();
        let done = std::sync::atomic::AtomicBool::new(false);
        let mut seen = 0;
        // Shared memory is used from two processes in practice; the pointers
        // inside are not Sync, so send the client over whole.
        struct Movable(Client);
        unsafe impl Send for Movable {}
        let c = Movable(c);
        std::thread::scope(|scope| {
            let done = &done;
            scope.spawn(move || {
                let c = c;
                for i in 0..200_000u32 {
                    c.0.write(0, Some(&Record { width: i, height: i, buffer: i, serial: i, title: String::new() }));
                }
                done.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                if let Slot::Used(r) = s.read(0) {
                    assert!(r.width == r.height && r.height == r.buffer && r.buffer == r.serial, "torn: {r:?}");
                    seen += 1;
                }
            }
        });
        assert!(seen > 0);
    }

    #[test]
    fn events_arrive_in_order_and_a_stuck_layer_is_noticed() {
        let (mut s, mut c) = pair();
        for i in 0..1000 {
            assert!(s.push(Event::Key { window: 1, code: i, pressed: true }));
            s.flush();
            assert_eq!(c.next_event().unwrap(), Some(Event::Key { window: 1, code: i, pressed: true }));
        }
        assert_eq!(c.next_event().unwrap(), None);
        // Movement alone never fills the ring.
        for _ in 0..1000 {
            assert!(s.push(Event::PointerMove { window: 0, x: -1, y: 2 }));
        }
        let taken = (0..1000).take_while(|_| s.push(Event::Close { window: 0 })).count();
        assert_eq!(taken as u32, EVENTS / 2);
    }

    #[test]
    fn layer_cannot_open_events_for_writing() {
        let (_s, mut h) = Server::new().unwrap();
        assert!(SharedMemory::open(h.remove(1), Access::ReadWrite).is_err());
    }
}
