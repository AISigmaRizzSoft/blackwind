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

pub const VERSION: u32 = 3;
pub const MAX_WINDOWS: usize = 256;
/// Most buffers a layer may have attached, and their total size.
pub const MAX_BUFFERS: usize = 1024;
pub const MAX_BUFFER_WORDS: usize = 512 << 20; // 2 GiB
pub const MAX_SIZE: u32 = 8192;
const MAGIC: u32 = 0x4d57_5742;
const HEADER: usize = 8;
const RECORD: usize = 56;
const TITLE_AT: usize = 18;
const APP_AT: usize = TITLE_AT + TITLE_BYTES / 4;
/// Length of the app name, then level and position of shell windows.
const MORE_AT: usize = APP_AT + TITLE_BYTES / 4;
const TITLE_BYTES: usize = 64;
/// Room for everything a layer can cause by itself: a few events for each of
/// its windows, if it waits for the answers.
const EVENTS: u32 = 4096;
/// Pointer movement is dropped when this much is waiting.
const EVENTS_BEHIND: u32 = 128;
const EVENT: usize = 8;

const USED: u32 = 1;
const ALPHA: u32 = 2;
const POPUP: u32 = 4;
const SHELL: u32 = 8;
const KEYBOARD: u32 = 16;

/// Window states, combined with `|`.
pub const MAXIMIZED: u32 = 1;
pub const FULLSCREEN: u32 = 2;
/// The user is dragging an edge.
pub const RESIZING: u32 = 4;
/// Only in requests: hide the window until the user wants it back.
pub const MINIMIZED: u32 = 8;

/// Edges, combined with `|`.
pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

/// Part of a window, in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// A window that belongs to another one, such as a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Popup {
    /// Must already be committed.
    pub parent: u32,
    /// Offset between the two geometries.
    pub x: i32,
    pub y: i32,
}

/// Where a part of the shell goes, from back to front. Ordinary windows are
/// above the desktop, and full screen ones above panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Desktop,
    /// One as wide as the screen, at its top or bottom, keeps that space free.
    Panel,
    Overlay,
}

/// A window of the desktop shell. Its layer needs the `shell` grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shell {
    pub level: Level,
    /// Position of its geometry on screen.
    pub x: i32,
    pub y: i32,
    /// Takes the keyboard when it opens. Others never get it.
    pub keyboard: bool,
}

/// State of one window, as its layer wants it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Record {
    pub width: u32,
    pub height: u32,
    /// Buffer to show: `width * height` pixels, 0xAARRGGBB.
    pub buffer: u32,
    /// Changes whenever there is something new to show.
    pub serial: u32,
    /// Pixels have transparency, with colors premultiplied. Otherwise the top
    /// byte is ignored.
    pub alpha: bool,
    /// The part the user thinks of as the window, without shadows.
    pub geometry: Area,
    /// The part that takes the pointer.
    pub input: Area,
    pub popup: Option<Popup>,
    pub shell: Option<Shell>,
    /// Which app it belongs to: the id the app goes by in the launcher.
    pub app: String,
    /// At most 64 bytes are kept.
    pub title: String,
}

impl Record {
    /// An opaque window with no shadow.
    pub fn plain(width: u32, height: u32) -> Record {
        let all = Area { x: 0, y: 0, w: width, h: height };
        Record { width, height, geometry: all, input: all, ..Default::default() }
    }
}

/// Positions in pointer events count from the corner of the window's pixels.
/// `window` is the record's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The content with this serial is on screen. Buffers it doesn't use are
    /// free to draw into.
    Presented {
        window: u32,
        serial: u32,
    },
    /// The first one after a leave also means the pointer entered.
    PointerMove {
        window: u32,
        x: i32,
        y: i32,
    },
    PointerLeave {
        window: u32,
    },
    /// Button 1 is left, 2 middle, 3 right.
    Button {
        window: u32,
        button: u32,
        pressed: bool,
        x: i32,
        y: i32,
    },
    /// 120 is one notch of a wheel; down and right are positive.
    Scroll {
        window: u32,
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
    /// This modifier key was already down when the window got focus.
    Held {
        window: u32,
        code: u32,
    },
    /// The user wants the window closed. A popup should just go away.
    Close {
        window: u32,
    },
    /// Please change to this geometry size and these states. Zero means the
    /// layer may choose.
    Configure {
        window: u32,
        width: u32,
        height: u32,
        state: u32,
    },
    /// Where the window's geometry is on screen.
    Moved {
        window: u32,
        x: i32,
        y: i32,
    },
    /// The answer to [`Client::remove`]. Nothing more will come about the old
    /// window, so its record may be used for another one.
    Removed {
        window: u32,
    },
    /// Size of the screen. Sent first, and when it changes.
    Screen {
        width: u32,
        height: u32,
    },
    /// For the shell: the list of windows is different now.
    WindowsChanged,
    /// For the shell: the user holds Alt+Tab with this window chosen, or has
    /// let go. Windows go by the number the compositor gave them.
    Switch {
        id: u32,
        done: bool,
    },
    /// For the shell: the Super key was tapped.
    Launcher,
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
            Event::PointerLeave { window } => [7, window, 0, 0, 0, 0],
            Event::Scroll { window, x, y } => [8, window, x as u32, y as u32, 0, 0],
            Event::Held { window, code } => [9, window, code, 0, 0, 0],
            Event::Configure { window, width, height, state } => [10, window, width, height, state, 0],
            Event::Moved { window, x, y } => [11, window, x as u32, y as u32, 0, 0],
            Event::Screen { width, height } => [12, 0, width, height, 0, 0],
            Event::Removed { window } => [13, window, 0, 0, 0, 0],
            Event::WindowsChanged => [14, 0, 0, 0, 0, 0],
            Event::Switch { id, done } => [15, 0, id, done as u32, 0, 0],
            Event::Launcher => [16, 0, 0, 0, 0, 0],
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
            7 => Event::PointerLeave { window },
            8 => Event::Scroll { window, x: a as i32, y: b as i32 },
            9 => Event::Held { window, code: a },
            10 => Event::Configure { window, width: a, height: b, state: c },
            11 => Event::Moved { window, x: a as i32, y: b as i32 },
            12 => Event::Screen { width: a, height: b },
            13 => Event::Removed { window },
            14 => Event::WindowsChanged,
            15 => Event::Switch { id: a, done: b != 0 },
            16 => Event::Launcher,
            _ => return None,
        })
    }
}

/// What a layer says over the channel.
pub enum Request {
    /// This window's record changed.
    Commit {
        window: u32,
    },
    /// The window is closed.
    Remove {
        window: u32,
    },
    Attach {
        buffer: u32,
        memory: SharedMemory,
    },
    Detach {
        buffer: u32,
    },
    /// Let the user drag the window. Ignored unless they hold a button on it.
    Move {
        window: u32,
    },
    /// The same for resizing by these edges.
    Resize {
        window: u32,
        edges: u32,
    },
    /// The window asks to be in these states.
    SetState {
        window: u32,
        state: u32,
    },
}

const COMMIT: u32 = 1;
const ATTACH: u32 = 2;
const DETACH: u32 = 3;
const MOVE: u32 = 4;
const RESIZE: u32 = 5;
const SET_STATE: u32 = 6;
const REMOVE: u32 = 7;

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
}

fn request_bytes(kind: u32, id: u32, arg: u32) -> Vec<u8> {
    [kind, id, arg].iter().flat_map(|w| w.to_le_bytes()).collect()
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
        let [kind, id, arg] = words(&bytes)[..] else { return Err(invalid("bad request")) };
        Ok(Some(match (kind, handles.len()) {
            (COMMIT, 0) => Request::Commit { window: id },
            (REMOVE, 0) => Request::Remove { window: id },
            (ATTACH, 1) => {
                Request::Attach { buffer: id, memory: SharedMemory::open(handles.remove(0), Access::ReadOnly)? }
            }
            (DETACH, 0) => Request::Detach { buffer: id },
            (MOVE, 0) => Request::Move { window: id },
            (RESIZE, 0) => Request::Resize { window: id, edges: arg },
            (SET_STATE, 0) => Request::SetState { window: id, state: arg },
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
            if copy[1] & USED == 0 {
                return Slot::Unused;
            }
            let text = |at: usize, length: u32| {
                let bytes: Vec<u8> = copy[at..][..TITLE_BYTES / 4].iter().flat_map(|w| w.to_le_bytes()).collect();
                String::from_utf8_lossy(&bytes[..(length as usize).min(TITLE_BYTES)]).into_owned()
            };
            let [length, level, x, y] = std::array::from_fn(|i| copy[MORE_AT + i]);
            let shell = Shell {
                level: [Level::Desktop, Level::Panel, Level::Overlay][level.min(2) as usize],
                x: x as i32,
                y: y as i32,
                keyboard: copy[1] & KEYBOARD != 0,
            };
            let area = |i: usize| Area { x: copy[i], y: copy[i + 1], w: copy[i + 2], h: copy[i + 3] };
            let popup = Popup { parent: copy[7], x: copy[8] as i32, y: copy[9] as i32 };
            return Slot::Used(Record {
                width: copy[2],
                height: copy[3],
                buffer: copy[4],
                serial: copy[5],
                alpha: copy[1] & ALPHA != 0,
                geometry: area(10),
                input: area(14),
                popup: (copy[1] & POPUP != 0).then_some(popup),
                shell: (copy[1] & SHELL != 0).then_some(shell),
                app: text(APP_AT, length),
                title: text(TITLE_AT, copy[6]),
            });
        }
        Slot::Busy
    }

    /// Queue an event. False means the layer has stopped reading.
    ///
    /// Pointer movement is dropped for layers that are behind, so that they catch
    /// up sooner and have room for events that matter.
    #[must_use]
    pub fn push(&mut self, event: Event) -> bool {
        // The layer writes its position, so it may be nonsense.
        let waiting = self.head.wrapping_sub(self.records.load(2));
        if waiting >= EVENTS {
            return false;
        }
        if waiting >= EVENTS_BEHIND && matches!(event, Event::PointerMove { .. }) {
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
        self.channel.send(&request_bytes(ATTACH, buffer, 0), &[&memory.handle()?])
    }

    pub fn detach(&self, buffer: u32) -> Result<()> {
        self.channel.send(&request_bytes(DETACH, buffer, 0), &[])
    }

    fn write_slot(&self, window: usize, record: Option<&Record>) {
        let at = HEADER + window * RECORD;
        let seq = self.records.load(at);
        self.records.store(at, seq.wrapping_add(1) | 1);
        let flags = record.map_or(0, |r| {
            let shell = r.shell.map_or(0, |s| SHELL | (s.keyboard as u32 * KEYBOARD));
            USED | (r.alpha as u32 * ALPHA) | (r.popup.is_some() as u32 * POPUP) | shell
        });
        self.records.store(at + 1, flags);
        if let Some(r) = record {
            let write_text = |to: usize, text: &str| {
                // Cut at a character boundary.
                let mut n = text.len().min(TITLE_BYTES);
                while !text.is_char_boundary(n) {
                    n -= 1;
                }
                let mut bytes = [0; TITLE_BYTES];
                bytes[..n].copy_from_slice(&text.as_bytes()[..n]);
                words(&bytes).into_iter().enumerate().for_each(|(i, w)| self.records.store(at + to + i, w));
                n as u32
            };
            let (title, app) = (write_text(TITLE_AT, &r.title), write_text(APP_AT, &r.app));
            let p = r.popup.unwrap_or(Popup { parent: 0, x: 0, y: 0 });
            let head = [r.width, r.height, r.buffer, r.serial, title, p.parent, p.x as u32, p.y as u32];
            let areas = [r.geometry, r.input].into_iter().flat_map(|a| [a.x, a.y, a.w, a.h]);
            for (i, w) in head.into_iter().chain(areas).enumerate() {
                self.records.store(at + 2 + i, w);
            }
            let s = r.shell.unwrap_or(Shell { level: Level::Desktop, x: 0, y: 0, keyboard: false });
            for (i, w) in [app, s.level as u32, s.x as u32, s.y as u32].into_iter().enumerate() {
                self.records.store(at + MORE_AT + i, w);
            }
        }
        self.records.store(at, (seq.wrapping_add(1) | 1).wrapping_add(1));
    }

    /// Change a window's record. The compositor looks at it after
    /// [`Client::commit`].
    pub fn write(&self, window: usize, record: &Record) {
        self.write_slot(window, Some(record));
    }

    /// Close a window. Leave its record alone until [`Event::Removed`].
    pub fn remove(&self, window: usize) -> Result<()> {
        self.write_slot(window, None);
        self.channel.send(&request_bytes(REMOVE, window as u32, 0), &[])
    }

    pub fn commit(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(COMMIT, window as u32, 0), &[])
    }

    pub fn start_move(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(MOVE, window as u32, 0), &[])
    }

    pub fn start_resize(&self, window: usize, edges: u32) -> Result<()> {
        self.channel.send(&request_bytes(RESIZE, window as u32, edges), &[])
    }

    pub fn set_state(&self, window: usize, state: u32) -> Result<()> {
        self.channel.send(&request_bytes(SET_STATE, window as u32, state), &[])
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
        let area = |x| Area { x, y: x + 1, w: x + 2, h: x + 3 };
        let popup = Some(Popup { parent: 7, x: -8, y: 9 });
        let title = "Hé".into();
        let r = Record {
            width: 3,
            height: 4,
            buffer: 5,
            serial: 6,
            alpha: true,
            geometry: area(10),
            input: area(20),
            popup,
            shell: Some(Shell { level: Level::Overlay, x: -3, y: 4, keyboard: true }),
            app: "a.b".into(),
            title,
        };
        c.write(5, &r);
        c.commit(5).unwrap();
        assert!(matches!(s.next_request().unwrap(), Some(Request::Commit { window: 5 })));
        assert_eq!(s.read(5), Slot::Used(r));
        c.remove(5).unwrap();
        assert!(matches!(s.next_request().unwrap(), Some(Request::Remove { window: 5 })));
        assert_eq!(s.read(5), Slot::Unused);
    }

    #[test]
    fn long_titles_are_cut_between_characters() {
        let (s, c) = pair();
        c.write(0, &Record { title: "é".repeat(40), ..Default::default() });
        assert!(matches!(s.read(0), Slot::Used(r) if r.title == "é".repeat(32)));
        c.write(0, &Record { title: format!("a{}", "é".repeat(40)), ..Default::default() });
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
                    c.0.write(0, &Record { width: i, height: i, buffer: i, serial: i, ..Default::default() });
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
        for _ in 0..2 * EVENTS {
            assert!(s.push(Event::PointerMove { window: 0, x: -1, y: 2 }));
        }
        let taken = (0..2 * EVENTS).take_while(|_| s.push(Event::Close { window: 0 })).count();
        assert_eq!(taken as u32, EVENTS - EVENTS_BEHIND);
    }

    #[test]
    fn layer_cannot_open_events_for_writing() {
        let (_s, mut h) = Server::new().unwrap();
        assert!(SharedMemory::open(h.remove(1), Access::ReadWrite).is_err());
    }
}
