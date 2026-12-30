// SPDX-License-Identifier: MIT
//! What crosses between programs and `libknight.so`. Programs use the rest of this crate instead.
use crate::{Action, Align, Event, Id, Image, Key, Modifiers, Origin, Press, Problem, Rect, TextInput, Ui};
use bw_abi::Wired;
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

/// The functions of [`Ui`] that work in the same way for all kinds of arguments. The macro in brackets makes
/// something of them.
#[doc(hidden)]
#[macro_export]
macro_rules! ui_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? UiFunctions, Ui, $crate::abi::functions().ui;
        fn exists[&](id: Id) -> bool;
        fn root[&]() -> Id;
        fn row[&mut](spacing: f32) -> Id;
        /// A row that goes on in another one below if there is too little room.
        fn flow[&mut](spacing: f32) -> Id;
        fn column[&mut](spacing: f32) -> Id;
        /// Text that stays on one line.
        fn text[&mut](text: str) -> Id;
        /// Text that may take several lines.
        fn paragraph[&mut](text: str) -> Id;
        /// Text on one line that ends in an ellipsis if there is too little room.
        fn short_text[&mut](text: str) -> Id;
        /// A picture that takes this much space. It keeps its shape and is centered.
        fn image[&mut](image: Image, width: f32, height: f32) -> Id;
        /// A button with nothing in it.
        fn empty_button[&mut](press: Press) -> Id;
        fn button[&mut](text: str) -> Id;
        fn switch[&mut](on: bool) -> Id;
        fn slider[&mut](min: f64, max: f64, step: f64, value: f64) -> Id;
        /// A field to pick a color from. Give it 0xRRGGBB. It reports [`Action::Changed`].
        fn color_picker[&mut](color: u32) -> Id;
        /// The color of a color picker: 0xffRRGGBB. Black if it is something else.
        fn color[&](id: Id) -> u32;
        /// Returns whether that changed it.
        fn set_color[&mut](id: Id, to: u32) -> bool;
        fn entry[&mut](text: str, placeholder: str) -> Id;
        /// Shows its child, and scrolls when that is too tall.
        fn scroll[&mut]() -> Id;
        fn add[&mut](parent: Id, child: Id) -> ();
        /// Let a widget that isn't a control have the focus. It uses no keys.
        fn set_focusable[&mut](id: Id, on: bool) -> ();
        /// Make a widget one with all others of this name, in any window of the program: they share their text, value
        /// or state, classes and focus.
        fn unify[&mut](id: Id, name: str) -> ();
        /// Like `add`, but before the widget that is at this place now.
        fn add_at[&mut](parent: Id, child: Id, at: usize) -> ();
        /// Remove a widget and everything in it.
        fn remove[&mut](id: Id) -> ();
        /// Remove everything in a widget.
        fn clear[&mut](id: Id) -> ();
        fn set_css_id[&mut](id: Id, name: str) -> ();
        fn set_class[&mut](id: Id, class: str, on: bool) -> ();
        /// A picture behind a widget's content, large enough to cover all of it.
        fn set_backdrop[&mut](id: Id, image: Option<Image>) -> ();
        /// Put a widget at another place among those that it is with.
        fn move_to[&mut](id: Id, at: usize) -> ();
        /// What is in a widget, in order.
        fn children[&](id: Id) -> Vec<Id>;
        /// Whether it would be shown, as far as it is up to the widget itself.
        fn is_visible[&](id: Id) -> bool;
        /// Never ask for more than this, on top of what the style says.
        fn set_max_width[&mut](id: Id, width: f32) -> ();
        fn set_expand[&mut](id: Id, horizontal: bool, vertical: bool) -> ();
        fn set_align[&mut](id: Id, horizontal: Align, vertical: Align) -> ();
        fn set_visible[&mut](id: Id, on: bool) -> ();
        /// Let the user drag a widget. It reports [`Action::Drag`] and then
        /// [`Action::Drop`], or [`Action::Clicked`] if it wasn't moved. Controls in
        /// it can't be used meanwhile.
        fn set_draggable[&mut](id: Id, on: bool) -> ();
        fn set_enabled[&mut](id: Id, on: bool) -> ();
        /// Name for assistive technology. For the window this is its title.
        fn set_label[&mut](id: Id, label: str) -> ();
        fn set_text[&mut](id: Id, new: str) -> ();
        fn is_on[&](id: Id) -> bool;
        /// Turn a switch or toggle on or off.
        fn set_on[&mut](id: Id, new: bool) -> ();
        /// Value of a slider.
        fn value[&](id: Id) -> f64;
        /// Set a slider to the nearest step. Returns whether that changed it.
        fn set_value[&mut](id: Id, to: f64) -> bool;
        /// Where a widget is, without its margin. Up to date after `layout`.
        fn rect[&](id: Id) -> Rect;
        /// Replace the style sheet of one origin. Returns what was wrong with it;
        /// the rest of it applies.
        fn set_css[&mut](origin: Origin, css: str) -> Vec<Problem>;
        /// Values that made no sense, found while styling.
        fn take_css_problems[&mut]() -> Vec<Problem>;
        /// Handle an event. For keys, returns whether it was used.
        fn event[&mut](event: Event) -> bool;
        /// What happened since the last call.
        fn take_actions[&mut]() -> Vec<Action>;
        /// Whether the pointer is on text that can be edited.
        fn points_at_text[&]() -> bool;
        /// The button, entry or other thing to use at a point.
        fn control_at[&](x: f32, y: f32) -> Option<Id>;
        /// Forget about what is being dragged.
        fn stop_drag[&mut]() -> ();
        /// Where the pointer was last.
        fn pointer[&]() -> (f32, f32);
        fn focused[&]() -> Option<Id>;
        /// Give a control the keyboard.
        fn focus[&mut](to: Option<Id>) -> ();
        /// Scroll so that a widget can be seen.
        fn reveal[&mut](id: Id) -> ();
        /// Where typed text goes, for input methods. None if nowhere.
        fn text_input[&mut]() -> Option<TextInput>;
        /// Work out where everything goes in a window of this size.
        fn layout[&mut](width: f32, height: f32) -> ();
        /// The height that shows everything at this width.
        fn height_for[&mut](width: f32) -> f32;
        /// The smallest size that shows everything, and the one that looks best.
        fn wanted_size[&mut]() -> ((f32, f32), (f32, f32));
        /// Whether [`Ui::paint`] would draw something different from last time.
        /// Call [`Ui::layout`] first.
        fn needs_paint[&]() -> bool;
        /// The tree with names, styles classes and positions, for debugging.
        fn dump[&]() -> String;
        }
    };
}
ui_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    /// It gets the fonts, which are from `libbwtext.so`, for good.
    pub ui_new: extern "C" fn(*mut (), SString) -> *mut (),
    pub ui_drop: extern "C" fn(*mut ()),
    pub text_of: extern "C" fn(*mut (), u64) -> Text,
    /// Pixels, how many, how many in a row, and the scale
    pub paint: extern "C" fn(*mut (), *mut (), u64, u64, f32),
    pub cover: extern "C" fn(Picture, u64, u64) -> Picture,
    pub ui: UiFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "knight";
    const MAJOR: u32 = 6;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

/// A text in the library
#[stabby::stabby]
pub struct Text {
    pub at: *const (),
    pub length: u64,
}

#[stabby::stabby]
pub struct Picture {
    pixels: SVec<u32>,
    width: u64,
}

#[stabby::stabby]
pub struct Trouble {
    text: SString,
    line: u32,
}

/// An event or action. What its fields mean depends on the kind.
#[stabby::stabby]
pub struct Happened {
    text: SString,
    id: u64,
    x: f32,
    y: f32,
    number: u32,
    kind: u8,
    on: bool,
    also: bool,
    held: u8,
}

#[stabby::stabby]
pub struct Box4 {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[stabby::stabby]
pub struct Typing {
    text: SString,
    entry: u64,
    from: u64,
    to: u64,
    cursor: Box4,
}

impl Wired for Id {
    type Wire = u64;
    type Kept = Id;
    type Rust<'a> = Id;
    fn give(v: Id) -> u64 {
        v.number()
    }
    fn keep(w: u64) -> Id {
        Id::from_number(w).expect("a widget from a library has a number")
    }
}

impl Wired for Rect {
    type Wire = Box4;
    type Kept = Rect;
    type Rust<'a> = Rect;
    fn give(v: Rect) -> Box4 {
        Box4 { x: v.x, y: v.y, w: v.w, h: v.h }
    }
    fn keep(w: Box4) -> Rect {
        Rect { x: w.x, y: w.y, w: w.w, h: w.h }
    }
}

impl Wired for Align {
    type Wire = u8;
    type Kept = Align;
    type Rust<'a> = Align;
    fn give(v: Align) -> u8 {
        v as u8
    }
    fn keep(w: u8) -> Align {
        [Align::Fill, Align::Start, Align::Center, Align::End].into_iter().find(|a| *a as u8 == w).unwrap_or_default()
    }
}

impl Wired for Press {
    type Wire = u8;
    type Kept = Press;
    type Rust<'a> = Press;
    fn give(v: Press) -> u8 {
        v as u8
    }
    fn keep(w: u8) -> Press {
        [Press::Toggle, Press::Radio].into_iter().find(|p| *p as u8 == w).unwrap_or(Press::Click)
    }
}

impl Wired for Origin {
    type Wire = u32;
    type Kept = Origin;
    type Rust<'a> = Origin;
    fn give(v: Origin) -> u32 {
        match v {
            Origin::Base => 0,
            Origin::App => 1,
            Origin::Theme => 2,
            Origin::Extra(n) => 3 + n as u32,
        }
    }
    fn keep(w: u32) -> Origin {
        match w {
            0 => Origin::Base,
            1 => Origin::App,
            2 => Origin::Theme,
            n => Origin::Extra((n - 3) as u16),
        }
    }
}

impl Wired for Image {
    type Wire = Picture;
    type Kept = Image;
    type Rust<'a> = Image;
    fn give(v: Image) -> Picture {
        Picture { pixels: v.pixels().into(), width: v.width() as u64 }
    }
    fn keep(w: Picture) -> Image {
        let height = w.pixels.len() / (w.width as usize).max(1);
        Image::new(w.width as usize, height, w.pixels.to_vec()).expect("a picture from a library has a size")
    }
}

impl Wired for Problem {
    type Wire = Trouble;
    type Kept = Problem;
    type Rust<'a> = Problem;
    fn give(v: Problem) -> Trouble {
        Trouble { text: v.text.as_str().into(), line: v.line }
    }
    fn keep(w: Trouble) -> Problem {
        Problem { line: w.line, text: w.text.to_string() }
    }
}

impl Wired for TextInput {
    type Wire = Typing;
    type Kept = TextInput;
    type Rust<'a> = TextInput;
    fn give(v: TextInput) -> Typing {
        let (from, to) = (v.selection.start as u64, v.selection.end as u64);
        Typing { text: v.text.as_str().into(), entry: v.entry.number(), from, to, cursor: Rect::give(v.cursor) }
    }
    fn keep(w: Typing) -> TextInput {
        TextInput {
            entry: Id::keep(w.entry),
            cursor: Rect::keep(w.cursor),
            text: w.text.to_string(),
            selection: w.from as usize..w.to as usize,
        }
    }
}

const NOTHING: Happened =
    Happened { text: SString::new(), id: 0, x: 0.0, y: 0.0, number: 0, kind: 0, on: false, also: false, held: 0 };

impl Wired for Event {
    type Wire = Happened;
    type Kept = Event;
    type Rust<'a> = Event;
    fn give(v: Event) -> Happened {
        match v {
            Event::PointerMove { x, y } => Happened { kind: 1, x, y, ..NOTHING },
            Event::PointerLeave => Happened { kind: 2, ..NOTHING },
            Event::Button { button, pressed, x, y } => {
                Happened { kind: 3, number: button, on: pressed, x, y, ..NOTHING }
            }
            Event::Scroll { y } => Happened { kind: 4, y, ..NOTHING },
            Event::Key { key, modifiers: m, repeat } => {
                let held = m.shift as u8 | (m.ctrl as u8) << 1 | (m.alt as u8) << 2;
                Happened { kind: 5, number: key.number(), held, on: repeat, ..NOTHING }
            }
            Event::Text(t) => Happened { kind: 6, text: t.as_str().into(), ..NOTHING },
            Event::Preedit(t, at) => Happened { kind: 7, text: t.as_str().into(), id: at as u64, ..NOTHING },
            Event::WindowFocus(on) => Happened { kind: 8, on, ..NOTHING },
        }
    }
    fn keep(w: Happened) -> Event {
        let is = |bit| w.held & bit != 0;
        match w.kind {
            1 => Event::PointerMove { x: w.x, y: w.y },
            2 => Event::PointerLeave,
            3 => Event::Button { button: w.number, pressed: w.on, x: w.x, y: w.y },
            4 => Event::Scroll { y: w.y },
            5 => Event::Key {
                key: Key::from_number(w.number).expect("a key from a library is one"),
                modifiers: Modifiers { shift: is(1), ctrl: is(2), alt: is(4) },
                repeat: w.on,
            },
            6 => Event::Text(w.text.to_string()),
            7 => Event::Preedit(w.text.to_string(), w.id as usize),
            8 => Event::WindowFocus(w.on),
            n => unreachable!("event {n} from a library with the same version"),
        }
    }
}

impl Wired for Action {
    type Wire = Happened;
    type Kept = Action;
    type Rust<'a> = Action;
    fn give(v: Action) -> Happened {
        match v {
            Action::Clicked(i) => Happened { kind: 1, id: i.number(), ..NOTHING },
            Action::Menu(i) => Happened { kind: 2, id: i.number(), ..NOTHING },
            Action::Drag(i, x, y) => Happened { kind: 3, id: i.number(), x, y, ..NOTHING },
            Action::Drop(i, x, y) => Happened { kind: 4, id: i.number(), x, y, ..NOTHING },
            Action::Toggled(i, on) => Happened { kind: 5, id: i.number(), on, ..NOTHING },
            Action::Changed(i) => Happened { kind: 6, id: i.number(), ..NOTHING },
            Action::Submitted(i) => Happened { kind: 7, id: i.number(), ..NOTHING },
            Action::Copy(t) => Happened { kind: 8, text: t.as_str().into(), ..NOTHING },
            Action::Paste => Happened { kind: 9, ..NOTHING },
            Action::MoveWindow => Happened { kind: 10, ..NOTHING },
        }
    }
    fn keep(w: Happened) -> Action {
        match w.kind {
            1 => Action::Clicked(Id::keep(w.id)),
            2 => Action::Menu(Id::keep(w.id)),
            3 => Action::Drag(Id::keep(w.id), w.x, w.y),
            4 => Action::Drop(Id::keep(w.id), w.x, w.y),
            5 => Action::Toggled(Id::keep(w.id), w.on),
            6 => Action::Changed(Id::keep(w.id)),
            7 => Action::Submitted(Id::keep(w.id)),
            8 => Action::Copy(w.text.to_string()),
            9 => Action::Paste,
            10 => Action::MoveWindow,
            n => unreachable!("action {n} from a library with the same version"),
        }
    }
}

bw_abi::lent_as_copies!(Id Rect Align Press Origin Image Event);
