// SPDX-License-Identifier: MIT
//! Shared memory protocol between the compositor and interface layers.
//!
//! Each layer gets its own two memories and a channel:
//!
//! - **records**, written by the layer: one record per window, holding the
//!   state the layer wants. The compositor only reads it.
//! - **events**, written by the compositor and read-only for the layer: a ring
//!   of input and notifications.
//! - the **channel** wakes the other side, and carries handles: of pixel
//!   buffers, and of pipes for what is pasted.
//!
//! Copying, selecting and dragging are the same thing here: a layer *offers*
//! something that it can give in certain formats, named by media types. Only the
//! layer with the keyboard can offer or see something copied, and only the one
//! under the pointer something dragged. The data goes straight from one layer
//! to the other through a pipe, once it is wanted.
//!
//! A layer can't see or touch another layer's memory. The compositor treats
//! everything a layer writes as hostile: it copies a record once, then checks
//! the copy.
pub mod changes;
pub mod output;
#[cfg(target_os = "linux")]
pub mod scene;

use bwos::gpu::{GraphicsMemory, Layout};
use bwos::{Access, Channel, Handle, Received, SharedMemory, Source};
use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, ErrorKind, Result};
use std::rc::{Rc, Weak};

pub const VERSION: u32 = 7;
pub const MAX_WINDOWS: usize = 256;
/// Most buffers a layer may have attached, and their total size.
pub const MAX_BUFFERS: usize = 1024;
pub const MAX_BUFFER_WORDS: usize = 512 << 20; // 2 GiB
/// Most pictures in graphics memory that a layer may pass on. They don't count as
/// buffers.
pub const MAX_LENT: usize = 256;
pub const MAX_SIZE: u32 = 8192;
const MAGIC: u32 = 0x4d57_5742;
const HEADER: usize = 8;
const RECORD: usize = 65;
const TITLE_AT: usize = 18;
const APP_AT: usize = TITLE_AT + TITLE_BYTES / 4;
/// Length of the app name, then level and position of shell windows, then where
/// other windows want to be and how often they said so.
const MORE_AT: usize = APP_AT + TITLE_BYTES / 4;
/// After that: which version of the pixels it is, the inlay, and what changed.
const CONTENT_AT: usize = MORE_AT + 7;
const TITLE_BYTES: usize = 64;
/// Room for everything a layer can cause by itself: a few events for each of
/// its windows, if it waits for the answers.
const EVENTS: u32 = 4096;
/// Pointer movement is dropped when this much is waiting.
const EVENTS_BEHIND: u32 = 128;
const EVENT: usize = 8;
/// After the events: the formats of each kind of offer. First the number of the
/// offer, or zero while it is being written, then the length.
const OFFERS_AT: usize = HEADER + EVENTS as usize * EVENT;
const OFFER: usize = 2 + OFFER_BYTES / 4;
/// Room for the names of all formats of an offer. More are cut off.
const OFFER_BYTES: usize = 8192;

const USED: u32 = 1;
const ALPHA: u32 = 2;
const POPUP: u32 = 4;
const SHELL: u32 = 8;
const KEYBOARD: u32 = 16;
const OWNED: u32 = 32;
const PASSIVE: u32 = 64;
const ABOVE: u32 = 128;
const PLACED: u32 = 256;
const INLAY: u32 = 512;
const INLAY_ALPHA: u32 = 1024;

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

/// Something that can be offered to other apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What the user copied.
    Copied,
    /// What the user selected last, for pasting with the middle button.
    Selected,
    /// What the user is dragging.
    Dragged,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Copied, Kind::Selected, Kind::Dragged];

    fn new(n: u32) -> Option<Kind> {
        Kind::ALL.get(n as usize).copied()
    }
}

/// What to do with something dragged. Zero is nothing.
pub const COPY: u32 = 1;
pub const MOVE_HERE: u32 = 2;
pub const ASK: u32 = 4;

/// What the pointer looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Arrow,
    Nothing,
    Text,
    Hand,
    Cross,
    Move,
    Wait,
    /// Busy, but can be used.
    Progress,
    Forbidden,
    Help,
    /// Up and down.
    ResizeY,
    ResizeX,
    /// From the top left to the bottom right.
    ResizeDown,
    /// From the bottom left to the top right.
    ResizeUp,
    Copy,
}

impl Shape {
    pub const ALL: [Shape; 15] = [
        Shape::Arrow,
        Shape::Nothing,
        Shape::Text,
        Shape::Hand,
        Shape::Cross,
        Shape::Move,
        Shape::Wait,
        Shape::Progress,
        Shape::Forbidden,
        Shape::Help,
        Shape::ResizeY,
        Shape::ResizeX,
        Shape::ResizeDown,
        Shape::ResizeUp,
        Shape::Copy,
    ];

    /// For dragging these edges.
    pub fn for_edges(edges: u32) -> Shape {
        match (edges & (TOP | BOTTOM), edges & (LEFT | RIGHT)) {
            (0, 0) => Shape::Arrow,
            (0, _) => Shape::ResizeX,
            (_, 0) => Shape::ResizeY,
            (TOP, LEFT) | (BOTTOM, RIGHT) => Shape::ResizeDown,
            _ => Shape::ResizeUp,
        }
    }
}

/// Largest side of a picture for the pointer.
pub const MAX_CURSOR: u32 = 128;

/// Where a part of the shell goes, from back to front. Ordinary windows are
/// above the desktop, and full screen ones above panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Desktop,
    /// Ordinary windows stay clear of the edge of the screen that its long side
    /// is on, or of the panel that is there already.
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

/// Where an app puts one of its own windows. Most leave that to the compositor,
/// but some kinds of apps are used to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Position of its geometry on screen.
    pub x: i32,
    pub y: i32,
    /// The window only goes there when this changes, so that the user can move
    /// it afterwards.
    pub count: u32,
}

/// A picture that an app has drawn with the graphics card, over the window's own
/// pixels. It has to fit inside. Use this only after [`Event::Direct`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inlay {
    /// From [`Client::lend`].
    pub buffer: u32,
    pub x: u32,
    pub y: u32,
    /// Like that of the window.
    pub alpha: bool,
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
    /// One more whenever the pixels are different ones.
    pub content: u32,
    /// The only part that is different from the content before, if the size is the
    /// same.
    pub changed: Area,
    pub inlay: Option<Inlay>,
    /// Pixels have transparency, with colors premultiplied. Otherwise the top
    /// byte is ignored.
    pub alpha: bool,
    /// The part the user thinks of as the window, without shadows.
    pub geometry: Area,
    /// The part that takes the pointer.
    pub input: Area,
    pub popup: Option<Popup>,
    /// An ordinary window that this one stays in front of, as dialogs do.
    pub owner: Option<u32>,
    pub shell: Option<Shell>,
    /// For an ordinary window. It takes effect together with a new size.
    pub place: Option<Place>,
    /// Never gets the keyboard, and doesn't count as a window that the user can
    /// switch to. For things like a notice or a palette of tools.
    pub passive: bool,
    /// Stays in front of ordinary windows that don't have this.
    pub above: bool,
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
    /// What can be pasted now, or is being dragged over a window. See
    /// [`Client::formats`]. Zero for nothing. `source` is the layer's own number
    /// for it if it comes from here, and zero otherwise.
    Offer {
        kind: Kind,
        offer: u32,
        source: u32,
    },
    /// Nobody will ask for this offer of the layer again.
    Cancelled {
        kind: Kind,
        source: u32,
    },
    /// Something is dragged over a window. The first one after a leave also
    /// means that it came in.
    DragMove {
        window: u32,
        x: i32,
        y: i32,
    },
    DragLeave {
        window: u32,
    },
    /// The user let go. Take the data and call [`Client::finish`].
    Drop {
        window: u32,
    },
    /// What would happen if the user let go now. For the source of a drag.
    Accepted {
        source: u32,
        action: u32,
    },
    /// Where the pointer is on screen while something of this layer is dragged,
    /// and whether it is over one of the layer's own windows.
    Dragging {
        source: u32,
        x: i32,
        y: i32,
        own: bool,
    },
    /// The user has let go, but it may still be read.
    Dropped {
        source: u32,
    },
    /// The drag is over, and this was done with it.
    Finished {
        source: u32,
        action: u32,
    },
    /// The window is hidden until the user wants it back, or was and isn't now.
    Minimized {
        window: u32,
        minimized: bool,
    },
    /// The user has let go of the window after moving or resizing it. The final
    /// place and size come before this.
    Settled {
        window: u32,
    },
    /// The part of the screen that isn't taken by panels. Sent after the size of
    /// the screen, and when it changes.
    Workspace {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    /// Whether pictures in graphics memory go to the screen as they are, so that
    /// copying them would be a waste. If not, inlays are slow or don't show.
    Direct {
        direct: bool,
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
            Event::Offer { kind, offer, source } => [17, 0, kind as u32, offer, source, 0],
            Event::Cancelled { kind, source } => [18, 0, kind as u32, source, 0, 0],
            Event::DragMove { window, x, y } => [19, window, x as u32, y as u32, 0, 0],
            Event::DragLeave { window } => [20, window, 0, 0, 0, 0],
            Event::Drop { window } => [21, window, 0, 0, 0, 0],
            Event::Accepted { source, action } => [22, 0, source, action, 0, 0],
            Event::Dropped { source } => [23, 0, source, 0, 0, 0],
            Event::Finished { source, action } => [24, 0, source, action, 0, 0],
            Event::Dragging { source, x, y, own } => [25, source, x as u32, y as u32, own as u32, 0],
            Event::Minimized { window, minimized } => [26, window, minimized as u32, 0, 0, 0],
            Event::Settled { window } => [27, window, 0, 0, 0, 0],
            Event::Workspace { x, y, width, height } => [28, 0, x as u32, y as u32, width, height],
            Event::Direct { direct } => [29, 0, direct as u32, 0, 0, 0],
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
            17 => Event::Offer { kind: Kind::new(a)?, offer: b, source: c },
            18 => Event::Cancelled { kind: Kind::new(a)?, source: b },
            19 => Event::DragMove { window, x: a as i32, y: b as i32 },
            20 => Event::DragLeave { window },
            21 => Event::Drop { window },
            22 => Event::Accepted { source: a, action: b },
            23 => Event::Dropped { source: a },
            24 => Event::Finished { source: a, action: b },
            25 => Event::Dragging { source: window, x: a as i32, y: b as i32, own: c != 0 },
            26 => Event::Minimized { window, minimized: a != 0 },
            27 => Event::Settled { window },
            28 => Event::Workspace { x: a as i32, y: b as i32, width: c, height: d },
            29 => Event::Direct { direct: a != 0 },
            _ => return None,
        })
    }
}

/// Where to go among a layer's own windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Behind all others.
    Back,
    /// In front, as far as that is up to the app.
    Front,
    /// Right behind this window.
    Behind(u32),
}

impl Order {
    fn pack(self) -> u32 {
        match self {
            Order::Back => u32::MAX,
            Order::Front => u32::MAX - 1,
            Order::Behind(w) => w,
        }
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
    /// The same with memory that an app got from the graphics card.
    Lend {
        buffer: u32,
        memory: GraphicsMemory,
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
    /// Offer something in these formats, or stop offering if there are none.
    /// Something dragged needs a button that is down on one of the layer's
    /// windows. The source is never zero.
    Offer {
        kind: Kind,
        source: u32,
        formats: String,
    },
    /// Send what is offered to a pipe.
    Paste {
        offer: u32,
        format: String,
        to: Handle,
    },
    /// What the window under the pointer would do with the thing dragged.
    Accept {
        offer: u32,
        action: u32,
    },
    /// The window has what was dropped, and did this with it.
    Finish {
        offer: u32,
        action: u32,
    },
    /// What the pointer looks like, until it goes to another window.
    Pointer(Shape),
    /// The same with a picture, and which pixel of it does the pointing.
    PointerImage {
        buffer: u32,
        size: (u32, u32),
        hot: (u32, u32),
    },
    /// Bring this window to the front and give it the keyboard. Only works while
    /// another window of the layer has it, or nobody.
    Activate {
        window: u32,
    },
    Order {
        window: u32,
        order: Order,
    },
}

/// Somebody wants what this layer has offered.
pub struct Paste {
    pub kind: Kind,
    pub source: u32,
    pub format: String,
    /// The end of a pipe to write to.
    pub to: Handle,
}

const COMMIT: u32 = 1;
const ATTACH: u32 = 2;
const DETACH: u32 = 3;
const MOVE: u32 = 4;
const RESIZE: u32 = 5;
const SET_STATE: u32 = 6;
const REMOVE: u32 = 7;
const OFFER_THIS: u32 = 8;
const PASTE: u32 = 9;
const ACCEPT: u32 = 10;
const FINISH: u32 = 11;
const POINTER: u32 = 12;
const POINTER_IMAGE: u32 = 13;
const ACTIVATE: u32 = 14;
const ORDER: u32 = 15;
const LEND: u32 = 16;

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidData, text)
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
}

/// How a picture is arranged, in messages.
pub(crate) fn layout_words(l: Layout) -> [u32; 4] {
    [l.width, l.height, l.offset, l.stride].map(|v| u32::try_from(v).unwrap_or(u32::MAX))
}

pub(crate) fn layout_from(w: [u32; 4]) -> Layout {
    let [width, height, offset, stride] = w.map(|v| v as usize);
    Layout { width, height, offset, stride }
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
        let events = SharedMemory::create((OFFERS_AT + Kind::ALL.len() * OFFER) * 4)?;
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
        let (head, text) = bytes.split_at_checked(12).ok_or_else(|| invalid("bad request"))?;
        let [kind, id, arg] = words(head)[..] else { return Err(invalid("bad request")) };
        let utf8 = || String::from_utf8(text.into()).map_err(|_| invalid("bad request"));
        Ok(Some(match (kind, handles.len()) {
            (COMMIT, 0) => Request::Commit { window: id },
            (REMOVE, 0) => Request::Remove { window: id },
            (ATTACH, 1) => {
                Request::Attach { buffer: id, memory: SharedMemory::open(handles.remove(0), Access::ReadOnly)? }
            }
            (LEND, 1) => {
                let layout = words(text)[..].try_into().map_err(|_| invalid("bad request"))?;
                let memory = GraphicsMemory::receive(handles.remove(0), layout_from(layout))?;
                Request::Lend { buffer: id, memory }
            }
            (DETACH, 0) => Request::Detach { buffer: id },
            (MOVE, 0) => Request::Move { window: id },
            (RESIZE, 0) => Request::Resize { window: id, edges: arg },
            (SET_STATE, 0) => Request::SetState { window: id, state: arg },
            (OFFER_THIS, 0) if arg != 0 => Request::Offer {
                kind: Kind::new(id).ok_or_else(|| invalid("bad kind"))?,
                source: arg,
                formats: utf8()?,
            },
            (PASTE, 1) => Request::Paste { offer: id, format: utf8()?, to: handles.remove(0) },
            (ACCEPT, 0) => Request::Accept { offer: id, action: arg },
            (FINISH, 0) => Request::Finish { offer: id, action: arg },
            (POINTER, 0) => Request::Pointer(*Shape::ALL.get(id as usize).ok_or_else(|| invalid("bad shape"))?),
            (POINTER_IMAGE, 0) => {
                let [w, h, x, y] = arg.to_le_bytes().map(u32::from);
                Request::PointerImage { buffer: id, size: (w, h), hot: (x, y) }
            }
            (ACTIVATE, 0) => Request::Activate { window: id },
            (ORDER, 0) => {
                let order = [Order::Back, Order::Front].into_iter().find(|o| o.pack() == arg);
                Request::Order { window: id, order: order.unwrap_or(Order::Behind(arg)) }
            }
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
            let [length, level, x, y, place_x, place_y, count] = std::array::from_fn(|i| copy[MORE_AT + i]);
            let place = Place { x: place_x as i32, y: place_y as i32, count };
            let shell = Shell {
                level: [Level::Desktop, Level::Panel, Level::Overlay][level.min(2) as usize],
                x: x as i32,
                y: y as i32,
                keyboard: copy[1] & KEYBOARD != 0,
            };
            let area = |i: usize| Area { x: copy[i], y: copy[i + 1], w: copy[i + 2], h: copy[i + 3] };
            let popup = Popup { parent: copy[7], x: copy[8] as i32, y: copy[9] as i32 };
            let popup = (copy[1] & POPUP != 0).then_some(popup);
            let [content, buffer, x, y, cx, cy, w, h] = std::array::from_fn(|i| copy[CONTENT_AT + i]);
            let changed = Area { x: cx, y: cy, w, h };
            let inlay = Inlay { buffer, x, y, alpha: copy[1] & INLAY_ALPHA != 0 };
            return Slot::Used(Record {
                content,
                changed,
                inlay: (copy[1] & INLAY != 0).then_some(inlay),
                width: copy[2],
                height: copy[3],
                buffer: copy[4],
                serial: copy[5],
                alpha: copy[1] & ALPHA != 0,
                geometry: area(10),
                input: area(14),
                popup,
                owner: (popup.is_none() && copy[1] & OWNED != 0).then_some(copy[7]),
                shell: (copy[1] & SHELL != 0).then_some(shell),
                place: (copy[1] & PLACED != 0).then_some(place),
                passive: copy[1] & PASSIVE != 0,
                above: copy[1] & ABOVE != 0,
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
        if waiting >= EVENTS_BEHIND
            && matches!(event, Event::PointerMove { .. } | Event::DragMove { .. } | Event::Dragging { .. })
        {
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

    /// Say what is offered now. Returns the same as [`Server::push`].
    #[must_use]
    pub fn offer(&mut self, kind: Kind, offer: u32, source: u32, formats: &str) -> bool {
        let mut length = formats.len().min(OFFER_BYTES);
        if length < formats.len() {
            // Only whole names.
            length = formats.as_bytes()[..length].iter().rposition(|b| *b == b'\n').unwrap_or(0);
        }
        let mut bytes = formats.as_bytes()[..length].to_vec();
        bytes.resize(length.next_multiple_of(4), 0);
        let at = OFFERS_AT + kind as usize * OFFER;
        self.events.store(at, 0);
        self.events.store(at + 1, length as u32);
        words(&bytes).into_iter().enumerate().for_each(|(i, w)| self.events.store(at + 2 + i, w));
        self.events.store(at, offer);
        self.push(Event::Offer { kind, offer, source })
    }

    /// Ask the layer for something it has offered. It gets nothing if it is too
    /// busy, and whoever wants the data sees the pipe close.
    pub fn paste(&self, kind: Kind, source: u32, format: &str, to: &Handle) {
        let mut bytes = request_bytes(PASTE, kind as u32, source);
        bytes.extend(format.as_bytes());
        let _ = self.channel.try_send(&bytes, &[to]);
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

type Kept = VecDeque<(u32, Option<Rc<dyn Any>>)>;

/// A layer's end.
pub struct Client {
    records: SharedMemory,
    events: SharedMemory,
    channel: Channel,
    tail: u32,
    pastes: VecDeque<Paste>,
    /// Graphics memory that the compositor knows, by number.
    lent: Vec<(u32, Weak<GraphicsMemory>)>,
    last_lent: u32,
    /// What windows still show, by window and serial. See [`Client::keep`].
    kept: BTreeMap<u32, Kept>,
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
        Ok(Client {
            records,
            events,
            channel: Channel::from_handle(channel),
            tail: 0,
            pastes: VecDeque::new(),
            lent: vec![],
            last_lent: 0,
            kept: BTreeMap::new(),
        })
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

    /// Pass graphics memory on, or find the number that it has got already. It
    /// can be used until nobody else has it any more. None if there is too much.
    pub fn lend(&mut self, memory: &Rc<GraphicsMemory>) -> Result<Option<u32>> {
        if let Some((n, _)) = self.lent.iter().find(|(_, m)| std::ptr::eq(m.as_ptr(), &**memory)) {
            return Ok(Some(*n));
        }
        self.take_back()?;
        if self.lent.len() >= MAX_LENT {
            return Ok(None);
        }
        // Apart from the numbers that layers count up.
        self.last_lent = self.last_lent.wrapping_add(1) | 1 << 31;
        let mut bytes = request_bytes(LEND, self.last_lent, 0);
        bytes.extend(layout_words(memory.layout()).iter().flat_map(|w| w.to_le_bytes()));
        self.channel.send(&bytes, &[&memory.to_send()?])?;
        self.lent.push((self.last_lent, Rc::downgrade(memory)));
        Ok(Some(self.last_lent))
    }

    fn take_back(&mut self) -> Result<()> {
        while let Some(i) = self.lent.iter().position(|(_, m)| m.strong_count() == 0) {
            let (number, _) = self.lent.swap_remove(i);
            self.detach(number)?;
        }
        Ok(())
    }

    /// Keep something until this window, which gets this serial now, shows
    /// another one. That is how to know when an app may use its memory again.
    pub fn keep(&mut self, window: usize, serial: u32, thing: Option<Rc<dyn Any>>) {
        // Those without anything only matter as the end of earlier ones.
        if thing.is_some() || self.kept.contains_key(&(window as u32)) {
            self.kept.entry(window as u32).or_default().push_back((serial, thing));
        }
    }

    fn let_go(&mut self, event: Event) {
        match event {
            Event::Presented { window, serial } => {
                let Some(list) = self.kept.get_mut(&window) else { return };
                if let Some(i) = list.iter().position(|(s, _)| *s == serial) {
                    list.drain(..i);
                }
                if list.iter().all(|(_, t)| t.is_none()) {
                    self.kept.remove(&window);
                }
            }
            Event::Removed { window } => drop(self.kept.remove(&window)),
            _ => {}
        }
    }

    fn write_slot(&self, window: usize, record: Option<&Record>) {
        let at = HEADER + window * RECORD;
        let seq = self.records.load(at);
        self.records.store(at, seq.wrapping_add(1) | 1);
        let flags = record.map_or(0, |r| {
            let shell = r.shell.map_or(0, |s| SHELL | (s.keyboard as u32 * KEYBOARD));
            USED | (r.alpha as u32 * ALPHA)
                | (r.popup.is_some() as u32 * POPUP)
                | (r.owner.is_some() as u32 * OWNED)
                | (r.place.is_some() as u32 * PLACED)
                | (r.passive as u32 * PASSIVE)
                | (r.above as u32 * ABOVE)
                | (r.inlay.is_some() as u32 * INLAY)
                | (r.inlay.is_some_and(|i| i.alpha) as u32 * INLAY_ALPHA)
                | shell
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
            let p = r.popup.unwrap_or(Popup { parent: r.owner.unwrap_or(0), x: 0, y: 0 });
            let head = [r.width, r.height, r.buffer, r.serial, title, p.parent, p.x as u32, p.y as u32];
            let areas = [r.geometry, r.input].into_iter().flat_map(|a| [a.x, a.y, a.w, a.h]);
            for (i, w) in head.into_iter().chain(areas).enumerate() {
                self.records.store(at + 2 + i, w);
            }
            let s = r.shell.unwrap_or(Shell { level: Level::Desktop, x: 0, y: 0, keyboard: false });
            let at_place = r.place.unwrap_or(Place { x: 0, y: 0, count: 0 });
            let shell = [app, s.level as u32, s.x as u32, s.y as u32];
            let place = [at_place.x as u32, at_place.y as u32, at_place.count];
            let inlay = r.inlay.map_or([0; 3], |i| [i.buffer, i.x, i.y]);
            let all = shell.into_iter().chain(place).chain([r.content]).chain(inlay).chain([
                r.changed.x,
                r.changed.y,
                r.changed.w,
                r.changed.h,
            ]);
            for (i, w) in all.enumerate() {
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

    /// See [`Request::Activate`].
    pub fn activate(&self, window: usize) -> Result<()> {
        self.channel.send(&request_bytes(ACTIVATE, window as u32, 0), &[])
    }

    pub fn order(&self, window: usize, order: Order) -> Result<()> {
        self.channel.send(&request_bytes(ORDER, window as u32, order.pack()), &[])
    }

    /// Offer something in these formats, or stop if there are none. The source
    /// is any number but zero.
    pub fn offer(&self, kind: Kind, source: u32, formats: &[String]) -> Result<()> {
        let mut bytes = request_bytes(OFFER_THIS, kind as u32, source);
        let mut text = String::new();
        for f in formats.iter().filter(|f| !f.is_empty() && !f.contains('\n')) {
            if text.len() + f.len() < OFFER_BYTES {
                text += if text.is_empty() { "" } else { "\n" };
                text += f;
            }
        }
        bytes.extend(text.into_bytes());
        self.channel.send(&bytes, &[])
    }

    /// The formats of an offer. None if there is a newer one, and another event
    /// says so.
    pub fn formats(&self, kind: Kind, offer: u32) -> Option<Vec<String>> {
        let at = OFFERS_AT + kind as usize * OFFER;
        if offer == 0 || self.events.load(at) != offer {
            return None;
        }
        let length = (self.events.load(at + 1) as usize).min(OFFER_BYTES);
        let mut bytes: Vec<u8> =
            (0..length.div_ceil(4)).flat_map(|i| self.events.load(at + 2 + i).to_le_bytes()).collect();
        bytes.truncate(length);
        if self.events.load(at) != offer {
            return None;
        }
        String::from_utf8(bytes).ok().map(|t| t.lines().map(Into::into).collect())
    }

    /// Have what is offered sent to a pipe. If that isn't possible, it closes.
    pub fn paste(&self, offer: u32, format: &str, to: &Handle) -> Result<()> {
        let mut bytes = request_bytes(PASTE, offer, 0);
        bytes.extend(format.as_bytes().iter().take(OFFER_BYTES));
        self.channel.send(&bytes, &[to])
    }

    pub fn accept(&self, offer: u32, action: u32) -> Result<()> {
        self.channel.send(&request_bytes(ACCEPT, offer, action), &[])
    }

    pub fn finish(&self, offer: u32, action: u32) -> Result<()> {
        self.channel.send(&request_bytes(FINISH, offer, action), &[])
    }

    /// Change what the pointer looks like while it is on this layer's windows.
    /// It is an arrow again whenever it comes to another window.
    pub fn pointer(&self, shape: Shape) -> Result<()> {
        self.channel.send(&request_bytes(POINTER, shape as u32, 0), &[])
    }

    /// Use the first pixels of a buffer, with transparency. They are copied. No
    /// side may be more than [`MAX_CURSOR`].
    pub fn pointer_image(&self, buffer: u32, size: (u32, u32), hot: (u32, u32)) -> Result<()> {
        let arg = u32::from_le_bytes([size.0, size.1, hot.0, hot.1].map(|v| v.min(MAX_CURSOR) as u8));
        self.channel.send(&request_bytes(POINTER_IMAGE, buffer, arg), &[])
    }

    /// Somebody who wants what this layer has offered. Look after each round of
    /// events.
    pub fn next_paste(&mut self) -> Option<Paste> {
        self.pastes.pop_front()
    }

    /// The next event. Call until None before waiting on [`Client::source`].
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        loop {
            match self.channel.recv()? {
                Received::Message(bytes, mut handles) => {
                    let head = bytes.split_at_checked(12).map(|(h, t)| (words(h), t));
                    let Some((head, format)) = head.filter(|_| handles.len() == 1) else { continue };
                    if let ([PASTE, kind, source], Ok(format)) = (&head[..], String::from_utf8(format.into())) {
                        let Some(kind) = Kind::new(*kind) else { continue };
                        self.pastes.push_back(Paste { kind, source: *source, format, to: handles.remove(0) });
                    }
                }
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
            if let Some(event) = event {
                self.let_go(event);
                return Ok(Some(event));
            }
        }
        self.take_back()?;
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
            content: 60,
            changed: Area { x: 64, y: 65, w: 66, h: 67 },
            inlay: Some(Inlay { buffer: 61, x: 62, y: 63, alpha: true }),
            alpha: true,
            geometry: area(10),
            input: area(20),
            popup,
            owner: None,
            shell: Some(Shell { level: Level::Overlay, x: -3, y: 4, keyboard: true }),
            place: Some(Place { x: -5, y: 6, count: 7 }),
            passive: true,
            above: true,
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
    fn graphics_memory_is_kept_as_long_as_it_shows() {
        let (mut s, mut c) = pair();
        let layout = Layout { width: 3, height: 2, offset: 8, stride: 16 };
        let memory = Rc::new(GraphicsMemory::plain(layout).unwrap());
        let n = c.lend(&memory).unwrap().unwrap();
        assert_eq!(c.lend(&memory).unwrap(), Some(n));
        let Some(Request::Lend { buffer, memory: same }) = s.next_request().unwrap() else { panic!() };
        assert_eq!((buffer, same.layout()), (n, layout));
        assert!(s.next_request().unwrap().is_none());

        let app = Rc::downgrade(&memory);
        c.keep(4, 1, Some(memory));
        c.keep(4, 2, None);
        for (serial, there) in [(1, true), (2, false)] {
            assert!(s.push(Event::Presented { window: 4, serial }));
            while c.next_event().unwrap().is_some() {}
            assert_eq!(app.upgrade().is_some(), there);
        }
        assert!(matches!(s.next_request().unwrap(), Some(Request::Detach { buffer }) if buffer == n));
        assert!(c.kept.is_empty());
        // Lines that overlap or don't fit.
        for (stride, height) in [(11, 2), (16, 3)] {
            let handle = same.to_send().unwrap();
            assert!(GraphicsMemory::receive(handle, Layout { stride, height, ..layout }).is_err());
        }
    }

    #[test]
    fn offers() {
        let (mut s, mut c) = pair();
        let names = ["text/plain", "a\nb", "", "x"].map(String::from);
        c.offer(Kind::Selected, 7, &names).unwrap();
        let Some(Request::Offer { kind: Kind::Selected, source: 7, formats }) = s.next_request().unwrap() else {
            panic!()
        };
        assert!(s.offer(Kind::Selected, 9, 0, &formats));
        assert_eq!(c.next_event().unwrap(), Some(Event::Offer { kind: Kind::Selected, offer: 9, source: 0 }));
        assert_eq!(c.formats(Kind::Selected, 9).unwrap(), ["text/plain", "x"]);
        assert!(c.formats(Kind::Selected, 8).is_none() && c.formats(Kind::Copied, 0).is_none());
        // Too many are cut between two.
        assert!(s.offer(Kind::Copied, 10, 0, &["12345"; 5000].join("\n")));
        let some = c.formats(Kind::Copied, 10).unwrap();
        assert!(some.len() > 1000 && some.iter().all(|f| f == "12345"));

        let (_, to) = bwos::pipe().unwrap();
        let to = to.into_handle();
        c.paste(9, "x", &to).unwrap();
        assert!(matches!(s.next_request().unwrap(), Some(Request::Paste { offer: 9, format, .. }) if format == "x"));
        s.paste(Kind::Copied, 3, "y", &to);
        assert_eq!(c.next_event().unwrap(), Some(Event::Offer { kind: Kind::Copied, offer: 10, source: 0 }));
        assert!(matches!(c.next_paste(), Some(p) if (p.source, &p.format[..]) == (3, "y")));
        c.pointer_image(5, (32, 128), (1, 2)).unwrap();
        let r = s.next_request().unwrap();
        assert!(matches!(r, Some(Request::PointerImage { buffer: 5, size: (32, 128), hot: (1, 2) })));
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
