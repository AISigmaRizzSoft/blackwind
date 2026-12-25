// SPDX-License-Identifier: MIT
//! `libknight_wayland.so`: windows of apps with libknight, on Wayland. The compositor takes no
//! connections from apps, so like all others they go through the Wayland layer.
//! This also makes them work on other desktops.
#![recursion_limit = "512"]
use bw_abi::Outcome;
use bw_app::keyboard::Keyboard;
use bwos::unix::Watch;
use bwos::{Handle, Pipe, SharedMemory};
use bwwm::changes::difference;
use bwwm::Area;
use interface::abi::{Functions, WindowFunctions};
use interface::Place;
use stabby::string::String as SString;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::{self, WlKeyboard},
    wl_output::{self, Mode, WlOutput},
    wl_pointer::{self, Axis, WlPointer},
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, ResizeEdge, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

const MAXIMIZED: i32 = 1;
const FULLSCREEN: i32 = 2;
const RESIZING: i32 = 4;
const ACTIVATED: i32 = 8;

/// The top, bottom, left and right, as in the header.
const SIDES: [i32; 4] = [1, 2, 4, 8];

fn failed(e: impl std::fmt::Display) -> Error {
    Error::other(format!("Wayland: {e}"))
}

enum Event {
    Pointer {
        window: i32,
        at: (f64, f64),
        time: u32,
    },
    PointerLeft {
        window: i32,
    },
    Button {
        window: i32,
        at: (f64, f64),
        time: u32,
        button: i32,
        down: bool,
    },
    Scroll {
        window: i32,
        by: (f64, f64),
        time: u32,
        precise: bool,
    },
    /// The modifiers are those from before it.
    Key {
        window: i32,
        time: u32,
        code: u32,
        down: bool,
        modifiers: u32,
        stroke: bw_app::keyboard::Stroke,
    },
    Keys {
        window: i32,
        here: bool,
    },
    Configure {
        window: i32,
        size: (i32, i32),
        state: i32,
    },
    Placed {
        window: i32,
        at: (i32, i32),
        size: (i32, i32),
    },
    Closed {
        window: i32,
    },
    Frame {
        window: i32,
    },
    Clipboard,
    Send {
        format: String,
        to: OwnedFd,
        /// Because of a drag instead of the clipboard.
        dragged: bool,
    },
    Lost,
    /// Something is dragged over a window.
    Over {
        window: i32,
        at: (f64, f64),
        time: u32,
        new: bool,
    },
    OverLeft {
        window: i32,
    },
    Dropped {
        window: i32,
    },
    Dragged(Dragged),
    Gone,
}

/// How it goes with what we drag.
enum Dragged {
    /// It would be this action if it were dropped here, or 0.
    Over(u32),
    Dropped,
    Done,
    Cancelled,
}

enum Role {
    Window(XdgToplevel),
    Popup(XdgPopup),
    /// What is next to the pointer while something is dragged.
    Icon,
}

struct Buffer {
    memory: SharedMemory,
    buffer: WlBuffer,
    size: (u32, u32),
    /// The desktop may still read it.
    busy: bool,
}

struct Window {
    surface: WlSurface,
    shell: Option<XdgSurface>,
    role: Role,
    buffers: Vec<Buffer>,
    /// The one on screen.
    front: Option<usize>,
    /// What the next configure event will be about.
    size: (i32, i32),
    state: i32,
    /// To be answered with the next picture.
    serial: Option<u32>,
    configured: bool,
    /// Whether it is too early for another picture.
    waiting: bool,
    /// Where the pointer is in an icon, and how much of that the next picture has to say.
    hot: (i32, i32),
    moved: (i32, i32),
}

struct State {
    windows: BTreeMap<i32, Window>,
    shm: WlShm,
    base: XdgWmBase,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    cursors: Option<WpCursorShapeManagerV1>,
    shapes: Option<WpCursorShapeDeviceV1>,
    cursor: Shape,
    hidden: bool,
    /// Window that has the pointer, where it is there, and when it came in.
    over: Option<(i32, (f64, f64), u32)>,
    keys_at: Option<i32>,
    layout: Option<Keyboard>,
    /// For how long a key is held before it repeats, and how often after that.
    repeat: (Duration, Duration),
    held: Option<(u32, Instant)>,
    clock: (u32, Instant),
    /// Of the last button or key, to prove that something was the user's idea.
    serial: u32,
    scroll: (f64, f64),
    notches: (i32, i32),
    events: VecDeque<Event>,
    clipboard: Option<(WlDataDeviceManager, WlDataDevice)>,
    source: Option<WlDataSource>,
    /// What can be pasted, and what may be soon, with their formats.
    offer: Option<WlDataOffer>,
    offers: Vec<(WlDataOffer, Vec<String>)>,
    /// What is dragged over one of our windows, and the number of that visit.
    over_us: Option<(i32, WlDataOffer, u32)>,
    dropped: Option<WlDataOffer>,
    /// What we drag.
    drag: Option<WlDataSource>,
    screens: Vec<(WlOutput, Screen)>,
}

/// Where it is and how large in what positions are in, in millimetres, in thousandths of a hertz, and its name.
#[derive(Clone, Default)]
struct Screen {
    at: (i32, i32),
    size: (i32, i32),
    real: (i32, i32),
    rate: i32,
    scale: i32,
    name: String,
}

struct Windows {
    connection: Connection,
    queue: EventQueue<State>,
    compositor: WlCompositor,
    state: State,
    last: i32,
    app: String,
    gone: bool,
}

impl State {
    fn window_of(&self, surface: &WlSurface) -> Option<i32> {
        self.windows.iter().find(|(_, w)| w.surface == *surface).map(|(n, _)| *n)
    }

    fn now(&self) -> u32 {
        self.clock.0.wrapping_add(self.clock.1.elapsed().as_millis() as u32)
    }

    fn key(&mut self, code: u32, down: bool, time: u32) {
        let (Some(window), Some(k)) = (self.keys_at, &mut self.layout) else { return };
        let modifiers = k.mask();
        let stroke = if down { k.stroke(code) } else { k.plain(code) };
        self.events.push_back(Event::Key { window, time, code, down, modifiers, stroke });
    }

    fn forget(&mut self, offer: &WlDataOffer) {
        self.offers.retain(|(o, _)| o != offer);
        offer.destroy();
    }

    fn show_cursor(&self) {
        let (Some((_, _, serial)), Some(p)) = (self.over, &self.pointer) else { return };
        if self.hidden {
            p.set_cursor(serial, None, 0, 0);
        } else if let Some(s) = &self.shapes {
            s.set_shape(serial, self.cursor);
        }
    }
}

impl Windows {
    fn open(app: &str) -> Result<Windows> {
        let connection = Connection::connect_to_env().map_err(failed)?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection).map_err(failed)?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=7, ()).map_err(failed)?;
        let clipboard = globals.bind::<WlDataDeviceManager, _, _>(&qh, 1..=3, ()).ok();
        let mut state = State {
            windows: BTreeMap::new(),
            shm: globals.bind(&qh, 1..=1, ()).map_err(failed)?,
            base: globals.bind(&qh, 1..=3, ()).map_err(failed)?,
            clipboard: clipboard.map(|m| (m.clone(), m.get_data_device(&seat, &qh, ()))),
            seat,
            pointer: None,
            keyboard: None,
            cursors: globals.bind(&qh, 1..=1, ()).ok(),
            shapes: None,
            cursor: Shape::Default,
            hidden: false,
            over: None,
            keys_at: None,
            layout: None,
            repeat: (Duration::from_millis(500), Duration::from_millis(33)),
            held: None,
            clock: (0, Instant::now()),
            serial: 0,
            scroll: (0.0, 0.0),
            notches: (0, 0),
            events: VecDeque::new(),
            source: None,
            offer: None,
            offers: vec![],
            over_us: None,
            dropped: None,
            drag: None,
            screens: vec![],
        };
        for g in globals.contents().clone_list().iter().filter(|g| g.interface == WlOutput::interface().name) {
            let output = globals.registry().bind(g.name, g.version.min(4), &qh, ());
            state.screens.push((output, Screen { scale: 1, ..Screen::default() }));
        }
        let compositor = globals.bind(&qh, 1..=5, ()).map_err(failed)?;
        // For the pointer, the keyboard and what can be pasted.
        queue.roundtrip(&mut state).map_err(failed)?;
        queue.roundtrip(&mut state).map_err(failed)?;
        Ok(Windows { connection, queue, compositor, state, last: 0, app: app.into(), gone: false })
    }

    fn add(&mut self, surface: WlSurface, shell: Option<XdgSurface>, role: Role, size: (i32, i32)) -> i32 {
        self.last += 1;
        surface.commit();
        let w = Window {
            surface,
            shell,
            role,
            buffers: vec![],
            front: None,
            size,
            state: 0,
            serial: None,
            configured: false,
            waiting: false,
            hot: (0, 0),
            moved: (0, 0),
        };
        self.state.windows.insert(self.last, w);
        self.last
    }

    fn window(&mut self, title: &str) -> i32 {
        let qh = self.queue.handle();
        let surface = self.compositor.create_surface(&qh, ());
        let shell = self.state.base.get_xdg_surface(&surface, &qh, ());
        let top = shell.get_toplevel(&qh, ());
        top.set_title(title.into());
        top.set_app_id(self.app.clone());
        self.add(surface, Some(shell), Role::Window(top), (0, 0))
    }

    fn popup(&mut self, parent: i32, p: Place, width: i32, height: i32) -> Option<i32> {
        let size = (width, height);
        let qh = self.queue.handle();
        let parent = self.state.windows.get(&parent)?.shell.clone()?;
        let how = self.positioner(&p, size);
        let surface = self.compositor.create_surface(&qh, ());
        let shell = self.state.base.get_xdg_surface(&surface, &qh, ());
        let popup = shell.get_popup(Some(&parent), &how, &qh, ());
        how.destroy();
        if p.grab {
            popup.grab(&self.state.seat, self.state.serial);
        }
        Some(self.add(surface, Some(shell), Role::Popup(popup), size))
    }

    /// Gives an open popup another place and size, unless it has to be opened again for that.
    fn move_popup(&mut self, window: i32, p: Place, width: i32, height: i32) -> bool {
        let Some(Role::Popup(popup)) = self.state.windows.get(&window).map(|w| &w.role) else { return false };
        if popup.version() < xdg_popup::REQ_REPOSITION_SINCE {
            return false;
        }
        let how = self.positioner(&p, (width, height));
        popup.reposition(&how, 0);
        how.destroy();
        true
    }

    fn positioner(&self, p: &Place, size: (i32, i32)) -> XdgPositioner {
        let qh = self.queue.handle();
        let how: XdgPositioner = self.state.base.create_positioner(&qh, ());
        how.set_size(size.0.max(1), size.1.max(1));
        how.set_anchor_rect(p.x, p.y, p.width.max(1), p.height.max(1));
        let sides = SIDES.map(|s| p.anchor & s != 0);
        how.set_anchor(match sides {
            [true, _, true, _] => Anchor::TopLeft,
            [true, _, _, true] => Anchor::TopRight,
            [_, true, true, _] => Anchor::BottomLeft,
            [_, true, _, true] => Anchor::BottomRight,
            [true, ..] => Anchor::Top,
            [_, true, ..] => Anchor::Bottom,
            [_, _, true, _] => Anchor::Left,
            [.., true] => Anchor::Right,
            _ => Anchor::None,
        });
        how.set_gravity(match SIDES.map(|s| p.gravity & s != 0) {
            [true, _, true, _] => Gravity::TopLeft,
            [true, _, _, true] => Gravity::TopRight,
            [_, true, true, _] => Gravity::BottomLeft,
            [_, true, _, true] => Gravity::BottomRight,
            [true, ..] => Gravity::Top,
            [_, true, ..] => Gravity::Bottom,
            [_, _, true, _] => Gravity::Left,
            [.., true] => Gravity::Right,
            _ => Gravity::None,
        });
        how.set_offset(p.dx, p.dy);
        let mut adjust = ConstraintAdjustment::SlideX | ConstraintAdjustment::SlideY;
        adjust.set(ConstraintAdjustment::FlipX, p.flip_x);
        adjust.set(ConstraintAdjustment::FlipY, p.flip_y);
        how.set_constraint_adjustment(adjust);
        how
    }

    fn kind(&self, window: i32) -> i32 {
        self.state.windows.get(&window).map_or(0, |w| match w.role {
            Role::Window(_) => 1,
            Role::Popup(_) => 2,
            Role::Icon => 3,
        })
    }

    fn close(&mut self, window: i32) {
        let Some(w) = self.state.windows.remove(&window) else { return };
        match w.role {
            Role::Window(t) => t.destroy(),
            Role::Popup(p) => p.destroy(),
            Role::Icon => {}
        }
        w.shell.iter().for_each(XdgSurface::destroy);
        w.surface.destroy();
        w.buffers.into_iter().for_each(|b| b.buffer.destroy());
        self.state.over.take_if(|o| o.0 == window);
        if self.state.keys_at == Some(window) {
            (self.state.keys_at, self.state.held) = (None, None);
        }
    }

    fn top(&self, window: i32) -> Option<&XdgToplevel> {
        match &self.state.windows.get(&window)?.role {
            Role::Window(t) => Some(t),
            _ => None,
        }
    }

    fn set_title(&self, window: i32, title: &str) {
        self.top(window).inspect(|t| t.set_title(title.into()));
    }

    fn set_parent(&self, window: i32, parent: i32) {
        self.top(window).inspect(|t| t.set_parent(self.top(parent)));
    }

    fn set_limits(&self, window: i32, least: (i32, i32), most: (i32, i32)) {
        if let Some(t) = self.top(window) {
            t.set_min_size(least.0, least.1);
            t.set_max_size(most.0, most.1);
        }
    }

    fn set_state(&self, window: i32, state: i32, on: bool) {
        let Some(t) = self.top(window) else { return };
        match (state, on) {
            (MAXIMIZED, true) => t.set_maximized(),
            (MAXIMIZED, false) => t.unset_maximized(),
            (FULLSCREEN, true) => t.set_fullscreen(None),
            (FULLSCREEN, false) => t.unset_fullscreen(),
            _ => {}
        }
    }

    fn minimize(&self, window: i32) {
        self.top(window).inspect(|t| t.set_minimized());
    }

    fn start_move(&self, window: i32) {
        self.top(window).inspect(|t| t._move(&self.state.seat, self.state.serial));
    }

    fn start_resize(&self, window: i32, sides: i32) {
        // The numbers are the same.
        let edge = ResizeEdge::try_from(sides as u32).unwrap_or(ResizeEdge::None);
        self.top(window).inspect(|t| t.resize(&self.state.seat, self.state.serial, edge));
    }

    fn set_cursor(&mut self, name: &str) {
        let hidden = name == "none";
        let shape = match name {
            "help" => Shape::Help,
            "pointer" => Shape::Pointer,
            "context-menu" => Shape::ContextMenu,
            "progress" => Shape::Progress,
            "wait" => Shape::Wait,
            "cell" => Shape::Cell,
            "crosshair" => Shape::Crosshair,
            "text" => Shape::Text,
            "vertical-text" => Shape::VerticalText,
            "alias" => Shape::Alias,
            "copy" => Shape::Copy,
            "move" => Shape::Move,
            "no-drop" => Shape::NoDrop,
            "not-allowed" => Shape::NotAllowed,
            "grab" => Shape::Grab,
            "grabbing" => Shape::Grabbing,
            "all-scroll" => Shape::AllScroll,
            "col-resize" => Shape::ColResize,
            "row-resize" => Shape::RowResize,
            "n-resize" | "s-resize" | "ns-resize" => Shape::NsResize,
            "e-resize" | "w-resize" | "ew-resize" => Shape::EwResize,
            "ne-resize" | "sw-resize" | "nesw-resize" => Shape::NeswResize,
            "nw-resize" | "se-resize" | "nwse-resize" => Shape::NwseResize,
            "zoom-in" => Shape::ZoomIn,
            "zoom-out" => Shape::ZoomOut,
            _ => Shape::Default,
        };
        if (self.state.hidden, self.state.cursor) != (hidden, shape) {
            (self.state.hidden, self.state.cursor) = (hidden, shape);
            self.state.show_cursor();
        }
    }

    // Pictures.

    /// Whether it can have another picture now.
    fn is_ready(&self, window: i32) -> bool {
        self.state.windows.get(&window).is_some_and(|w| w.configured && !w.waiting)
    }

    fn show(&mut self, window: i32, size: (u32, u32), pixels: &[u32]) -> Result<()> {
        let qh = self.queue.handle();
        let s = &mut self.state;
        let Some(w) = s.windows.get_mut(&window) else { return Ok(()) };
        let all = Area { x: 0, y: 0, w: size.0, h: size.1 };
        let before = w.front.map(|i| &w.buffers[i]).filter(|b| b.size == size);
        let changed = match before {
            Some(b) => difference(&b.memory, size.0 as usize, all, pixels),
            None => Some(all),
        };
        if let Some(c) = changed {
            let front = w.front.take();
            // Those of another size go as soon as the desktop is done with them.
            let shown = front.map(|i| w.buffers[i].buffer.id());
            w.buffers.retain(|b| {
                let keep = b.size == size || b.busy || Some(b.buffer.id()) == shown;
                if !keep {
                    b.buffer.destroy();
                }
                keep
            });
            let free = |b: &Buffer| b.size == size && !b.busy && Some(b.buffer.id()) != shown;
            let i = match w.buffers.iter().position(free) {
                Some(i) => i,
                None => {
                    let memory = SharedMemory::create((size.0 * size.1 * 4) as usize)?;
                    let fd: OwnedFd = memory.handle()?.into();
                    let (width, height) = (size.0 as i32, size.1 as i32);
                    let pool = s.shm.create_pool(fd.as_fd(), width * height * 4, &qh, ());
                    let buffer = pool.create_buffer(0, width, height, width * 4, Format::Argb8888, &qh, window);
                    pool.destroy();
                    w.buffers.push(Buffer { memory, buffer, size, busy: false });
                    w.buffers.len() - 1
                }
            };
            let b = &mut w.buffers[i];
            b.memory.copy_in(0, pixels);
            b.busy = true;
            let hot = std::mem::take(&mut w.moved);
            if w.surface.version() >= 5 {
                w.surface.attach(Some(&b.buffer), 0, 0);
                if hot != (0, 0) {
                    w.surface.offset(-hot.0, -hot.1);
                }
            } else {
                w.surface.attach(Some(&b.buffer), -hot.0, -hot.1);
            }
            if w.surface.version() >= 4 {
                w.surface.damage_buffer(c.x as i32, c.y as i32, c.w as i32, c.h as i32);
            } else {
                w.surface.damage(c.x as i32, c.y as i32, c.w as i32, c.h as i32);
            }
            w.front = Some(i);
        }
        if let Some((serial, shell)) = w.serial.take().zip(w.shell.as_ref()) {
            shell.ack_configure(serial);
            shell.set_window_geometry(0, 0, size.0 as i32, size.1 as i32);
        }
        if changed.is_some() {
            w.surface.frame(&qh, window);
            w.waiting = true;
        }
        w.surface.commit();
        Ok(())
    }

    fn want_frame(&mut self, window: i32) {
        let qh = self.queue.handle();
        if let Some(w) = self.state.windows.get_mut(&window).filter(|w| w.configured && !w.waiting) {
            w.surface.frame(&qh, window);
            w.surface.commit();
            w.waiting = true;
        }
    }

    // Events.

    fn next(&mut self) -> Option<interface::Event> {
        let e = self.next_event()?;
        Some(flat(e, self.modifiers()))
    }

    fn next_event(&mut self) -> Option<Event> {
        loop {
            if let Some(e) = self.state.events.pop_front() {
                return Some(e);
            }
            if self.gone {
                return None;
            }
            match self.read() {
                Ok(true) => continue,
                Ok(false) => {}
                Err(_) => {
                    self.gone = true;
                    return Some(Event::Gone);
                }
            }
            let (code, at) = self.state.held?;
            if at > Instant::now() {
                return None;
            }
            // Not a burst if the app was busy for a while.
            self.state.held = Some((code, Instant::now() + self.state.repeat.1));
            self.state.key(code, true, self.state.now());
        }
    }

    /// Handle what has come. Whether there was anything.
    fn read(&mut self) -> Result<bool> {
        let before = self.queue.dispatch_pending(&mut self.state).map_err(failed)?;
        if before > 0 {
            return Ok(true);
        }
        let Some(guard) = self.queue.prepare_read() else { return Ok(true) };
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(failed(e)),
        }
        Ok(self.queue.dispatch_pending(&mut self.state).map_err(failed)? > 0)
    }

    fn flush(&mut self) {
        // If there is too much, the rest goes out the next time.
        if let Err(WaylandError::Io(e)) = self.connection.flush() {
            if e.kind() != ErrorKind::WouldBlock && !std::mem::replace(&mut self.gone, true) {
                self.state.events.push_back(Event::Gone);
            }
        }
    }

    fn source(&self) -> i64 {
        bwos::number_of(&Watch(self.connection.as_fd()))
    }

    fn timeout(&self) -> Option<i32> {
        if !self.state.events.is_empty() {
            return Some(0);
        }
        // Rounded up, or it would wait for nothing a few times.
        let left = |at: Instant| at.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32;
        self.state.held.map(|(_, at)| left(at))
    }

    fn modifiers(&self) -> u32 {
        self.state.layout.as_ref().map_or(0, Keyboard::mask)
    }

    // Clipboard.

    fn copy(&mut self, formats: Vec<String>) {
        let qh = self.queue.handle();
        let Some((manager, device)) = &self.state.clipboard else { return };
        let source = (!formats.is_empty()).then(|| manager.create_data_source(&qh, ()));
        for f in formats {
            source.iter().for_each(|s| s.offer(f.clone()));
        }
        device.set_selection(source.as_ref(), self.state.serial);
        if let Some(old) = std::mem::replace(&mut self.state.source, source) {
            old.destroy();
        }
    }

    fn screens(&self) -> Vec<interface::Screen> {
        let known = self.state.screens.iter().map(|s| &s.1).filter(|s| s.size.0 > 0);
        let flat = |s: &Screen| interface::Screen {
            name: s.name.as_str().into(),
            x: s.at.0,
            y: s.at.1,
            width: s.size.0 / s.scale,
            height: s.size.1 / s.scale,
            real_width: s.real.0,
            real_height: s.real.1,
            rate: s.rate,
            scale: s.scale,
        };
        known.map(flat).collect()
    }

    fn formats(&self) -> Vec<String> {
        let offer = self.state.offers.iter().find(|(o, _)| Some(o) == self.state.offer.as_ref());
        offer.map_or(vec![], |(_, f)| f.clone())
    }

    /// Where what was copied can be read, once the other app has sent it.
    fn paste(&mut self, format: &str) -> Option<Handle> {
        let offer = self.state.offer.as_ref()?;
        let (from, to): (Pipe, Pipe) = bwos::pipe().ok()?;
        let to: OwnedFd = to.into_handle().into();
        offer.receive(format.into(), to.as_fd());
        self.flush();
        Some(from.into_handle())
    }

    // Dragging.

    /// Something to draw what is dragged in.
    fn icon(&mut self, x: i32, y: i32) -> i32 {
        let hot = (x, y);
        let surface = self.compositor.create_surface(&self.queue.handle(), ());
        let n = self.add(surface, None, Role::Icon, (0, 0));
        let w = self.state.windows.get_mut(&n).unwrap();
        (w.configured, w.hot, w.moved) = (true, hot, hot);
        n
    }

    fn set_hotspot(&mut self, icon: i32, x: i32, y: i32) {
        let hot = (x, y);
        if let Some(w) = self.state.windows.get_mut(&icon) {
            (w.moved, w.hot) = ((w.moved.0 + hot.0 - w.hot.0, w.moved.1 + hot.1 - w.hot.1), hot);
        }
    }

    /// Only while a button is down, and the pointer isn't ours until it is dropped.
    fn drag(&mut self, from: i32, icon: i32, formats: Vec<String>, actions: u32) -> bool {
        let qh = self.queue.handle();
        let s = &mut self.state;
        let Some(((manager, device), window)) = s.clipboard.as_ref().zip(s.windows.get(&from)) else { return false };
        let source = manager.create_data_source(&qh, ());
        formats.iter().for_each(|f| source.offer(f.clone()));
        if source.version() >= 3 {
            source.set_actions(DndAction::from_bits_truncate(actions));
        }
        let icon = s.windows.get(&icon).map(|w| &w.surface);
        device.start_drag(Some(&source), &window.surface, icon, s.serial);
        if let Some(old) = s.drag.replace(source) {
            old.destroy();
        }
        true
    }

    fn visitor(&self) -> Option<&WlDataOffer> {
        self.state.dropped.as_ref().or(self.state.over_us.as_ref().map(|o| &o.1))
    }

    fn drag_formats(&self) -> Vec<String> {
        let offer = self.state.offers.iter().find(|(o, _)| Some(o) == self.visitor());
        offer.map_or(vec![], |(_, f)| f.clone())
    }

    /// Whether what is over a window could be dropped there, and what for.
    fn drag_answer(&self, format: Option<String>, actions: u32, best: u32) {
        let Some((_, offer, serial)) = &self.state.over_us else { return };
        offer.accept(*serial, format);
        if offer.version() >= 3 {
            offer.set_actions(DndAction::from_bits_truncate(actions), DndAction::from_bits_truncate(best));
        }
    }

    fn drag_read(&mut self, format: &str) -> Option<Handle> {
        let offer = self.visitor()?.clone();
        let (from, to): (Pipe, Pipe) = bwos::pipe().ok()?;
        let to: OwnedFd = to.into_handle().into();
        offer.receive(format.into(), to.as_fd());
        self.flush();
        Some(from.into_handle())
    }

    /// Everything that was dropped has been read, or it isn't wanted.
    fn drag_finish(&mut self, taken: bool) {
        let Some(offer) = self.state.dropped.take() else { return };
        if taken && offer.version() >= 3 {
            offer.finish();
        }
        self.state.forget(&offer);
    }
}

/// The numbers are those in the header.
fn flat(e: Event, modifiers: u32) -> interface::Event {
    let new = |kind, window| interface::Event { kind, window, modifiers, handle: -1, ..Default::default() };
    match e {
        Event::Pointer { window, at: (x, y), time } => interface::Event { x, y, time, ..new(1, window) },
        Event::PointerLeft { window } => new(2, window),
        Event::Button { window, at: (x, y), time, button, down } => {
            interface::Event { x, y, time, button, down: down as i32, ..new(3, window) }
        }
        Event::Scroll { window, by: (x, y), time, precise } => {
            interface::Event { x, y, time, precise: precise as i32, ..new(4, window) }
        }
        Event::Key { window, time, code, down, modifiers, stroke } => interface::Event {
            time,
            modifiers,
            down: down as i32,
            code: code as i32,
            symbol: stroke.symbol as i32,
            key: stroke.key.map_or(0, |k| k.number() as i32),
            text: stroke.text.as_str().into(),
            ..new(5, window)
        },
        Event::Keys { window, here } => interface::Event { down: here as i32, ..new(6, window) },
        Event::Configure { window, size: (width, height), state } => {
            interface::Event { width, height, state, ..new(7, window) }
        }
        Event::Placed { window, at, size: (width, height) } => {
            interface::Event { x: at.0 as f64, y: at.1 as f64, width, height, ..new(8, window) }
        }
        Event::Closed { window } => new(9, window),
        Event::Frame { window } => new(10, window),
        Event::Clipboard => new(11, 0),
        Event::Send { format, to, dragged } => interface::Event {
            handle: Handle::from(to).into_number(),
            down: dragged as i32,
            text: format.as_str().into(),
            ..new(12, 0)
        },
        Event::Lost => new(13, 0),
        Event::Gone => new(14, 0),
        Event::Over { window, at: (x, y), time, new: first } => {
            interface::Event { x, y, time, down: first as i32, ..new(15, window) }
        }
        Event::OverLeft { window } => new(16, window),
        Event::Dropped { window } => new(17, window),
        Event::Dragged(Dragged::Over(action)) => interface::Event { state: action as i32, ..new(18, 0) },
        Event::Dragged(Dragged::Dropped) => new(19, 0),
        Event::Dragged(Dragged::Done) => interface::Event { state: 1, ..new(20, 0) },
        Event::Dragged(Dragged::Cancelled) => new(20, 0),
    }
}

bw_abi::export!(
    Functions,
    Functions { open, close, show, windows: interface::window_functions!([bw_abi::serve] Windows) }
);

extern "C" fn open(app: SString) -> Outcome<*mut ()> {
    Windows::open(&app).map(|w| Box::into_raw(Box::new(w)).cast()).into()
}

extern "C" fn close(raw: *mut ()) {
    // SAFETY: `open` made it, and it isn't used again.
    drop(unsafe { Box::<Windows>::from_raw(raw.cast()) })
}

extern "C" fn show(raw: *mut (), window: i32, w: u32, h: u32, pixels: *const (), length: u64) -> Outcome<bool> {
    // SAFETY: the interface crate made these from borrowed things.
    let (windows, pixels) =
        unsafe { (&mut *raw.cast::<Windows>(), std::slice::from_raw_parts(pixels.cast::<u32>(), length as usize)) };
    windows.show(window, (w, h), pixels).map(|_| true).into()
}

type Q = QueueHandle<State>;

impl Dispatch<WlOutput, ()> for State {
    fn event(s: &mut Self, o: &WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &Q) {
        let Some((_, screen)) = s.screens.iter_mut().find(|(have, _)| have == o) else { return };
        match e {
            wl_output::Event::Geometry { x, y, physical_width, physical_height, .. } => {
                (screen.at, screen.real) = ((x, y), (physical_width, physical_height));
            }
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, refresh } if f.contains(Mode::Current) => {
                (screen.size, screen.rate) = ((width, height), refresh);
            }
            wl_output::Event::Scale { factor } => screen.scale = factor.max(1),
            wl_output::Event::Name { name } => screen.name = name,
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, ()> for State {
    fn event(s: &mut Self, x: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &Q) {
        let xdg_surface::Event::Configure { serial } = e else { return };
        let Some((n, w)) = s.windows.iter_mut().find(|(_, w)| w.shell.as_ref() == Some(x)) else { return };
        (w.serial, w.configured) = (Some(serial), true);
        if let Role::Window(_) = w.role {
            s.events.push_back(Event::Configure { window: *n, size: w.size, state: w.state });
        }
    }
}

impl Dispatch<XdgToplevel, ()> for State {
    fn event(s: &mut Self, t: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &Q) {
        let is = |w: &Window| matches!(&w.role, Role::Window(x) if x == t);
        let Some((n, w)) = s.windows.iter_mut().find(|(_, w)| is(w)) else { return };
        match e {
            xdg_toplevel::Event::Configure { width, height, states } => {
                w.size = (width.max(0), height.max(0));
                let one = |b: &[u8]| match u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) {
                    1 => MAXIMIZED,
                    2 => FULLSCREEN,
                    3 => RESIZING,
                    4 => ACTIVATED,
                    _ => 0,
                };
                w.state = states.chunks_exact(4).map(one).fold(0, |a, b| a | b);
            }
            xdg_toplevel::Event::Close => s.events.push_back(Event::Closed { window: *n }),
            _ => {}
        }
    }
}

impl Dispatch<XdgPopup, ()> for State {
    fn event(s: &mut Self, p: &XdgPopup, e: xdg_popup::Event, _: &(), _: &Connection, _: &Q) {
        let is = |w: &Window| matches!(&w.role, Role::Popup(x) if x == p);
        let Some((n, _)) = s.windows.iter_mut().find(|(_, w)| is(w)) else { return };
        let window = *n;
        match e {
            xdg_popup::Event::Configure { x, y, width, height } => {
                s.events.push_back(Event::Placed { window, at: (x, y), size: (width, height) })
            }
            xdg_popup::Event::PopupDone => s.events.push_back(Event::Closed { window }),
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(_: &mut Self, b: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &Q) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            b.pong(serial);
        }
    }
}

impl Dispatch<WlBuffer, i32> for State {
    fn event(s: &mut Self, b: &WlBuffer, e: wl_buffer::Event, window: &i32, _: &Connection, _: &Q) {
        if let (wl_buffer::Event::Release, Some(w)) = (e, s.windows.get_mut(window)) {
            w.buffers.iter_mut().filter(|x| x.buffer == *b).for_each(|x| x.busy = false);
        }
    }
}

impl Dispatch<WlCallback, i32> for State {
    fn event(s: &mut Self, _: &WlCallback, e: wl_callback::Event, window: &i32, _: &Connection, _: &Q) {
        if let (wl_callback::Event::Done { .. }, Some(w)) = (e, s.windows.get_mut(window)) {
            w.waiting = false;
            s.events.push_back(Event::Frame { window: *window });
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &Q) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = e else { return };
        if has.contains(wl_seat::Capability::Pointer) && s.pointer.is_none() {
            let p = seat.get_pointer(qh, ());
            s.shapes = s.cursors.as_ref().map(|c| c.get_pointer(&p, qh, ()));
            s.pointer = Some(p);
        }
        if has.contains(wl_seat::Capability::Keyboard) && s.keyboard.is_none() {
            s.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(s: &mut Self, p: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &Q) {
        use wl_pointer::Event as E;
        let vertical = |a: &WEnum<Axis>| *a == WEnum::Value(Axis::VerticalScroll);
        match &e {
            E::Enter { serial, surface, surface_x, surface_y } => {
                let Some(window) = s.window_of(surface) else { return };
                let at = (*surface_x, *surface_y);
                s.over = Some((window, at, *serial));
                s.show_cursor();
                s.events.push_back(Event::Pointer { window, at, time: s.now() });
            }
            E::Motion { time, surface_x, surface_y } => {
                s.clock = (*time, Instant::now());
                let Some(o) = &mut s.over else { return };
                o.1 = (*surface_x, *surface_y);
                s.events.push_back(Event::Pointer { window: o.0, at: o.1, time: *time });
            }
            E::Leave { .. } => {
                if let Some((window, ..)) = s.over.take() {
                    s.events.push_back(Event::PointerLeft { window });
                }
            }
            E::Button { serial, time, button, state } => {
                (s.serial, s.clock) = (*serial, (*time, Instant::now()));
                let Some((window, at, _)) = s.over else { return };
                let down = *state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                let button = match button {
                    0x110 => 1,
                    0x111 => 3,
                    0x112 => 2,
                    0x113 | 0x116 => 8,
                    0x114 | 0x115 => 9,
                    _ => return,
                };
                s.events.push_back(Event::Button { window, at, time: *time, button, down });
            }
            E::Axis { axis, value, .. } if vertical(axis) => s.scroll.1 += value,
            E::Axis { value, .. } => s.scroll.0 += value,
            E::AxisDiscrete { axis, discrete } if vertical(axis) => s.notches.1 += discrete,
            E::AxisDiscrete { discrete, .. } => s.notches.0 += discrete,
            _ => {}
        }
        if matches!(e, E::Frame) || p.version() < 5 {
            let (smooth, notches) = (std::mem::take(&mut s.scroll), std::mem::take(&mut s.notches));
            let Some((window, ..)) = s.over.filter(|_| smooth != (0.0, 0.0)) else { return };
            let precise = notches == (0, 0);
            let by = if precise { smooth } else { (notches.0 as f64, notches.1 as f64) };
            s.events.push_back(Event::Scroll { window, by, time: s.now(), precise });
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(s: &mut Self, _: &WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &Q) {
        match e {
            wl_keyboard::Event::Keymap { fd, size, .. } => {
                let mut text = vec![0; size.min(1 << 24) as usize];
                let read = File::from(fd).read_exact_at(&mut text, 0);
                let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
                text.truncate(end);
                let layout = read.and_then(|_| String::from_utf8(text).map_err(Error::other));
                match layout.and_then(Keyboard::from_text) {
                    Ok(k) => s.layout = Some(k),
                    Err(e) => eprintln!("libknight: keyboard layout: {e}"),
                }
            }
            wl_keyboard::Event::Enter { serial, surface, .. } => {
                s.serial = serial;
                s.keys_at = s.window_of(&surface);
                if let Some(window) = s.keys_at {
                    s.events.push_back(Event::Keys { window, here: true });
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                s.held = None;
                if let Some(window) = s.keys_at.take() {
                    s.events.push_back(Event::Keys { window, here: false });
                }
            }
            wl_keyboard::Event::Key { serial, time, key, state } => {
                (s.serial, s.clock) = (serial, (time, Instant::now()));
                let down = state != WEnum::Value(wl_keyboard::KeyState::Released);
                s.held.take_if(|h| down || h.0 == key);
                if down && !s.repeat.1.is_zero() && s.layout.as_ref().is_some_and(|k| k.repeats(key)) {
                    s.held = Some((key, Instant::now() + s.repeat.0));
                }
                s.key(key, down, time);
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = &mut s.layout {
                    k.set(mods_depressed, mods_latched, mods_locked, group);
                }
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                let every = if rate > 0 { Duration::from_millis(1000 / rate as u64) } else { Duration::ZERO };
                s.repeat = (Duration::from_millis(delay.max(0) as u64), every);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(s: &mut Self, _: &WlDataDevice, e: wl_data_device::Event, _: &(), _: &Connection, _: &Q) {
        match e {
            wl_data_device::Event::DataOffer { id } => s.offers.push((id, vec![])),
            wl_data_device::Event::Selection { id } => {
                s.offer = id;
                // Older ones can't be used any more.
                let used = [s.offer.clone(), s.over_us.as_ref().map(|o| o.1.clone()), s.dropped.clone()];
                s.offers.retain(|(o, _)| {
                    let keep = used.iter().flatten().any(|u| u == o);
                    if !keep {
                        o.destroy();
                    }
                    keep
                });
                s.events.push_back(Event::Clipboard);
            }
            wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                let (Some(window), Some(offer)) = (s.window_of(&surface), id) else { return };
                s.over_us = Some((window, offer, serial));
                s.events.push_back(Event::Over { window, at: (x, y), time: s.now(), new: true });
            }
            wl_data_device::Event::Motion { time, x, y } => {
                let Some((window, ..)) = s.over_us else { return };
                s.events.push_back(Event::Over { window, at: (x, y), time, new: false });
            }
            wl_data_device::Event::Leave => {
                let Some((window, offer, _)) = s.over_us.take() else { return };
                s.forget(&offer);
                s.events.push_back(Event::OverLeft { window });
            }
            wl_data_device::Event::Drop => {
                let Some((window, offer, _)) = s.over_us.take() else { return };
                if let Some(old) = s.dropped.replace(offer) {
                    s.forget(&old);
                }
                s.events.push_back(Event::Dropped { window });
            }
            _ => {}
        }
    }
    event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(s: &mut Self, o: &WlDataOffer, e: wl_data_offer::Event, _: &(), _: &Connection, _: &Q) {
        if let wl_data_offer::Event::Offer { mime_type } = e {
            s.offers.iter_mut().filter(|(x, _)| x == o).for_each(|(_, f)| f.push(mime_type.clone()));
        }
    }
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(s: &mut Self, x: &WlDataSource, e: wl_data_source::Event, _: &(), _: &Connection, _: &Q) {
        let dragged = s.drag.as_ref() == Some(x);
        match e {
            wl_data_source::Event::Send { mime_type, fd } => {
                s.events.push_back(Event::Send { format: mime_type, to: fd, dragged });
            }
            wl_data_source::Event::Cancelled if s.source.as_ref() == Some(x) => {
                x.destroy();
                s.source = None;
                s.events.push_back(Event::Lost);
            }
            _ if !dragged => {}
            // Older desktops have no actions.
            wl_data_source::Event::Target { mime_type } if x.version() < 3 => {
                s.events.push_back(Event::Dragged(Dragged::Over(mime_type.is_some() as u32)));
            }
            wl_data_source::Event::Action { dnd_action } => {
                let action = dnd_action.into_result().map_or(0, |a| a.bits());
                s.events.push_back(Event::Dragged(Dragged::Over(action)));
            }
            wl_data_source::Event::DndDropPerformed => s.events.push_back(Event::Dragged(Dragged::Dropped)),
            wl_data_source::Event::DndFinished | wl_data_source::Event::Cancelled => {
                x.destroy();
                s.drag = None;
                let done = matches!(e, wl_data_source::Event::DndFinished);
                s.events.push_back(Event::Dragged(if done { Dragged::Done } else { Dragged::Cancelled }));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &Q) {}
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlDataDeviceManager);
delegate_noop!(State: ignore XdgPositioner);
delegate_noop!(State: ignore WpCursorShapeManagerV1);
delegate_noop!(State: ignore WpCursorShapeDeviceV1);
