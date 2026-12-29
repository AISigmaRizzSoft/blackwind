// SPDX-License-Identifier: MIT
//! Is a touchpad, and a Wayland app that wants to know what fingers do on it. So it knows both what they did and what
//! the app should hear.
#[path = "../mouse.rs"]
mod mouse;

use bwwm::{Gesture, Motion, Touch, FINE, WHOLE};
use mouse::Mouse;
use std::error::Error;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_pointer::{self, WlPointer},
    wl_registry,
    wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::wp::{
    pointer_gestures::zv1::client::{
        zwp_pointer_gesture_hold_v1::{self as hold, ZwpPointerGestureHoldV1},
        zwp_pointer_gesture_pinch_v1::{self as pinch, ZwpPointerGesturePinchV1},
        zwp_pointer_gesture_swipe_v1::{self as swipe, ZwpPointerGestureSwipeV1},
        zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

/// What it was told.
#[derive(Default, Debug)]
struct Heard {
    active: bool,
    closed: bool,
    at: Option<(f64, f64)>,
    /// Since the last time, as text.
    all: Vec<String>,
}

struct App {
    queue: EventQueue<Heard>,
    heard: Heard,
    surface: WlSurface,
    pointer: WlPointer,
    gestures: ZwpPointerGesturesV1,
    swipe: ZwpPointerGestureSwipeV1,
}

impl App {
    fn new(title: &str, size: (i32, i32)) -> Res<App> {
        let connection = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Heard>(&connection)?;
        let q = queue.handle();
        let compositor: WlCompositor = globals.bind(&q, 4..=5, ())?;
        let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
        let viewporter: WpViewporter = globals.bind(&q, 1..=1, ())?;
        let colors: WpSinglePixelBufferManagerV1 = globals.bind(&q, 1..=1, ())?;
        let seat: WlSeat = globals.bind(&q, 5..=7, ())?;
        let pointer = seat.get_pointer(&q, ());
        let gestures: ZwpPointerGesturesV1 = globals.bind(&q, 3..=3, ())?;
        let swipe = gestures.get_swipe_gesture(&pointer, &q, ());
        gestures.get_pinch_gesture(&pointer, &q, ());
        gestures.get_hold_gesture(&pointer, &q, ());
        let surface = compositor.create_surface(&q, ());
        let toplevel = shell.get_xdg_surface(&surface, &q, ()).get_toplevel(&q, ());
        toplevel.set_title(title.into());
        surface.commit();
        let mut app = App { queue, heard: Heard::default(), surface, pointer, gestures, swipe };
        app.sync()?;
        app.surface.attach(Some(&colors.create_u32_rgba_buffer(1 << 30, 1 << 30, 1 << 31, u32::MAX, &q, ())), 0, 0);
        viewporter.get_viewport(&app.surface, &q, ()).set_destination(size.0, size.1);
        app.surface.commit();
        while !app.heard.active {
            app.queue.blocking_dispatch(&mut app.heard)?;
        }
        Ok(app)
    }

    fn sync(&mut self) -> Res {
        self.queue.roundtrip(&mut self.heard)?;
        Ok(())
    }

    /// What it hears when fingers do this.
    fn after(&mut self, mouse: &mut Mouse, all: &[Gesture]) -> Res<Vec<String>> {
        self.sync()?;
        mouse.gestures(all)?;
        self.news()
    }

    fn news(&mut self) -> Res<Vec<String>> {
        self.sync()?;
        Ok(std::mem::take(&mut self.heard.all))
    }
}

fn begin(touch: Touch, fingers: u32) -> Gesture {
    Gesture::Begin { touch, fingers }
}

/// By these parts of a pixel.
fn go(x: i32, y: i32) -> Gesture {
    Gesture::Move(Motion { x, y, raw_x: 2 * x, raw_y: 2 * y })
}

/// In quarters, both of them.
fn turn(scale: i32, angle: i32) -> Gesture {
    Gesture::Turn { scale: (scale * WHOLE / 4) as u32, angle: angle * WHOLE / 4 }
}

const END: Gesture = Gesture::End { cancelled: false };
const CANCEL: Gesture = Gesture::End { cancelled: true };

/// Only be the touchpad, and do the same again and again.
fn touch() -> Res {
    let mouse = &mut Mouse::connect()?;
    mouse.settle()?;
    mouse.go_to((320, 226))?;
    loop {
        mouse.gestures(&[begin(Touch::Swipe, 3), go(FINE, -2 * FINE), END])?;
        mouse.gestures(&[begin(Touch::Pinch, 2), turn(5, 2), go(FINE, 0), CANCEL])?;
        mouse.gestures(&[begin(Touch::Hold, 4), END])?;
    }
}

/// With another touchpad, say what the app hears until its window is closed.
fn listen() -> Res {
    let mut app = App::new("Fingers", (900, 600))?;
    println!("listens");
    while !app.heard.closed {
        app.queue.blocking_dispatch(&mut app.heard)?;
        app.heard.all.drain(..).for_each(|h| println!("{h}"));
    }
    Ok(())
}

fn run() -> Res {
    let mouse = &mut Mouse::connect()?;
    let mut other = App::new("Other", (120, 80))?;
    let mut app = App::new("Fingers", (300, 200))?;
    mouse.settle()?;
    // Its window is on top of the other one, somewhere.
    mouse.go_to((320, 200))?;
    app.sync()?;
    check!(app.heard.at.is_some(), "the pointer is on the app");
    app.news()?;

    let half = FINE / 2;
    let h = app.after(mouse, &[begin(Touch::Swipe, 3), go(half, -FINE), go(FINE, 0), END])?;
    check!(h == ["swipe 3", "by 0.5 -1", "by 1 0", "end"], "three fingers swipe, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Pinch, 2), turn(5, 2), go(0, 0), turn(8, -1), go(FINE, FINE), CANCEL])?;
    let should = ["pinch 2", "by 0 0, scale 1.25, turn 0.5", "by 1 1, scale 2, turn -0.25", "cancelled"];
    check!(h == should, "two fingers pinch, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Hold, 4), END])?;
    check!(h == ["hold 4", "end"], "four fingers rest, {h:?}");
    check!(other.news()?.is_empty(), "the app under it hears nothing");

    let h = app.after(mouse, &[go(FINE, 0), turn(1, 1), END, CANCEL])?;
    check!(h.is_empty(), "nothing without a beginning, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Swipe, 3), begin(Touch::Hold, 3), END])?;
    check!(h == ["swipe 3", "cancelled", "hold 3", "end"], "one at a time, {h:?}");

    // Too many at once, for an app that doesn't look.
    mouse.gestures(&[begin(Touch::Swipe, 3)])?;
    for _ in 0..10 {
        mouse.gestures(&[go(FINE, -half)].repeat(50))?;
    }
    let h = app.after(mouse, &[END])?;
    let mut way = (0.0, 0.0);
    for by in h.iter().filter_map(|h| h.strip_prefix("by ")?.split_once(' ')) {
        way = (way.0 + by.0.parse::<f64>()?, way.1 + by.1.parse::<f64>()?);
    }
    check!(way == (500.0, -250.0) && h.last().is_some_and(|h| h == "end"), "it hears of all the way, {way:?}");
    check!(h.len() < 400, "but not of every step, {}", h.len());

    // Those that come later don't get half of it, and the end isn't lost when another one is gone.
    app.after(mouse, &[begin(Touch::Swipe, 3)])?;
    app.gestures.get_swipe_gesture(&app.pointer, &app.queue.handle(), ());
    let h = app.after(mouse, &[go(FINE, 0)])?;
    check!(h == ["by 1 0"], "a new listener doesn't hear the rest, {h:?}");
    app.swipe.destroy();
    let h = app.after(mouse, &[go(FINE, 0), END])?;
    check!(h.is_empty(), "nor does one that is gone, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Swipe, 3), END])?;
    check!(h == ["swipe 3", "end"], "the new one hears the next, {h:?}");

    app.after(mouse, &[begin(Touch::Swipe, 3)])?;
    mouse.go_to((2, 2))?;
    let h = app.after(mouse, &[go(FINE, 0)])?;
    check!(app.heard.at.is_none() && h == ["by 1 0"], "goes on when the pointer is elsewhere, {h:?}");
    mouse.update()?;
    let h = app.after(mouse, &[go(FINE, 0), END])?;
    check!(h == ["by 1 0", "end"], "and after an update, {h:?}");
    let h = app.after(mouse, &[begin(Touch::Swipe, 3), go(FINE, 0), END])?;
    check!(h.is_empty(), "nothing when the pointer isn't there, {h:?}");

    mouse.go_to((320, 200))?;
    app.after(mouse, &[begin(Touch::Pinch, 2)])?;
    app.surface.attach(None, 0, 0);
    app.surface.commit();
    app.sync()?;
    let h = app.after(mouse, &[])?;
    check!(h == ["cancelled"], "ends with the window, {h:?}");
    let h = app.after(mouse, &[turn(5, 0), go(FINE, 0), END])?;
    check!(h.is_empty(), "and stays that way, {h:?}");
    Ok(())
}

fn main() {
    let result = match std::env::args().next_back().as_deref() {
        Some("--listen") => listen(),
        Some("--touch") => touch(),
        _ => run(),
    };
    if let Err(e) = result {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}

macro_rules! hears {
    ($kind:ty, |$heard:ident, $from:pat_param, $event:pat_param| $do:expr) => {
        impl Dispatch<$kind, ()> for Heard {
            fn event(
                $heard: &mut Self,
                $from: &$kind,
                $event: <$kind as wayland_client::Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                $do
            }
        }
    };
}
hears!(XdgSurface, |_heard, xdg, event| {
    if let xdg_surface::Event::Configure { serial } = event {
        xdg.ack_configure(serial);
    }
});
hears!(XdgToplevel, |heard, _, event| {
    match event {
        xdg_toplevel::Event::Configure { states, .. } => {
            heard.active = states.chunks(4).any(|s| s == (xdg_toplevel::State::Activated as u32).to_ne_bytes());
        }
        xdg_toplevel::Event::Close => heard.closed = true,
        _ => {}
    }
});
hears!(XdgWmBase, |_heard, base, event| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        base.pong(serial);
    }
});
hears!(WlPointer, |heard, _, event| match event {
    wl_pointer::Event::Enter { surface_x, surface_y, .. } | wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
        heard.at = Some((surface_x, surface_y));
    }
    wl_pointer::Event::Leave { .. } => heard.at = None,
    _ => {}
});
hears!(ZwpPointerGestureSwipeV1, |heard, _, event| heard.all.push(match event {
    swipe::Event::Begin { fingers, .. } => format!("swipe {fingers}"),
    swipe::Event::Update { dx, dy, .. } => format!("by {dx} {dy}"),
    swipe::Event::End { cancelled, .. } => end(cancelled),
    _ => "?".into(),
}));
hears!(ZwpPointerGesturePinchV1, |heard, _, event| heard.all.push(match event {
    pinch::Event::Begin { fingers, .. } => format!("pinch {fingers}"),
    pinch::Event::Update { dx, dy, scale, rotation, .. } => format!("by {dx} {dy}, scale {scale}, turn {rotation}"),
    pinch::Event::End { cancelled, .. } => end(cancelled),
    _ => "?".into(),
}));
hears!(ZwpPointerGestureHoldV1, |heard, _, event| heard.all.push(match event {
    hold::Event::Begin { fingers, .. } => format!("hold {fingers}"),
    hold::Event::End { cancelled, .. } => end(cancelled),
    _ => "?".into(),
}));

fn end(cancelled: i32) -> String {
    if cancelled != 0 { "cancelled" } else { "end" }.into()
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Heard {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Heard: ignore WlBuffer);
delegate_noop!(Heard: ignore WlSurface);
delegate_noop!(Heard: ignore WlSeat);
delegate_noop!(Heard: WlCompositor);
delegate_noop!(Heard: WpSinglePixelBufferManagerV1);
delegate_noop!(Heard: WpViewporter);
delegate_noop!(Heard: WpViewport);
delegate_noop!(Heard: ZwpPointerGesturesV1);
