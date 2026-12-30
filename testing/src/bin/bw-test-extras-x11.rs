// SPDX-License-Identifier: MIT
//! Is a mouse, and an X11 app that uses the smaller extensions: pixels of windows by name, what was drawn, input in
//! place of the user, and when the user was last there.
//!
//! With the argument `other` it is another app, which must not hear of any of it. With `film 5` it is one that keeps
//! the screen from locking for five seconds, and `old-film 5` does the same as programs did before there was an extension
//! for it. `monitors` waits for one of two monitors to be turned off and on again.
#[path = "../mouse.rs"]
mod mouse;

use bwos::unix::AppMemory;
use mouse::Mouse;
use std::error::Error;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::damage::{self, ConnectionExt as _, ReportLevel};
use x11rb::protocol::dbe::{ConnectionExt as _, SwapAction, SwapInfo};
use x11rb::protocol::dpms::ConnectionExt as _;
use x11rb::protocol::randr::{self, ConnectionExt as _, NotifyMask};
use x11rb::protocol::res::ConnectionExt as _;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

const BLUE: u32 = 0x2020c0;
const YELLOW: u32 = 0xe0e020;
const RED: u32 = 0xc02020;
const GREEN: u32 = 0x20c020;

struct App {
    c: RustConnection,
    root: u32,
    window: u32,
    gc: u32,
}

fn refused(r: Result<(), ReplyError>, kind: ErrorKind) -> bool {
    matches!(r, Err(ReplyError::X11Error(e)) if e.error_kind == kind)
}

fn rect(x: i16, y: i16, width: u16, height: u16) -> Rectangle {
    Rectangle { x, y, width, height }
}

type Place = (i16, i16, u16, u16);

fn place(r: Rectangle) -> Place {
    (r.x, r.y, r.width, r.height)
}

impl App {
    fn new(title: &str, (w, h): (u16, u16)) -> Res<App> {
        let (c, n) = x11rb::connect(None)?;
        let screen = &c.setup().roots[n];
        let (root, window, gc) = (screen.root, c.generate_id()?, c.generate_id()?);
        let input = EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
        let aux = CreateWindowAux::new().background_pixel(BLUE).event_mask(input | EventMask::FOCUS_CHANGE);
        c.create_window(24, window, root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        c.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
        c.map_window(window)?;
        c.flush()?;
        while !matches!(c.wait_for_event()?, Event::FocusIn(_)) {}
        Ok(App { c, root, window, gc })
    }

    fn inside(&self, (x, y): (i16, i16), (w, h): (u16, u16)) -> Res<u32> {
        let id = self.c.generate_id()?;
        let aux = CreateWindowAux::new().background_pixel(RED);
        self.c.create_window(24, id, self.window, x, y, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        Ok(id)
    }

    fn fill(&self, on: u32, color: u32, r: Rectangle) -> Res {
        self.c.change_gc(self.gc, &ChangeGCAux::new().foreground(color))?;
        self.c.poly_fill_rectangle(on, self.gc, &[r])?;
        Ok(())
    }

    fn pixel(&self, of: u32, x: i16, y: i16) -> Res<u32> {
        let r = self.c.get_image(ImageFormat::Z_PIXMAP, of, x, y, 1, 1, !0)?.reply()?;
        Ok(u32::from_le_bytes(r.data[..4].try_into()?) & 0xffffff)
    }

    fn name(&self, window: u32) -> Res<u32> {
        let id = self.c.generate_id()?;
        self.c.composite_name_window_pixmap(window, id)?.check()?;
        Ok(id)
    }

    fn events(&self) -> Res<Vec<Event>> {
        self.c.sync()?;
        let mut all = vec![];
        while let Some(e) = self.c.poll_for_event()? {
            if let Event::Error(e) = e {
                return Err(format!("{e:?}").into());
            }
            all.push(e);
        }
        Ok(all)
    }

    /// Which areas were drawn, as it was told.
    fn damaged(&self) -> Res<Vec<(u32, Place)>> {
        let one = |e| if let Event::DamageNotify(e) = e { Some((e.damage, place(e.area))) } else { None };
        Ok(self.events()?.into_iter().filter_map(one).collect())
    }

    /// Keys and buttons: kind, which, and when.
    fn input(&self) -> Res<Vec<(u8, u8, u32)>> {
        let one = |e| match e {
            Event::KeyPress(e) | Event::KeyRelease(e) => Some((e.response_type, e.detail, e.time)),
            Event::ButtonPress(e) | Event::ButtonRelease(e) => Some((e.response_type, e.detail, e.time)),
            _ => None,
        };
        Ok(self.events()?.into_iter().filter_map(one).collect())
    }

    fn fake(&self, kind: u8, detail: u8, delay: u32, (x, y): (i32, i32)) -> Res {
        self.c.xtest_fake_input(kind, detail, delay, self.root, x as i16, y as i16, 0)?;
        Ok(())
    }

    fn idle(&self) -> Res<u32> {
        Ok(self.c.screensaver_query_info(self.root)?.reply()?.ms_since_user_input)
    }
}

fn pixels(a: &App) -> Res {
    let (c, window) = (&a.c, a.window);
    c.composite_query_version(0, 4)?.reply()?;
    c.xfixes_query_version(5, 0)?.reply()?;
    let whole = a.name(window)?;
    a.fill(window, GREEN, rect(0, 0, 50, 50))?;
    check!((a.pixel(whole, 10, 10)?, a.pixel(whole, 60, 60)?) == (GREEN, BLUE), "a name for the pixels of a window");
    c.configure_window(window, &ConfigureWindowAux::new().width(320))?;
    a.fill(window, RED, rect(0, 0, 50, 50))?;
    let g = c.get_geometry(whole)?.reply()?;
    check!((g.width, a.pixel(whole, 10, 10)?) == (300, GREEN), "keeps the old ones when it gets another size");
    c.free_pixmap(whole)?;
    let r = c.composite_redirect_window(window, Redirect::MANUAL)?.check();
    check!(refused(r, ErrorKind::Access), "windows on the desktop are up to the compositor");
    c.composite_redirect_window(window, Redirect::AUTOMATIC)?.check()?;
    c.composite_redirect_subwindows(a.root, Redirect::AUTOMATIC)?.check()?;
    let r = c.composite_redirect_subwindows(a.root, Redirect::MANUAL)?.check();
    check!(refused(r, ErrorKind::Access), "nobody takes that over");

    a.fill(window, BLUE, rect(0, 0, 320, 200))?;
    // Larger than what is around it, as with those that Wine has out of the way.
    let child = a.inside((20, 20), (400, 40))?;
    let r = c.composite_name_window_pixmap(child, c.generate_id()?)?.check();
    check!(refused(r, ErrorKind::Match), "no name for a window that isn't there");
    c.composite_redirect_window(child, Redirect::MANUAL)?.check()?;
    c.map_window(child)?;
    a.fill(child, YELLOW, rect(100, 0, 300, 40))?;
    check!(a.pixel(window, 200, 30)? == BLUE, "what is drawn in one of its own isn't on the window");
    let own = a.name(child)?;
    check!((a.pixel(own, 10, 5)?, a.pixel(own, 390, 5)?) == (RED, YELLOW), "but it is all there");
    let from = c.generate_id()?;
    c.create_gc(from, window, &CreateGCAux::new().subwindow_mode(SubwindowMode::INCLUDE_INFERIORS))?;
    c.copy_area(child, window, from, 350, 0, 200, 100, 30, 30)?;
    check!(a.pixel(window, 210, 110)? == YELLOW, "the app puts it where it wants");
    a.fill(window, GREEN, rect(0, 0, 320, 60))?;
    check!(a.pixel(window, 30, 30)? == GREEN, "nothing is in the way there");
    let r = c.composite_unredirect_window(child, Redirect::AUTOMATIC)?.check();
    check!(refused(r, ErrorKind::Value), "can only take back what was asked for");
    c.composite_unredirect_window(child, Redirect::MANUAL)?.check()?;
    check!(a.pixel(window, 30, 30)? == RED, "in the window again");
    c.composite_redirect_subwindows(window, Redirect::AUTOMATIC)?.check()?;
    a.fill(child, YELLOW, rect(0, 0, 400, 40))?;
    check!(a.pixel(window, 30, 30)? == YELLOW, "with its own ones, but shown for the app");
    c.configure_window(child, &ConfigureWindowAux::new().y(100))?;
    check!((a.pixel(window, 30, 30)?, a.pixel(window, 30, 110)?) == (BLUE, YELLOW), "goes along when it is moved");
    let inner = c.generate_id()?;
    let aux = CreateWindowAux::new().background_pixel(GREEN);
    c.create_window(24, inner, child, 5, 5, 10, 10, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
    c.map_window(inner)?;
    check!(a.pixel(window, 30, 110)? == GREEN, "and so does what is in it");
    c.destroy_window(child)?;
    check!(a.pixel(window, 30, 110)? == BLUE, "gone");
    c.composite_unredirect_subwindows(window, Redirect::AUTOMATIC)?.check()?;
    a.events()?;
    Ok(())
}

fn drawn(a: &App) -> Res {
    let (c, window) = (&a.c, a.window);
    c.damage_query_version(1, 1)?.reply()?;
    let new = |on: u32, level| -> Res<u32> {
        let id = c.generate_id()?;
        c.damage_create(id, on, level)?.check()?;
        Ok(id)
    };
    let d = new(window, ReportLevel::NON_EMPTY)?;
    check!(a.damaged()? == [(d, (0, 0, 320, 200))], "a window begins as new");
    c.damage_subtract(d, x11rb::NONE, x11rb::NONE)?;
    a.fill(window, RED, rect(5, 6, 7, 8))?;
    a.fill(window, RED, rect(50, 60, 7, 8))?;
    check!(a.damaged()? == [(d, (5, 6, 7, 8))], "hears once that something was drawn");
    let (parts, some) = (c.generate_id()?, c.generate_id()?);
    c.xfixes_create_region(parts, &[])?;
    c.xfixes_create_region(some, &[rect(0, 0, 40, 40)])?;
    c.damage_subtract(d, some, parts)?;
    let r = c.xfixes_fetch_region(parts)?.reply()?.rectangles;
    check!(r.into_iter().map(place).eq([(5, 6, 7, 8)]), "takes a part of it");
    check!(a.damaged()? == [(d, (50, 60, 7, 8))], "and hears of the rest");
    c.damage_destroy(d)?;

    let d = new(window, ReportLevel::DELTA_RECTANGLES)?;
    c.damage_subtract(d, x11rb::NONE, x11rb::NONE)?;
    let child = a.inside((100, 100), (30, 30))?;
    c.map_window(child)?;
    a.damaged()?;
    c.damage_subtract(d, x11rb::NONE, x11rb::NONE)?;
    a.fill(child, YELLOW, rect(1, 2, 3, 4))?;
    a.fill(child, YELLOW, rect(1, 2, 3, 4))?;
    check!(a.damaged()? == [(d, (101, 102, 3, 4))], "what is drawn in a window inside counts, once");
    c.destroy_window(child)?;
    c.damage_destroy(d)?;
    a.events()?;

    let pixmap = c.generate_id()?;
    c.create_pixmap(24, pixmap, window, 100, 100)?;
    let d = new(pixmap, ReportLevel::RAW_RECTANGLES)?;
    check!(a.damaged()?.is_empty(), "a pixmap doesn't");
    c.put_image(ImageFormat::Z_PIXMAP, pixmap, a.gc, 2, 1, 98, 3, 0, 24, &[0; 8])?;
    a.fill(pixmap, RED, rect(90, 90, 50, 50))?;
    c.copy_area(pixmap, pixmap, a.gc, 0, 0, 20, 20, 9, 8)?;
    let all: Vec<Place> = a.damaged()?.into_iter().map(|d| d.1).collect();
    check!(all == [(98, 3, 2, 1), (90, 90, 10, 10), (20, 20, 9, 8)], "each thing on a pixmap, {all:?}");
    c.free_pixmap(pixmap)?;
    c.damage_destroy(d)?.check()?;
    let r = c.damage_destroy(d)?.check();
    check!(refused(r, ErrorKind::DamageBadDamage), "can't be destroyed twice");
    let d = new(a.root, ReportLevel::NON_EMPTY)?;
    a.fill(window, RED, rect(5, 6, 7, 8))?;
    check!(a.damaged()?.is_empty(), "nobody sees the screen this way");
    c.damage_destroy(d)?;
    Ok(())
}

fn input(a: &App, mouse: &mut Mouse) -> Res {
    let c = &a.c;
    c.xtest_get_version(2, 2)?.reply()?;
    mouse.choose("App")?;
    let r = c.translate_coordinates(a.window, a.root, 0, 0)?.reply()?;
    let corner = (r.dst_x as i32, r.dst_y as i32);
    let on = |x: i32, y: i32| (corner.0 + x, corner.1 + y);
    mouse.go_to(on(200, 150))?;
    a.events()?;
    let (down, up, press, release) = (KEY_PRESS_EVENT, KEY_RELEASE_EVENT, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT);
    a.fake(down, 38, 0, (0, 0))?;
    a.fake(up, 38, 150, (0, 0))?;
    a.fake(press, 1, 0, (0, 0))?;
    a.fake(release, 1, 0, (0, 0))?;
    let all = a.input()?;
    let kinds: Vec<(u8, u8)> = all.iter().map(|e| (e.0, e.1)).collect();
    check!(kinds == [(down, 38), (up, 38), (press, 1), (release, 1)], "keys and buttons get to the app, {kinds:?}");
    let held = all[1].2 - all[0].2;
    check!((150..1000).contains(&held), "as late as it says, {held}");
    a.fake(MOTION_NOTIFY_EVENT, 0, 0, on(100, 50))?;
    a.fake(MOTION_NOTIFY_EVENT, 1, 0, (5, -5))?;
    c.sync()?;
    mouse.settle()?;
    check!(mouse.at == on(105, 45), "moves the pointer");
    let r = c.xtest_fake_input(down, 3, 0, a.root, 0, 0, 0)?.check();
    check!(refused(r, ErrorKind::Value), "there is no such key");

    // The other app is another program, which complains if it gets anything.
    a.fake(down, 39, 0, (0, 0))?;
    c.sync()?;
    mouse.choose("Other")?;
    check!(a.input()?.iter().map(|e| (e.0, e.1)).eq([(down, 39), (up, 39)]), "lets go when the user goes elsewhere");
    for (kind, detail) in [(down, 40), (up, 40), (press, 1), (release, 1)] {
        a.fake(kind, detail, 0, (0, 0))?;
    }
    a.fake(MOTION_NOTIFY_EVENT, 1, 0, (50, 50))?;
    check!(a.input()?.is_empty(), "nothing there");
    mouse.settle()?;
    check!(mouse.at == on(105, 45), "not even the pointer");
    // Over the window of the app, but the user is in the other one.
    a.fake(press, 1, 0, (0, 0))?;
    check!(a.input()?.is_empty(), "nor a click on its own");
    Ok(())
}

fn times(a: &App, mouse: &mut Mouse) -> Res {
    let c = &a.c;
    c.screensaver_query_version(1, 1)?.reply()?;
    mouse.go(3, 3)?;
    let began = Instant::now();
    std::thread::sleep(Duration::from_millis(2500));
    let (idle, real) = (a.idle()?, began.elapsed().as_millis() as u32);
    check!((real..real + 1500).contains(&idle), "nobody was there for {idle} ms, at least {real}");
    mouse.go(3, 3)?;
    let idle = a.idle()?;
    check!(idle < 1200, "somebody is there again, {idle}");
    // As with any input that isn't real.
    std::thread::sleep(Duration::from_millis(1500));
    mouse.choose("App")?;
    a.fake(KEY_PRESS_EVENT, 38, 0, (0, 0))?;
    a.fake(KEY_RELEASE_EVENT, 38, 0, (0, 0))?;
    let idle = a.idle()?;
    check!(idle >= 1500, "an app isn't somebody, {idle}");
    check!(!c.dpms_capable()?.reply()?.capable, "monitors can't be turned off from here");
    let i = c.dpms_info()?.reply()?;
    check!(!i.state && u16::from(i.power_level) == 0, "and are on");
    Ok(())
}

fn updated(a: &App, mouse: &mut Mouse) -> Res {
    let (c, window) = (&a.c, a.window);
    let child = a.inside((20, 20), (40, 40))?;
    c.composite_redirect_window(child, Redirect::MANUAL)?;
    c.map_window(child)?;
    a.fill(child, YELLOW, rect(0, 0, 40, 40))?;
    a.fill(window, BLUE, rect(0, 0, 320, 200))?;
    let d = c.generate_id()?;
    c.damage_create(d, child, ReportLevel::NON_EMPTY)?;
    c.damage_subtract(d, x11rb::NONE, x11rb::NONE)?;
    let (back, segment) = (c.generate_id()?, c.generate_id()?);
    c.dbe_allocate_back_buffer(window, back, 0)?.check()?;
    a.fill(back, GREEN, rect(0, 0, 320, 200))?;
    let file = AppMemory::create(400)?;
    file.write_bytes(0, &[0x77; 400]).ok_or("can't write")?;
    c.shm_attach_fd(segment, file.as_fd().try_clone_to_owned()?, true)?.check()?;
    c.sync()?;
    mouse.update()?;
    a.events()?;
    let own = a.name(child)?;
    check!((a.pixel(own, 5, 5)?, a.pixel(window, 25, 25)?) == (YELLOW, BLUE), "still has its own after an update");
    a.fill(child, RED, rect(1, 1, 1, 1))?;
    check!(a.damaged()? == [(d, (1, 1, 1, 1))], "and hears what is drawn");
    let z = ImageFormat::Z_PIXMAP.into();
    c.shm_put_image(back, a.gc, 10, 10, 0, 0, 10, 10, 0, 0, 24, z, false, segment, 0)?.check()?;
    c.dbe_swap_buffers(&[SwapInfo { window, swap_action: SwapAction::UNDEFINED }])?.check()?;
    let two = (a.pixel(window, 5, 5)?, a.pixel(window, 100, 100)?);
    check!(two == (0x777777, GREEN), "and has its second pixels, and the memory it shares");
    std::thread::sleep(Duration::from_millis(1500));
    check!(a.idle()? >= 1500, "and when somebody was there");
    Ok(())
}

/// How much it uses, as others see it too.
fn uses(a: &App) -> Res {
    let c = &a.c;
    let count = |name: &[u8]| -> Res<u32> {
        let kind = c.intern_atom(false, name)?.reply()?.atom;
        let types = c.res_query_client_resources(a.window)?.reply()?.types;
        Ok(types.iter().find(|t| t.resource_type == kind).map_or(0, |t| t.count))
    };
    let bytes = || -> Res<u32> { Ok(c.res_query_client_pixmap_bytes(a.window)?.reply()?.bytes) };
    let before = (count(b"PIXMAP")?, bytes()?);
    let pixmap = c.generate_id()?;
    c.create_pixmap(24, pixmap, a.window, 50, 20)?;
    let after = (count(b"PIXMAP")?, bytes()?);
    check!(after == (before.0 + 1, before.1 + 4000), "a pixmap more, {before:?} and {after:?}");
    c.free_pixmap(pixmap)?;
    let own = c.setup().resource_id_base;
    let mut others =
        c.query_tree(a.root)?.reply()?.children.into_iter().filter(|w| w >> 21 != 0 && w >> 21 != own >> 21);
    let other = others.next().ok_or("where is the other app?")?;
    // The tests are all one app, so it may be told about.
    check!(c.res_query_client_resources(other)?.reply().is_ok(), "the other one can be asked about");
    Ok(())
}

/// The next news about one monitor: where, and whether it is there. The other one may move meanwhile.
fn monitor_news(c: &RustConnection, crtc: u32, output: u32) -> Res<(Option<Place>, bool)> {
    let (mut place, mut there) = (None, None);
    loop {
        match c.wait_for_event()? {
            Event::RandrNotify(e) if e.sub_code == randr::Notify::CRTC_CHANGE && e.u.as_cc().crtc == crtc => {
                let e = e.u.as_cc();
                place = Some((e.mode != 0).then_some((e.x, e.y, e.width, e.height)));
            }
            Event::RandrNotify(e) if e.sub_code == randr::Notify::OUTPUT_CHANGE && e.u.as_oc().output == output => {
                let e = e.u.as_oc();
                there = Some(e.connection == randr::Connection::CONNECTED);
                let known = c.randr_get_output_info(e.output, 0)?.reply().is_ok();
                check!(Some(known) == there, "asking says the same");
            }
            Event::Error(e) => return Err(format!("{e:?}").into()),
            _ => {}
        }
        if let (Some(p), Some(t)) = (place, there) {
            return Ok((p, t));
        }
    }
}

fn monitors() -> Res {
    let (c, n) = x11rb::connect(None)?;
    let root = c.setup().roots[n].root;
    c.randr_query_version(1, 5)?.reply()?;
    check!(c.randr_get_monitors(root, true)?.reply()?.monitors.len() == 2, "two monitors");
    let all = c.randr_get_screen_resources(root)?.reply()?;
    let (crtc, output) = (all.crtcs[1], all.outputs[1]);
    c.randr_select_input(root, NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE)?.check()?;
    // For the scenario.
    println!("listens");
    let news = monitor_news(&c, crtc, output)?;
    check!(news == (None, false), "one is gone: {news:?}");
    let news = monitor_news(&c, crtc, output)?;
    check!(news == (Some((640, 0, 800, 600)), true), "there again: {news:?}");
    Ok(())
}

/// Turns the screen saver off for a while, and then on as it was. After that it only starts the time over, again and again.
fn old_film(length: Duration) -> Res {
    let a = App::new("Film", (120, 80))?;
    let before = a.c.get_screen_saver()?.reply()?;
    let set = |timeout: i16| -> Res {
        a.c.set_screen_saver(timeout, 0, before.prefer_blanking, before.allow_exposures)?.check()?;
        Ok(())
    };
    set(0)?;
    if a.c.get_screen_saver()?.reply()?.timeout != 0 {
        return Err("it isn't off".into());
    }
    std::thread::sleep(length);
    set(before.timeout as i16)?;
    let began = Instant::now();
    while began.elapsed() < length {
        a.c.force_screen_saver(ScreenSaver::RESET)?.check()?;
        std::thread::sleep(Duration::from_millis(1500));
    }
    std::thread::sleep(Duration::from_secs(60));
    Ok(())
}

fn run() -> Res {
    match std::env::args().nth(1).as_deref() {
        Some("other") => {
            let a = App::new("Other", (120, 80))?;
            loop {
                match a.c.wait_for_event()? {
                    Event::KeyPress(_) | Event::ButtonPress(_) | Event::DamageNotify(damage::NotifyEvent { .. }) => {
                        return Err("another app got in".into());
                    }
                    _ => {}
                }
            }
        }
        Some("monitors") => return monitors(),
        Some("old-film") => {
            let seconds = std::env::args().nth(2).and_then(|s| s.parse().ok()).ok_or("for how long?")?;
            return old_film(Duration::from_secs(seconds));
        }
        Some("film") => {
            let a = App::new("Film", (120, 80))?;
            a.c.screensaver_suspend(1)?.check()?;
            let seconds = std::env::args().nth(2).and_then(|s| s.parse().ok()).ok_or("for how long?")?;
            std::thread::sleep(Duration::from_secs(seconds));
            a.c.screensaver_suspend(0)?.check()?;
            std::thread::sleep(Duration::from_secs(60));
            return Ok(());
        }
        _ => {}
    }
    let mouse = &mut Mouse::connect()?;
    // Until the other one is there.
    while mouse.choose("Other").is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let a = App::new("App", (300, 200))?;
    mouse.settle()?;
    pixels(&a)?;
    drawn(&a)?;
    uses(&a)?;
    input(&a, mouse)?;
    times(&a, mouse)?;
    updated(&a, mouse)?;
    check!(mouse.choose("Other").is_ok(), "the other app never got anything");
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
