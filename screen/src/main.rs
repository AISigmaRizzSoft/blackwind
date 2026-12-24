// SPDX-License-Identifier: MIT
//! Shows a BlackWind session on the computer's own screen, and gives it the
//! keyboard and mouse.
//!
//!     bw-screen [MONITOR] [/dev/dri/renderD128] [--draw-pointer]
//!
//! MONITOR is a name such as `HDMI-A-1`, for when there are several. Only one is
//! used. The graphics card that it is connected to puts the windows together if it
//! can, or another one if said so. With `/dev/null` none does. The compositor
//! knows nothing of all this, see [`bwwm::output`]. If this crashes and starts
//! again, all windows are still there.
//!
//! The graphics card also shows the pointer over everything else, so that moving it
//! draws nothing. If that goes wrong, `--draw-pointer` makes it a part of the picture.
//!
//! Ctrl+Alt+F1 to F12 go to other sessions and text consoles.
use bwbus::{map, until_session_ends, Bus};
use bwos::console::{Console, Event, Pointer};
use bwos::gpu::RenderDevice;
use bwos::{wait, Access, Channel, SharedMemory, Wait};
use bwwm::output::{encode, next_whole, possible, Input, Show, FRAMES};
use bwwm::scene::Card;
use std::io::{Error, Result};
use std::path::Path;

const CTRL: [u32; 2] = [29, 97];
const ALT: [u32; 2] = [56, 100];

/// The number of an F key.
fn function_key(code: u32) -> Option<u32> {
    match code {
        59..=68 => Some(code - 58),
        87 | 88 => Some(code - 76),
        _ => None,
    }
}

/// Turns what devices do into what the desktop understands.
#[derive(Default)]
struct Devices {
    /// Two keyboards can hold the same key.
    keys: Vec<u32>,
    buttons: Vec<u32>,
    at: (f64, f64),
    /// Until then the pointer is in the middle.
    moved: bool,
    /// Less than a whole step of scrolling.
    rest: (f64, f64),
    size: (u32, u32),
}

/// What to do about an event.
#[derive(Debug, PartialEq)]
enum Do {
    Send(Input),
    SwitchTo(u32),
}

impl Devices {
    fn resize(&mut self, size: (u32, u32)) -> Input {
        if !self.moved {
            self.at = (size.0 as f64 / 2.0, size.1 as f64 / 2.0);
        }
        self.size = size;
        self.move_to(self.at)
    }

    fn place(&self) -> (i32, i32) {
        (self.at.0 as i32, self.at.1 as i32)
    }

    fn pointer(&self) -> Input {
        let (x, y) = self.place();
        Input::Pointer { x, y }
    }

    fn move_to(&mut self, (x, y): (f64, f64)) -> Input {
        let end = |size: u32| size.saturating_sub(1) as f64;
        self.at = (x.clamp(0.0, end(self.size.0)), y.clamp(0.0, end(self.size.1)));
        self.pointer()
    }

    fn event(&mut self, event: Event) -> Vec<Do> {
        let send = |i| vec![Do::Send(i)];
        match event {
            Event::Key { code, pressed: true } => {
                let is_first = !self.keys.contains(&code);
                self.keys.push(code);
                let has = |any: [u32; 2]| self.keys.iter().any(|k| any.contains(k));
                match function_key(code).filter(|_| has(CTRL) && has(ALT)) {
                    Some(n) => vec![Do::SwitchTo(n)],
                    None if is_first => send(Input::Key { code, pressed: true }),
                    None => vec![],
                }
            }
            Event::Key { code, .. } => {
                let Some(i) = self.keys.iter().position(|k| *k == code) else { return vec![] };
                self.keys.swap_remove(i);
                match self.keys.contains(&code) {
                    true => vec![],
                    false => send(Input::Key { code, pressed: false }),
                }
            }
            Event::Move { x, y } => {
                self.moved = true;
                let old = self.pointer();
                let new = self.move_to((self.at.0 + x, self.at.1 + y));
                if new == old {
                    return vec![];
                }
                send(new)
            }
            Event::MoveTo { x, y } => {
                self.moved = true;
                let new = self.move_to((x * self.size.0 as f64, y * self.size.1 as f64));
                send(new)
            }
            Event::Button { button, pressed } => {
                let held = self.buttons.iter().position(|b| *b == button);
                match held {
                    Some(i) if !pressed => drop(self.buttons.swap_remove(i)),
                    None if pressed => self.buttons.push(button),
                    _ => return vec![],
                }
                send(Input::Button { button, pressed })
            }
            Event::Scroll { x, y } => {
                let all = (self.rest.0 + x, self.rest.1 + y);
                self.rest = (all.0.fract(), all.1.fract());
                match (all.0 as i32, all.1 as i32) {
                    (0, 0) => vec![],
                    (x, y) => send(Input::Scroll { x, y }),
                }
            }
            Event::Away => {
                self.keys.clear();
                self.rest = (0.0, 0.0);
                let up = std::mem::take(&mut self.buttons).into_iter();
                let mut all: Vec<Do> = up.map(|button| Do::Send(Input::Button { button, pressed: false })).collect();
                all.extend([Do::Send(Input::KeysAway), Do::Send(Input::PointerAway)]);
                all
            }
            Event::Back => send(self.pointer()),
            Event::Screen => vec![],
        }
    }
}

/// The compositor's memory.
struct Memory {
    number: u32,
    size: (u32, u32),
    pixels: SharedMemory,
}

fn run() -> Result<()> {
    let mut bus = Bus::connect()?;
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let draw_pointer = args.iter().position(|a| a == "--draw-pointer").map(|i| args.remove(i)).is_some();
    let device = args.pop_if(|a| a.starts_with('/'));
    let mut console = Console::open(args.pop())?;
    let (_, handles) = bus.call("compositor", "connect-screen", map([]), &[])?;
    let handle = handles.into_iter().next().ok_or_else(|| Error::other("the compositor sent no channel"))?;
    let channel = Channel::from_handle(handle);
    let send = |input: Input| channel.send(&encode(&input), &[]);

    let mut devices = Devices::default();
    let mut memory: Option<Memory> = None;
    let mut own_pointer = !draw_pointer;
    let offer = |console: &Console, own: bool| {
        send(Input::OwnPointer { largest: if own { console.largest_pointer() } else { 0 } })
    };
    offer(&console, own_pointer)?;
    // Frames that nobody has seen yet, and the first time everything is there.
    let mut waiting: Vec<(u32, u32)> = vec![];
    let mut is_ready = false;
    let fit = |console: &Console, now: Option<(u32, u32)>| match console.size().map(|(w, h)| possible(w, h)) {
        Some((width, height)) if now != Some((width, height)) => send(Input::Size { width, height }),
        _ => Ok(()),
    };
    fit(&console, None)?;

    let device = device.map_or_else(|| console.render_device(), |d| RenderDevice::at(Path::new(&d)));
    let mut card = match device.and_then(|d| Card::new(d, true)) {
        Ok(c) => {
            eprintln!("screen: draws with the graphics card: {}", c.name());
            send(Input::Compose { scenes: true })?;
            Some(c)
        }
        Err(e) => {
            eprintln!("screen: draws without the graphics card: {e}");
            None
        }
    };
    let lose = |card: &mut Option<Card>, why: Error| {
        eprintln!("screen: draws without the graphics card from now on: {why}");
        *card = None;
        send(Input::Compose { scenes: false })
    };
    // The canvas on the monitor, and the one that is about to be.
    let (mut front, mut coming): (Option<usize>, Option<usize>) = (None, None);
    let mut is_moved = false;
    loop {
        // First, since everything else can take longer.
        if std::mem::take(&mut is_moved) {
            if let Err(e) = console.move_pointer(devices.place()) {
                eprintln!("screen: the graphics card doesn't move the pointer: {e}");
                own_pointer = false;
                let _ = console.set_pointer(None);
                offer(&console, own_pointer)?;
            }
        }
        while let Some((message, handle, pictures)) = next_whole::<Show>(&channel)? {
            match message {
                Show::Memory { number, width, height } => {
                    let handle = handle.ok_or_else(|| Error::other("the compositor sent no memory"))?;
                    let pixels = SharedMemory::open(handle, Access::ReadOnly)?;
                    if pixels.words() < (width * height * FRAMES) as usize {
                        return Err(Error::other("the compositor sent too little memory"));
                    }
                    memory = Some(Memory { number, size: (width, height), pixels });
                    send(devices.resize((width, height)))?;
                    // If that fails, it will the next time as well.
                    let _ = console.move_pointer(devices.place());
                    if let Some(c) = &mut card {
                        // Nobody will see this one, but the desktop waits for it.
                        if let Some(scene) = c.drawn.take() {
                            send(Input::Shown { scene })?;
                        }
                        (front, coming) = (None, None);
                        if let Err(e) = c.resize((width, height)) {
                            lose(&mut card, e)?;
                        }
                    }
                }
                Show::Pointer { width, height, hot } => {
                    let look = handle.map(|h| -> Result<Pointer> {
                        let memory = SharedMemory::open(h, Access::ReadOnly)?;
                        let mut pixels = vec![0; memory.words().min((width * height) as usize)];
                        memory.copy_out(0, &mut pixels);
                        Ok(Pointer { width, height, hot, pixels })
                    });
                    let look = look.transpose()?;
                    if let Err(e) = console.set_pointer(look.as_ref().filter(|_| own_pointer)) {
                        eprintln!("screen: the graphics card doesn't show the pointer: {e}");
                        own_pointer = false;
                        offer(&console, own_pointer)?;
                    }
                }
                // From before it knew that the card draws.
                Show::Frame { memory, frame } if card.is_some() => send(Input::Done { memory, frame })?,
                Show::Frame { memory, frame } => waiting.push((memory, frame)),
                Show::Scene { number, .. } => card.iter_mut().for_each(|c| c.scene = Some((number, pictures.clone()))),
                _ => {
                    if let Some(c) = &mut card {
                        c.buffer(message, handle)?;
                    }
                }
            }
        }
        if let Some(c) = card.as_mut().filter(|_| console.can_show()) {
            if let Some(scene) = c.drawn.take() {
                send(Input::Shown { scene })?;
                if let Some(old) = std::mem::replace(&mut front, coming.take()) {
                    c.busy[old] = false;
                }
            }
            let (has, needs) = (memory.as_ref().map(|m| m.size), console.size());
            let result = if has == needs {
                c.draw().and_then(|canvas| {
                    let Some(i) = canvas else { return Ok(()) };
                    coming = Some(i);
                    console.show_drawn(c.canvases[i].memory().ok_or(std::io::ErrorKind::Unsupported)?)?;
                    if !std::mem::replace(&mut is_ready, true) {
                        bus.ready()?;
                    }
                    Ok(())
                })
            } else if needs.is_some_and(|(w, h)| possible(w, h) != (w, h)) {
                Err(Error::other("the monitor is too large"))
            } else {
                // There will be one with the right size.
                c.scene.take().map_or(Ok(()), |(scene, _)| send(Input::Shown { scene }))
            };
            if let Err(e) = result {
                lose(&mut card, e)?;
            }
        }
        // Only the last one matters. Without a screen it waits, and the
        // compositor stops drawing when it has no more frames.
        if console.can_show() {
            for (i, (number, frame)) in waiting.iter().enumerate() {
                if let Some(m) = memory.as_ref().filter(|m| m.number == *number && i + 1 == waiting.len()) {
                    let start = *frame as usize * (m.size.0 * m.size.1) as usize;
                    console.show(&m.pixels, start, m.size)?;
                }
                send(Input::Done { memory: *number, frame: *frame })?;
            }
            if !waiting.is_empty() && !std::mem::replace(&mut is_ready, true) {
                bus.ready()?;
            }
            waiting.clear();
        }
        let sources = console.sources()?;
        let mut waits = vec![Wait::read(bus.source()), Wait::read(&channel)];
        waits.extend(sources.iter().map(|s| Wait::read(s)));
        wait(&waits, None)?;
        while let Some(call) = bus.next_call()? {
            bus.reply(&call, Err("no methods here".into()))?;
        }
        for event in console.events()? {
            is_moved = true;
            if event == Event::Screen {
                fit(&console, memory.as_ref().map(|m| m.size))?;
                offer(&console, own_pointer)?;
            }
            for what in devices.event(event) {
                match what {
                    Do::Send(input) => send(input)?,
                    Do::SwitchTo(number) => console.switch_to(number),
                }
            }
        }
    }
}

fn main() {
    if let Err(e) = until_session_ends(run()) {
        eprintln!("screen: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> Devices {
        let mut d = Devices::default();
        d.resize((1280, 720));
        assert_eq!(d.resize((800, 600)), Input::Pointer { x: 400, y: 300 });
        d
    }

    fn key(code: u32, pressed: bool) -> Event {
        Event::Key { code, pressed }
    }

    #[test]
    fn pointer_stays_on_the_screen() {
        let mut d = devices();
        assert_eq!(d.event(Event::Move { x: 0.4, y: 0.0 }), []);
        assert_eq!(d.event(Event::Move { x: 0.7, y: 0.0 }), [Do::Send(Input::Pointer { x: 401, y: 300 })]);
        assert_eq!(d.event(Event::Move { x: 1e9, y: -1e9 }), [Do::Send(Input::Pointer { x: 799, y: 0 })]);
        assert_eq!(d.event(Event::MoveTo { x: 0.5, y: 1.0 }), [Do::Send(Input::Pointer { x: 400, y: 599 })]);
        assert_eq!(d.resize((320, 200)), Input::Pointer { x: 319, y: 199 });
    }

    #[test]
    fn two_keyboards() {
        let mut d = devices();
        assert_eq!(d.event(key(30, true)).len(), 1);
        assert_eq!(d.event(key(30, true)), []);
        assert_eq!(d.event(key(30, false)), []);
        assert_eq!(d.event(key(30, false)).len(), 1);
        assert_eq!(d.event(key(30, false)), []);
    }

    #[test]
    fn other_sessions() {
        let mut d = devices();
        assert_eq!(d.event(key(61, true)).len(), 1);
        d.event(key(61, false));
        d.event(key(29, true));
        d.event(key(100, true));
        assert_eq!(d.event(key(61, true)), [Do::SwitchTo(3)]);
        assert_eq!(d.event(key(88, true)), [Do::SwitchTo(12)]);
        d.event(Event::Button { button: 1, pressed: true });
        let up = Do::Send(Input::Button { button: 1, pressed: false });
        assert_eq!(d.event(Event::Away), [up, Do::Send(Input::KeysAway), Do::Send(Input::PointerAway)]);
        // Nothing is held any more.
        assert_eq!(d.event(key(61, true)).len(), 1);
        assert!(matches!(d.event(Event::Back)[..], [Do::Send(Input::Pointer { .. })]));
    }

    #[test]
    fn slow_scrolling_adds_up() {
        let mut d = devices();
        assert_eq!(d.event(Event::Scroll { x: 0.0, y: 0.6 }), []);
        assert_eq!(d.event(Event::Scroll { x: 0.0, y: 0.6 }), [Do::Send(Input::Scroll { x: 0, y: 1 })]);
    }
}
