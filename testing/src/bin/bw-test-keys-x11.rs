// SPDX-License-Identifier: MIT
//! An X11 app that grabs the keyboard, as virtual machines do. It writes to a file which keys are pressed, and when the
//! user goes to another window. On A it lets go of the keyboard, or takes it again. On B it does that for a menu.
//!
//!     bw-test-keys-x11 FILE
use std::error::Error;
use std::fs::File;
use std::io::Write;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const A: u8 = 30;
const B: u8 = 48;

struct App {
    c: RustConnection,
    file: File,
    lines: usize,
    window: u32,
}

impl App {
    /// Numbered, so that none is too much.
    fn say(&mut self, text: &str) -> Result<(), Box<dyn Error>> {
        self.lines += 1;
        Ok(writeln!(self.file, "{} {text}", self.lines)?)
    }

    fn grab(&mut self) -> Result<(), Box<dyn Error>> {
        let how = GrabMode::ASYNC;
        let status = self.c.grab_keyboard(true, self.window, x11rb::CURRENT_TIME, how, how)?.reply()?.status;
        self.say(if status == GrabStatus::SUCCESS { "grabbed" } else { "refused" })
    }

    fn let_go(&mut self) -> Result<(), Box<dyn Error>> {
        self.c.ungrab_keyboard(x11rb::CURRENT_TIME)?;
        self.c.sync()?;
        self.say("let go")
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let file = File::create(std::env::args().nth(1).ok_or("which file?")?)?;
    let (c, n) = x11rb::connect(None)?;
    let (root, window, menu) = (c.setup().roots[n].root, c.generate_id()?, c.generate_id()?);
    let atom = |name: &str| -> Result<u32, Box<dyn Error>> { Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let (protocols, delete) = (atom("WM_PROTOCOLS")?, atom("WM_DELETE_WINDOW")?);
    let aux =
        CreateWindowAux::new().background_pixel(0x40407f).event_mask(EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE);
    c.create_window(24, window, root, 0, 0, 160, 100, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Machine")?;
    c.change_property32(PropMode::REPLACE, window, protocols, AtomEnum::ATOM, &[delete])?;
    let aux = CreateWindowAux::new().background_pixel(0xffffff).override_redirect(1);
    c.create_window(24, menu, root, 20, 20, 60, 80, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
    c.map_window(window)?;
    c.flush()?;

    let mut app = App { c, file, lines: 0, window };
    let (mut begun, mut has_keys) = (false, false);
    loop {
        let own = |mode| mode != NotifyMode::GRAB && mode != NotifyMode::UNGRAB;
        match app.c.wait_for_event()? {
            Event::FocusIn(e) if own(e.mode) => {
                if std::mem::replace(&mut begun, true) {
                    app.say("back")?;
                } else {
                    app.grab()?;
                    has_keys = true;
                }
            }
            Event::FocusOut(e) if own(e.mode) => app.say("away")?,
            Event::KeyPress(e) => {
                app.say(&format!("key {}", e.detail - 8))?;
                if e.detail - 8 == A {
                    has_keys = !has_keys;
                    if has_keys {
                        app.grab()?
                    } else {
                        app.let_go()?
                    }
                }
                if e.detail - 8 == B {
                    app.let_go()?;
                    app.grab()?;
                    app.c.map_window(menu)?;
                    app.c.flush()?;
                }
            }
            Event::ClientMessage(e) if e.data.as_data32()[0] == delete => return app.say("closed"),
            _ => {}
        }
    }
}
