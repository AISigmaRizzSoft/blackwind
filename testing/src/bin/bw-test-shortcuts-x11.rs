// SPDX-License-Identifier: MIT
//! An X11 app that has shortcuts everywhere: Ctrl+Alt+P, with any locks, and the key to play. It tries to get A too, which
//! only works while it is in use itself. It writes to a file what it hears, and Q lets go of Ctrl+Alt+P.
//!
//!     bw-test-shortcuts-x11 FILE
use std::error::Error;
use std::fs::File;
use std::io::Write;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

fn main() -> Result<(), Box<dyn Error>> {
    let mut file = File::create(std::env::args().nth(1).ok_or("which file?")?)?;
    let (c, n) = x11rb::connect(None)?;
    let (root, window) = (c.setup().roots[n].root, c.generate_id()?);
    let aux = CreateWindowAux::new().background_pixel(0x40407f).event_mask(EventMask::KEY_PRESS);
    c.create_window(24, window, root, 0, 0, 160, 100, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Music")?;
    let how = GrabMode::ASYNC;
    let grab = |modifiers: ModMask, key: u8| c.grab_key(false, root, modifiers, key + 8, how, how);
    let (all, lock, num) = (ModMask::CONTROL | ModMask::M1, ModMask::LOCK, ModMask::M2);
    let each = [all, all | lock, all | num, all | lock | num];
    for modifiers in each {
        grab(modifiers, 25)?.check()?;
    }
    grab(ModMask::ANY, 164)?.check()?;
    grab(ModMask::from(0u16), 30)?.check()?;
    c.map_window(window)?;
    c.sync()?;
    let mut lines = 0;
    let mut say = |text: String| {
        lines += 1;
        writeln!(file, "{lines} {text}")
    };
    loop {
        match c.wait_for_event()? {
            Event::KeyPress(e) => {
                let from = if e.event == root { "root" } else { "window" };
                say(format!("down {} {} {from}", e.detail - 8, u16::from(e.state)))?;
                if e.detail - 8 == 16 {
                    for modifiers in each {
                        c.ungrab_key(25 + 8, root, modifiers)?;
                    }
                    c.sync()?;
                    say("let go".into())?;
                }
            }
            Event::KeyRelease(e) if e.event == root => say(format!("up {} {}", e.detail - 8, u16::from(e.state)))?,
            _ => {}
        }
    }
}
