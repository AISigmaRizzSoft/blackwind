// SPDX-License-Identifier: MIT
//! The Wayland interface layer: apps connect here as if this were a Wayland
//! compositor, and their windows are passed on to the real one.
//!
//!     bw-wayland SOCKET_NAME [/dev/dri/renderD128]
//!
//! The socket goes in `XDG_RUNTIME_DIR`. It exists once this is ready, so apps
//! should start after it, with `WAYLAND_DISPLAY` set to its name. The keyboard
//! layout comes from the usual `XKB_DEFAULT_LAYOUT` and related variables. The
//! graphics card for apps is the computer's main one, if not said otherwise.
//!
//! One process serves all Wayland apps, so nothing an app does may crash it or
//! make the compositor drop it.
mod clipboard;
mod cursor;
mod gpu;
mod output;
mod positioner;
mod seat;
mod shell;
mod surface;

use bwbus::{map, until_session_ends, Bus};
use bwos::gpu::RenderDevice;
use bwos::unix::Watch;
use bwos::{wait, Wait};
use bwwm::monitors::Monitors;
use bwwm::{Client, Event};
use gpu::Card;
use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use surface::Surface;
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_callback::WlCallback;
use wayland_server::{Display, DisplayHandle, ListeningSocket};

/// Surfaces are known by number. Numbers are never reused.
type Id = u32;

struct State {
    display: DisplayHandle,
    compositor: Client,
    /// Set when the compositor can't be reached any more.
    lost: Option<Error>,
    surfaces: BTreeMap<Id, Surface>,
    last_id: Id,
    /// Windows and popups, by their surface.
    windows: BTreeMap<Id, shell::Window>,
    /// Records in use: whose they are and what they show. That is None while
    /// waiting for the compositor to let go of a closed window.
    slots: BTreeMap<u32, (Option<ClientId>, Option<Id>)>,
    last_buffer: u32,
    buffer_words: usize,
    seat: seat::Seat,
    clipboard: clipboard::Clipboard,
    /// The surface that is the pointer now, and the pixel that points.
    cursor: Option<(Id, (i32, i32))>,
    /// Without it, apps let the processor draw.
    card: Option<Card>,
    /// The card also draws the screen, so that it needs no copies.
    direct: bool,
    monitors: Monitors,
    /// The same, while some of them are still being told.
    coming: Monitors,
    outputs: output::Outputs,
    /// Frame callbacks of things that aren't in a window, such as cursors.
    later: Vec<WlCallback>,
    started: Instant,
}

impl State {
    fn time(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    /// Remember if talking to the compositor failed; the main loop stops then.
    fn sent(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.lost.get_or_insert(e);
        }
    }

    fn window_at(&mut self, slot: u32) -> Option<Id> {
        self.slots.get(&slot)?.1
    }

    fn event(&mut self, event: Event) {
        let slot = match event {
            Event::Monitor { .. } | Event::Workspace { .. } => {
                if self.coming.hear(&event) {
                    self.use_monitors(self.coming.clone());
                }
                return;
            }
            Event::WindowsChanged
            | Event::Locked { .. }
            | Event::Switch { .. }
            | Event::Terminal
            | Event::Launcher
            | Event::Dragging { .. } => return,
            Event::Minimized { .. } | Event::Settled { .. } | Event::Screen { .. } => return,
            Event::Direct { direct } => return self.set_direct(direct),
            Event::Locks { on } => return self.set_locks(on),
            Event::Offer { kind, offer, source } => return self.offered(kind, offer, source),
            Event::Cancelled { source, .. } => return self.offer_cancelled(source),
            Event::Accepted { source, action } => return self.drag_accepted(source, action),
            Event::Dropped { source } => return self.drag_dropped(source),
            Event::Finished { source, action } => return self.drag_finished(source, action),
            Event::Removed { window } => {
                self.slots.remove(&window);
                return;
            }
            Event::Presented { window, .. }
            | Event::PointerMove { window, .. }
            | Event::PointerLeave { window }
            | Event::Button { window, .. }
            | Event::Scroll { window, .. }
            | Event::Key { window, .. }
            | Event::Focus { window, .. }
            | Event::Held { window, .. }
            | Event::Close { window }
            | Event::DragMove { window, .. }
            | Event::DragLeave { window }
            | Event::Drop { window }
            | Event::Configure { window, .. }
            | Event::Moved { window, .. } => window,
        };
        // Late news about a window that is gone.
        let Some(id) = self.window_at(slot) else {
            if let Event::Button { button, pressed: false, .. } = event {
                self.button(button, false);
            }
            return;
        };
        match event {
            Event::Presented { serial, .. } => self.presented(id, serial),
            Event::PointerMove { x, y, .. } => self.pointer_moved(id, x, y),
            Event::PointerLeave { .. } => self.pointer_left(),
            Event::Button { button, pressed, x, y, .. } => {
                self.pointer_moved(id, x, y);
                self.button(button, pressed);
            }
            Event::Scroll { x, y, .. } => self.scroll(x, y),
            Event::Key { code, pressed, .. } => self.key(code, pressed),
            Event::Held { code, .. } => self.key_held(code),
            Event::Focus { focused, .. } => self.focus(id, focused),
            Event::Close { .. } => self.close(id),
            Event::DragMove { x, y, .. } => self.drag_moved(id, x, y),
            Event::DragLeave { .. } => self.drag_left(),
            Event::Drop { .. } => self.dropped_here(),
            Event::Configure { width, height, state, .. } => self.configure(id, width, height, state),
            Event::Moved { x, y, .. } => {
                if let Some(w) = self.windows.get_mut(&id) {
                    w.at = (x, y);
                }
                self.look_where();
            }
            _ => {}
        }
    }
}

struct App;

impl ClientData for App {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, id: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            eprintln!("wayland: client {id:?} protocol error: {error:?}");
        }
    }
}

fn run(name: &str, device: Option<&Path>) -> Result<()> {
    let mut bus = Bus::connect()?;
    let (_, handles) = bus.call("compositor", "connect-layer", map([]), &[])?;
    let mut compositor = Client::new(handles)?;
    let mut monitors = Monitors::default();
    loop {
        match compositor.next_event()? {
            Some(Event::Screen { .. }) => break,
            Some(event) => drop(monitors.hear(&event)),
            None => drop(wait(&[Wait::read(compositor.source())], None)?),
        }
    }

    let mut display = Display::<State>::new().map_err(Error::other)?;
    let handle = display.handle();
    surface::globals(&handle);
    shell::globals(&handle);
    seat::globals(&handle);
    clipboard::globals(&handle);
    cursor::globals(&handle);
    let find = || {
        let card = RenderDevice::find()?;
        if card.makes_lines() {
            Ok(card)
        } else {
            Err(Error::other("its driver can't make memory that we can read"))
        }
    };
    let card = match device.map_or_else(find, RenderDevice::at).and_then(Card::new) {
        Ok(card) => {
            gpu::globals(&handle);
            Some(card)
        }
        Err(e) => {
            eprintln!("wayland: apps draw without the graphics card: {e}");
            None
        }
    };
    let socket = ListeningSocket::bind(name).map_err(|e| Error::other(format!("socket {name}: {e}")))?;
    let mut state = State {
        display: handle,
        compositor,
        lost: None,
        surfaces: BTreeMap::new(),
        last_id: 0,
        windows: BTreeMap::new(),
        slots: BTreeMap::new(),
        last_buffer: 0,
        buffer_words: 0,
        seat: seat::Seat::new()?,
        clipboard: Default::default(),
        cursor: None,
        card,
        direct: false,
        monitors: monitors.clone(),
        coming: monitors.clone(),
        outputs: Default::default(),
        later: vec![],
        started: Instant::now(),
    };
    state.use_monitors(monitors);
    bus.ready()?;

    loop {
        while let Some(event) = state.compositor.next_event()? {
            state.event(event);
        }
        while let Some(p) = state.compositor.next_paste() {
            state.paste(p);
        }
        while let Some(call) = bus.next_call()? {
            bus.reply(&call, Err("no methods here".into()))?;
        }
        // Not fatal: the app may be gone already, or be out of handles.
        while let Ok(Some(stream)) = socket.accept() {
            let _ = display.handle().insert_client(stream, Arc::new(App));
        }
        display.dispatch_clients(&mut state)?;
        state.draw_waiting();
        display.flush_clients()?;
        if let Some(e) = state.lost.take() {
            return Err(e);
        }
        let timeout = (!state.later.is_empty()).then_some(Duration::from_millis(16));
        let (apps, new) = (Watch(display.as_fd()), Watch(socket.as_fd()));
        let drawing = state.waits();
        let mut sources =
            vec![Wait::read(state.compositor.source()), Wait::read(bus.source()), Wait::read(&apps), Wait::read(&new)];
        sources.extend(drawing.iter().map(|m| Wait::read(&**m)));
        if !wait(&sources, timeout)?.contains(&true) {
            let time = state.time();
            state.later.drain(..).for_each(|c| c.done(time));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match &args[..] {
        [name, device @ ..] if !name.contains('/') && device.len() < 2 => {
            until_session_ends(run(name, device.first().map(Path::new)))
        }
        _ => Err(Error::other("usage: bw-wayland SOCKET_NAME [/dev/dri/renderD128]")),
    };
    if let Err(e) = result {
        eprintln!("wayland: {e}");
        std::process::exit(1);
    }
}

/// Handles that no app data hangs on.
fn keep_alive<T: wayland_server::Resource>(list: &mut Vec<T>) {
    list.retain(|r| r.is_alive());
}
