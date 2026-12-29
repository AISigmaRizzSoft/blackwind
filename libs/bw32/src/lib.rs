// SPDX-License-Identifier: MIT
//! How win32 programs talk to `bw-win32`, the layer for their windows.
//!
//! This speaks win32's language: windows are known by the number in their
//! handle, and described by their styles, owner, and window and client
//! rectangles in screen coordinates. Whoever provides the win32 API, such as
//! Wine with our driver, keeps loading programs, sending messages and drawing.
//! The layer decides where that ends up on the desktop.
//!
//! Every process has its own connection, and several can belong to one
//! *session*, whose windows know each other: one Wine prefix, for example. The
//! first gets a secret number, which the others have to show.
//!
//! Only top-level windows are known here. What is inside them is up to the
//! program.
//!
//! This crate is only the interface: the messages, and what calls `libbw32.so`, which is made from the folder
//! `shared`. That library also has functions for C.
#![recursion_limit = "512"]
pub mod abi;
mod client;
pub mod keyboard;
mod wire;

pub use client::{socket_path, Client, Frame};
pub use keyboard::{Held, Keys, Typed};
use std::io::{Error, ErrorKind, Result};
use wire::{Reader, Writer};

pub const VERSION: u32 = 2;
/// How many monitors there can be besides the main one
pub const MAX_OTHERS: usize = 15;
/// Largest side of an icon.
pub const MAX_ICON: u32 = 256;
/// What a layer may know besides what all of this version do, for [`Notice::Welcome`].
pub const KNOWS_ICONS: u32 = 1;
/// Longest title and longest list of rectangles or formats, in bytes.
pub const MAX_TEXT: usize = 1024;
pub const MAX_RECTS: usize = 2048;
pub const MAX_FORMATS: usize = 64;

/// Window styles that matter here, with win32's numbers.
pub mod style {
    pub const POPUP: u32 = 0x8000_0000;
    pub const MINIMIZE: u32 = 0x2000_0000;
    pub const VISIBLE: u32 = 0x1000_0000;
    pub const DISABLED: u32 = 0x0800_0000;
    pub const MAXIMIZE: u32 = 0x0100_0000;
    /// Both bits.
    pub const CAPTION: u32 = 0x00c0_0000;
    pub const SYSMENU: u32 = 0x0008_0000;
    pub const THICKFRAME: u32 = 0x0004_0000;
    pub const MINIMIZEBOX: u32 = 0x0002_0000;
    pub const MAXIMIZEBOX: u32 = 0x0001_0000;
}

/// The same for extended styles.
pub mod ex_style {
    pub const TOPMOST: u32 = 8;
    pub const TRANSPARENT: u32 = 0x20;
    pub const TOOLWINDOW: u32 = 0x80;
    pub const APPWINDOW: u32 = 0x4_0000;
    pub const LAYERED: u32 = 0x8_0000;
    pub const NOACTIVATE: u32 = 0x0800_0000;
}

/// Where a window can go in [`Request::Stack`], besides behind another one.
pub const STACK_FRONT: u32 = 0;
pub const STACK_BACK: u32 = 1;

#[stabby::stabby]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect { left, top, right: left.saturating_add(width), bottom: top.saturating_add(height) }
    }

    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    pub fn moved(&self, x: i32, y: i32) -> Rect {
        Rect {
            left: self.left.saturating_add(x),
            top: self.top.saturating_add(y),
            right: self.right.saturating_add(x),
            bottom: self.bottom.saturating_add(y),
        }
    }

    pub fn meet(&self, o: &Rect) -> Rect {
        Rect {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.min(o.right),
            bottom: self.bottom.min(o.bottom),
        }
    }

    pub fn join(&self, o: &Rect) -> Rect {
        match (self.is_empty(), o.is_empty()) {
            (true, _) => *o,
            (_, true) => *self,
            _ => Rect {
                left: self.left.min(o.left),
                top: self.top.min(o.top),
                right: self.right.max(o.right),
                bottom: self.bottom.max(o.bottom),
            },
        }
    }

    /// Whether all of the other one is inside.
    pub fn covers(&self, o: &Rect) -> bool {
        self.left <= o.left && self.top <= o.top && self.right >= o.right && self.bottom >= o.bottom
    }
}

/// One of several monitors
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    pub area: Rect,
    /// The part without panels
    pub work: Rect,
}

/// All about a top-level window but its text and pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub owner: u32,
    pub style: u32,
    pub ex_style: u32,
    /// All of it, and the part inside its frame, on screen.
    pub window: Rect,
    pub client: Rect,
    /// How thick win32 makes the frame of a window with these styles: at the top
    /// with the caption, and on the other sides. The client part of windows that
    /// draw their own starts further out.
    pub frame_top: u32,
    pub frame_side: u32,
    /// The last [`Notice::Configure`] that the window has seen.
    pub seen: u32,
}

/// How a window with the layered style lets others show through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layered {
    /// For all of it. 255 is solid.
    pub alpha: u8,
    /// Pixels of this color, 0xRRGGBB, aren't there.
    pub key: Option<u32>,
    /// Every pixel has its own alpha, and its colors are multiplied with that.
    pub pixels: bool,
}

impl Default for Layered {
    fn default() -> Self {
        Layered { alpha: 255, key: None, pixels: false }
    }
}

/// What the user can do to a window by dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Move,
    /// By these edges, as in [`TOP`] and the others.
    Size(u32),
}

pub const TOP: u32 = 1;
pub const BOTTOM: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;

/// What the pointer looks like. Numbers are those of win32's own cursors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Nothing,
    /// IDC_ARROW and the others.
    Standard(u32),
    /// The first pixels of a memory that comes along, 0xAARRGGBB with colors
    /// multiplied, and which one points.
    Image {
        size: (u32, u32),
        hot: (u32, u32),
    },
}

/// What a program says.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// First of all. The session is zero for a new one. The name is that of the
    /// program, such as `notepad.exe`.
    Hello {
        version: u32,
        session: u64,
        name: String,
    },
    /// A window is new or has changed.
    Window {
        window: u32,
        state: State,
    },
    Destroy {
        window: u32,
    },
    Title {
        window: u32,
        text: String,
    },
    /// The parts of a window that are there, or None for all of it.
    Shape {
        window: u32,
        rects: Option<Vec<Rect>>,
    },
    Layered {
        window: u32,
        layered: Layered,
    },
    /// There are new pixels in this part. If the memory is new, it comes along.
    /// The program leaves it alone until [`Notice::Shown`].
    Show {
        window: u32,
        width: u32,
        height: u32,
        damage: Rect,
    },
    /// Put a window behind another one, or [`STACK_FRONT`] or [`STACK_BACK`].
    Stack {
        window: u32,
        after: u32,
    },
    /// The program wants this window to have the keyboard.
    Foreground {
        window: u32,
    },
    /// Let the user go on dragging a window that they hold a button on.
    Drag {
        window: u32,
        how: Drag,
    },
    Pointer(Pointer),
    /// Act as if the screen had this size, as old games ask for. Zero is the
    /// real one.
    Mode {
        width: u32,
        height: u32,
    },
    /// This connection takes care of the clipboard of the session.
    KeepClipboard,
    /// Something was copied. Predefined formats are written `#13`, and others go
    /// by their registered name.
    Copied {
        formats: Vec<String>,
    },
    /// Write what can be pasted to a pipe that comes along.
    Paste {
        format: String,
    },
    /// The icon of a window: the first pixels of a memory that comes along, like those of [`Pointer::Image`]. Without a
    /// size it has none. Only for layers that know [`KNOWS_ICONS`].
    Icon {
        window: u32,
        size: (u32, u32),
    },
}

/// Which state a window should be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    Normal,
    Maximized,
}

/// What the layer says.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// The answer to [`Request::Hello`].
    Welcome {
        session: u64,
        /// [`KNOWS_ICONS`], or zero from layers before that. They throw out who asks for what they don't know.
        knows: u32,
    },
    /// Size of the main monitor, which begins at 0, 0, and the part without
    /// panels. Before anything else, and when it changes.
    Screen {
        width: u32,
        height: u32,
        /// How large it can be, whatever [`Request::Mode`] says.
        real: (u32, u32),
        work: Rect,
        /// At most [`MAX_OTHERS`], somewhere around it.
        others: Vec<Monitor>,
    },
    /// What is on the keys.
    Keyboard(Keys),
    Focus {
        window: u32,
        focused: bool,
    },
    /// Positions are on screen.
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
    Wheel {
        window: u32,
        x: i32,
        y: i32,
    },
    /// Scan codes with a prefix are written like 0xe01d. The other number is the
    /// virtual key.
    Key {
        window: u32,
        scan: u32,
        key: u32,
        pressed: bool,
    },
    /// The user or the desktop wants the window like this. Win32's own frame is
    /// part of the rectangle.
    Configure {
        window: u32,
        rect: Rect,
        show: Show,
        /// The user is dragging an edge, by these.
        edges: u32,
        /// Goes into [`State::seen`].
        count: u32,
    },
    /// The user begins or ends moving or resizing it.
    Dragged {
        window: u32,
        began: bool,
    },
    Minimize {
        window: u32,
        minimized: bool,
    },
    /// The user pressed a button in the title bar: close, or maximize or restore.
    Close {
        window: u32,
    },
    /// The user is doing something elsewhere, so menus should go away.
    Cancel {
        window: u32,
    },
    /// The layer has copied the pixels of [`Request::Show`].
    Shown {
        window: u32,
    },
    /// Something can be pasted now that comes from elsewhere, or nothing.
    Clipboard {
        formats: Vec<String>,
    },
    /// Write what was copied to a pipe that comes along.
    Wanted {
        format: String,
    },
}

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "bad message")
}

fn formats(r: &mut Reader) -> Option<Vec<String>> {
    let n = r.word()? as usize;
    (n <= MAX_FORMATS).then(|| (0..n).map(|_| r.text()).collect()).flatten()
}

fn put_formats(w: &mut Writer, formats: &[String]) {
    w.word(formats.len().min(MAX_FORMATS) as u32);
    formats.iter().take(MAX_FORMATS).for_each(|f| w.text(f));
}

impl Request {
    pub fn pack(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Request::Hello { version, session, name } => {
                w.words(&[1, *version, *session as u32, (*session >> 32) as u32]);
                w.text(name);
            }
            Request::Window { window, state: s } => {
                w.words(&[2, *window, s.owner, s.style, s.ex_style]);
                w.rect(&s.window);
                w.rect(&s.client);
                w.words(&[s.frame_top, s.frame_side, s.seen]);
            }
            Request::Destroy { window } => w.words(&[3, *window]),
            Request::Title { window, text } => {
                w.words(&[4, *window]);
                w.text(text);
            }
            Request::Shape { window, rects } => {
                w.words(&[5, *window, rects.is_some() as u32]);
                let rects = rects.as_deref().unwrap_or(&[]);
                let rects = &rects[..rects.len().min(MAX_RECTS)];
                w.word(rects.len() as u32);
                rects.iter().for_each(|r| w.rect(r));
            }
            Request::Layered { window, layered: l } => {
                let key = l.key.unwrap_or(0);
                w.words(&[6, *window, l.alpha as u32, l.key.is_some() as u32, key, l.pixels as u32]);
            }
            Request::Show { window, width, height, damage } => {
                w.words(&[7, *window, *width, *height]);
                w.rect(damage);
            }
            Request::Stack { window, after } => w.words(&[8, *window, *after]),
            Request::Foreground { window } => w.words(&[9, *window]),
            Request::Drag { window, how } => w.words(&[
                10,
                *window,
                match how {
                    Drag::Move => 0,
                    Drag::Size(edges) => *edges,
                },
            ]),
            Request::Pointer(Pointer::Nothing) => w.words(&[11, 0]),
            Request::Pointer(Pointer::Standard(n)) => w.words(&[11, 1, *n]),
            Request::Pointer(Pointer::Image { size, hot }) => w.words(&[11, 2, size.0, size.1, hot.0, hot.1]),
            Request::Mode { width, height } => w.words(&[12, *width, *height]),
            Request::KeepClipboard => w.word(13),
            Request::Copied { formats } => {
                w.word(14);
                put_formats(&mut w, formats);
            }
            Request::Paste { format } => {
                w.word(15);
                w.text(format);
            }
            Request::Icon { window, size } => w.words(&[16, *window, size.0, size.1]),
        }
        w.done()
    }

    pub fn unpack(bytes: &[u8]) -> Result<Request> {
        Request::read(&mut Reader::new(bytes)).ok_or_else(invalid)
    }

    fn read(r: &mut Reader) -> Option<Request> {
        Some(match r.word()? {
            1 => Request::Hello {
                version: r.word()?,
                session: r.word()? as u64 | (r.word()? as u64) << 32,
                name: r.text()?,
            },
            2 => Request::Window {
                window: r.word()?,
                state: State {
                    owner: r.word()?,
                    style: r.word()?,
                    ex_style: r.word()?,
                    window: r.rect()?,
                    client: r.rect()?,
                    frame_top: r.word()?,
                    frame_side: r.word()?,
                    seen: r.word()?,
                },
            },
            3 => Request::Destroy { window: r.word()? },
            4 => Request::Title { window: r.word()?, text: r.text()? },
            5 => {
                let (window, some, n) = (r.word()?, r.word()? != 0, r.word()? as usize);
                let rects: Vec<Rect> =
                    (n <= MAX_RECTS).then(|| (0..n).map(|_| r.rect()).collect::<Option<_>>()).flatten()?;
                Request::Shape { window, rects: some.then_some(rects) }
            }
            6 => {
                let (window, alpha) = (r.word()?, r.word()?.min(255) as u8);
                let (some, key, pixels) = (r.word()? != 0, r.word()? & 0xff_ffff, r.word()? != 0);
                Request::Layered { window, layered: Layered { alpha, key: some.then_some(key), pixels } }
            }
            7 => Request::Show { window: r.word()?, width: r.word()?, height: r.word()?, damage: r.rect()? },
            8 => Request::Stack { window: r.word()?, after: r.word()? },
            9 => Request::Foreground { window: r.word()? },
            10 => Request::Drag {
                window: r.word()?,
                how: match r.word()? {
                    0 => Drag::Move,
                    edges => Drag::Size(edges),
                },
            },
            11 => Request::Pointer(match r.word()? {
                0 => Pointer::Nothing,
                1 => Pointer::Standard(r.word()?),
                _ => Pointer::Image { size: (r.word()?, r.word()?), hot: (r.word()?, r.word()?) },
            }),
            12 => Request::Mode { width: r.word()?, height: r.word()? },
            13 => Request::KeepClipboard,
            14 => Request::Copied { formats: formats(r)? },
            15 => Request::Paste { format: r.text()? },
            16 => Request::Icon { window: r.word()?, size: (r.word()?, r.word()?) },
            _ => return None,
        })
    }
}

impl Notice {
    pub fn pack(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Notice::Welcome { session, knows } => w.words(&[1, *session as u32, (*session >> 32) as u32, *knows]),
            Notice::Screen { width, height, real, work, others } => {
                w.words(&[2, *width, *height, real.0, real.1]);
                w.rect(work);
                w.word(others.len() as u32);
                others.iter().for_each(|m| {
                    w.rect(&m.area);
                    w.rect(&m.work);
                });
            }
            Notice::Keyboard(k) => {
                w.word(3);
                k.pack(&mut w);
            }
            Notice::Focus { window, focused } => w.words(&[4, *window, *focused as u32]),
            Notice::PointerMove { window, x, y } => w.words(&[5, *window, *x as u32, *y as u32]),
            Notice::PointerLeave { window } => w.words(&[6, *window]),
            Notice::Button { window, button, pressed, x, y } => {
                w.words(&[7, *window, *button, *pressed as u32, *x as u32, *y as u32])
            }
            Notice::Wheel { window, x, y } => w.words(&[8, *window, *x as u32, *y as u32]),
            Notice::Key { window, scan, key, pressed } => w.words(&[9, *window, *scan, *key, *pressed as u32]),
            Notice::Configure { window, rect, show, edges, count } => {
                w.words(&[10, *window]);
                w.rect(rect);
                w.words(&[*show as u32, *edges, *count]);
            }
            Notice::Dragged { window, began } => w.words(&[11, *window, *began as u32]),
            Notice::Minimize { window, minimized } => w.words(&[12, *window, *minimized as u32]),
            Notice::Close { window } => w.words(&[13, *window]),
            Notice::Cancel { window } => w.words(&[14, *window]),
            Notice::Shown { window } => w.words(&[15, *window]),
            Notice::Clipboard { formats } => {
                w.word(16);
                put_formats(&mut w, formats);
            }
            Notice::Wanted { format } => {
                w.word(17);
                w.text(format);
            }
        }
        w.done()
    }

    /// None for something that a newer layer says.
    pub fn unpack(bytes: &[u8]) -> Option<Notice> {
        let r = &mut Reader::new(bytes);
        Some(match r.word()? {
            1 => Notice::Welcome { session: r.word()? as u64 | (r.word()? as u64) << 32, knows: r.word().unwrap_or(0) },
            2 => Notice::Screen {
                width: r.word()?,
                height: r.word()?,
                real: (r.word()?, r.word()?),
                work: r.rect()?,
                others: (0..r.word().filter(|n| *n as usize <= MAX_OTHERS)?)
                    .map(|_| Some(Monitor { area: r.rect()?, work: r.rect()? }))
                    .collect::<Option<_>>()?,
            },
            3 => Notice::Keyboard(Keys::read(r)?),
            4 => Notice::Focus { window: r.word()?, focused: r.word()? != 0 },
            5 => Notice::PointerMove { window: r.word()?, x: r.int()?, y: r.int()? },
            6 => Notice::PointerLeave { window: r.word()? },
            7 => Notice::Button {
                window: r.word()?,
                button: r.word()?,
                pressed: r.word()? != 0,
                x: r.int()?,
                y: r.int()?,
            },
            8 => Notice::Wheel { window: r.word()?, x: r.int()?, y: r.int()? },
            9 => Notice::Key { window: r.word()?, scan: r.word()?, key: r.word()?, pressed: r.word()? != 0 },
            10 => Notice::Configure {
                window: r.word()?,
                rect: r.rect()?,
                show: if r.word()? == 0 { Show::Normal } else { Show::Maximized },
                edges: r.word()?,
                count: r.word()?,
            },
            11 => Notice::Dragged { window: r.word()?, began: r.word()? != 0 },
            12 => Notice::Minimize { window: r.word()?, minimized: r.word()? != 0 },
            13 => Notice::Close { window: r.word()? },
            14 => Notice::Cancel { window: r.word()? },
            15 => Notice::Shown { window: r.word()? },
            16 => Notice::Clipboard { formats: formats(r)? },
            17 => Notice::Wanted { format: r.text()? },
            _ => return None,
        })
    }
}

// For the layer, when it goes on as its next version.

bw_abi::keep!(struct Rect { left, top, right, bottom });
bw_abi::keep!(struct Monitor { area, work });
bw_abi::keep!(struct State { owner, style, ex_style, window, client, frame_top, frame_side, seen });
bw_abi::keep!(struct Layered { alpha, key, pixels });

/// As it is sent, since the version of that has to be the same anyway.
impl bw_abi::Keep for Notice {
    fn write(&self, out: &mut bw_abi::Out) -> bw_abi::State {
        self.pack().write(out)
    }
    fn read(state: &bw_abi::State, from: &mut bw_abi::In) -> std::result::Result<Self, String> {
        Notice::unpack(&Vec::read(state, from)?).ok_or("not a notice".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let r = Rect::new(-5, 6, 70, 80);
        let state =
            State { owner: 1, style: 2, ex_style: 3, window: r, client: r, frame_top: 4, frame_side: 5, seen: 6 };
        let (w, texts) = (0x1234, vec!["#13".to_string(), "HTML Format".into()]);
        let image = Pointer::Image { size: (32, 31), hot: (3, 4) };
        let requests = [
            Request::Hello { version: 1, session: 0x1_2345_6789_abcd, name: "é.exe".into() },
            Request::Window { window: w, state },
            Request::Destroy { window: w },
            Request::Title { window: w, text: "".into() },
            Request::Shape { window: w, rects: Some(vec![r, r]) },
            Request::Shape { window: w, rects: None },
            Request::Layered { window: w, layered: Layered { alpha: 7, key: Some(8), pixels: true } },
            Request::Show { window: w, width: 9, height: 10, damage: r },
            Request::Stack { window: w, after: STACK_BACK },
            Request::Foreground { window: w },
            Request::Drag { window: w, how: Drag::Move },
            Request::Drag { window: w, how: Drag::Size(TOP | LEFT) },
            Request::Pointer(Pointer::Nothing),
            Request::Pointer(Pointer::Standard(32512)),
            Request::Pointer(image),
            Request::Mode { width: 640, height: 480 },
            Request::KeepClipboard,
            Request::Copied { formats: texts.clone() },
            Request::Paste { format: "#8".into() },
            Request::Icon { window: w, size: (48, 32) },
        ];
        for m in requests {
            let bytes = m.pack();
            assert_eq!(Request::unpack(&bytes).unwrap(), m);
            // Cut off anywhere is an error, not a panic.
            (0..bytes.len()).for_each(|n| assert!(Request::unpack(&bytes[..n]).is_err(), "{m:?} cut at {n}"));
        }
        let notices = [
            Notice::Welcome { session: 0xfedc_ba98_7654_3210, knows: KNOWS_ICONS },
            Notice::Screen {
                width: 1,
                height: 2,
                real: (3, 4),
                work: r,
                others: vec![Monitor { area: r, work: r }; 2],
            },
            Notice::Focus { window: w, focused: true },
            Notice::PointerMove { window: w, x: -1, y: 2 },
            Notice::PointerLeave { window: w },
            Notice::Button { window: w, button: 3, pressed: true, x: -4, y: 5 },
            Notice::Wheel { window: w, x: 120, y: -120 },
            Notice::Key { window: w, scan: 0xe01d, key: 0xa3, pressed: true },
            Notice::Configure { window: w, rect: r, show: Show::Maximized, edges: LEFT, count: 9 },
            Notice::Dragged { window: w, began: true },
            Notice::Minimize { window: w, minimized: true },
            Notice::Close { window: w },
            Notice::Cancel { window: w },
            Notice::Shown { window: w },
            Notice::Clipboard { formats: texts },
            Notice::Wanted { format: "#1".into() },
        ];
        for m in notices {
            assert_eq!(Notice::unpack(&m.pack()), Some(m));
        }
        // As a layer says it that doesn't know icons.
        let before = Notice::unpack(&Notice::Welcome { session: 5, knows: 0 }.pack()[..12]);
        assert_eq!(before, Some(Notice::Welcome { session: 5, knows: 0 }));
    }
}
