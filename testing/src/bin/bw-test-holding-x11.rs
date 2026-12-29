// SPDX-License-Identifier: MIT
//! Is a mouse, and an X11 app that looks around with it like games do: it puts
//! the pointer back into the middle each time, or keeps it in a window, and
//! listens to the mouse itself.
#[path = "../mouse.rs"]
mod mouse;

use mouse::Mouse;
use std::error::Error;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _, XIEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

struct App {
    c: RustConnection,
    root: u32,
    window: u32,
}

/// What it was told since the last time.
#[derive(Default, Debug, PartialEq)]
struct Heard {
    /// How far the mouse went, and without acceleration.
    way: (f64, f64),
    raw: (f64, f64),
    /// Where the pointer went, on the screen.
    places: Vec<(i32, i32)>,
}

impl App {
    fn new(title: &str, (w, h): (u16, u16)) -> Res<App> {
        let (c, n) = x11rb::connect(None)?;
        let screen = &c.setup().roots[n];
        let (root, window) = (screen.root, c.generate_id()?);
        let events = EventMask::POINTER_MOTION | EventMask::FOCUS_CHANGE;
        let aux = CreateWindowAux::new().background_pixel(0x40407f).event_mask(events);
        c.create_window(24, window, root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        c.map_window(window)?;
        c.flush()?;
        while !matches!(c.wait_for_event()?, Event::FocusIn(_)) {}
        Ok(App { c, root, window })
    }

    /// Where the window is on the screen.
    fn corner(&self) -> Res<(i32, i32)> {
        let r = self.c.translate_coordinates(self.window, self.root, 0, 0)?.reply()?;
        Ok((r.dst_x.into(), r.dst_y.into()))
    }

    fn pointer(&self) -> Res<(i32, i32)> {
        let r = self.c.query_pointer(self.root)?.reply()?;
        Ok((r.root_x.into(), r.root_y.into()))
    }

    fn hear(&self) -> Res<Heard> {
        self.c.sync()?;
        let mut heard = Heard::default();
        while let Some(e) = self.c.poll_for_event()? {
            match e {
                Event::XinputRawMotion(e) => {
                    let sum = |to: &mut (f64, f64), v: &[xinput::Fp3232]| {
                        let one = |v: &xinput::Fp3232| v.integral as f64 + v.frac as f64 / 4294967296.0;
                        *to = (to.0 + one(&v[0]), to.1 + one(&v[1]));
                    };
                    sum(&mut heard.way, &e.axisvalues);
                    sum(&mut heard.raw, &e.axisvalues_raw);
                }
                Event::MotionNotify(e) => heard.places.push((e.root_x.into(), e.root_y.into())),
                Event::Error(e) => return Err(format!("{e:?}").into()),
                _ => {}
            }
        }
        Ok(heard)
    }

    fn both(&self, mouse: &mut Mouse) -> Res<Heard> {
        self.c.sync()?;
        mouse.settle()?;
        self.hear()
    }

    fn warp(&self, to: u32, x: i32, y: i32) -> Res {
        self.c.warp_pointer(x11rb::NONE, to, 0, 0, 0, 0, x as i16, y as i16)?;
        Ok(())
    }

    fn grab(&self, confine: u32) -> Res<GrabStatus> {
        let (how, events) = (GrabMode::ASYNC, EventMask::POINTER_MOTION);
        let r = self.c.grab_pointer(false, self.window, events, how, how, confine, 0u32, 0u32)?;
        Ok(r.reply()?.status)
    }
}

fn run() -> Res {
    let mouse = &mut Mouse::connect()?;
    let other = App::new("Other", (120, 80))?;
    let game = App::new("Game", (300, 200))?;
    game.c.xinput_xi_query_version(2, 2)?.reply()?;
    let mask = xinput::EventMask { deviceid: 1, mask: vec![XIEventMask::RAW_MOTION] };
    game.c.xinput_xi_select_events(game.root, &[mask])?;
    game.both(mouse)?;

    let corner = game.corner()?;
    let on = |x: i32, y: i32| (corner.0 + x, corner.1 + y);
    mouse.go_to(on(100, 100))?;
    game.hear()?;
    mouse.go(8, -5)?;
    let h = game.hear()?;
    check!((h.way, h.raw) == ((8.0, -5.0), (4.0, -2.5)), "says how the mouse moves");
    check!(h.places == [on(108, 95)], "and the pointer");

    game.warp(game.window, 150, 90)?;
    check!(game.pointer()? == on(150, 90), "the pointer is there at once");
    let h = game.both(mouse)?;
    check!(h.places == [on(150, 90)] && h.raw == (0.0, 0.0), "that isn't the mouse, {h:?}");
    check!(mouse.at == on(150, 90), "the mouse goes on from there");
    game.warp(0, -10, 10)?;
    game.both(mouse)?;
    check!(mouse.at == on(140, 100), "goes by some way");
    // Only if the pointer is in the lower half.
    game.c.warp_pointer(game.window, game.window, 0, 110, 0, 0, 5, 5)?;
    game.both(mouse)?;
    check!(mouse.at == on(140, 100), "only goes if it comes from some place");
    game.c.warp_pointer(game.window, game.window, 0, 90, 0, 0, 150, 100)?;
    game.both(mouse)?;
    check!(mouse.at == on(150, 100), "goes if it does");
    game.warp(game.window, 5000, 100)?;
    game.both(mouse)?;
    check!(mouse.at == on(299, 100), "stays in the window");
    game.c.xinput_xi_warp_pointer(x11rb::NONE, game.window, 0, 0, 0, 0, 150 << 16, 100 << 16, 2u16)?;
    game.both(mouse)?;
    check!(mouse.at == on(150, 100), "goes there with the newer way to say it, too");

    // Each time the mouse moves, back to the middle. What the mouse says meanwhile isn't lost.
    let (mut way, mut last, mut waits) = ((0, 0), (150, 100), false);
    let mut look = |places: Vec<(i32, i32)>| -> Res {
        for (x, y) in places {
            let at = (x - corner.0, y - corner.1);
            if waits && at == (150, 100) {
                waits = false;
            } else {
                way = (way.0 + at.0 - last.0, way.1 + at.1 - last.1);
                if !waits {
                    game.warp(game.window, 150, 100)?;
                    waits = true;
                }
            }
            last = at;
        }
        Ok(game.c.flush()?)
    };
    for i in 0..60 {
        mouse.push(7, if i % 2 == 0 { 3 } else { -4 })?;
        look(game.hear()?.places)?;
        if i % 5 == 0 {
            mouse.settle()?;
        }
    }
    while let places @ [_, ..] = &game.both(mouse)?.places[..] {
        look(places.to_vec())?;
    }
    let rest = (mouse.at.0 - on(150, 100).0, mouse.at.1 - on(150, 100).1);
    check!(way == (420, -30), "all of the way counts, {way:?}");
    check!(rest == (0, 0), "it stays around the middle, {rest:?}");

    mouse.go_to(on(20, 20))?;
    game.hear()?;
    // As Wine does it: a window that nobody sees, for the part of the screen.
    let part = game.c.generate_id()?;
    let aux = CreateWindowAux::new().override_redirect(1);
    let (x, y) = on(50, 60);
    let kind = WindowClass::INPUT_ONLY;
    game.c.create_window(0, part, game.root, x as i16, y as i16, 100, 50, 0, kind, 0, &aux)?;
    check!(game.grab(part)? == GrabStatus::NOT_VIEWABLE, "can't keep it in a window that isn't there");
    game.c.map_window(part)?;
    check!(game.grab(part)? == GrabStatus::SUCCESS, "keeps it in a window");
    game.both(mouse)?;
    check!(mouse.at == on(50, 60) && mouse.room.is_some(), "takes the pointer there");
    game.hear()?;
    mouse.go(500, 500)?;
    let h = game.hear()?;
    check!(mouse.at == on(149, 109) && h.raw == (250.0, 250.0), "that is as far as it gets, but not the mouse");
    mouse.update()?;
    mouse.go(-20, 500)?;
    let h = game.hear()?;
    check!(mouse.at == on(129, 109) && h.raw == (-10.0, 250.0), "nothing changes with an update, {h:?}");
    game.c.configure_window(part, &ConfigureWindowAux::new().x(x + 100))?;
    game.both(mouse)?;
    check!(mouse.at == on(150, 109), "goes along with that window");
    mouse.choose("Other")?;
    mouse.go(-90, 0)?;
    check!(mouse.at == on(60, 109) && mouse.room.is_none(), "the user can go elsewhere");
    game.warp(game.window, 200, 100)?;
    game.both(mouse)?;
    check!(mouse.at == on(60, 109), "apps that aren't used can't move the pointer");
    mouse.choose("Game")?;
    game.both(mouse)?;
    check!(mouse.at == on(150, 109) && mouse.room.is_some(), "is kept there again when the user is back");
    game.c.ungrab_pointer(0u32)?;
    game.both(mouse)?;
    mouse.go(-90, 0)?;
    check!(mouse.at == on(60, 109) && mouse.room.is_none(), "frees it");
    other.c.sync()?;
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
