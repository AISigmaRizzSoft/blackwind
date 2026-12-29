// SPDX-License-Identifier: MIT
//! The window on Wayland.
use crate::{open_card, title, Desktop, Frame};
use bw_crash::render;
use bwos::gpu::GraphicsMemory;
use bwos::unix::Watch;
use bwwm::output::{possible, Input, Show, FRAMES};
use bwwm::scene::Card;
use bwwm::{Gesture, Motion, Touch, FINE, WHOLE};
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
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
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self as params, Flags, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_hold_v1::{self, ZwpPointerGestureHoldV1},
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gesture_swipe_v1::{self, ZwpPointerGestureSwipeV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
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
    /// The frames, for when the graphics card doesn't draw.
    handle: OwnedFd,
}

struct View {
    desktop: Desktop,
    card: Option<(Card, ZwpLinuxDmabufV1)>,
    /// Whether the other desktop took the card's memory, once it has said so.
    taken: Option<bool>,
    shm: WlShm,
    surface: WlSurface,
    window: XdgSurface,
    toplevel: XdgToplevel,
    seat: WlSeat,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    /// To hear what fingers do on a touchpad.
    gestures: Option<ZwpPointerGesturesV1>,
    inhibit: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    /// While all keys come here.
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    /// The user of the other desktop has taken them back.
    refused: bool,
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
    fn crash(
        &mut self,
        detail: &str,
        qh: &QueueHandle<View>,
        queue: &mut wayland_client::EventQueue<View>,
    ) -> Result<()> {
        self.card = None;
        let size = self.wanted;
        let pixels = render(size.0, size.1, "SESSION STOPPED", detail);
        let memory = bwos::SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, &pixels);
        let fd = OwnedFd::from(memory.handle()?);
        self.new_memory(u32::MAX, size, fd, qh)?;
        self.toplevel.set_title("BlackWind: Session stopped".into());
        self.next = Some((u32::MAX, 0));
        self.waiting = false;
        while !self.configured {
            queue.blocking_dispatch(self).map_err(failed)?;
        }
        self.show(qh);
        while !self.closed {
            queue.blocking_dispatch(self).map_err(failed)?;
            self.show(qh);
        }
        Ok(())
    }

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
        if self.card.is_some() {
            // Nobody will see this one, but the desktop waits for it.
            self.seen();
            match self.card_memory(number, size, qh) {
                Ok(buffers) => {
                    self.memory = Some(Memory { number, size, buffers, handle: fd });
                    return Ok(());
                }
                Err(e) => self.lose_card(e),
            }
        }
        let (w, h) = (size.0 as i32, size.1 as i32);
        let one = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|n| *n > 0);
        let all = one.and_then(|n| n.checked_mul(FRAMES as i32)).ok_or_else(|| failed("the screen is too large"))?;
        let pool = self.shm.create_pool(fd.as_fd(), all, qh, ());
        let buffer = |i: u32| {
            let at = all / FRAMES as i32 * i as i32;
            pool.create_buffer(at, w, h, w * 4, Format::Xrgb8888, qh, (number, i))
        };
        self.memory = Some(Memory { number, size, buffers: (0..FRAMES).map(buffer).collect(), handle: fd });
        pool.destroy();
        Ok(())
    }

    fn card_memory(&mut self, number: u32, size: Size, qh: &QueueHandle<View>) -> Result<Vec<WlBuffer>> {
        let Some((card, dmabuf)) = &mut self.card else { return Ok(vec![]) };
        card.resize(size)?;
        let buffer = |(i, c): (usize, &GraphicsMemory)| {
            let (width, height) = (size.0 as i32, size.1 as i32);
            let (params, format) = describe(dmabuf, c, qh)?;
            let buffer = params.create_immed(width, height, format, Flags::empty(), qh, (number, i as u32));
            params.destroy();
            Ok(buffer)
        };
        card.canvases.iter().enumerate().map(buffer).collect()
    }

    /// The compositor draws from now on.
    fn lose_card(&mut self, why: Error) {
        eprintln!("nested: draws without the graphics card from now on: {why}");
        self.card = None;
        self.send(Input::Compose { scenes: false });
    }

    /// The scene that was drawn last can be seen, or never will be.
    fn seen(&mut self) {
        if let Some(scene) = self.card.as_mut().and_then(|(c, _)| c.take_drawn(0)) {
            self.send(Input::Shown { scene });
        }
    }

    /// Let the card draw what the desktop wants to show.
    fn draw(&mut self, qh: &QueueHandle<View>) -> Result<()> {
        let (Some((card, _)), Some(m)) = (&mut self.card, &self.memory) else { return Ok(()) };
        match card.draw() {
            Ok(Some(i)) => self.next = Some((m.number, i as u32)),
            Ok(None) => {}
            Err(e) => {
                self.lose_card(e);
                let m = self.memory.take().unwrap();
                self.old.extend(m.buffers);
                self.new_memory(m.number, m.size, m.handle, qh)?;
            }
        }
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
            self.refused = false;
        } else if let Some(m) = &self.inhibit {
            self.inhibitor = Some(m.inhibit_shortcuts(&self.surface, &self.seat, qh, ()));
        }
        self.show_title();
    }

    fn show_title(&self) {
        let title = if self.inhibit.is_some() { title(self.inhibitor.is_some() && !self.refused) } else { "BlackWind" };
        self.toplevel.set_title(title.into());
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for View {
    fn event(
        v: &mut Self,
        of: &ZwpKeyboardShortcutsInhibitorV1,
        e: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if v.inhibitor.as_ref() == Some(of) {
            v.refused = matches!(e, zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive);
            v.show_title();
        }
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
        let wl_buffer::Event::Release = e else { return };
        match &mut v.card {
            Some((card, _)) if v.memory.as_ref().is_some_and(|m| m.number == f.0) => card.give_back(f.1 as usize),
            Some(_) => {}
            None => v.send(Input::Done { memory: f.0, frame: f.1 }),
        }
    }
}

impl Dispatch<WlCallback, ()> for View {
    fn event(v: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        v.waiting = false;
        // One that came meanwhile will be, with the next.
        if v.next.is_none() {
            v.seen();
        }
    }
}

impl Dispatch<WlSeat, ()> for View {
    fn event(v: &mut Self, s: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = e else { return };
        if has.contains(wl_seat::Capability::Pointer) && v.pointer.is_none() {
            let pointer = s.get_pointer(qh, ());
            if let Some(g) = &v.gestures {
                g.get_swipe_gesture(&pointer, qh, ());
                g.get_pinch_gesture(&pointer, qh, ());
                if g.version() >= 3 {
                    g.get_hold_gesture(&pointer, qh, ());
                }
            }
            v.pointer = Some(pointer);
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

impl View {
    fn gesture(&mut self, what: Gesture) {
        self.send(Input::Gesture(what));
    }

    fn fingers_moved(&mut self, dx: f64, dy: f64) {
        let [x, y] = [dx, dy].map(|d| (d * FINE as f64).round() as i32);
        self.gesture(Gesture::Move(Motion { x, y, raw_x: x, raw_y: y }));
    }
}

impl Dispatch<ZwpPointerGestureSwipeV1, ()> for View {
    fn event(
        v: &mut Self,
        _: &ZwpPointerGestureSwipeV1,
        e: zwp_pointer_gesture_swipe_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_swipe_v1::Event;
        match e {
            Event::Begin { fingers, .. } => v.gesture(Gesture::Begin { touch: Touch::Swipe, fingers }),
            Event::Update { dx, dy, .. } => v.fingers_moved(dx, dy),
            Event::End { cancelled, .. } => v.gesture(Gesture::End { cancelled: cancelled != 0 }),
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for View {
    fn event(
        v: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        e: zwp_pointer_gesture_pinch_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event;
        match e {
            Event::Begin { fingers, .. } => v.gesture(Gesture::Begin { touch: Touch::Pinch, fingers }),
            Event::Update { dx, dy, scale, rotation, .. } => {
                let whole = |v: f64| (v * WHOLE as f64).round();
                v.gesture(Gesture::Turn { scale: whole(scale) as u32, angle: whole(rotation) as i32 });
                v.fingers_moved(dx, dy);
            }
            Event::End { cancelled, .. } => v.gesture(Gesture::End { cancelled: cancelled != 0 }),
            _ => {}
        }
    }
}

impl Dispatch<ZwpPointerGestureHoldV1, ()> for View {
    fn event(
        v: &mut Self,
        _: &ZwpPointerGestureHoldV1,
        e: zwp_pointer_gesture_hold_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_hold_v1::Event;
        match e {
            Event::Begin { fingers, .. } => v.gesture(Gesture::Begin { touch: Touch::Hold, fingers }),
            Event::End { cancelled, .. } => v.gesture(Gesture::End { cancelled: cancelled != 0 }),
            _ => {}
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

impl Dispatch<ZwpLinuxBufferParamsV1, ()> for View {
    fn event(
        v: &mut Self,
        _: &ZwpLinuxBufferParamsV1,
        e: params::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let params::Event::Created { buffer } = &e {
            buffer.destroy();
        }
        v.taken = Some(matches!(e, params::Event::Created { .. }));
    }
    event_created_child!(View, ZwpLinuxBufferParamsV1, [params::EVT_CREATED_OPCODE => (WlBuffer, (0, 0))]);
}

/// The card's memory, as the other desktop wants to have it, and the format.
fn describe(
    dmabuf: &ZwpLinuxDmabufV1,
    memory: &GraphicsMemory,
    qh: &QueueHandle<View>,
) -> Result<(ZwpLinuxBufferParamsV1, u32)> {
    let (layout, fd) = (memory.layout(), memory.handle()?);
    let params = dmabuf.create_params(qh, ());
    // Line by line, which is number 0 of the arrangements.
    params.add(fd.as_fd(), 0, layout.offset as u32, layout.stride as u32, 0, 0);
    Ok((params, u32::from_le_bytes(*b"XR24")))
}

delegate_noop!(View: ignore ZwpLinuxDmabufV1);
delegate_noop!(View: ignore WlCompositor);
delegate_noop!(View: ignore ZwpPointerGesturesV1);
delegate_noop!(View: ignore WlSurface);
delegate_noop!(View: ignore WlShm);
delegate_noop!(View: ignore WlShmPool);
delegate_noop!(View: ignore ZxdgDecorationManagerV1);
delegate_noop!(View: ignore ZxdgToplevelDecorationV1);
delegate_noop!(View: ignore ZwpKeyboardShortcutsInhibitManagerV1);

pub fn run(mut desktop: Desktop, device: Option<&Path>) -> Result<()> {
    let c = Connection::connect_to_env().map_err(failed)?;
    let (globals, mut queue) = registry_queue_init::<View>(&c).map_err(failed)?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).map_err(failed)?;
    let base: XdgWmBase = globals.bind(&qh, 1..=3, ()).map_err(failed)?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(failed)?;
    let seat: WlSeat = globals.bind(&qh, 1..=8, ()).map_err(failed)?;
    let inhibit = globals.bind(&qh, 1..=1, ()).ok();
    let gestures = globals.bind(&qh, 1..=3, ()).ok();

    // The first thing the compositor says is how large the screen is.
    let (number, size, handle) = loop {
        match desktop.next()? {
            Some((Show::Memory { number, width, height }, Some(h), _)) => break (number, (width, height), h),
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
    let dmabuf = globals.bind::<ZwpLinuxDmabufV1, _, _>(&qh, 3..=3, ()).ok();
    let mut v = View {
        desktop,
        card: dmabuf.and_then(|d| Some((open_card(device)?, d))),
        taken: None,
        shm,
        surface,
        window,
        toplevel,
        seat,
        pointer: None,
        keyboard: None,
        gestures,
        inhibit,
        inhibitor: None,
        refused: false,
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
    // Try it with something small. Being refused later would end the connection.
    if let Some((card, dmabuf)) = &v.card {
        let (params, format) = describe(dmabuf, card.canvases.first().ok_or(ErrorKind::Unsupported)?, &qh)?;
        params.create(64, 64, format, Flags::empty());
        let name = card.name();
        while v.taken.is_none() {
            queue.blocking_dispatch(&mut v).map_err(failed)?;
        }
        params.destroy();
        if v.taken == Some(true) {
            eprintln!("nested: draws with the graphics card: {name}");
            v.send(Input::Compose { scenes: true });
        } else {
            v.lose_card(failed("the other desktop doesn't take its memory"));
        }
    }
    let result = (|| -> Result<()> {
        v.show_title();
        v.new_memory(number, size, handle.into(), &qh)?;
        v.surface.commit();
        v.desktop.ready()?;
        loop {
            queue.dispatch_pending(&mut v).map_err(failed)?;
            while let Some((show, handle, pictures)) = v.desktop.next()? {
                match (show, handle) {
                    (Show::Memory { number, width, height }, Some(h)) => {
                        v.new_memory(number, (width, height), h.into(), &qh)?
                    }
                    (Show::Memory { .. }, None) => return Err(Error::other("the compositor sent no memory")),
                    // From before it knew that the card draws.
                    (Show::Frame { memory, frame }, _) if v.card.is_some() => v.send(Input::Done { memory, frame }),
                    (Show::Frame { memory, frame }, _) => v.frame((memory, frame)),
                    (Show::Scene { number, .. }, _) => {
                        if let Some((card, _)) = &mut v.card {
                            card.set_scene(number, &pictures);
                        }
                    }
                    (show, handle) => {
                        let result = v.card.as_mut().map(|(card, _)| card.buffer(show, handle));
                        if let Some(Err(e)) = result {
                            return Err(e);
                        }
                    }
                }
            }
            v.draw(&qh)?;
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
    })();
    if let Err(e) = result {
        if e.kind() == ErrorKind::BrokenPipe {
            return Ok(());
        }
        return v.crash(&format!("{e}"), &qh, &mut queue);
    }
    Ok(())
}
