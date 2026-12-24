// SPDX-License-Identifier: MIT
//! The window on Wayland.
use crate::{title, Desktop, Frame};
use bwos::unix::Watch;
use bwwm::output::{possible, Input, Show, FRAMES};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsFd, OwnedFd};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, Axis, WlPointer},
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    zxdg_toplevel_decoration_v1::{Mode, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

fn failed(e: impl std::fmt::Display) -> Error {
    Error::other(format!("Wayland: {e}"))
}

type Size = (u32, u32);

struct Memory {
    number: u32,
    size: Size,
    buffers: Vec<WlBuffer>,
}

struct View {
    desktop: Desktop,
    shm: WlShm,
    surface: WlSurface,
    window: XdgSurface,
    toplevel: XdgToplevel,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    inhibit: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    /// While all keys come here.
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    memory: Option<Memory>,
    /// Buffers of earlier ones, of which one may still be on screen.
    old: Vec<WlBuffer>,
    /// The size that the desktop wants from its next message on.
    wanted: Size,
    /// A message that has to be answered along with a frame of this size.
    unanswered: Option<(u32, Size)>,
    /// It may only have a picture after the first message.
    configured: bool,
    /// What was shown last.
    shown: Option<Size>,
    /// What to show next, and whether it is too early for that.
    next: Option<Frame>,
    waiting: bool,
    /// Sum of what a wheel did since the last frame of events: smooth, and in
    /// notches.
    smooth: (f64, f64),
    notches: (i32, i32),
    closed: bool,
    /// Something went wrong while handling events.
    error: Option<Error>,
}

impl View {
    fn done(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.error.get_or_insert(e);
        }
    }

    fn send(&mut self, input: Input) {
        let r = self.desktop.send(input);
        self.done(r);
    }

    fn new_memory(&mut self, number: u32, size: Size, fd: OwnedFd, qh: &QueueHandle<View>) -> Result<()> {
        self.old.extend(self.memory.take().into_iter().flat_map(|m| m.buffers));
        self.next = None;
        let (w, h) = (size.0 as i32, size.1 as i32);
        let one = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|n| *n > 0);
        let all = one.and_then(|n| n.checked_mul(FRAMES as i32)).ok_or_else(|| failed("the screen is too large"))?;
        let pool = self.shm.create_pool(fd.as_fd(), all, qh, ());
        let buffer = |i: u32| {
            let at = all / FRAMES as i32 * i as i32;
            pool.create_buffer(at, w, h, w * 4, Format::Xrgb8888, qh, (number, i))
        };
        self.memory = Some(Memory { number, size, buffers: (0..FRAMES).map(buffer).collect() });
        pool.destroy();
        Ok(())
    }

    fn frame(&mut self, frame: Frame) {
        if self.memory.as_ref().is_none_or(|m| m.number != frame.0 || frame.1 >= FRAMES) {
            return;
        }
        // An older one that nobody will see now.
        if let Some((memory, frame)) = self.next.replace(frame) {
            self.send(Input::Done { memory, frame });
        }
    }

    /// Show the next frame, if it is time for that.
    fn show(&mut self, qh: &QueueHandle<View>) {
        let Some(m) = &self.memory else { return };
        if !self.configured {
            return;
        }
        if let Some((serial, size)) = self.unanswered {
            // Until there is a frame that fits, what is shown stays.
            let has = if self.next.is_some() { Some(m.size) } else { self.shown };
            if has != Some(possible(size.0, size.1)) {
                return;
            }
            self.window.ack_configure(serial);
            self.unanswered = None;
            if self.next.is_none() {
                self.surface.commit();
                return;
            }
        }
        if self.waiting {
            return;
        }
        let Some((_, frame)) = self.next.take() else { return };
        self.surface.attach(Some(&m.buffers[frame as usize]), 0, 0);
        self.surface.damage(0, 0, i32::MAX, i32::MAX);
        self.surface.frame(qh, ());
        self.surface.commit();
        self.old.drain(..).for_each(|b| b.destroy());
        (self.shown, self.waiting) = (Some(m.size), true);
    }

    fn change_keys(&mut self, qh: &QueueHandle<View>) {
        if let Some(i) = self.inhibitor.take() {
            i.destroy();
        } else if let Some(m) = &self.inhibit {
            self.inhibitor = Some(m.inhibit_shortcuts(&self.surface, &self.seat, qh, ()));
        }
        self.show_title();
    }

    fn show_title(&self) {
        let title = if self.inhibit.is_some() { title(self.inhibitor.is_some()) } else { "BlackWind" };
        self.toplevel.set_title(title.into());
    }
}

impl Dispatch<XdgSurface, ()> for View {
    fn event(v: &mut Self, _: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            v.unanswered = Some((serial, v.wanted));
            v.configured = true;
            let (width, height) = v.wanted;
            v.send(Input::Size { width, height });
        }
    }
}

impl Dispatch<XdgToplevel, ()> for View {
    fn event(v: &mut Self, _: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                // Zero is up to us.
                let or = |wanted: i32, now: u32| u32::try_from(wanted).ok().filter(|w| *w > 0).unwrap_or(now);
                v.wanted = (or(width, v.wanted.0), or(height, v.wanted.1));
            }
            xdg_toplevel::Event::Close => v.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for View {
    fn event(_: &mut Self, b: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            b.pong(serial);
        }
    }
}

impl Dispatch<WlBuffer, Frame> for View {
    fn event(v: &mut Self, _: &WlBuffer, e: wl_buffer::Event, f: &Frame, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = e {
            v.send(Input::Done { memory: f.0, frame: f.1 });
        }
    }
}

impl Dispatch<WlCallback, ()> for View {
    fn event(v: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        v.waiting = false;
    }
}

impl Dispatch<WlSeat, ()> for View {
    fn event(v: &mut Self, s: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = e else { return };
        if has.contains(wl_seat::Capability::Pointer) && v.pointer.is_none() {
            v.pointer = Some(s.get_pointer(qh, ()));
        }
        if has.contains(wl_seat::Capability::Keyboard) && v.keyboard.is_none() {
            v.keyboard = Some(s.get_keyboard(qh, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for View {
    fn event(v: &mut Self, p: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wl_pointer::Event;
        let vertical = |a: WEnum<Axis>| a == WEnum::Value(Axis::VerticalScroll);
        match e {
            Event::Enter { serial, surface_x, surface_y, .. } => {
                // We draw it ourselves.
                p.set_cursor(serial, None, 0, 0);
                v.send(Input::Pointer { x: surface_x.floor() as i32, y: surface_y.floor() as i32 });
            }
            Event::Motion { surface_x, surface_y, .. } => {
                v.send(Input::Pointer { x: surface_x.floor() as i32, y: surface_y.floor() as i32 })
            }
            Event::Leave { .. } => {
                let r = v.desktop.pointer_away();
                v.done(r);
            }
            Event::Button { button, state, .. } => {
                let pressed = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                if let Some(b) = [0x110, 0x112, 0x111].iter().position(|b| *b == button) {
                    let r = v.desktop.button(b as u32 + 1, pressed);
                    v.done(r);
                }
            }
            Event::Axis { axis, value, .. } if vertical(axis) => v.smooth.1 += value,
            Event::Axis { value, .. } => v.smooth.0 += value,
            Event::AxisValue120 { axis, value120 } if vertical(axis) => v.notches.1 += value120,
            Event::AxisValue120 { value120, .. } => v.notches.0 += value120,
            Event::AxisDiscrete { axis, discrete } if vertical(axis) => v.notches.1 += discrete * 120,
            Event::AxisDiscrete { discrete, .. } => v.notches.0 += discrete * 120,
            _ => {}
        }
        if matches!(e, Event::Frame) || p.version() < 5 {
            // Smooth amounts are like distances. A notch is about 15 of them. What is
            // left over counts next time.
            let ((sx, sy), (nx, ny)) = (v.smooth, std::mem::take(&mut v.notches));
            let (x, y) = (if nx != 0 { nx } else { (sx * 8.0) as i32 }, if ny != 0 { ny } else { (sy * 8.0) as i32 });
            v.smooth =
                (if nx != 0 { 0.0 } else { sx - x as f64 / 8.0 }, if ny != 0 { 0.0 } else { sy - y as f64 / 8.0 });
            if (x, y) != (0, 0) {
                v.send(Input::Scroll { x, y });
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for View {
    fn event(v: &mut Self, _: &WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match e {
            wl_keyboard::Event::Key { key, state, .. } => {
                match v.desktop.key(key, state != WEnum::Value(wl_keyboard::KeyState::Released)) {
                    Ok(true) => v.change_keys(qh),
                    r => v.done(r.map(drop)),
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                let r = v.desktop.keys_away();
                v.done(r);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for View {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(View: ignore WlCompositor);
delegate_noop!(View: ignore WlSurface);
delegate_noop!(View: ignore WlShm);
delegate_noop!(View: ignore WlShmPool);
delegate_noop!(View: ignore ZxdgDecorationManagerV1);
delegate_noop!(View: ignore ZxdgToplevelDecorationV1);
delegate_noop!(View: ignore ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(View: ignore ZwpKeyboardShortcutsInhibitorV1);

pub fn run(mut desktop: Desktop) -> Result<()> {
    let c = Connection::connect_to_env().map_err(failed)?;
    let (globals, mut queue) = registry_queue_init::<View>(&c).map_err(failed)?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).map_err(failed)?;
    let base: XdgWmBase = globals.bind(&qh, 1..=3, ()).map_err(failed)?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(failed)?;
    let seat: WlSeat = globals.bind(&qh, 1..=8, ()).map_err(failed)?;
    let inhibit = globals.bind(&qh, 1..=1, ()).ok();

    // The first thing the compositor says is how large the screen is.
    let (number, size, handle) = loop {
        match desktop.next()? {
            Some((Show::Memory { number, width, height }, Some(h))) => break (number, (width, height), h),
            Some(_) => return Err(Error::other("the compositor sent no memory")),
            None => drop(desktop.wait(&Watch(c.as_fd()), false)?),
        }
    };
    let surface = compositor.create_surface(&qh, ());
    let window = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = window.get_toplevel(&qh, ());
    toplevel.set_app_id("blackwind".into());
    let smallest = possible(0, 0);
    toplevel.set_min_size(smallest.0 as i32, smallest.1 as i32);
    if let Ok(m) = globals.bind::<ZxdgDecorationManagerV1, _, _>(&qh, 1..=1, ()) {
        m.get_toplevel_decoration(&toplevel, &qh, ()).set_mode(Mode::ServerSide);
    }
    let mut v = View {
        desktop,
        shm,
        surface,
        window,
        toplevel,
        seat,
        pointer: None,
        keyboard: None,
        inhibit,
        inhibitor: None,
        memory: None,
        old: vec![],
        wanted: size,
        unanswered: None,
        configured: false,
        shown: None,
        next: None,
        waiting: false,
        smooth: (0.0, 0.0),
        notches: (0, 0),
        closed: false,
        error: None,
    };
    v.show_title();
    v.new_memory(number, size, handle.into(), &qh)?;
    v.surface.commit();
    v.desktop.ready()?;
    loop {
        queue.dispatch_pending(&mut v).map_err(failed)?;
        while let Some((show, handle)) = v.desktop.next()? {
            match (show, handle) {
                (Show::Memory { number, width, height }, Some(h)) => {
                    v.new_memory(number, (width, height), h.into(), &qh)?
                }
                (Show::Memory { .. }, None) => return Err(Error::other("the compositor sent no memory")),
                (Show::Frame { memory, frame }, _) => v.frame((memory, frame)),
            }
        }
        v.show(&qh);
        if let Some(e) = v.error.take() {
            return Err(e);
        }
        if v.closed {
            return Ok(());
        }
        let full = match queue.flush() {
            Ok(()) => false,
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => true,
            Err(e) => return Err(failed(e)),
        };
        // None if there are events already.
        let Some(guard) = queue.prepare_read() else { continue };
        let ready = v.desktop.wait(&Watch(guard.connection_fd()), full)?;
        if ready {
            match guard.read() {
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(failed(e)),
                Ok(_) => {}
            }
        }
    }
}
