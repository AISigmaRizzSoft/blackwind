// SPDX-License-Identifier: MIT
//! What programs and the engine tell each other.
use crate::abi;
use bw_abi::Wired;
use std::fmt;
use std::rc::Rc;

/// Names a widget. Stays valid until the widget is removed, and is never
/// reused after that.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Id {
    #[doc(hidden)]
    pub index: u32,
    #[doc(hidden)]
    pub age: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Smaller by this much at the top, right, bottom and left.
    pub fn shrink(&self, [t, r, b, l]: [f32; 4]) -> Rect {
        Rect { x: self.x + l, y: self.y + t, w: (self.w - l - r).max(0.0), h: (self.h - t - b).max(0.0) }
    }

    /// The smallest one around both.
    pub fn around(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        let (r, b) = ((self.x + self.w).max(o.x + o.w), (self.y + self.h).max(o.y + o.h));
        Rect { x, y, w: r - x, h: b - y }
    }

    pub fn overlap(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        Rect { x, y, w: (r - x).max(0.0), h: (b - y).max(0.0) }
    }
}

impl Id {
    /// For other languages. Never 0.
    pub fn number(self) -> u64 {
        (self.age as u64) << 32 | (self.index as u64 + 1)
    }

    pub fn from_number(n: u64) -> Option<Id> {
        Some(Id { index: (n as u32).checked_sub(1)?, age: (n >> 32) as u32 })
    }
}

/// What to do with space a widget doesn't need.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    #[default]
    Fill,
    Start,
    Center,
    End,
}

/// What pressing a button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Click,
    /// Stays down until pressed again.
    Toggle,
    /// Like toggle, but lets go of the others with the same parent.
    Radio,
}

/// Pixels from the top left, 0xAARRGGBB with colors premultiplied. Copies share
/// them.
#[derive(Clone, PartialEq)]
pub struct Image {
    width: usize,
    pixels: Rc<Vec<u32>>,
}

impl Image {
    /// None if the number of pixels doesn't fit.
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> Option<Image> {
        let good = width > 0 && height > 0 && width.checked_mul(height) == Some(pixels.len());
        good.then(|| Image { width, pixels: Rc::new(pixels) })
    }

    /// 0xAARRGGBB, premultiplied, row by row.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.pixels.len() / self.width
    }

    /// The same, enlarged or shrunk to cover this many pixels exactly. Drawing
    /// one that has the right size already is much faster.
    pub fn covering(&self, width: usize, height: usize) -> Image {
        let small = (abi::functions().cover)(<Image as Wired>::give(self.clone()), width as u64, height as u64);
        <Image as Wired>::keep(small)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    Enter,
    Escape,
    Space,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// The letter on a key, lower case, for shortcuts.
    Letter(char),
}

const KEYS: [Key; 14] = [
    Key::Tab,
    Key::Enter,
    Key::Escape,
    Key::Space,
    Key::Backspace,
    Key::Delete,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
];

impl Key {
    /// For other languages, as in `knight.h`. Never 0.
    pub fn number(self) -> u32 {
        match self {
            Key::Letter(c) => LETTER + c as u32,
            k => KEYS.iter().position(|x| *x == k).map_or(0, |i| i as u32 + 1),
        }
    }

    pub fn from_number(n: u32) -> Option<Key> {
        match n.checked_sub(LETTER) {
            Some(c) => char::from_u32(c).map(Key::Letter),
            None => KEYS.get((n as usize).checked_sub(1)?).copied(),
        }
    }
}

/// Keys with letters come after this.
const LETTER: u32 = 0x100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeave,
    /// Button 1 is left.
    Button {
        button: u32,
        pressed: bool,
        x: f32,
        y: f32,
    },
    /// In pixels, down is positive.
    Scroll {
        y: f32,
    },
    /// Send this first. If it returns false and the key also types something,
    /// send that as [`Event::Text`].
    Key {
        key: Key,
        modifiers: Modifiers,
        /// The key is being held down.
        repeat: bool,
    },
    /// Finished text, from the keyboard, an input method or the clipboard.
    Text(String),
    /// Text an input method is still working on, and the cursor's byte
    /// position in it. Empty when it is done.
    Preedit(String, usize),
    /// Whether the window has the keyboard.
    WindowFocus(bool),
}

/// What the app or whoever embeds the engine should react to.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Clicked(Id),
    /// Clicked with the right button. The window itself if it wasn't on a
    /// control. [`Ui::pointer`] says where.
    Menu(Id),
    /// A draggable widget is held over this point, which may be outside the
    /// window.
    Drag(Id, f32, f32),
    /// It was let go there.
    Drop(Id, f32, f32),
    /// A switch or toggle, turned on or off by the user.
    Toggled(Id, bool),
    /// Another slider value, color or entry text.
    Changed(Id),
    /// Enter was pressed in an entry.
    Submitted(Id),
    /// Put this on the clipboard.
    Copy(String),
    /// Answer with the clipboard's content as [`Event::Text`].
    Paste,
    /// The user drags a widget of the class `headerbar`.
    MoveWindow,
}

/// For input methods: where text would go now.
#[derive(Clone, Debug, PartialEq)]
pub struct TextInput {
    pub entry: Id,
    /// The cursor, in the window. Suggestions belong next to it.
    pub cursor: Rect,
    pub text: String,
    /// Byte positions in the text.
    pub selection: std::ops::Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub line: u32,
    pub text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.text)
    }
}

/// Who wrote a style sheet. Later ones win.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Origin {
    /// The look that comes with the engine.
    Base,
    /// What an app wants, or the toolkit that it is made with.
    App,
    /// More style sheets of an app, where any rule of a later one wins over all earlier ones.
    Extra(u16),
    /// The user's theme, which has the last word.
    Theme,
}
