// SPDX-License-Identifier: MIT
//! Shows a BlackWind session in a window on another desktop, for trying it out.
//!
//!     bw-nested [wayland|x11] [/dev/dri/renderD128]
//!
//! Without an argument it uses Wayland if there is a `WAYLAND_DISPLAY`, and else
//! X11. The compositor knows nothing of either, see [`bwwm::output`]. This ends
//! when the window is closed, and so does the session if it is `essential` there.
//!
//! The graphics card puts the windows together if it can: the computer's main one,
//! if not said otherwise. With `/dev/null` it never does.
//!
//! The other desktop keeps its shortcuts, such as Alt+Tab. Pressing and letting
//! go of Ctrl+Shift sends all keys here, as far as it allows that, and doing so
//! again ends it.
mod wayland;
mod x11;

use bwbus::{map, until_session_ends, Bus};
use bwos::gpu::RenderDevice;
use bwos::{wait, Channel, Source, Wait};
use bwwm::output::{encode, next_whole, Input, Show, Whole};
use bwwm::scene::Card;
use std::io::{Error, Result};
use std::path::Path;

/// The compositor's end.
pub struct Desktop {
    bus: Bus,
    channel: Channel,
    /// Keys and buttons that it thinks are held.
    keys: Vec<u32>,
    buttons: Vec<u32>,
    /// Ctrl and Shift went down, and nothing else since.
    chord: bool,
}

/// Which frame of which memory.
pub type Frame = (u32, u32);

fn disconnected(e: Error, where_: &str) -> Error {
    Error::new(e.kind(), format!("{where_}: {e}"))
}

const CTRL: [u32; 2] = [29, 97];
const SHIFT: [u32; 2] = [42, 54];

impl Desktop {
    fn open() -> Result<Desktop> {
        let mut bus = Bus::connect().map_err(|e| Error::other(format!("systemb unavailable: {e}")))?;
        let (_, handles) = bus
            .call("compositor", "connect-screen", map([]), &[])
            .map_err(|e| Error::other(format!("compositor unavailable: {e}")))?;
        let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no channel"))?;
        Ok(Desktop { bus, channel: Channel::from_handle(handle), keys: vec![], buttons: vec![], chord: false })
    }

    /// The window is there.
    pub fn ready(&mut self) -> Result<()> {
        self.bus.ready().map_err(|e| disconnected(e, "systemb disconnected"))
    }

    pub fn next(&self) -> Result<Option<Whole<Show>>> {
        next_whole(&self.channel).map_err(|e| disconnected(e, "compositor disconnected"))
    }

    pub fn send(&self, input: Input) -> Result<()> {
        self.channel.send(&encode(&input), &[]).map_err(|e| disconnected(e, "compositor disconnected"))
    }

    /// True if the user wants to change who gets all keys.
    pub fn key(&mut self, code: u32, pressed: bool) -> Result<bool> {
        let held = self.keys.iter().position(|k| *k == code);
        match (pressed, held) {
            (true, None) => self.keys.push(code),
            (false, Some(i)) => drop(self.keys.swap_remove(i)),
            // The compositor's layers repeat keys themselves.
            _ => return Ok(false),
        }
        let has = |any: [u32; 2]| self.keys.iter().any(|k| any.contains(k));
        if pressed {
            self.chord = has(CTRL) && has(SHIFT) && self.keys.len() == 2;
        }
        self.send(Input::Key { code, pressed })?;
        Ok(!pressed && self.keys.is_empty() && std::mem::take(&mut self.chord))
    }

    pub fn keys_away(&mut self) -> Result<()> {
        self.keys.clear();
        self.chord = false;
        self.send(Input::KeysAway)
    }

    pub fn button(&mut self, button: u32, pressed: bool) -> Result<()> {
        self.chord = false;
        self.buttons.retain(|b| *b != button);
        if pressed {
            self.buttons.push(button);
        }
        self.send(Input::Button { button, pressed })
    }

    /// Whether the pointer really left. While a button is held, it hasn't.
    pub fn pointer_away(&mut self) -> Result<()> {
        if self.buttons.is_empty() {
            self.send(Input::PointerAway)?;
        }
        Ok(())
    }

    /// Wait for the compositor or this.
    pub fn wait(&mut self, other: &dyn Source, other_writable: bool) -> Result<bool> {
        let other = Wait { source: other, readable: true, writable: other_writable };
        let ready = wait(&[Wait::read(self.bus.source()), Wait::read(&self.channel), other], None)
            .map_err(|e| disconnected(e, "session connection ended"))?;
        while let Some(call) = self.bus.next_call().map_err(|e| disconnected(e, "systemb disconnected"))? {
            self.bus
                .reply(&call, Err("no methods here".into()))
                .map_err(|e| disconnected(e, "systemb disconnected"))?;
        }
        Ok(ready[2])
    }
}

/// The graphics card, if it can draw. The log says why not.
pub fn open_card(device: Option<&Path>) -> Option<Card> {
    let device = device.map_or_else(RenderDevice::find, RenderDevice::at);
    let card = device.and_then(|d| Card::new(d, false));
    card.inspect_err(|e| eprintln!("nested: draws without the graphics card: {e}")).ok()
}

pub fn title(all_keys: bool) -> &'static str {
    match all_keys {
        true => "BlackWind (has all keys, Ctrl+Shift to stop)",
        false => "BlackWind (Ctrl+Shift to send all keys here)",
    }
}

fn run() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let device = args.pop_if(|a| a.starts_with('/'));
    let device = device.as_deref().map(Path::new);
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let on_wayland = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] if set("WAYLAND_DISPLAY") => true,
        [] if set("DISPLAY") => false,
        [] => return Err(Error::other("there is no desktop to open a window on: no WAYLAND_DISPLAY or DISPLAY")),
        ["wayland"] => true,
        ["x11"] => false,
        _ => return Err(Error::other("usage: bw-nested [wayland|x11] [/dev/dri/renderD128]")),
    };
    let desktop = Desktop::open()?;
    if on_wayland {
        wayland::run(desktop, device)
    } else {
        x11::run(desktop, device)
    }
}

fn main() {
    if let Err(e) = until_session_ends(run()) {
        eprintln!("nested: {e}");
        std::process::exit(1);
    }
}
