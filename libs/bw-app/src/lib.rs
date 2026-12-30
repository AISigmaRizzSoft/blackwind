// SPDX-License-Identifier: MIT
//! Programs with libknight windows: connects the engine to the compositor, the
//! keyboard, input methods and the user's settings.
//!
//! [`App`] is for programs with one window. [`Session`] can have any number, and
//! is what the shell uses.
//!
//! | Variable | Meaning |
//! |---|---|
//! | `KNIGHT_FONTS` | Use only the fonts in this folder, so that tests look the same everywhere |
//! | `XKB_DEFAULT_LAYOUT` and so on | Keyboard layout |
//!
//! This crate is only the interface. The rest is in `libbw_app.so`, from the folder `shared`.
#![recursion_limit = "512"]
pub mod abi;
pub mod keyboard;
pub mod panels;
pub mod settings;
pub mod sound;
pub mod symbols;
pub mod themes;
pub mod titlebar;
pub mod widgets;

pub use bw_native::monitors;
pub use bw_native::monitors::Monitors;
pub use bw_native::{Event as SystemEvent, Level, Shell, CAPS_LOCK, NUM_LOCK, SCROLL_LOCK};
pub use bwbus::{map, Call, Value};
pub use knight::{Action, Align, Event, Id, Image, Key, Modifiers, Origin, Press, Ui};
pub use settings::Settings;
use std::collections::BTreeMap;
use std::io::Result;
use std::mem::ManuallyDrop;
use std::time::Instant;

/// What a program may want to react to. The number is the window's.
pub enum News {
    Action(u32, Action),
    /// A key that no widget had a use for.
    Key(u32, Key),
    /// Text that no widget had a use for.
    Typed(u32, String),
    /// A mouse button went down somewhere in the window.
    Press(u32),
    Focus(u32, bool),
    /// A window has another size now.
    Resized {
        window: u32,
        width: u32,
        height: u32,
    },
    /// The user wants it closed.
    Close(u32),
    /// Something that isn't about one of our windows.
    System(SystemEvent),
    /// Another program calls. Answer with [`Session::reply`].
    Call(Call),
    /// The answer to [`Session::find_pictures`]: their paths
    Pictures(Vec<String>),
    /// The answer to [`Session::read_picture`], without one if it can't be read
    Picture {
        path: String,
        size: (u32, u32),
        image: Option<Image>,
    },
    /// The time given to [`Session::next`] has come.
    Time,
}

pub struct Session {
    /// In the shared library
    raw: *mut (),
    /// Windows that are open. They are the library's.
    windows: BTreeMap<u32, ManuallyDrop<Ui>>,
    settings: Settings,
}

impl Drop for Session {
    fn drop(&mut self) {
        (abi::functions().drop_session)(self.raw)
    }
}

impl Session {
    pub fn new(css: &str) -> Result<Session> {
        let raw = (abi::functions().new_session)(css.into()).result()?;
        let mut session = Session { raw, windows: BTreeMap::new(), settings: Settings::default() };
        session.settings = session.settings_now();
        Ok(session)
    }

    /// Call another program.
    pub fn call(&mut self, to: &str, member: &str, body: Value) -> Result<(Value, Vec<bwos::Handle>)> {
        self.call_program(to, member, &body)
    }

    /// Tell another program something without waiting for it. See [`bwbus::Bus::post`].
    pub fn post(&mut self, to: &str, member: &str, body: Value) -> Result<()> {
        self.post_program(to, member, &body)
    }

    pub fn reply(&self, call: &Call, result: std::result::Result<Value, String>) -> Result<()> {
        match result {
            Ok(v) => self.answer(call, Some(&v), ""),
            Err(why) => self.answer(call, None, &why),
        }
    }

    /// Create a window. It appears once [`Session::next`] waits.
    pub fn open(&mut self, title: &str, width: u32, height: u32) -> Result<u32> {
        let id = self.open_window(title, width, height)?;
        // SAFETY: it stays until the window is closed, and then this goes first.
        self.windows.insert(id, unsafe { Ui::borrowed(self.ui_of(id) as usize as *mut ()) });
        Ok(id)
    }

    /// Create a menu or something like it, on one of our windows and this far from its corner. It never has the
    /// keyboard. [`News::Close`] says when the user clicked elsewhere.
    pub fn open_popup(&mut self, parent: u32, (x, y): (i32, i32), (width, height): (u32, u32)) -> Result<u32> {
        let id = self.open_popup_window(parent, x, y, width, height)?;
        // SAFETY: as above.
        self.windows.insert(id, unsafe { Ui::borrowed(self.ui_of(id) as usize as *mut ()) });
        Ok(id)
    }

    /// Put a popup somewhere else on its window.
    pub fn move_popup(&mut self, popup: u32, (x, y): (i32, i32)) -> Result<()> {
        self.place_popup(popup, x, y)
    }

    /// Does nothing if it is closed already.
    pub fn close(&mut self, window: u32) -> Result<()> {
        self.windows.remove(&window);
        self.close_window(window)
    }

    /// Panics if the window is closed.
    pub fn ui(&mut self, window: u32) -> &mut Ui {
        self.windows.get_mut(&window).expect("window is closed")
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Use these settings from now on. Doesn't save them.
    pub fn apply(&mut self, settings: Settings) -> Result<()> {
        self.use_settings(&settings)?;
        self.settings = settings;
        Ok(())
    }

    /// Look for the wallpapers that the system has. [`News::Pictures`] says what there is.
    pub fn find_pictures(&mut self) -> Result<()> {
        self.look_for_pictures()
    }

    /// Read a PNG, JPEG, WebP, GIF or SVG file, enlarged or shrunk to cover this many pixels exactly. What doesn't
    /// begin with `/` is a wallpaper of an installed theme. It comes as [`News::Picture`], since large ones take a while.
    pub fn read_picture(&mut self, path: &str, width: u32, height: u32) -> Result<()> {
        self.get_picture(path, width, height)
    }

    /// Wait until something happens, or until this time.
    pub fn next(&mut self, until: Option<Instant>) -> Result<News> {
        self.next_news(until.map(|u| u.saturating_duration_since(Instant::now())))
    }
}

/// A program with one window.
pub struct App {
    pub session: Session,
    window: u32,
    ready: bool,
}

impl App {
    /// Connect to the session. The window opens on the first call to
    /// [`App::next_action`], so fill it before that. It is smaller than this if
    /// the main monitor doesn't have the room.
    pub fn new(title: &str, css: &str, width: u32, height: u32) -> Result<App> {
        let mut session = Session::new(css)?;
        // They are sent before anything else.
        let mut monitors = Monitors::default();
        loop {
            match session.next(None)? {
                News::System(SystemEvent::Screen { .. }) => break,
                News::System(e) => drop(monitors.hear(&e)),
                _ => {}
            }
        }
        // Some space around it, and for the frame.
        let room = |side: u32| side.saturating_sub(40).max(1);
        let work = monitors.all()[0].work;
        let (width, height) = (width.min(room(work.w)), height.min(room(work.h)));
        let window = session.open(title, width, height)?;
        Ok(App { session, window, ready: false })
    }

    pub fn ui(&mut self) -> &mut Ui {
        self.session.ui(self.window)
    }

    /// Scroll so that a widget can be seen.
    pub fn reveal(&mut self, id: Id) {
        self.session.layout(self.window);
        self.ui().reveal(id);
    }

    /// Wait until the user does something. None if they closed the window.
    pub fn next_action(&mut self) -> Result<Option<Action>> {
        loop {
            match self.next_news()? {
                News::Action(_, a) => return Ok(Some(a)),
                News::Close(_) => return Ok(None),
                News::Call(call) => self.session.reply(&call, Err("no methods here".into()))?,
                _ => {}
            }
        }
    }

    /// Wait until anything happens, for programs that want to know more than what
    /// the user does.
    pub fn next_news(&mut self) -> Result<News> {
        if !std::mem::replace(&mut self.ready, true) {
            self.session.ready()?;
        }
        self.session.next(None)
    }
}
