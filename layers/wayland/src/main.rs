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
//! For tests, `place-window {app, surface, x, y}` (needs `debug`) puts the window with this surface there, and says whether
//! it is `there` already. Apps have numbers in the order that they came, and surfaces the ones that their app knows.
//! `is-drawing` says whether anything still has to get on screen.
//!
//! One process serves all Wayland apps, so nothing an app does may crash it or
//! make the compositor drop it.
mod activation;
mod awake;
mod clipboard;
mod cursor;
mod decoration;
mod earlier;
mod gestures;
mod gpu;
mod icon;
mod idle;
mod keys;
mod output;
mod permissions;
mod pointer;
mod positioner;
mod presentation;
mod seat;
mod shell;
mod surface;
mod typing;
mod view;

use bw_app::titlebar::Look;
use bwbus::{map, until_session_ends, Bus, Call, HAND_OVER, STAYS, SYSTEMB};
use bwos::gpu::RenderDevice;
use bwos::unix::Watch;
use bwos::{wait, Wait};
use bwwm::monitors::Monitors;
use bwwm::{Client, Event};
use earlier::Session;
use gpu::Card;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Error, Result};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use surface::Surface;
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::wl_callback::WlCallback;
use wayland_server::{Client as Connection, DisplayHandle, Resource};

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
    slots: BTreeMap<u32, (Option<u32>, Option<Id>)>,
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
    /// For apps to put windows of others in front.
    tokens: Vec<activation::Token>,
    /// Apps that hold the pointer, or follow the mouse.
    holding: pointer::Holding,
    /// Apps that want to know what fingers do on a touchpad.
    gestures: gestures::Gestures,
    /// Apps that keep the screen from locking.
    awake: awake::Awake,
    /// Apps that want to know when the user is away.
    idle: idle::Idle,
    /// Apps that want all keys.
    keys: keys::Keys,
    /// Text fields, and those who type in them.
    typing: typing::Typing,
    /// What apps may do, and what waits for the user to say so.
    permissions: permissions::Permissions,
    /// For title bars, with their height.
    look: (Look, i32),
    /// Menus that a click may close, until it is clear where that was
    closing: Vec<Id>,
    /// Frame callbacks of things that aren't in a window, such as cursors.
    later: Vec<WlCallback>,
    started: Instant,
    /// How many apps there were.
    last_app: u32,
    globals: Vec<earlier::Global>,
    /// While apps of an earlier version are taken over: what the next of their objects is about.
    again: Option<Box<dyn std::any::Any + Send>>,
}

impl State {
    fn new(display: DisplayHandle, compositor: Client, monitors: Monitors) -> Result<State> {
        Ok(State {
            display,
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
            card: None,
            direct: false,
            coming: monitors.clone(),
            monitors,
            outputs: Default::default(),
            tokens: vec![],
            holding: Default::default(),
            gestures: Default::default(),
            awake: Default::default(),
            idle: Default::default(),
            keys: Default::default(),
            typing: Default::default(),
            permissions: Default::default(),
            look: decoration::load(),
            closing: vec![],
            later: vec![],
            started: Instant::now(),
            last_app: 0,
            globals: vec![],
            again: None,
        })
    }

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
            | Event::Screenshot
            | Event::History { .. }
            | Event::KeysTaken { .. }
            | Event::Launcher
            | Event::Dragging { .. } => return,
            Event::Minimized { .. } | Event::Settled { .. } | Event::Screen { .. } => return,
            Event::Keys { window, on } => return self.takes_keys(window, on),
            Event::Used { ago, awake } => return self.was_used(ago, awake),
            Event::Gesture { what, .. } => return self.gesture(what),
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
            | Event::Motion { window, .. }
            | Event::Holding { window, .. }
            | Event::PointerShifted { window, .. }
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
            Event::Motion { by, .. } => self.mouse_moved(by),
            Event::Holding { on, .. } => self.now_holds(on),
            Event::Button { button, pressed, x, y, .. } => {
                if pressed {
                    self.keep_menus(id);
                }
                self.pointer_moved(id, x, y);
                self.button(button, pressed);
            }
            Event::Scroll { x, y, .. } => self.scroll(x, y),
            Event::Key { code, pressed, .. } => self.key(code, pressed),
            Event::Held { code, .. } => self.key_held(code),
            Event::Focus { focused, .. } => self.focus(id, focused),
            Event::Close { .. } if self.is_menu(id) => self.closing.push(id),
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
                self.place_again();
            }
            _ => {}
        }
    }
}

/// What we know about the connection of an app.
struct App {
    number: u32,
    /// The number of its socket, which the library owns.
    socket: RawFd,
}

impl ClientData for App {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, reason: DisconnectReason) {
        if let DisconnectReason::ProtocolError(error) = reason {
            eprintln!("wayland: app {} broke the rules: {error:?}", self.number);
        }
    }
}

impl App {
    fn on(connection: &Connection) -> &App {
        connection.get_data().expect("all have this")
    }

    /// The number of the app that something belongs to, if it still exists.
    fn of(resource: &impl Resource) -> Option<u32> {
        resource.client().map(|c| App::on(&c).number)
    }
}

/// The socket that apps connect to.
struct Door {
    listener: Watch<UnixListener>,
    /// Others don't take the name while this is locked.
    lock: File,
    path: PathBuf,
}
bw_abi::keep!(struct Door { listener, lock, path });

impl Door {
    fn open(name: &str) -> Result<Door> {
        let fail = |e: Error| Error::other(format!("socket {name}: {e}"));
        let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|f| f.is_absolute());
        let folder = folder.ok_or_else(|| fail(Error::other("XDG_RUNTIME_DIR isn't set")))?;
        let (path, lock_path) = (folder.join(name), folder.join(format!("{name}.lock")));
        let lock = loop {
            let lock = File::options().create(true).append(true).open(&lock_path).map_err(fail)?;
            lock.try_lock().map_err(|e| fail(e.into()))?;
            // The one before may have removed it just now.
            let is_same = |there: std::fs::Metadata| Ok::<_, Error>(there.ino() == lock.metadata()?.ino());
            if std::fs::metadata(&lock_path).is_ok_and(|there| is_same(there).unwrap_or(false)) {
                break lock;
            }
        };
        // Left over from one that crashed.
        if std::fs::symlink_metadata(&path).is_ok() {
            std::fs::remove_file(&path).map_err(fail)?;
        }
        let listener = UnixListener::bind(&path).map_err(fail)?;
        listener.set_nonblocking(true)?;
        Ok(Door { listener: Watch(listener), lock, path })
    }

    /// Not when this is dropped, as it also is in a trial of the next version.
    fn remove(&self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_added_extension("lock"));
    }
}

/// All that the next version needs.
struct Whole {
    bus: Bus,
    /// The one that asks for it
    call: Call,
    door: Door,
    session: Session,
}
bw_abi::keep!(struct Whole { bus, call, door, session });

fn begin(name: &str, device: Option<&Path>) -> Result<(Bus, Door, Session)> {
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

    let find = || {
        let card = RenderDevice::find()?;
        if card.makes_lines() {
            Ok(card)
        } else {
            Err(Error::other("its driver can't make memory that we can read"))
        }
    };
    let mut session = Session::new(compositor, monitors.clone())?;
    match device.map_or_else(find, RenderDevice::at).and_then(Card::new) {
        Ok(card) => session.state.card = Some(card),
        Err(e) => eprintln!("wayland: apps draw without the graphics card: {e}"),
    }
    session.state.add_missing_globals();
    session.state.use_monitors(monitors);
    let door = Door::open(name)?;
    bus.ready()?;
    Ok((bus, door, session))
}

fn run(name: &str, device: Option<&Path>, earlier: Option<Whole>) -> Result<()> {
    let (mut bus, mut door, mut session) = match earlier {
        Some(mut w) => {
            w.session.resume()?;
            w.bus.took_over(&w.call)?;
            (w.bus, w.door, w.session)
        }
        None => begin(name, device)?,
    };
    // Its apps include tools for the clipboard, which work without a window.
    // Said after an update too, since the version before may not have.
    session.state.compositor.watch_clipboard()?;
    session.state.hold_again();
    // When the compositor surely shows nothing from before an update any more.
    let settled = Instant::now() + Duration::from_millis(100);
    loop {
        match turn(&mut bus, &door, &mut session, settled) {
            Ok(None) => {}
            Ok(Some(call)) => {
                let all = Whole { bus, call, door, session };
                all.bus.hand_over(&all.call, &all)?;
                // It didn't work.
                (bus, door, session) = (all.bus, all.door, all.session);
            }
            Err(e) => {
                door.remove();
                return Err(e);
            }
        }
    }
}

/// Do what there is to do, and wait for more. Returns early if systemb asks for the next version.
fn turn(bus: &mut Bus, door: &Door, session: &mut Session, settled: Instant) -> Result<Option<Call>> {
    let Session { display, state, .. } = session;
    let mut hands_over = None;
    while let Some(call) = bus.next_call()? {
        if call.member == HAND_OVER && call.from == SYSTEMB {
            hands_over = Some(call);
            continue;
        }
        let answer = match call.member.as_str() {
            "place-window" if call.granted("debug") => state.place_window(&call.body),
            "is-drawing" if call.granted("debug") => Ok(map([("drawing", state.is_drawing().into())])),
            _ if state.permissions_told(&call) => Ok(map([])),
            _ => Err("no methods here".into()),
        };
        bus.reply(&call, answer.map(|a| (a, vec![])))?;
    }
    while let Some(event) = state.compositor.next_event()? {
        state.event(event);
    }
    state.close_clicked_away();
    while let Some(p) = state.compositor.next_paste() {
        state.paste(p);
    }
    // Not fatal: the app may be gone already, or be out of handles.
    while let Ok((stream, _)) = door.listener.0.accept() {
        state.last_app += 1;
        let app = App { number: state.last_app, socket: stream.as_raw_fd() };
        let _ = display.handle().insert_client(stream, Arc::new(app));
    }
    display.dispatch_clients(state)?;
    state.update_typing(bus);
    state.draw_waiting();
    state.update_holding();
    state.paste_allowed(bus);
    state.update_awake(bus);
    state.update_idle();
    state.update_keys(bus);
    display.flush_clients()?;
    if let Some(e) = state.lost.take() {
        return Err(e);
    }
    if let Some(call) = hands_over {
        let prepared = session.prepare();
        if let Some(e) = session.state.lost.take() {
            return Err(e);
        }
        match prepared {
            Ok(()) => return Ok(Some(call)),
            // Not a refusal, after which systemb may start us again without any apps.
            Err(e) => bus.reply(&call, Ok((map([(STAYS, e.as_str().into())]), vec![])))?,
        }
        return Ok(None);
    }
    let old = state.card.as_mut().filter(|c| c.has_old());
    let has_old = old.is_some();
    if let Some(card) = old.filter(|_| Instant::now() >= settled) {
        card.give_back();
    }
    let timeout = (has_old || !state.later.is_empty()).then_some(Duration::from_millis(16));
    let timeout = timeout.into_iter().chain(state.idle.patience()).min();
    let apps = Watch(display.as_fd());
    let drawing = state.waits();
    let mut sources = vec![
        Wait::read(state.compositor.source()),
        Wait::read(bus.source()),
        Wait::read(&apps),
        Wait::read(&door.listener),
    ];
    sources.extend(drawing.iter().map(|m| Wait::read(&**m)));
    if !wait(&sources, timeout)?.contains(&true) {
        let time = state.time();
        state.later.drain(..).for_each(|c| c.done(time));
    }
    Ok(None)
}

fn main() {
    let earlier = bw_abi::take_over::<Whole>();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match &args[..] {
        [name, device @ ..] if !name.contains('/') && device.len() < 2 => {
            until_session_ends(run(name, device.first().map(Path::new), earlier))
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
