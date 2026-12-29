// SPDX-License-Identifier: MIT
//! The win32 layer: windows of win32 programs on a BlackWind desktop.
//!
//!     bw-win32 NAME
//!
//! where programs get WIN32_DISPLAY=NAME.
//!
//! Programs talk to it as described in [`bw32`]. For those that run in Wine, a
//! driver does that, so no X11 or Wayland is needed. Programs of one session,
//! such as one Wine prefix, know of each other's windows. Others don't.
mod clipboard;
mod formats;
mod input;
mod keyboard;
mod view;
mod window;

use bw32::{socket_path, Notice, Pointer, Request, VERSION};
use bw_abi::{In, Keep, Out, State};
use bw_app::titlebar::Look;
use bw_native::{Display, Event};
use bwbus::{until_session_ends, Bus, Call, HAND_OVER, SYSTEMB};
use bwos::unix::Listener;
use bwos::{wait, Channel, Handle, Received, Wait};
use bwwm::monitors::Monitors;
use knight::Fonts;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Error, Read, Result};
use std::path::Path;
use std::time::Instant;
use view::View;
use window::Window;

const MAX_PROGRAMS: usize = 200;
/// Requests of one program before it is another's turn.
const TURN: usize = 200;
/// Notices that wait for a program. One with more isn't going to read them.
const MAX_WAITING: usize = 20_000;

/// Programs and sessions are known by numbers that are never used again.
type Id = u32;
/// A window: its session, and the number in its win32 handle.
type Key = (Id, u32);

struct Program {
    channel: Channel,
    /// None until it has said hello.
    session: Option<Id>,
    name: String,
    waiting: VecDeque<(Notice, Option<Handle>)>,
    /// What the pointer looks like on its windows.
    pointer: input::Look,
}

struct Session {
    secret: u64,
    view: View,
    /// The program that asked for another screen mode.
    mode_by: Option<Id>,
    clipboard: clipboard::Clipboard,
}

struct Layer {
    display: Display,
    look: Look,
    monitors: Monitors,
    programs: BTreeMap<Id, Program>,
    sessions: BTreeMap<Id, Session>,
    last_id: Id,
    windows: BTreeMap<Key, Window>,
    /// The order that programs want them in, front first.
    stacked: Vec<Key>,
    /// Which window has a slot at the compositor.
    slots: BTreeMap<u32, Key>,
    input: input::Input,
    transfers: clipboard::Transfers,
    /// Set when the compositor can't be reached any more.
    lost: Option<Error>,
}

bw_abi::keep!(struct Program { channel, session, name, waiting, pointer });
bw_abi::keep!(struct Session { secret, view, mode_by, clipboard });
bw_abi::keep!(
    struct Layer {
        display, monitors, programs, sessions, last_id, windows, stacked, slots, input, transfers
    } new { look: load_look().map_err(|e| e.to_string())?, lost: None }
);
bw_abi::keep!(struct Whole { speaks, bus, call, listener, layer });

/// All that the next version needs.
struct Whole {
    speaks: Speaks,
    bus: Bus,
    /// The one that asks for it
    call: Call,
    listener: Listener,
    layer: Layer,
}

/// The version of the protocol that programs use, which don't start again.
struct Speaks;

impl Keep for Speaks {
    fn write(&self, out: &mut Out) -> State {
        VERSION.write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        match u32::read(state, from)? {
            VERSION => Ok(Speaks),
            other => Err(format!("programs speak version {other}, not {VERSION}")),
        }
    }
}

impl Layer {
    /// Keep the result of something that only fails without a compositor.
    fn sent<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.lost.get_or_insert(e);
                None
            }
        }
    }

    fn new_id(&mut self) -> Id {
        self.last_id += 1;
        self.last_id
    }

    fn tell(&mut self, program: Id, notice: Notice) {
        self.tell_with(program, notice, None);
    }

    fn tell_with(&mut self, program: Id, notice: Notice, handle: Option<Handle>) {
        let Some(p) = self.programs.get_mut(&program) else { return };
        // Only the last of several is news.
        if let Some((last, _)) = p.waiting.back_mut() {
            let same = match (&*last, &notice) {
                (Notice::PointerMove { window: a, .. }, Notice::PointerMove { window: b, .. }) => a == b,
                (Notice::Configure { window: a, .. }, Notice::Configure { window: b, .. }) => a == b,
                _ => false,
            };
            if same {
                *last = notice;
                return;
            }
        }
        p.waiting.push_back((notice, handle));
    }

    /// Tell the program that a window belongs to.
    fn tell_owner(&mut self, key: Key, notice: Notice) {
        if let Some(program) = self.windows.get(&key).map(|w| w.program) {
            self.tell(program, notice);
        }
    }

    fn members(&self, session: Id) -> Vec<Id> {
        self.programs.iter().filter(|(_, p)| p.session == Some(session)).map(|(id, _)| *id).collect()
    }

    /// Send what is waiting. False if the program has stopped listening.
    fn send_waiting(&mut self, id: Id) -> bool {
        let Some(p) = self.programs.get_mut(&id) else { return true };
        while let Some((notice, handle)) = p.waiting.front() {
            let handles: Vec<&Handle> = handle.iter().collect();
            match p.channel.try_send(&notice.pack(), &handles) {
                Ok(true) => drop(p.waiting.pop_front()),
                Ok(false) => return p.waiting.len() < MAX_WAITING,
                Err(_) => return false,
            }
        }
        true
    }

    fn screen_notice(&self, session: Id) -> Notice {
        let v = &self.sessions[&session].view;
        let (width, height) = (v.size.0 as u32, v.size.1 as u32);
        let (real, work) = ((v.real.0 as u32, v.real.1 as u32), v.monitors[0].work);
        Notice::Screen { width, height, real, work, others: v.monitors[1..].to_vec() }
    }

    /// The real screen or a session's mode is different now.
    fn screen_changed(&mut self) {
        for id in self.sessions.keys().copied().collect::<Vec<_>>() {
            let s = self.sessions.get_mut(&id).unwrap();
            let view = View::new(&self.monitors, s.view.mode);
            if s.view == view {
                continue;
            }
            s.view = view;
            let notice = self.screen_notice(id);
            self.members(id).into_iter().for_each(|p| self.tell(p, notice.clone()));
            self.windows.iter_mut().filter(|(k, _)| k.0 == id).for_each(|(_, w)| w.dirty = true);
        }
    }

    fn set_mode(&mut self, session: Id, by: Option<Id>, mode: Option<(i32, i32)>) {
        let s = self.sessions.get_mut(&session).unwrap();
        s.view.mode = mode;
        s.mode_by = by.filter(|_| mode.is_some());
        // Compared with the new one there.
        let view = View::new(&self.monitors, mode);
        if (s.view.size, s.view.scale) != (view.size, view.scale) {
            self.screen_changed();
        }
    }

    // Programs.

    fn accept(&mut self, listener: &Listener) {
        while let Some((channel, _)) = listener.accept() {
            if self.programs.len() < MAX_PROGRAMS {
                let id = self.new_id();
                let (pointer, name) = (Default::default(), String::new());
                self.programs.insert(id, Program { channel, session: None, name, waiting: VecDeque::new(), pointer });
            }
        }
    }

    fn hello(&mut self, id: Id, version: u32, secret: u64, name: String) -> std::result::Result<(), String> {
        if version != VERSION {
            return Err(format!("it speaks version {version}, not {VERSION}"));
        }
        let session = if secret == 0 {
            let mut bytes = [0; 8];
            std::fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut bytes))
                .map_err(|e| format!("no random numbers: {e}"))?;
            let session = self.new_id();
            let view = View::new(&self.monitors, None);
            let secret = u64::from_ne_bytes(bytes) | 1;
            self.sessions.insert(session, Session { secret, view, mode_by: None, clipboard: Default::default() });
            session
        } else {
            let known = self.sessions.iter().find(|(_, s)| s.secret == secret);
            *known.ok_or("it doesn't know the secret of a session")?.0
        };
        let p = self.programs.get_mut(&id).unwrap();
        (p.session, p.name) = (Some(session), name.chars().take(60).collect());
        let secret = self.sessions[&session].secret;
        self.tell(id, Notice::Welcome { session: secret, knows: bw32::KNOWS_ICONS });
        self.tell(id, self.screen_notice(session));
        self.tell(id, Notice::Keyboard(self.input.keyboard.keys.clone()));
        Ok(())
    }

    fn end(&mut self, id: Id, why: Option<String>) {
        let Some(p) = self.programs.remove(&id) else { return };
        if let Some(why) = why {
            eprintln!(
                "win32: closed the connection of {}: {why}",
                if p.name.is_empty() { "a program" } else { &p.name }
            );
        }
        let gone: Vec<Key> = self.windows.iter().filter(|(_, w)| w.program == id).map(|(k, _)| *k).collect();
        gone.into_iter().for_each(|k| self.destroy(k));
        let Some(session) = p.session else { return };
        self.keeper_left(session, id);
        if self.members(session).is_empty() {
            self.sessions.remove(&session);
        } else if self.sessions[&session].mode_by == Some(id) {
            self.set_mode(session, None, None);
        }
    }

    /// Handle what a program sent. An error if it breaks the rules, and false if
    /// it has left.
    fn serve(&mut self, id: Id) -> std::result::Result<bool, String> {
        for _ in 0..TURN {
            let Some(p) = self.programs.get(&id) else { return Ok(true) };
            match p.channel.recv() {
                Ok(Received::Message(bytes, handles)) => {
                    let request = Request::unpack(&bytes).map_err(|e| e.to_string())?;
                    self.request(id, request, handles.into_iter().next())?;
                }
                Ok(Received::Empty) => break,
                Ok(Received::Closed) => return Ok(false),
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(true)
    }

    fn request(&mut self, id: Id, request: Request, handle: Option<Handle>) -> std::result::Result<(), String> {
        match (self.programs[&id].session, request) {
            (None, Request::Hello { version, session, name }) => self.hello(id, version, session, name),
            (None, _) => Err("it didn't say hello".into()),
            (Some(_), Request::Hello { .. }) => Err("it said hello twice".into()),
            (Some(session), request) => self.known(id, session, request, handle),
        }
    }

    /// Whether a program may change this window.
    fn is_its(&self, id: Id, key: Key) -> bool {
        self.windows.get(&key).is_some_and(|w| w.program == id)
    }

    fn known(
        &mut self,
        id: Id,
        session: Id,
        request: Request,
        handle: Option<Handle>,
    ) -> std::result::Result<(), String> {
        let its = |window: u32| Some((session, window)).filter(|k| self.is_its(id, *k));
        match request {
            Request::Hello { .. } => {}
            Request::Window { window, state } => return self.set_window(id, (session, window), state),
            Request::Destroy { window } => {
                if let Some(k) = its(window) {
                    self.destroy(k);
                }
            }
            Request::Title { window, text } => {
                if let Some(k) = its(window) {
                    self.windows.get_mut(&k).unwrap().set_title(text);
                }
            }
            Request::Shape { window, rects } => {
                if let Some(k) = its(window) {
                    let w = self.windows.get_mut(&k).unwrap();
                    (w.shape, w.dirty) = (rects, true);
                }
            }
            Request::Layered { window, layered } => {
                if let Some(k) = its(window) {
                    let w = self.windows.get_mut(&k).unwrap();
                    (w.layered, w.dirty) = (Some(layered), true);
                }
            }
            Request::Icon { window, size } => {
                if let Some(k) = its(window) {
                    self.windows.get_mut(&k).unwrap().set_icon(size, handle)?;
                    self.send_icon(k);
                }
            }
            Request::Show { window, width, height, damage } => {
                match its(window) {
                    Some(k) => return self.show(k, (width, height), damage, handle),
                    // Let it go on.
                    None => self.tell(id, Notice::Shown { window }),
                }
            }
            Request::Stack { window, after } => {
                if let Some(k) = its(window) {
                    self.stack(k, after);
                }
            }
            Request::Foreground { window } => self.foreground((session, window)),
            Request::Drag { window, how } => {
                if let Some(k) = its(window) {
                    self.start_drag(k, how, true);
                }
            }
            Request::Pointer(p) => {
                let look = match p {
                    Pointer::Nothing => input::Look::Shape(bwwm::Shape::Nothing),
                    Pointer::Standard(n) => input::Look::Shape(input::shape(n)),
                    Pointer::Image { size, hot } => {
                        input::image(size, hot, handle).ok_or("bad picture for the pointer")?
                    }
                };
                self.programs.get_mut(&id).unwrap().pointer = look;
                self.input.pointer_changed();
            }
            Request::Mode { width, height } => {
                let mode = (width as i32, height as i32);
                let fits = (100..=8192).contains(&width) && (100..=8192).contains(&height);
                let real = self.sessions[&session].view.real;
                self.set_mode(session, Some(id), Some(mode).filter(|m| fits && *m != real));
            }
            Request::KeepClipboard => self.keep_clipboard(session, id),
            Request::Copied { formats } => self.copied(session, id, formats),
            Request::Paste { format } => self.ask_for(session, id, &format, handle),
        }
        Ok(())
    }

    /// Handle something from the compositor.
    fn happened(&mut self, event: Event) {
        match event {
            Event::Monitor { .. } | Event::Workspace { .. } => {
                if self.monitors.hear(&event) {
                    self.screen_changed();
                }
            }
            Event::Offer { kind, offer, source } => self.offered(kind, offer, source),
            Event::Cancelled { kind, source } => self.cancelled(kind, source),
            Event::Locks { on } => self.input.keyboard.set_locks(on),
            Event::PointerMove { window, x, y } => self.pointer_moved(window, x, y),
            Event::PointerLeave { window } => self.pointer_left(window),
            Event::Button { window, button, pressed, x, y } => self.button(window, button, pressed, (x, y)),
            Event::Scroll { window, x, y } => self.scroll(window, x, y),
            Event::Key { code, pressed, .. } => self.key(code, pressed),
            Event::Held { code, .. } => self.key(code, true),
            Event::Focus { window, focused } => self.focused(window, focused),
            Event::Close { window } => self.asked_to_close(window),
            Event::Configure { window, width, height, state } => self.configured(window, (width, height), state),
            Event::Moved { window, x, y } => self.moved(window, x, y),
            Event::Minimized { window, minimized } => self.minimized(window, minimized),
            Event::Settled { window } => self.settled(window),
            // It says itself when it can be drawn again. Nothing can be dropped
            // on win32 programs yet, and the rest is for the shell.
            _ => {}
        }
    }
}

fn load_look() -> Result<Look> {
    let fonts = match std::env::var_os("KNIGHT_FONTS") {
        Some(folder) => Fonts::in_folder(Path::new(&folder)),
        None => Fonts::installed(),
    };
    Ok(Look::new(fonts.ok_or_else(|| Error::other("no fonts found"))?))
}

fn begin() -> Result<(Bus, Listener, Layer)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [name] = &args[..] else { return Err(Error::other("usage: bw-win32 NAME")) };
    let path = socket_path(name)?;
    let mut bus = Bus::connect()?;
    let mut display = Display::open(&mut bus)?;
    let mut monitors = Monitors::default();
    loop {
        match display.next_event()? {
            Some(Event::Screen { .. }) => break,
            Some(event) => drop(monitors.hear(&event)),
            None => display.wait(&bus)?,
        }
    }
    let layer = Layer {
        display,
        look: load_look()?,
        monitors,
        programs: BTreeMap::new(),
        sessions: BTreeMap::new(),
        last_id: 0,
        windows: BTreeMap::new(),
        stacked: Vec::new(),
        slots: BTreeMap::new(),
        input: input::Input::new()?,
        transfers: Default::default(),
        lost: None,
    };
    let listener = Listener::bind(&path).map_err(|e| Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    bus.ready()?;
    Ok((bus, listener, layer))
}

fn run(earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut listener, mut layer) = match earlier {
        Some(mut w) => {
            // For their title bars.
            w.layer.windows.values_mut().for_each(|w| w.dirty = true);
            w.bus.took_over(&w.call)?;
            (w.bus, w.listener, w.layer)
        }
        None => begin()?,
    };
    loop {
        let mut hands_over = None;
        while let Some(call) = bus.next_call()? {
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            bus.reply(&call, Err("no methods here".into()))?;
        }
        while let Some(event) = layer.display.next_event()? {
            layer.happened(event);
        }
        while let Some(p) = layer.display.next_paste() {
            layer.wanted(p);
        }
        // Now nothing more waits in the display.
        if let Some(call) = hands_over {
            let all = Whole { speaks: Speaks, bus, call, listener, layer };
            all.bus.hand_over(&all.call, &all)?;
            // It didn't work.
            (bus, listener, layer) = (all.bus, all.listener, all.layer);
        }
        layer.transfers.go_on();
        layer.settle_focus();
        layer.cancel_menus();
        layer.repeat_key();
        let again = layer.draw_windows();
        layer.show_pointer();
        if let Some(e) = layer.lost.take() {
            return Err(e);
        }
        for id in layer.programs.keys().copied().collect::<Vec<_>>() {
            if !layer.send_waiting(id) {
                layer.end(id, None);
            }
        }

        let ids: Vec<Id> = layer.programs.keys().copied().collect();
        let mut sources = vec![Wait::read(layer.display.source()), Wait::read(bus.source()), Wait::read(&listener)];
        sources.extend(layer.programs.values().map(|p| Wait {
            source: &p.channel,
            readable: true,
            writable: !p.waiting.is_empty(),
        }));
        sources.extend(layer.transfers.waits());
        let now = Instant::now();
        let until = [again, layer.input.repeat_at()].into_iter().flatten().min();
        let ready = wait(&sources, until.map(|at: Instant| at.saturating_duration_since(now)))?;
        drop(sources);
        if ready[2] {
            layer.accept(&listener);
        }
        for (id, _) in ids.into_iter().zip(&ready[3..]).filter(|(_, r)| **r) {
            match layer.serve(id) {
                Ok(true) => {}
                Ok(false) => layer.end(id, None),
                Err(why) => layer.end(id, Some(why)),
            }
        }
    }
}

fn main() {
    let earlier = bw_abi::take_over::<Whole>();
    if let Err(e) = until_session_ends(run(earlier)) {
        eprintln!("win32: {e}");
        std::process::exit(1);
    }
}
