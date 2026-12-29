// SPDX-License-Identifier: MIT
//! Is a mouse, and a Wayland app that wants to have it for itself like games
//! do. So it knows both what the mouse did and what the app should hear.
#[path = "../mouse.rs"]
mod mouse;

use mouse::Mouse;
use std::error::Error;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry,
    wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::wp::{
    pointer_constraints::zv1::client::{
        zwp_confined_pointer_v1::{self, ZwpConfinedPointerV1},
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::XdgWmBase,
};

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

/// What it was told so far.
#[derive(Default, Debug)]
struct Heard {
    active: bool,
    /// On the surface that the pointer is on.
    at: Option<(f64, f64)>,
    /// How far the mouse went, and without acceleration.
    way: (f64, f64),
    raw: (f64, f64),
    /// How often the pointer moved.
    moves: u32,
    /// Events that no frame has ended yet.
    open: u32,
    /// All that was said about holding it.
    holds: Vec<&'static str>,
}

struct App {
    queue: EventQueue<Heard>,
    heard: Heard,
    globals: GlobalList,
    surface: WlSurface,
    pointer: WlPointer,
    constraints: ZwpPointerConstraintsV1,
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
        let surface = compositor.create_surface(&q, ());
        let toplevel = shell.get_xdg_surface(&surface, &q, ()).get_toplevel(&q, ());
        toplevel.set_title(title.into());
        surface.commit();
        let constraints = globals.bind(&q, 1..=1, ())?;
        let mut app = App { queue, heard: Heard::default(), globals, surface, pointer, constraints };
        app.sync()?;
        app.surface.attach(Some(&colors.create_u32_rgba_buffer(1 << 30, 1 << 30, 1 << 31, u32::MAX, &q, ())), 0, 0);
        viewporter.get_viewport(&app.surface, &q, ()).set_destination(size.0, size.1);
        app.surface.commit();
        while !app.heard.active {
            app.queue.blocking_dispatch(&mut app.heard)?;
        }
        Ok(app)
    }

    /// Do what the app just asked for, and hear what comes of it.
    fn sync(&mut self) -> Res {
        self.queue.roundtrip(&mut self.heard)?;
        Ok(())
    }

    fn both(&mut self, mouse: &mut Mouse) -> Res {
        self.sync()?;
        mouse.settle()?;
        self.sync()?;
        if self.heard.open > 0 {
            return Err("pointer events without a frame".into());
        }
        Ok(())
    }

    fn region(&self, (x, y, w, h): (i32, i32, i32, i32)) -> Res<WlRegion> {
        let q = self.queue.handle();
        let region = self.globals.bind::<WlCompositor, _, _>(&q, 4..=5, ())?.create_region(&q, ());
        region.add(x, y, w, h);
        Ok(region)
    }

    fn lock(&self, lifetime: Lifetime) -> ZwpLockedPointerV1 {
        self.constraints.lock_pointer(&self.surface, &self.pointer, None, lifetime, &self.queue.handle(), ())
    }

    fn take(&mut self) -> Heard {
        let empty = Heard { active: self.heard.active, at: self.heard.at, ..Default::default() };
        std::mem::replace(&mut self.heard, empty)
    }
}

fn run() -> Res {
    let mut mouse = Mouse::connect()?;
    let other = &mut App::new("Other", (120, 80))?;
    let game = &mut App::new("Game", (300, 200))?;
    let app = game.queue.handle();
    play(&mut mouse, other, game, &app)?;
    play_simply(&mut mouse.exchange()?, game)?;

    other.lock(Lifetime::Persistent);
    other.lock(Lifetime::Persistent);
    check!(other.sync().is_err(), "a surface can't have two");
    Ok(())
}

/// With a mouse that only says where it is, on a table without an end.
fn play_simply(mouse: &mut Mouse, game: &mut App) -> Res {
    mouse.go_to((320, 200))?;
    game.both(mouse)?;
    let at = game.heard.at.ok_or("the pointer isn't on the window")?;
    let lock = game.lock(Lifetime::Persistent);
    game.both(mouse)?;
    game.take();
    mouse.go(30, -20)?;
    game.both(mouse)?;
    let h = game.take();
    check!((h.way, h.moves, h.at) == ((30.0, -20.0), 0, Some(at)), "locks the pointer of a simple mouse");
    lock.destroy();
    game.both(mouse)?;
    mouse.go(5, 1)?;
    game.both(mouse)?;
    check!(game.take().at == Some((at.0 + 5.0, at.1 + 1.0)), "it goes on from there");
    Ok(())
}

fn play(mouse: &mut Mouse, other: &mut App, game: &mut App, q: &QueueHandle<Heard>) -> Res {
    let relative: ZwpRelativePointerManagerV1 = game.globals.bind(q, 1..=1, ())?;
    relative.get_relative_pointer(&game.pointer, q, ());

    // Somewhere in it, wherever it is.
    mouse.go_to((320, 200))?;
    game.both(mouse)?;
    let at = game.heard.at.ok_or("the pointer isn't on the window")?;
    let corner = (320 - at.0 as i32, 200 - at.1 as i32);
    let on = |x: i32, y: i32| (corner.0 + x, corner.1 + y);
    mouse.go_to(on(100, 100))?;
    game.both(mouse)?;
    game.take();
    mouse.go(8, -4)?;
    game.both(mouse)?;
    let h = game.take();
    check!((h.way, h.raw, h.at) == ((8.0, -4.0), (4.0, -2.0), Some((108.0, 96.0))), "says how the mouse moves");

    let lock = game.lock(Lifetime::Persistent);
    game.both(mouse)?;
    check!(game.take().holds == ["locked"] && mouse.room.is_some(), "locks the pointer");
    mouse.go(-500, 300)?;
    game.both(mouse)?;
    let h = game.take();
    check!((h.way, h.moves) == ((-500.0, 300.0), 0) && mouse.at == on(108, 96), "it stays there, but not the mouse");

    mouse.update()?;
    mouse.go(10, 10)?;
    game.both(mouse)?;
    let h = game.take();
    check!(h.way == (10.0, 10.0) && h.moves == 0 && h.holds.is_empty(), "nothing changes with an update");
    check!(mouse.at == on(108, 96), "it is still in its place");

    mouse.choose("Other")?;
    game.both(mouse)?;
    check!(game.take().holds == ["unlocked"] && mouse.room.is_none(), "the user can go elsewhere");
    mouse.go(3, 0)?;
    check!(mouse.at == on(111, 96), "then it moves again");
    mouse.choose("Game")?;
    game.both(mouse)?;
    check!(game.take().holds == ["locked"], "locks it again when the user is back");

    lock.set_cursor_position_hint(50.0, 60.0);
    game.surface.commit();
    lock.destroy();
    game.sync()?;
    // The mouse does this before it hears that it is free, so only the app gets that.
    mouse.push(5, 0)?;
    game.both(mouse)?;
    check!(mouse.at == on(50, 60), "goes where the app showed it, {:?}", mouse.at);
    check!(game.take().at == Some(((mouse.at.0 - corner.0) as f64, 60.0)), "the app knows that place");

    let once = game.lock(Lifetime::Oneshot);
    game.both(mouse)?;
    mouse.choose("Other")?;
    mouse.choose("Game")?;
    game.both(mouse)?;
    check!(game.take().holds == ["locked", "unlocked"], "locks only once if the app wants that");

    // The other one is over, so there can be another now.
    let region = game.region((40, 50, 50, 40))?;
    let confined =
        game.constraints.confine_pointer(&game.surface, &game.pointer, Some(&region), Lifetime::Persistent, q, ());
    game.both(mouse)?;
    check!(game.take().holds == ["confined"], "keeps it in a region");
    mouse.go(500, 500)?;
    check!(mouse.at == on(89, 89), "that is as far as it gets");
    mouse.go(-500, -500)?;
    check!(mouse.at == on(40, 50), "in all directions");
    confined.set_region(Some(&game.region((100, 10, 20, 20))?));
    game.both(mouse)?;
    check!(mouse.at == on(40, 50), "a new region counts from the next commit on");
    game.surface.commit();
    game.both(mouse)?;
    check!(mouse.at == on(100, 29), "and takes the pointer along");
    confined.destroy();
    game.both(mouse)?;
    mouse.go(-60, 0)?;
    check!(mouse.at == on(40, 29) && mouse.room.is_none(), "frees it");

    // Only once the pointer gets there.
    let region = game.region((100, 0, 100, 100))?;
    let confined =
        game.constraints.confine_pointer(&game.surface, &game.pointer, Some(&region), Lifetime::Persistent, q, ());
    game.take();
    game.both(mouse)?;
    check!(game.take().holds.is_empty() && mouse.at == on(40, 29), "doesn't pull it in");
    mouse.go(80, 0)?;
    game.both(mouse)?;
    check!(game.take().holds == ["confined"], "but keeps it once it is there");

    // The other isn't used, and has none of this.
    let theirs = other.lock(Lifetime::Persistent);
    other.both(mouse)?;
    check!(other.take().holds.is_empty(), "nobody takes it from another window");
    theirs.destroy();
    other.sync()?;
    confined.destroy();
    once.destroy();
    game.both(mouse)
}

fn main() {
    if let Err(e) = run() {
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
    if let xdg_toplevel::Event::Configure { states, .. } = event {
        heard.active = states.chunks(4).any(|s| s == (xdg_toplevel::State::Activated as u32).to_ne_bytes());
    }
});
hears!(WlPointer, |heard, _, event| {
    heard.open += 1;
    match event {
        wl_pointer::Event::Enter { surface_x, surface_y, .. } => heard.at = Some((surface_x, surface_y)),
        wl_pointer::Event::Leave { .. } => heard.at = None,
        wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
            heard.at = Some((surface_x, surface_y));
            heard.moves += 1;
        }
        wl_pointer::Event::Frame => heard.open = 0,
        _ => {}
    }
});
hears!(ZwpRelativePointerV1, |heard, _, event| {
    if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, dx_unaccel, dy_unaccel, .. } = event {
        heard.open += 1;
        heard.way = (heard.way.0 + dx, heard.way.1 + dy);
        heard.raw = (heard.raw.0 + dx_unaccel, heard.raw.1 + dy_unaccel);
    }
});
hears!(ZwpLockedPointerV1, |heard, _, event| heard.holds.push(match event {
    zwp_locked_pointer_v1::Event::Locked => "locked",
    _ => "unlocked",
}));
hears!(ZwpConfinedPointerV1, |heard, _, event| heard.holds.push(match event {
    zwp_confined_pointer_v1::Event::Confined => "confined",
    _ => "unconfined",
}));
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
delegate_noop!(Heard: ignore XdgWmBase);
delegate_noop!(Heard: WlCompositor);
delegate_noop!(Heard: WlRegion);
delegate_noop!(Heard: WpSinglePixelBufferManagerV1);
delegate_noop!(Heard: WpViewport);
delegate_noop!(Heard: WpViewporter);
delegate_noop!(Heard: ZwpPointerConstraintsV1);
delegate_noop!(Heard: ZwpRelativePointerManagerV1);
