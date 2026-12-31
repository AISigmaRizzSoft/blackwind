// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbw_app.so`. Programs use the rest of this crate instead.
use crate::keyboard::{KeyboardFunctions, Stroke};
use crate::panels::{Edge, On, Panel};
use crate::settings::{DesktopIcons, SettingsFunctions};
use crate::themes::ThemeFunctions;
use crate::titlebar::{Button, TitleBarFunctions, Used};
use crate::widgets::{Kind, Placed, Widget, WidgetFunctions};
use crate::{News, Session, Settings, SystemEvent};
use bw_abi::{Lent, Outcome, Wired};
use knight::abi::{Happened, Picture};
use knight::{Action, Image, Key, Modifiers};
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! session_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? SessionFunctions, Session, $crate::abi::functions().session;
        /// Show the windows, and tell systemb that this program is up. Others that
        /// start after it can then rely on them, such as on where a panel is.
        fn ready[&mut]() -> std::io::Result<()>;
        /// See [`Session::call`].
        fn call_program[&mut](to: str, member: str, body: bwbus::Value) -> std::io::Result<bwbus::abi::Replied>;
        /// See [`Session::post`].
        fn post_program[&mut](to: str, member: str, body: bwbus::Value) -> std::io::Result<()>;
        /// See [`Session::reply`].
        fn answer[&](call: bwbus::abi::Asked, fine: Option<bwbus::Value>, why: str) -> std::io::Result<()>;
        /// See [`Session::open`].
        fn open_window[&mut](title: str, width: u32, height: u32) -> std::io::Result<u32>;
        /// See [`Session::open_popup`].
        fn open_popup_window[&mut](parent: u32, x: i32, y: i32, width: u32, height: u32) -> std::io::Result<u32>;
        /// See [`Session::move_popup`].
        fn place_popup[&mut](popup: u32, x: i32, y: i32) -> std::io::Result<()>;
        /// Have a window stay in front of ordinary ones, and never be a tile. For questions that belong to another
        /// program's window.
        fn keep_above[&mut](window: u32) -> std::io::Result<()>;
        /// The modifiers that are down, as in [`crate::keyboard::Keyboard::mask`].
        fn modifiers[&]() -> u32;
        /// See [`Session::close`].
        fn close_window[&mut](window: u32) -> std::io::Result<()>;
        /// The address of a window's widgets, or 0
        fn ui_of[&](window: u32) -> u64;
        fn size[&](window: u32) -> (u32, u32);
        fn resize[&mut](window: u32, width: u32, height: u32) -> std::io::Result<()>;
        /// Make a window part of the desktop shell, or move it.
        fn place[&mut](window: u32, place: $crate::Shell) -> std::io::Result<()>;
        /// Bring the positions of widgets up to date.
        fn layout[&mut](window: u32) -> ();
        fn settings_now[&]() -> $crate::Settings;
        /// See [`Session::apply`].
        fn use_settings[&mut](settings: $crate::Settings) -> std::io::Result<()>;
        /// See [`Session::next`].
        /// See [`Session::find_pictures`].
        fn look_for_pictures[&mut]() -> std::io::Result<()>;
        /// See [`Session::read_picture`].
        fn get_picture[&mut](path: str, width: u32, height: u32) -> std::io::Result<()>;
        fn next_news[&mut](time: Option<std::time::Duration>) -> std::io::Result<$crate::News>;
        }
    };
}
session_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    /// With the program's own style sheet
    pub new_session: extern "C" fn(SString) -> Outcome<*mut ()>,
    pub drop_session: extern "C" fn(*mut ()),
    pub new_keyboard: extern "C" fn() -> Outcome<*mut ()>,
    pub keyboard_from_text: extern "C" fn(SString) -> Outcome<*mut ()>,
    pub drop_keyboard: extern "C" fn(*mut ()),
    /// Takes the fonts.
    pub new_look: extern "C" fn(*mut ()) -> *mut (),
    pub drop_look: extern "C" fn(*mut ()),
    /// Zero is any height.
    pub new_title_bar: extern "C" fn(*mut (), SString, SVec<Button>, i32) -> NewBar,
    pub drop_title_bar: extern "C" fn(*mut ()),
    pub session: SessionFunctions,
    pub keyboard: KeyboardFunctions,
    pub title_bar: TitleBarFunctions,
    pub settings: SettingsFunctions,
    pub themes: ThemeFunctions,
    pub widgets: WidgetFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bw_app";
    const MAJOR: u32 = 22;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

#[stabby::stabby]
pub struct NewBar {
    pub raw: *mut (),
    pub height: i32,
}

#[stabby::stabby]
pub struct Item {
    /// The app's id
    text: SString,
    /// Its place in [`Kind::PLAIN`], or how many those are for an app
    kind: u8,
    /// One more than its place in [`Kind::variants`], or 0
    variant: u8,
}

#[stabby::stabby]
pub struct Bar {
    widgets: SVec<Item>,
    monitor: SString,
    edge: u8,
    full: bool,
    hides: bool,
}

/// [`Placed`]
#[stabby::stabby]
pub struct Pinned {
    widget: Item,
    monitor: SString,
    x: i32,
    y: i32,
}

/// [`Settings`]
#[stabby::stabby]
pub struct Chosen {
    accent: SString,
    wallpaper: SString,
    theme: SString,
    terminal: SString,
    desktop: SVec<SString>,
    /// What for, and which keys, in turn
    shortcuts: SVec<SString>,
    panels: SVec<Bar>,
    hub: SVec<Item>,
    loose: SVec<Pinned>,
    lock: SVec<Pinned>,
    text_size: i64,
    hover_delay: i64,
    hover_margin: i64,
    lock_after: i64,
    /// Its place in [`DesktopIcons::ALL`]
    desktop_icons: u8,
    dark: bool,
    kana: bool,
    swap_escape: bool,
    caps_lock: bool,
    num_lock: bool,
    scroll_lock: bool,
    hover: bool,
    front_ends: bool,
    wine_driver: bool,
    xdg_apps: bool,
    lock_asleep: bool,
    tiling: bool,
    reopen: bool,
}

impl Wired for Widget {
    type Wire = Item;
    type Kept = Widget;
    type Rust<'a> = &'a Widget;
    fn give(v: &Widget) -> Item {
        let variant = v.variant.map_or(0, |i| i + 1);
        match &v.kind {
            Kind::App(id) => Item { text: id.as_str().into(), kind: Kind::PLAIN.len() as u8, variant },
            plain => {
                let kind = Kind::PLAIN.iter().position(|(_, k)| k == plain).expect("all are in there");
                Item { text: SString::new(), kind: kind as u8, variant }
            }
        }
    }
    fn keep(w: Item) -> Widget {
        let kind = match Kind::PLAIN.get(w.kind as usize) {
            Some((_, k)) => k.clone(),
            None => Kind::App(w.text.to_string()),
        };
        Widget { kind, variant: w.variant.checked_sub(1) }
    }
}

impl Wired for Placed {
    type Wire = Pinned;
    type Kept = Placed;
    type Rust<'a> = &'a Placed;
    fn give(v: &Placed) -> Pinned {
        Pinned { widget: Widget::give(&v.widget), monitor: v.monitor.name().into(), x: v.at.0, y: v.at.1 }
    }
    fn keep(w: Pinned) -> Placed {
        Placed { widget: Widget::keep(w.widget), monitor: On::named(&w.monitor), at: (w.x, w.y) }
    }
}

impl Wired for Panel {
    type Wire = Bar;
    type Kept = Panel;
    type Rust<'a> = &'a Panel;
    fn give(v: &Panel) -> Bar {
        Bar {
            widgets: v.widgets.iter().map(Widget::give).collect(),
            monitor: v.monitor.name().into(),
            edge: v.edge as u8,
            full: v.full,
            hides: v.hides,
        }
    }
    fn keep(w: Bar) -> Panel {
        let edge = Edge::ALL.into_iter().find(|e| *e as u8 == w.edge).expect("a panel from a library has an edge");
        Panel {
            edge,
            monitor: On::named(&w.monitor),
            full: w.full,
            hides: w.hides,
            widgets: Vec::<Widget>::keep(w.widgets),
        }
    }
}

impl Wired for Settings {
    type Wire = Chosen;
    type Kept = Settings;
    type Rust<'a> = &'a Settings;
    fn give(v: &Settings) -> Chosen {
        Chosen {
            accent: str::give(&v.accent),
            wallpaper: str::give(&v.wallpaper),
            theme: str::give(&v.theme),
            terminal: str::give(&v.terminal),
            desktop: <[String]>::give(&v.desktop),
            shortcuts: v.shortcuts.iter().flat_map(|(what, keys)| [str::give(what), str::give(keys)]).collect(),
            desktop_icons: DesktopIcons::ALL.iter().position(|(i, _)| *i == v.desktop_icons).expect("all are in there")
                as u8,
            panels: v.panels.iter().map(Panel::give).collect(),
            hub: v.hub.iter().map(Widget::give).collect(),
            loose: v.loose.iter().map(Placed::give).collect(),
            lock: v.lock.iter().map(Placed::give).collect(),
            text_size: v.text_size,
            dark: v.dark,
            kana: v.kana,
            swap_escape: v.swap_escape,
            caps_lock: v.caps_lock,
            num_lock: v.num_lock,
            scroll_lock: v.scroll_lock,
            hover: v.hover,
            hover_delay: v.hover_delay,
            hover_margin: v.hover_margin,
            front_ends: v.front_ends,
            wine_driver: v.wine_driver,
            xdg_apps: v.xdg_apps,
            lock_after: v.lock_after,
            lock_asleep: v.lock_asleep,
            tiling: v.tiling,
            reopen: v.reopen,
        }
    }
    fn keep(w: Chosen) -> Settings {
        Settings {
            dark: w.dark,
            accent: str::keep(w.accent),
            text_size: w.text_size,
            kana: w.kana,
            swap_escape: w.swap_escape,
            caps_lock: w.caps_lock,
            num_lock: w.num_lock,
            scroll_lock: w.scroll_lock,
            hover: w.hover,
            hover_delay: w.hover_delay,
            hover_margin: w.hover_margin,
            front_ends: w.front_ends,
            wine_driver: w.wine_driver,
            xdg_apps: w.xdg_apps,
            lock_after: w.lock_after,
            lock_asleep: w.lock_asleep,
            tiling: w.tiling,
            reopen: w.reopen,
            wallpaper: str::keep(w.wallpaper),
            desktop: Vec::<String>::keep(w.desktop),
            desktop_icons: DesktopIcons::ALL.get(w.desktop_icons as usize).map_or(DesktopIcons::Main, |(i, _)| *i),
            panels: Vec::<Panel>::keep(w.panels),
            hub: Vec::<Widget>::keep(w.hub),
            loose: Vec::<Placed>::keep(w.loose),
            lock: Vec::<Placed>::keep(w.lock),
            theme: str::keep(w.theme),
            terminal: str::keep(w.terminal),
            shortcuts: Vec::<String>::keep(w.shortcuts).chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect(),
        }
    }
}
impl Lent for Settings {
    fn lend(kept: &Settings) -> &Settings {
        kept
    }
}

/// The same as [`Settings`], for functions that make new ones
pub struct NewSettings;

impl Wired for NewSettings {
    type Wire = Chosen;
    type Kept = Settings;
    type Rust<'a> = Settings;
    fn give(v: Settings) -> Chosen {
        Settings::give(&v)
    }
    fn keep(w: Chosen) -> Settings {
        Settings::keep(w)
    }
}

/// [`Stroke`]
#[stabby::stabby]
pub struct Struck {
    text: SString,
    /// Zero for none
    key: u32,
    symbol: u32,
    shift: bool,
    ctrl: bool,
    alt: bool,
}

impl Wired for Stroke {
    type Wire = Struck;
    type Kept = Stroke;
    type Rust<'a> = Stroke;
    fn give(v: Stroke) -> Struck {
        let Modifiers { shift, ctrl, alt } = v.modifiers;
        Struck { text: str::give(&v.text), key: v.key.map_or(0, Key::number), symbol: v.symbol, shift, ctrl, alt }
    }
    fn keep(w: Struck) -> Stroke {
        let modifiers = Modifiers { shift: w.shift, ctrl: w.ctrl, alt: w.alt };
        Stroke { key: Key::from_number(w.key), modifiers, text: str::keep(w.text), symbol: w.symbol }
    }
}

bw_abi::as_they_are!(Button);

impl Wired for Used {
    type Wire = u8;
    type Kept = Used;
    type Rust<'a> = Used;
    fn give(v: Used) -> u8 {
        match v {
            Used::Button(b) => b as u8,
            Used::Move => 10,
            Used::Twice => 11,
        }
    }
    fn keep(w: u8) -> Used {
        match Button::ALL.into_iter().find(|b| *b as u8 == w) {
            Some(b) => Used::Button(b),
            None if w == 10 => Used::Move,
            None => Used::Twice,
        }
    }
}

/// [`News`]. The kind says which of the others mean something.
#[stabby::stabby]
pub struct Told {
    action: SVec<Happened>,
    call: SVec<bwbus::abi::Answer>,
    names: SVec<SString>,
    picture: SVec<Picture>,
    event: [u32; 6],
    window: u32,
    key: u32,
    kind: u8,
    on: bool,
}

impl Wired for News {
    type Wire = Told;
    type Kept = News;
    type Rust<'a> = News;
    fn give(v: News) -> Told {
        let (action, call, names, picture) = (SVec::new(), SVec::new(), SVec::new(), SVec::new());
        let mut to = Told { action, call, names, picture, event: [0; 6], window: 0, key: 0, kind: 0, on: false };
        match v {
            News::Action(w, a) => {
                (to.kind, to.window) = (1, w);
                to.action.push(Action::give(a));
            }
            News::Key(w, k) => (to.kind, to.window, to.key) = (2, w, k.number()),
            News::Typed(w, text) => {
                (to.kind, to.window) = (11, w);
                to.names.push(str::give(&text));
            }
            News::Press(w) => (to.kind, to.window) = (3, w),
            News::Focus(w, on) => (to.kind, to.window, to.on) = (4, w, on),
            News::Close(w) => (to.kind, to.window) = (5, w),
            News::Resized { window, width, height } => {
                (to.kind, to.window, to.event[0], to.event[1]) = (12, window, width, height);
            }
            News::System(e) => (to.kind, to.event) = (6, SystemEvent::give(e)),
            News::Call(c) => {
                to.kind = 7;
                to.call.push(bwbus::Call::give(c));
            }
            News::Time => to.kind = 8,
            News::Pictures(paths) => (to.kind, to.names) = (9, <[String]>::give(&paths)),
            News::Picture { path, size, image } => {
                (to.kind, to.event[0], to.event[1]) = (10, size.0, size.1);
                to.names.push(str::give(&path));
                to.picture.extend(image.map(Image::give));
            }
        }
        to
    }
    fn keep(mut w: Told) -> News {
        let known = "a library with this version knows the same news";
        match w.kind {
            1 => News::Action(w.window, Action::keep(w.action.pop().expect(known))),
            2 => News::Key(w.window, Key::from_number(w.key).expect(known)),
            3 => News::Press(w.window),
            4 => News::Focus(w.window, w.on),
            5 => News::Close(w.window),
            6 => News::System(SystemEvent::keep(w.event)),
            7 => News::Call(bwbus::Call::keep(w.call.pop().expect(known))),
            11 => News::Typed(w.window, str::keep(w.names.pop().expect(known))),
            12 => News::Resized { window: w.window, width: w.event[0], height: w.event[1] },
            9 => News::Pictures(Vec::<String>::keep(w.names)),
            10 => News::Picture {
                path: str::keep(w.names.pop().expect(known)),
                size: (w.event[0], w.event[1]),
                image: w.picture.pop().map(Image::keep),
            },
            _ => News::Time,
        }
    }
}
