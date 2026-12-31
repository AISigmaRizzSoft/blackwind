// SPDX-License-Identifier: MIT
//! The X11 layer: windows of X11 apps on a BlackWind desktop.
//!
//!     bw-x11 :N
//!
//! where apps get DISPLAY=:N.
//!
//! This is an X server of our own, with no code from X.Org and no Xwayland. It
//! has no drivers, and it is its own window manager: windows of apps become
//! ordinary windows on the desktop.
//!
//! Apps can't spy on each other as they can on other X servers. Input goes only
//! to the app whose window has it, and nobody can read what is in somebody
//! else's window or type into it. See `Server::same_app`.
mod buffers;
mod client;
mod color;
mod cursor;
mod damage;
mod drag;
mod draw;
mod ext;
mod fake;
mod font;
mod gestures;
mod glx;
mod gpu;
mod hotkeys;
mod input;
mod keymap;
mod keys;
mod manage;
mod offscreen;
mod region;
mod render;
mod saver;
mod selection;
mod server;
mod shm;
mod surface;
mod sync;
mod warp;
mod window;
mod xinput;
mod xinput1;
mod xkb;

use bw_native::{Display, Event};
use bwbus::{map, until_session_ends, Bus, Call, HAND_OVER, SYSTEMB};
use bwos::gpu::RenderDevice;
use bwos::unix::{peer, user, Watch};
use bwos::{wait, Wait};
use bwwm::monitors::Monitors;
use client::Client;
use input::Input;
use knight::Fonts;
use manage::Look;
use server::Server;
use std::io::{Error, ErrorKind, Result};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// As many as there are numbers for.
const MAX_CLIENTS: u32 = 255;
/// Requests of one app before it is another's turn.
const TURN: usize = 2000;

/// More than three count from eight, after the wheel.
fn button_number(button: u32) -> u8 {
    if button > 3 {
        button.min(100) as u8 + 4
    } else {
        button as u8
    }
}

impl Server {
    /// Handle something from the compositor.
    fn happened(&mut self, event: Event) {
        let slot = match event {
            Event::Monitor { .. } => {
                if self.coming.hear(&event) {
                    self.use_monitors(self.coming.clone());
                }
                return;
            }
            Event::Screen { .. }
            | Event::WindowsChanged
            | Event::Locked { .. }
            | Event::Switch { .. }
            | Event::Terminal
            | Event::Screenshot
            | Event::History { .. }
            | Event::Keys { .. }
            | Event::KeysTaken { .. }
            | Event::Launcher
            | Event::Holding { .. } => return,
            Event::Used { ago, .. } => return self.was_used(ago),
            Event::Motion { by, .. } => return self.mouse_moved(by),
            Event::Gesture { what, .. } => return self.gesture(what),
            Event::PointerShifted { .. } => return self.input.asked.done(),
            Event::Presented { .. } | Event::Removed { .. } | Event::Settled { .. } => return,
            Event::Direct { direct } => return self.set_direct(direct),
            Event::Locks { on } => return self.set_locks(on),
            Event::Workspace { .. } => {
                self.coming.hear(&event);
                return self.show_workspace();
            }
            Event::Offer { kind, offer, source } => return self.offered(kind, offer, source),
            Event::Cancelled { kind, source } => return self.cancelled(kind, source),
            Event::Accepted { source, action } => return self.drag_accepted(source, action),
            Event::Dropped { source } => return self.drag_dropped(source),
            Event::Finished { source, action } => return self.drag_finished(source, action),
            Event::Dragging { source, x, y, own } => return self.dragging(source, x, y, own),
            Event::PointerMove { window, .. }
            | Event::PointerLeave { window }
            | Event::Button { window, .. }
            | Event::Scroll { window, .. }
            | Event::Key { window, .. }
            | Event::Focus { window, .. }
            | Event::Held { window, .. }
            | Event::Close { window }
            | Event::Minimized { window, .. }
            | Event::DragMove { window, .. }
            | Event::DragLeave { window }
            | Event::Drop { window }
            | Event::Configure { window, .. }
            | Event::Moved { window, .. } => window,
        };
        // Late news about a window that is gone.
        let Some(id) = self.slots.get(&slot).copied() else {
            if let Event::Button { button, pressed: false, .. } = event {
                self.button(button_number(button), false);
            }
            return;
        };
        if matches!(event, Event::PointerMove { .. } | Event::Button { .. } | Event::Key { .. }) {
            self.hears_input();
        }
        if matches!(event, Event::PointerMove { .. } | Event::Button { .. }) {
            self.end_cancelled();
        }
        match event {
            Event::PointerMove { x, y, .. } => drop(self.point_at(id, x, y)),
            Event::PointerLeave { .. } => {
                self.leave_frame(id);
                // During a drag that began here, the app still follows it.
                if !self.is_dragging() {
                    self.pointer_moved(None, 0, 0);
                }
            }
            Event::Button { button, pressed, x, y, .. } => {
                let ours = self.point_at(id, x, y);
                if ours {
                    self.dismiss_popups();
                    self.press_frame(id, button, pressed, x, y);
                } else {
                    // A click that gets to the app does the same.
                    self.input.dismiss = false;
                    self.button(button_number(button), pressed);
                }
            }
            Event::DragMove { x, y, .. } => self.drag_over(id, x, y),
            Event::DragLeave { .. } => self.drag_left(),
            Event::Drop { .. } => self.dropped_here(),
            Event::Scroll { x, y, .. } => self.scroll(x, y),
            Event::Key { code, pressed, .. } => self.key(code, pressed),
            Event::Held { code, .. } => self.key_held(code),
            Event::Focus { focused, .. } => self.focus_top(id, focused),
            Event::Close { .. } if self.windows[&id].free => self.input.dismiss = true,
            Event::Close { .. } => self.ask_to_close(id),
            Event::Configure { width, height, state, .. } => self.configure_top(id, width as i32, height as i32, state),
            Event::Moved { x, y, .. } => self.moved_top(id, x, y),
            Event::Minimized { minimized, .. } => self.minimized_top(id, minimized),
            _ => {}
        }
    }

    /// Handle what an app sent. False if it has left.
    fn serve(&mut self, id: u32, read: bool) -> Result<bool> {
        let (screen, mask) = (self.screen, self.windows[&server::ROOT].everyone());
        let client = self.clients.get_mut(&id).unwrap();
        let there = !read || client.read()?;
        client.greet(id, screen, mask)?;
        for _ in 0..TURN {
            // Handling one may end the connection of any app.
            let Some(client) = self.clients.get_mut(&id).filter(|c| c.listens()) else { break };
            let Some((header, body)) = client.request()? else { break };
            self.request(id, header, &body);
            if !self.leaving.is_empty() {
                break;
            }
        }
        // It may have said something before it left, such as what to paste.
        Ok(there)
    }

    fn end(&mut self, id: u32, why: Option<Error>) {
        if let Some(why) = why.filter(|w| ![ErrorKind::BrokenPipe, ErrorKind::ConnectionReset].contains(&w.kind())) {
            eprintln!("x11: closed the connection of app {id}: {why}");
        }
        self.remove_client(id);
    }

    fn accept(&mut self, listener: &UnixListener) {
        while let Ok((stream, _)) = listener.accept() {
            let free = (1..=MAX_CLIENTS).find(|i| !self.clients.contains_key(i));
            let (Some(id), Ok((owner, process))) = (free, peer(&stream)) else { continue };
            // The folder of the socket may be open to everybody.
            if owner == user() && stream.set_nonblocking(true).is_ok() {
                self.clients.insert(id, Client::new(stream, process));
            }
        }
    }
}

/// Where apps look for a display.
fn socket_path(name: &str) -> Result<PathBuf> {
    let number = name.strip_prefix(':').and_then(|n| n.parse::<u16>().ok());
    let number = number.ok_or_else(|| Error::other(format!("{name} is not a display, such as :1")))?;
    let folder = Path::new("/tmp/.X11-unix");
    if std::fs::create_dir(folder).is_ok() {
        // For everybody, like /tmp itself: others may have displays too.
        std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o1777))?;
    }
    Ok(folder.join(format!("X{number}")))
}

fn listen(path: &Path) -> Result<UnixListener> {
    let fail = |e: Error| Error::other(format!("{}: {e}", path.display()));
    if UnixStream::connect(path).is_ok() {
        return Err(fail(ErrorKind::AddrInUse.into()));
    }
    // Left over from one that crashed.
    if std::fs::symlink_metadata(path).is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type())) {
        std::fs::remove_file(path).map_err(fail)?;
    }
    let listener = UnixListener::bind(path).map_err(fail)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// All that the next version needs.
struct Whole {
    bus: Bus,
    /// The one that asks for it
    call: Call,
    listener: Watch<UnixListener>,
    server: Server,
    /// Which windows have a title bar
    framed: Vec<u32>,
}
bw_abi::keep!(struct Whole { bus, call, listener, server, framed });

fn begin() -> Result<(Bus, Watch<UnixListener>, Server)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (name, device) = match &args[..] {
        [name] => (name, None),
        [name, device] => (name, Some(Path::new(device))),
        _ => return Err(Error::other("usage: bw-x11 :N [/dev/dri/renderD128]")),
    };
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
    let look = Look::new(Fonts::installed());
    let device = device.map_or_else(RenderDevice::find, RenderDevice::at);
    match &device {
        Ok(d) => eprintln!("x11: apps draw with {}", d.path().display()),
        Err(e) => eprintln!("x11: apps draw without the graphics card: {e}"),
    }
    let server = Server::new(display, monitors, Input::new()?, look, device.ok());
    let listener = Watch(listen(&socket_path(name)?)?);
    bus.ready()?;
    Ok((bus, listener, server))
}

fn run(earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut listener, mut server) = match earlier {
        Some(mut w) => {
            w.server.resume(&w.framed);
            w.server.hold_again();
            w.bus.took_over(&w.call)?;
            (w.bus, w.listener, w.server)
        }
        None => begin()?,
    };
    // For apps that may see what is copied while they aren't in use. Said after an update too, since the version before
    // may not have.
    server.display.watch_clipboard()?;
    loop {
        let mut hands_over = None;
        while let Some(call) = bus.next_call()? {
            if call.member == HAND_OVER && call.from == SYSTEMB {
                hands_over = Some(call);
                continue;
            }
            let known = server.permissions_told(&call) || server.hotkey_told(&call);
            bus.reply(&call, known.then(|| (map([]), vec![])).ok_or("no methods here".into()))?;
        }
        while let Some(event) = server.display.next_event()? {
            server.happened(event);
        }
        while let Some(p) = server.display.next_paste() {
            server.paste(p);
        }
        server.paste_unseen(&mut bus);
        // Now nothing more waits in the display.
        if let Some(call) = hands_over {
            let framed = server.prepare();
            let all = Whole { bus, call, listener, server, framed };
            all.bus.hand_over(&all.call, &all)?;
            // It didn't work.
            (bus, listener, server) = (all.bus, all.listener, all.server);
        }
        server.move_data();
        server.ask_again();
        server.dismiss_popups();
        server.repeat_key();
        server.wake_up();
        server.show_pictures();
        for id in std::mem::take(&mut server.leaving) {
            server.end(id, None);
        }
        server.draw_tops();
        server.update_hold();
        server.update_awake(&mut bus);
        server.update_keys(&mut bus);
        server.update_hotkeys(&mut bus);
        server.give_back();
        server.show_pointer();
        if let Some(e) = server.lost.take() {
            return Err(e);
        }
        for id in server.clients.keys().copied().collect::<Vec<_>>() {
            if let Err(e) = server.clients.get_mut(&id).unwrap().write() {
                server.end(id, Some(e));
            }
        }

        // Some may have more to do than fits in one turn.
        let busy = |c: &Client| c.listens() && c.has_request();
        let ids: Vec<(u32, bool)> = server.clients.iter().map(|(id, c)| (*id, busy(c))).collect();
        let mut sources = vec![Wait::read(server.display.source()), Wait::read(bus.source()), Wait::read(&listener)];
        sources.extend(server.clients.values().map(|c| Wait {
            source: &c.stream,
            readable: c.listens(),
            writable: !c.output.is_empty(),
        }));
        let clients = 3..sources.len();
        sources.extend(server.selections.waits());
        let (memory, pictures_at) = server.pictures_wait();
        sources.extend(memory.iter().map(|m| Wait::read(&**m)));
        let now = Instant::now();
        let next = server.input.repeat_at().into_iter().chain(server.ask_again_at());
        let next =
            next.chain(server.wake_up_at()).chain(server.keys_at()).chain(server.saver_at()).chain(pictures_at).min();
        let until = next.map(|at| at.saturating_duration_since(now));
        let until = if ids.iter().any(|i| i.1) || !server.leaving.is_empty() || server.has_unseen() {
            Some(Default::default())
        } else {
            until
        };
        let ready = wait(&sources, until)?;
        drop(sources);
        if ready[2] {
            server.accept(&listener.0);
        }
        for ((id, busy), ready) in ids.into_iter().zip(&ready[clients]) {
            if (*ready || busy) && server.clients.contains_key(&id) {
                match server.serve(id, *ready) {
                    Ok(true) => {}
                    Ok(false) => server.end(id, None),
                    Err(e) => server.end(id, Some(e)),
                }
            }
        }
    }
}

fn main() {
    let earlier = bw_abi::take_over::<Whole>();
    if let Err(e) = until_session_ends(run(earlier)) {
        eprintln!("x11: {e}");
        std::process::exit(1);
    }
}
