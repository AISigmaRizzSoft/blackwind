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
//!
//! This crate is only the interface: what things are called, and how they look on the way. Both ends are in
//! `libbwwm.so`, from the folder `shared`.
#![recursion_limit = "512"]
pub mod abi;
pub mod changes;
pub mod monitors;
pub mod output;
#[cfg(target_os = "linux")]
pub mod scene;

use bw_abi::{In, Keep, Keepsake, Kept, Out, State};
use bwos::gpu::{GraphicsMemory, Layout};
pub use bwos::Touch;
use bwos::{Elsewhere, Handle, Source};
use std::any::Any;
use std::io::{Error, ErrorKind, Result};
use std::rc::Rc;
use wire::*;

pub const VERSION: u32 = 9;
pub const MAX_WINDOWS: usize = 256;
/// For how long an app may still copy something after its window closed.
pub const COPIES_AFTER: std::time::Duration = std::time::Duration::from_secs(2);
/// With no formats and this as the source, a layer that [watches the clipboard](Request::WatchClipboard) clears it,
/// whoever offered what is there.
pub const ANY_SOURCE: u32 = u32::MAX;
/// Most buffers a layer may have attached, and their total size.
pub const MAX_BUFFERS: usize = 1024;
pub const MAX_BUFFER_WORDS: usize = 512 << 20; // 2 GiB
/// Most pictures in graphics memory that a layer may pass on. They don't count as
/// buffers.
pub const MAX_LENT: usize = 256;
pub const MAX_SIZE: u32 = 8192;
/// The same for the screen that all monitors are on. X11 can't count further.
pub const MAX_SCREEN: u32 = 32767;

/// Where things are in the two memories, and what messages are called. For the two ends in the library.
#[doc(hidden)]
pub mod wire {
    use bwos::gpu::Layout;

    pub const MAGIC: u32 = 0x4d57_5742;
    pub const HEADER: usize = 8;
    pub const RECORD: usize = 69;
    pub const TITLE_AT: usize = 18;
    pub const APP_AT: usize = TITLE_AT + TITLE_BYTES / 4;
    /// Length of the app name, then level and position of shell windows, then where
    /// other windows want to be and how often they said so.
    pub const MORE_AT: usize = APP_AT + TITLE_BYTES / 4;
    /// After that: which version of the pixels it is, the inlay, what changed, and the
    /// smallest and the largest size.
    pub const CONTENT_AT: usize = MORE_AT + 7;
    pub const TITLE_BYTES: usize = 64;
    /// Room for everything a layer can cause by itself: a few events for each of
    /// its windows, if it waits for the answers.
    pub const EVENTS: u32 = 4096;
    /// Pointer movement is dropped when this much is waiting.
    pub const EVENTS_BEHIND: u32 = 128;
    pub const EVENT: usize = 8;
    /// After the events: the formats of each kind of offer. First the number of the
    /// offer, or zero while it is being written, then the length.
    pub const OFFERS_AT: usize = HEADER + EVENTS as usize * EVENT;
    pub const OFFER: usize = 2 + OFFER_BYTES / 4;
    /// Room for the names of all formats of an offer. More are cut off.
    pub const OFFER_BYTES: usize = 8192;

    pub const USED: u32 = 1;
    pub const ALPHA: u32 = 2;
    pub const POPUP: u32 = 4;
    pub const SHELL: u32 = 8;
    pub const KEYBOARD: u32 = 16;
    pub const OWNED: u32 = 32;
    pub const PASSIVE: u32 = 64;
    pub const ABOVE: u32 = 128;
    pub const PLACED: u32 = 256;
    pub const INLAY: u32 = 512;
    pub const INLAY_ALPHA: u32 = 1024;
    pub const GRIP: u32 = 2048;
    /// The edge is in the four bits from here.
    pub const HIDES_AT: u32 = 12;
    pub const HELD: u32 = 1 << 16;

    pub const COMMIT: u32 = 1;
    pub const ATTACH: u32 = 2;
    pub const DETACH: u32 = 3;
    pub const MOVE: u32 = 4;
    pub const RESIZE: u32 = 5;
    pub const SET_STATE: u32 = 6;
    pub const REMOVE: u32 = 7;
    pub const OFFER_THIS: u32 = 8;
    pub const PASTE: u32 = 9;
    pub const ACCEPT: u32 = 10;
    pub const FINISH: u32 = 11;
    pub const POINTER: u32 = 12;
    pub const POINTER_IMAGE: u32 = 13;
    pub const ACTIVATE: u32 = 14;
    pub const ORDER: u32 = 15;
    pub const LEND: u32 = 16;
    /// To the layer, with a handle: the events are in this memory from now on, also those that it hasn't read yet.
    pub const EVENTS_HERE: u32 = 17;
    /// With a handle, or without one to take the icon away.
    pub const ICON: u32 = 18;
    pub const WATCH_CLIPBOARD: u32 = 19;
    pub const WATCH_MOTION: u32 = 20;
    pub const HOLD: u32 = 21;
    pub const SHIFT_POINTER: u32 = 22;
    pub const STAY_AWAKE: u32 = 23;
    pub const WATCH_USE: u32 = 24;
    pub const TAKE_KEYS: u32 = 25;

    /// Where the memory with the events says which of these the compositor knows. Older ones have 0 there, and would drop
    /// a layer for such a request.
    pub const KNOWS_AT: usize = 3;
    pub const KNOWS_ICONS: u32 = 1;
    /// Each knows all before it.
    pub const KNOWS_CLIPBOARD_TOOLS: u32 = 2;
    pub const KNOWS_HOLDING: u32 = 3;
    pub const KNOWS_USE: u32 = 4;
    pub const KNOWS_KEYS: u32 = 5;

    pub fn words(bytes: &[u8]) -> Vec<u32> {
        bytes.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
    }

    /// How a picture is arranged, in messages.
    pub fn layout_words(l: Layout) -> [u32; 4] {
        [l.width, l.height, l.offset, l.stride].map(|v| u32::try_from(v).unwrap_or(u32::MAX))
    }

    pub fn layout_from(w: [u32; 4]) -> Layout {
        let [width, height, offset, stride] = w.map(|v| v as usize);
        Layout { width, height, offset, stride }
    }
}

/// Window states, combined with `|`.
pub const MAXIMIZED: u32 = 1;
pub const FULLSCREEN: u32 = 2;
/// The user is dragging an edge.
pub const RESIZING: u32 = 4;
/// Only in requests: hide the window until the user wants it back.
pub const MINIMIZED: u32 = 8;
/// Only from the compositor: the window shares the room with others next to it, so it
/// should have exactly this size, and needs no shadow.
pub const TILED: u32 = 16;

/// Edges, combined with `|`.
pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

/// Part of a window, in its own pixels.
#[stabby::stabby]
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
#[stabby::stabby]
#[repr(u8)]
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

    #[doc(hidden)]
    pub fn new(n: u32) -> Option<Kind> {
        Kind::ALL.get(n as usize).copied()
    }
}

/// What to do with something dragged. Zero is nothing.
pub const COPY: u32 = 1;
pub const MOVE_HERE: u32 = 2;
pub const ASK: u32 = 4;

/// What the pointer looks like.
#[stabby::stabby]
#[repr(u8)]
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

/// How a window [holds](Request::Hold) the pointer.
#[stabby::stabby]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// It stays in the area.
    Inside,
    /// It doesn't move at all, once it is in the area.
    Still,
}

impl Hold {
    #[doc(hidden)]
    pub const ALL: [Hold; 2] = [Hold::Inside, Hold::Still];
}

/// How far a mouse has moved, in parts of a pixel of which there are [`FINE`].
#[stabby::stabby]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Motion {
    /// With acceleration, like the pointer.
    pub x: i32,
    pub y: i32,
    /// Without, as the device said it.
    pub raw_x: i32,
    pub raw_y: i32,
}

/// The scale and the angles of [`Gesture::Turn`] have this many parts.
pub const WHOLE: i32 = 1 << 16;

/// What fingers do on a touchpad, in this order. There is never more than one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Begin {
        touch: Touch,
        fingers: u32,
    },
    /// Only for a pinch, and right before its [`Gesture::Move`]: how far apart the fingers are compared to the beginning,
    /// and by how many degrees they turned clockwise since the last time.
    Turn {
        scale: u32,
        angle: i32,
    },
    /// By how much their middle moved. Not when they rest.
    Move(Motion),
    /// If it was cancelled, nothing should come of it.
    End {
        cancelled: bool,
    },
}

impl Gesture {
    /// Which of these it is, and the rest.
    fn pack(self) -> (u32, [u32; 4]) {
        match self {
            Gesture::Begin { touch, fingers } => (0, [touch as u32, fingers, 0, 0]),
            Gesture::Turn { scale, angle } => (1, [scale, angle as u32, 0, 0]),
            Gesture::Move(m) => (2, [m.x, m.y, m.raw_x, m.raw_y].map(|v| v as u32)),
            Gesture::End { cancelled } => (3, [cancelled as u32, 0, 0, 0]),
        }
    }

    fn unpack(which: u32, [a, b, c, d]: [u32; 4]) -> Option<Gesture> {
        Some(match which {
            0 => {
                let touch = [Touch::Swipe, Touch::Pinch, Touch::Hold].into_iter().find(|t| *t as u32 == a)?;
                Gesture::Begin { touch, fingers: b }
            }
            1 => Gesture::Turn { scale: a, angle: b as i32 },
            2 => Gesture::Move(Motion { x: a as i32, y: b as i32, raw_x: c as i32, raw_y: d as i32 }),
            3 => Gesture::End { cancelled: a != 0 },
            _ => return None,
        })
    }
}

/// A pixel has this many parts in a [`Motion`].
pub const FINE: i32 = 256;

/// Largest side of a picture for the pointer.
pub const MAX_CURSOR: u32 = 128;

/// Largest side of a window's icon. Layers may have larger ones, which get smaller on the way.
pub const MAX_ICON: u32 = 64;

/// Where a part of the shell goes, from back to front. Ordinary windows are
/// above the desktop, and full screen ones above panels.
#[stabby::stabby]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Desktop,
    /// Ordinary windows stay clear of the edge of the screen that its long side
    /// is on, or of the panel that is there already.
    Panel,
    Overlay,
}

/// A window of the desktop shell. Its layer needs the `shell` grant.
#[stabby::stabby]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shell {
    /// Position of its geometry on screen.
    pub x: i32,
    pub y: i32,
    /// For a panel: the edge that it hides behind until the pointer is there, such as
    /// [`TOP`]. Windows can use its place then. 0 if it always shows.
    pub hides: u32,
    pub level: Level,
    /// Takes the keyboard when it opens. Others never get it.
    pub keyboard: bool,
    /// It hides later, and shows for now.
    pub held: bool,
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
#[stabby::stabby]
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
    /// The user can resize it by its edges, from just outside of them. For windows
    /// that have nothing of their own there.
    pub grip: bool,
    /// The smallest and the largest size of its geometry that make sense, or 0. If they are
    /// the same, it has only that one.
    pub least: (u32, u32),
    pub most: (u32, u32),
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

/// See [`Event::Locks`].
pub const CAPS_LOCK: u32 = 1;
pub const NUM_LOCK: u32 = 2;
pub const SCROLL_LOCK: u32 = 4;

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
    /// A mouse was moved while the pointer is on this window, even if the pointer can't move. Comes before
    /// [`Event::PointerMove`], and only to layers that [asked](Request::WatchMotion).
    Motion {
        window: u32,
        by: Motion,
    },
    /// The window holds the pointer now, or doesn't any more. It may again later. See [`Request::Hold`].
    Holding {
        window: u32,
        on: bool,
    },
    /// The answer to [`Request::ShiftPointer`]: how far the pointer went. What comes after this counts from there.
    PointerShifted {
        window: u32,
        x: i32,
        y: i32,
    },
    /// This many milliseconds ago the user did something, with any app. Comes about once a second while the user does,
    /// and only to layers that [asked](Request::WatchUse). `awake` is whether something keeps the screen from locking,
    /// such as a film. Then this also comes when that changes. Older compositors never say so.
    Used {
        ago: u32,
        awake: bool,
    },
    /// Whether this window gets all keys while it has the keyboard, or whether the user doesn't want that. The answer to
    /// [`Request::TakeKeys`], and comes again when the user changes it.
    Keys {
        window: u32,
        on: bool,
    },
    /// Only to the shell: the user should know that this window gets all keys, or that it doesn't any more.
    KeysTaken {
        id: u32,
        on: bool,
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
    /// Fingers do something on a touchpad. It goes to the window that the pointer is on when it begins, and the rest of
    /// it does too, wherever the pointer is then. The end comes even if the window is gone.
    Gesture {
        window: u32,
        what: Gesture,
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
    /// One of the monitors, and where on the screen it is. All are sent at first, and
    /// again when one changes. The first one is the main one. See
    /// [`monitors::Monitors`], which keeps track of these.
    Monitor {
        number: u32,
        count: u32,
        /// See [`monitors::id_of`].
        id: u32,
        area: Area,
    },
    /// Size of the screen that all monitors are on. Sent after the monitors.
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
    /// For the shell: the user wants a terminal.
    Terminal,
    /// For the screenshot tool: the user wants a picture of the screen.
    Screenshot,
    /// For the clipboard history: the user wants to see it, with the pointer here on the screen.
    History {
        x: i32,
        y: i32,
    },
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
    /// The part of a monitor that isn't taken by panels. Sent after the monitors,
    /// and when it changes.
    Workspace {
        monitor: u32,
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
    /// Which locks are on: [`CAPS_LOCK`], [`NUM_LOCK`] and [`SCROLL_LOCK`]. The compositor
    /// keeps track of them for all layers. Sent at first and when it changes, after the key.
    Locks {
        on: u32,
    },
    /// For the program that unlocks the screen: it is locked, or isn't any more. Only
    /// windows of that program show while it is, and only then.
    Locked {
        locked: bool,
    },
}

impl Event {
    #[doc(hidden)]
    pub fn pack(self) -> [u32; 6] {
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
            Event::Workspace { monitor, x, y, width, height } => [28, monitor, x as u32, y as u32, width, height],
            Event::Direct { direct } => [29, 0, direct as u32, 0, 0, 0],
            Event::Terminal => [32, 0, 0, 0, 0, 0],
            Event::Screenshot => [34, 0, 0, 0, 0, 0],
            Event::History { x, y } => [39, 0, x as u32, y as u32, 0, 0],
            Event::Locked { locked } => [31, 0, locked as u32, 0, 0, 0],
            Event::Locks { on } => [33, 0, on, 0, 0, 0],
            Event::Motion { window, by } => [35, window, by.x as u32, by.y as u32, by.raw_x as u32, by.raw_y as u32],
            Event::Holding { window, on } => [36, window, on as u32, 0, 0, 0],
            Event::PointerShifted { window, x, y } => [37, window, x as u32, y as u32, 0, 0],
            Event::Used { ago, awake } => [38, 0, ago, awake as u32, 0, 0],
            Event::Keys { window, on } => [40, window, on as u32, 0, 0, 0],
            Event::KeysTaken { id, on } => [41, 0, id, on as u32, 0, 0],
            Event::Gesture { window, what } => {
                let (which, [a, b, c, d]) = what.pack();
                [42 + which, window, a, b, c, d]
            }
            Event::Monitor { number, count, id, area: a } => [30, number << 16 | count, a.x, a.y, a.w << 16 | a.h, id],
        }
    }

    #[doc(hidden)]
    pub fn unpack([kind, window, a, b, c, d]: [u32; 6]) -> Option<Event> {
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
            28 => Event::Workspace { monitor: window, x: a as i32, y: b as i32, width: c, height: d },
            29 => Event::Direct { direct: a != 0 },
            30 => {
                let area = Area { x: a, y: b, w: c >> 16, h: c & 0xffff };
                Event::Monitor { number: window >> 16, count: window & 0xffff, id: d, area }
            }
            31 => Event::Locked { locked: a != 0 },
            33 => Event::Locks { on: a },
            32 => Event::Terminal,
            34 => Event::Screenshot,
            35 => {
                let [x, y, raw_x, raw_y] = [a, b, c, d].map(|v| v as i32);
                Event::Motion { window, by: Motion { x, y, raw_x, raw_y } }
            }
            36 => Event::Holding { window, on: a != 0 },
            37 => Event::PointerShifted { window, x: a as i32, y: b as i32 },
            38 => Event::Used { ago: a, awake: b != 0 },
            39 => Event::History { x: a as i32, y: b as i32 },
            40 => Event::Keys { window, on: a != 0 },
            41 => Event::KeysTaken { id: a, on: b != 0 },
            42..=45 => Event::Gesture { window, what: Gesture::unpack(kind - 42, [a, b, c, d])? },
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
    #[doc(hidden)]
    pub fn pack(self) -> u32 {
        match self {
            Order::Back => u32::MAX,
            Order::Front => u32::MAX - 1,
            Order::Behind(w) => w,
        }
    }

    #[doc(hidden)]
    pub fn unpack(n: u32) -> Order {
        [Order::Back, Order::Front].into_iter().find(|o| o.pack() == n).unwrap_or(Order::Behind(n))
    }
}

impl Record {
    /// As words, with room for the counter at the beginning.
    #[doc(hidden)]
    pub fn pack(&self) -> [u32; RECORD] {
        let mut out = [0; RECORD];
        let shell = self.shell.map_or(0, |s| {
            SHELL | (s.keyboard as u32 * KEYBOARD) | (s.hides & 15) << HIDES_AT | (s.held as u32 * HELD)
        });
        out[1] = USED
            | (self.alpha as u32 * ALPHA)
            | (self.popup.is_some() as u32 * POPUP)
            | (self.owner.is_some() as u32 * OWNED)
            | (self.place.is_some() as u32 * PLACED)
            | (self.passive as u32 * PASSIVE)
            | (self.above as u32 * ABOVE)
            | (self.grip as u32 * GRIP)
            | (self.inlay.is_some() as u32 * INLAY)
            | (self.inlay.is_some_and(|i| i.alpha) as u32 * INLAY_ALPHA)
            | shell;
        let mut write_text = |to: usize, text: &str| {
            // Cut at a character boundary.
            let mut n = text.len().min(TITLE_BYTES);
            while !text.is_char_boundary(n) {
                n -= 1;
            }
            let mut bytes = [0; TITLE_BYTES];
            bytes[..n].copy_from_slice(&text.as_bytes()[..n]);
            out[to..].iter_mut().zip(bytes.as_chunks().0).for_each(|(o, b)| *o = u32::from_le_bytes(*b));
            n as u32
        };
        let (title, app) = (write_text(TITLE_AT, &self.title), write_text(APP_AT, &self.app));
        let p = self.popup.unwrap_or(Popup { parent: self.owner.unwrap_or(0), x: 0, y: 0 });
        let head = [self.width, self.height, self.buffer, self.serial, title, p.parent, p.x as u32, p.y as u32];
        let areas = [self.geometry, self.input].into_iter().flat_map(|a| [a.x, a.y, a.w, a.h]);
        out[2..].iter_mut().zip(head.into_iter().chain(areas)).for_each(|(o, w)| *o = w);
        let s =
            self.shell.unwrap_or(Shell { level: Level::Desktop, x: 0, y: 0, keyboard: false, hides: 0, held: false });
        let at = self.place.unwrap_or(Place { x: 0, y: 0, count: 0 });
        let inlay = self.inlay.map_or([0; 3], |i| [i.buffer, i.x, i.y]);
        let c = self.changed;
        let more = [app, s.level as u32, s.x as u32, s.y as u32, at.x as u32, at.y as u32, at.count, self.content]
            .into_iter()
            .chain(inlay)
            .chain([c.x, c.y, c.w, c.h])
            .chain([self.least.0, self.least.1, self.most.0, self.most.1]);
        out[MORE_AT..].iter_mut().zip(more).for_each(|(o, w)| *o = w);
        out
    }

    /// Not checked, but whatever is in there makes some record. None if it isn't used.
    #[doc(hidden)]
    pub fn unpack(copy: &[u32; RECORD]) -> Option<Record> {
        if copy[1] & USED == 0 {
            return None;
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
            hides: copy[1] >> HIDES_AT & 15,
            held: copy[1] & HELD != 0,
        };
        let area = |i: usize| Area { x: copy[i], y: copy[i + 1], w: copy[i + 2], h: copy[i + 3] };
        let popup = Popup { parent: copy[7], x: copy[8] as i32, y: copy[9] as i32 };
        let popup = (copy[1] & POPUP != 0).then_some(popup);
        let [content, buffer, x, y, cx, cy, w, h, least_w, least_h, most_w, most_h] =
            std::array::from_fn(|i| copy[CONTENT_AT + i]);
        let changed = Area { x: cx, y: cy, w, h };
        let inlay = Inlay { buffer, x, y, alpha: copy[1] & INLAY_ALPHA != 0 };
        Some(Record {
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
            grip: copy[1] & GRIP != 0,
            least: (least_w, least_h),
            most: (most_w, most_h),
            app: text(APP_AT, length),
            title: text(TITLE_AT, copy[6]),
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
        /// Of [`bwos::SharedMemory`]
        memory: Handle,
    },
    /// The same with memory that an app got from the graphics card.
    Lend {
        buffer: u32,
        memory: Handle,
        layout: Layout,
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
    /// The app's own icon for this window: a square with this side, 0xAARRGGBB, premultiplied. None is for no icon.
    Icon {
        window: u32,
        icon: Option<(u32, Handle)>,
    },
    /// The layer has apps that are tools for the clipboard. From now on it hears of all that is copied or selected,
    /// and may paste, replace and clear that while other apps are in use. Not what is dragged, and nothing is pasted
    /// while the screen is locked.
    WatchClipboard,
    /// Whether the layer wants each [`Event::Motion`].
    WatchMotion {
        on: bool,
    },
    /// Keep the pointer in this part of a window's pixels. That begins once the window has the keyboard and the pointer
    /// is there, and [ends](Event::Holding) whenever something else gets the keyboard, so that the user can always get
    /// out. Each layer can have one of these. None ends it.
    Hold {
        window: u32,
        hold: Option<(Hold, Area)>,
    },
    /// Move the pointer this far, which has to be from and to a place on this window, and only while its app has the
    /// keyboard. The answer is [`Event::PointerShifted`] in any case.
    ///
    /// This isn't about a place, since the user may have moved it meanwhile.
    ShiftPointer {
        window: u32,
        by: (i32, i32),
    },
    /// Whether the screen shouldn't lock by itself as long as this window can be seen, such as for a film.
    StayAwake {
        window: u32,
        on: bool,
    },
    /// Whether the layer wants each [`Event::Used`]. One comes right away.
    WatchUse {
        on: bool,
    },
    /// Whether this window wants all keys while it has the keyboard, also those of our shortcuts, such as for a virtual
    /// machine. The user can always take them back. Answered with [`Event::Keys`] if it does.
    TakeKeys {
        window: u32,
        on: bool,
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

impl Request {
    /// From a message: its kind and two numbers, then a text or more numbers, and what came along. An error means that
    /// the layer is misbehaving.
    fn unpack([kind, id, arg]: [u32; 3], text: &[u8], handle: Option<Handle>) -> Result<Request> {
        let bad = || Error::new(ErrorKind::InvalidData, "bad request");
        let utf8 = || String::from_utf8(text.into()).map_err(|_| bad());
        Ok(match (kind, handle) {
            (COMMIT, None) => Request::Commit { window: id },
            (REMOVE, None) => Request::Remove { window: id },
            (ATTACH, Some(memory)) => Request::Attach { buffer: id, memory },
            (LEND, Some(memory)) => {
                let layout = words(text)[..].try_into().map_err(|_| bad())?;
                Request::Lend { buffer: id, memory, layout: layout_from(layout) }
            }
            (DETACH, None) => Request::Detach { buffer: id },
            (MOVE, None) => Request::Move { window: id },
            (RESIZE, None) => Request::Resize { window: id, edges: arg },
            (SET_STATE, None) => Request::SetState { window: id, state: arg },
            (OFFER_THIS, None) if arg != 0 => {
                Request::Offer { kind: Kind::new(id).ok_or_else(bad)?, source: arg, formats: utf8()? }
            }
            (PASTE, Some(to)) => Request::Paste { offer: id, format: utf8()?, to },
            (ACCEPT, None) => Request::Accept { offer: id, action: arg },
            (FINISH, None) => Request::Finish { offer: id, action: arg },
            (POINTER, None) => Request::Pointer(*Shape::ALL.get(id as usize).ok_or_else(bad)?),
            (POINTER_IMAGE, None) => {
                let [w, h, x, y] = arg.to_le_bytes().map(u32::from);
                Request::PointerImage { buffer: id, size: (w, h), hot: (x, y) }
            }
            (ACTIVATE, None) => Request::Activate { window: id },
            (ORDER, None) => Request::Order { window: id, order: Order::unpack(arg) },
            (ICON, memory) => Request::Icon { window: id, icon: memory.map(|m| (arg, m)) },
            (WATCH_CLIPBOARD, None) => Request::WatchClipboard,
            (WATCH_MOTION, None) => Request::WatchMotion { on: arg != 0 },
            (HOLD, None) if arg == 0 => Request::Hold { window: id, hold: None },
            (HOLD, None) => {
                let hold = *Hold::ALL.get(arg as usize - 1).ok_or_else(bad)?;
                let [x, y, w, h] = words(text)[..].try_into().map_err(|_| bad())?;
                Request::Hold { window: id, hold: Some((hold, Area { x, y, w, h })) }
            }
            (SHIFT_POINTER, None) => {
                let [y] = words(text)[..].try_into().map_err(|_| bad())?;
                Request::ShiftPointer { window: id, by: (arg as i32, y as i32) }
            }
            (STAY_AWAKE, None) => Request::StayAwake { window: id, on: arg != 0 },
            (WATCH_USE, None) => Request::WatchUse { on: arg != 0 },
            (TAKE_KEYS, None) => Request::TakeKeys { window: id, on: arg != 0 },
            _ => return Err(bad()),
        })
    }
}

/// Reading a window record.
#[derive(Debug, PartialEq, Eq)]
// It never lives long, and never in a list.
#[allow(clippy::large_enum_variant)]
pub enum Slot {
    Unused,
    /// The layer is writing it right now. Another commit will follow.
    Busy,
    Used(Record),
}

/// The compositor's end of one layer.
pub struct Server {
    /// In the shared library
    raw: *mut (),
    source: Elsewhere,
}

impl Drop for Server {
    fn drop(&mut self) {
        (abi::functions().drop_server)(self.raw)
    }
}

impl Server {
    /// Create the memories, and the handles to give to the layer.
    pub fn new() -> Result<(Server, Vec<Handle>)> {
        let new = (abi::functions().new_server)().result()?;
        let handles = new.handles();
        Ok((Server { raw: new.raw, source: Elsewhere::new(new.source) }, handles))
    }

    pub fn source(&self) -> &dyn Source {
        &self.source
    }

    /// The next request. An error means the layer is gone or misbehaving, and
    /// should be dropped.
    pub fn next_request(&self) -> Result<Option<Request>> {
        let Some(asked) = self.receive()? else { return Ok(None) };
        let (head, text, handle) = asked.parts();
        Request::unpack(head, &text, handle).map(Some)
    }
}

/// The layer goes on with the next version of the compositor and doesn't notice.
impl Keep for Server {
    fn write(&self, out: &mut Out) -> State {
        let n = (abi::functions().keep_server)(self.raw);
        let (handles, rest) = n.split_at(abi::SERVER_HANDLES);
        State::List(vec![
            State::List(handles.iter().map(|n| out.handle(*n)).collect()),
            State::List(rest.iter().map(|n| State::Number(*n)).collect()),
        ])
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let [handles, rest] = state.list()? else { return Err("not a layer".into()) };
        let handles = handles.list()?.iter().map(|h| from.handle(h)).collect::<std::result::Result<Vec<_>, _>>()?;
        let numbers = handles.into_iter().map(Handle::into_number).map(Ok);
        let numbers = numbers.chain(rest.list()?.iter().map(State::number)).collect::<std::result::Result<_, _>>()?;
        let new = (abi::functions().resume_server)(numbers).result().map_err(|e| e.to_string())?;
        Ok(Server { raw: new.raw, source: Elsewhere::new(new.source) })
    }
}

/// Like in the protocol, whose version has to be the same anyway.
impl Keep for Record {
    fn write(&self, out: &mut Out) -> State {
        self.pack().write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        Record::unpack(&Keep::read(state, from)?).ok_or("a record isn't used".into())
    }
}

bw_abi::keep!(struct Area { x, y, w, h });

impl Keep for Hold {
    fn write(&self, out: &mut Out) -> State {
        (*self as u32).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        Hold::ALL.get(usize::read(state, from)?).copied().ok_or("not a way to hold the pointer".into())
    }
}

impl Keep for Shape {
    fn write(&self, out: &mut Out) -> State {
        (*self as u32).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        Shape::ALL.get(usize::read(state, from)?).copied().ok_or("not a shape".into())
    }
}

bw_abi::keep!(struct Place { x, y, count });
bw_abi::keep!(
    enum Kind {
        Copied,
        Selected,
        Dragged,
    }
);

/// A layer's end.
pub struct Client {
    raw: *mut (),
    source: Elsewhere,
}

impl Drop for Client {
    fn drop(&mut self) {
        (abi::functions().drop_client)(self.raw)
    }
}

/// The next version of the layer goes on with the same windows. No event or paste may be waiting in here. Nor can there
/// be graphics memory yet, see [`Client::lend`] and [`Client::keep`].
impl Keep for Client {
    fn write(&self, out: &mut Out) -> State {
        (abi::functions().keep_client)(self.raw).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let new = (abi::functions().resume_client)(Kept::read(state, from)?).result().map_err(|e| e.to_string())?;
        Ok(Client { raw: new.raw, source: Elsewhere::new(new.source) })
    }
}

impl Client {
    pub fn new(handles: Vec<Handle>) -> Result<Client> {
        let new = (abi::functions().new_client)(handles.into_iter().map(Handle::into_number).collect()).result()?;
        Ok(Client { raw: new.raw, source: Elsewhere::new(new.source) })
    }

    pub fn source(&self) -> &dyn Source {
        &self.source
    }

    /// Pass graphics memory on, or find the number that it has got already. It
    /// can be used until nobody else has it any more. None if there is too much.
    pub fn lend(&mut self, memory: &Rc<GraphicsMemory>) -> Result<Option<u32>> {
        // The keepsake makes sure that nothing else gets this address meanwhile.
        let at = Rc::as_ptr(memory) as usize;
        match self.lent(at) {
            Some(n) => Ok(Some(n)),
            None => self.lend_new(at, &memory.to_send()?, memory.layout(), Keepsake::weak(memory)),
        }
    }

    /// Keep something until this window, which gets this serial now, shows
    /// another one. That is how to know when an app may use its memory again.
    pub fn keep(&mut self, window: usize, serial: u32, thing: Option<Rc<dyn Any>>) {
        self.keep_it(window, serial, thing.map(Keepsake::strong));
    }
}
