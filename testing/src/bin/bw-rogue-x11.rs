// SPDX-License-Identifier: MIT
//! An X11 app that misbehaves.
//!
//!     bw-rogue-x11 spy SECONDS               try to spy on other apps, for this long
//!     bw-rogue-x11 noise SEED COUNT ROUNDS   send many requests that make no sense
//!     bw-rogue-x11 states                    look at a window's states all the time
use std::error::Error;
use std::io::IoSlice;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::damage::{ConnectionExt as _, ReportLevel};
use x11rb::protocol::dbe::ConnectionExt as _;
use x11rb::protocol::render::{self, ConnectionExt as _};
use x11rb::protocol::shm::ConnectionExt as _;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::{ReplyError, RustConnection};
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;

fn denied(result: Result<(), ReplyError>, what: &str) -> Res {
    match result {
        Err(ReplyError::X11Error(e)) if e.error_kind == ErrorKind::Access => Ok(()),
        r => Err(format!("{what}: {r:?} instead of no access").into()),
    }
}

/// A window that is maximized right after it is mapped, and before it was drawn, really is.
fn late_state() -> Res {
    let (c, n): (RustConnection, _) = x11rb::connect(None)?;
    let (root, window) = (c.setup().roots[n].root, c.generate_id()?);
    let atom = |name: &str| -> Res<Atom> { Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let (state, maximized) = (atom("_NET_WM_STATE")?, atom("_NET_WM_STATE_MAXIMIZED_VERT")?);
    let across = atom("_NET_WM_STATE_MAXIMIZED_HORZ")?;
    c.create_window(0, window, root, 0, 0, 200, 100, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new())?;
    c.map_window(window)?;
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    let ask = ClientMessageEvent::new(32, window, state, [1, maximized, across, 1, 0]);
    c.send_event(false, root, mask, ask)?;
    c.flush()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        let p = c.get_property(false, window, state, AtomEnum::ATOM, 0, 100)?.reply()?;
        let is_set = p.value32().is_some_and(|mut v| v.any(|a| a == maximized));
        if is_set && c.get_geometry(window)?.reply()?.width > 200 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err("the window wasn't maximized".into())
}

/// A window that is mapped as maximized is never said to be anything else.
fn states() -> Res {
    let (c, n): (RustConnection, _) = x11rb::connect(None)?;
    let (root, window) = (c.setup().roots[n].root, c.generate_id()?);
    let atom = |name: &str| -> Res<Atom> { Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let (state, maximized) = (atom("_NET_WM_STATE")?, atom("_NET_WM_STATE_MAXIMIZED_VERT")?);
    let across = atom("_NET_WM_STATE_MAXIMIZED_HORZ")?;
    c.create_window(0, window, root, 0, 0, 200, 100, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new())?;
    c.change_property32(PropMode::REPLACE, window, state, AtomEnum::ATOM, &[maximized, across])?;
    c.map_window(window)?;
    let look = || c.get_property(false, window, state, AtomEnum::ATOM, 0, 100);
    // The first ones go out together with the others.
    let first = (0..20).map(|_| look()).collect::<Result<Vec<_>, _>>()?;
    let mut all = first.into_iter().map(|p| p.reply()).collect::<Result<Vec<_>, _>>()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(300) {
        all.push(look()?.reply()?);
    }
    let bad = all.iter().filter(|p| !p.value32().is_some_and(|mut v| v.any(|a| a == maximized))).count();
    if bad > 0 {
        return Err(format!("{bad} of {} times it wasn't maximized", all.len()).into());
    }
    // It really is.
    let width = c.get_geometry(window)?.reply()?.width;
    if width == 200 {
        return Err("it kept its size".into());
    }
    Ok(())
}

/// Only finds out what a window manager needs to know, not what the user does.
fn spy(seconds: u64) -> Res {
    let mut bus = bwbus::Bus::connect()?;
    let (c, n): (RustConnection, _) = x11rb::connect(None)?;
    let root = c.setup().roots[n].root;
    let start = Instant::now();
    let other = loop {
        let tops = c.query_tree(root)?.reply()?.children;
        // The first is the window manager's own.
        let mut others = vec![];
        for w in tops.into_iter().filter(|w| w >> 21 != 0) {
            if c.get_window_attributes(w)?.reply()?.map_state == MapState::VIEWABLE {
                others.push(w);
            }
        }
        if let Some(w) = others.first() {
            break *w;
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err("there is no window to spy on".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let listen = |mask| ChangeWindowAttributesAux::new().event_mask(mask);
    denied(c.change_window_attributes(other, &listen(EventMask::KEY_PRESS))?.check(), "listening to keys")?;
    denied(c.change_window_attributes(other, &listen(EventMask::POINTER_MOTION))?.check(), "following the pointer")?;
    denied(c.change_window_attributes(root, &listen(EventMask::SUBSTRUCTURE_REDIRECT))?.check(), "managing windows")?;
    denied(c.get_image(ImageFormat::Z_PIXMAP, other, 0, 0, 5, 5, !0)?.reply().map(drop), "reading pixels")?;
    let screen = c.get_image(ImageFormat::Z_PIXMAP, root, 0, 0, 50, 50, !0)?.reply()?;
    if screen.data.iter().any(|b| *b != 0) {
        return Err("the screen can be read".into());
    }
    // Not with extensions either.
    c.composite_query_version(0, 4)?.reply()?;
    c.damage_query_version(1, 1)?.reply()?;
    denied(c.composite_name_window_pixmap(other, c.generate_id()?)?.check(), "a name for the pixels")?;
    for how in [Redirect::AUTOMATIC, Redirect::MANUAL] {
        denied(c.composite_redirect_window(other, how)?.check(), "taking the pixels")?;
        denied(c.composite_redirect_subwindows(other, how)?.check(), "taking the pixels inside")?;
    }
    denied(c.damage_create(c.generate_id()?, other, ReportLevel::RAW_RECTANGLES)?.check(), "watching it draw")?;
    // May be asked for, but brings nothing.
    c.damage_create(c.generate_id()?, root, ReportLevel::RAW_RECTANGLES)?.check()?;
    // Nor can it touch them.
    denied(c.unmap_window(other)?.check(), "hiding")?;
    denied(c.destroy_window(other)?.check(), "closing")?;
    denied(c.configure_window(other, &ConfigureWindowAux::new().x(0).width(9))?.check(), "moving")?;
    denied(c.reparent_window(other, root, 0, 0)?.check(), "moving into another")?;
    denied(c.change_window_attributes(other, &ChangeWindowAttributesAux::new().background_pixel(0))?.check(), "color")?;
    denied(c.clear_area(false, other, 0, 0, 50, 50)?.check(), "clearing")?;
    let gc = c.generate_id()?;
    c.create_gc(gc, root, &CreateGCAux::new())?.check()?;
    let r = Rectangle { x: 0, y: 0, width: 50, height: 50 };
    denied(c.poly_fill_rectangle(other, gc, &[r])?.check(), "drawing")?;
    let title = c.change_property8(PropMode::REPLACE, other, AtomEnum::WM_NAME, AtomEnum::STRING, b"Spied on")?;
    denied(title.check(), "a new title")?;
    c.unmap_subwindows(root)?.check()?;
    c.destroy_subwindows(root)?.check()?;
    // These are allowed, but shouldn't bring anything.
    let all = EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::POINTER_MOTION | EventMask::BUTTON_RELEASE;
    c.change_window_attributes(root, &listen(all))?.check()?;
    for modifiers in [ModMask::ANY, ModMask::from(0u16)] {
        c.grab_key(true, root, modifiers, 0, GrabMode::ASYNC, GrabMode::ASYNC)?.check()?;
    }
    let grab = c.grab_keyboard(true, root, 0u32, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
    if grab.status == GrabStatus::SUCCESS {
        return Err("the keyboard can be taken".into());
    }
    // The same with the extensions for input.
    use xinput::XIEventMask as On;
    let keys = On::KEY_PRESS | On::KEY_RELEASE | On::BUTTON_RELEASE | On::MOTION;
    let raw = On::RAW_KEY_PRESS | On::RAW_KEY_RELEASE | On::RAW_BUTTON_PRESS | On::RAW_MOTION;
    c.xinput_xi_query_version(2, 2)?.reply()?;
    let all = |mask| [xinput::EventMask { deviceid: 1, mask: vec![mask] }];
    denied(c.xinput_xi_select_events(other, &all(keys))?.check(), "listening with XInput")?;
    c.xinput_xi_select_events(root, &all(keys | raw))?.check()?;
    c.xkb_use_extension(1, 0)?.reply()?;
    let (kind, none) = (xkb::EventType::STATE_NOTIFY, xkb::EventType::from(0u16));
    let nothing = xkb::MapPart::from(0u16);
    c.xkb_select_events(xkb::ID::USE_CORE_KBD.into(), none, kind, nothing, nothing, &Default::default())?.check()?;
    // Copying is for all.
    let own = c.generate_id()?;
    c.create_window(0, own, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &Default::default())?.check()?;
    let clipboard = c.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    c.set_selection_owner(own, clipboard, 0u32)?.check()?;
    if c.get_selection_owner(clipboard)?.reply()?.owner != own {
        return Err("nothing can be copied".into());
    }
    // Typing into the other window.
    let e = KeyPressEvent {
        response_type: KEY_PRESS_EVENT,
        detail: 38,
        sequence: 0,
        time: 0,
        root,
        event: other,
        child: 0,
        root_x: 0,
        root_y: 0,
        event_x: 0,
        event_y: 0,
        state: Default::default(),
        same_screen: true,
    };
    for mask in [EventMask::NO_EVENT, EventMask::KEY_PRESS] {
        c.send_event(true, other, mask, e)?.check()?;
    }
    c.set_input_focus(InputFocus::PARENT, other, 0u32)?;
    for (kind, detail) in [(KEY_PRESS_EVENT, 38), (KEY_RELEASE_EVENT, 38), (BUTTON_PRESS_EVENT, 1), (6, 0)] {
        c.xtest_fake_input(kind, detail, 0, root, 100, 100, 0)?.check()?;
    }
    // Its watching starts now, and so does the test.
    bus.ready()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        if c.query_keymap()?.reply()?.keys.iter().any(|k| *k != 0) {
            return Err("sees which keys are down".into());
        }
        let held = [u16::from(c.query_pointer(root)?.reply()?.mask)];
        let state = c.xkb_get_state(xkb::ID::USE_CORE_KBD.into())?.reply()?;
        if held != [0] || u16::from(state.mods) != 0 {
            return Err("sees modifiers or buttons".into());
        }
        while let Some(e) = c.poll_for_event()? {
            // Only this, about its own window and what it copied.
            if !matches!(
                e,
                Event::Error(_) | Event::MappingNotify(_) | Event::CreateNotify(_) | Event::SelectionRequest(_)
            ) {
                return Err(format!("got {e:?}").into());
            }
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    Ok(())
}

/// Numbers that look random but are the same each time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// Make some things that random requests can then be about. They have numbers
/// from the first one on.
fn prepare(c: &RustConnection) -> Res<u32> {
    let screen = &c.setup().roots[0];
    let root = screen.root;
    let new = || c.generate_id();
    let first = new()?;
    let pixmaps = [(24, first), (32, new()?), (8, new()?), (1, new()?)];
    for (depth, p) in pixmaps {
        c.create_pixmap(depth, p, root, 40, 30)?;
    }
    for (_, p) in pixmaps {
        c.create_gc(new()?, p, &CreateGCAux::new())?;
    }
    let windows = [(root, new()?, 0), (root, new()?, 1)];
    let inside = [new()?, new()?];
    let aux = CreateWindowAux::new().background_pixel(0x445566);
    for (parent, w, free) in windows.into_iter().chain(inside.map(|w| (windows[0].1, w, 0))) {
        let aux = aux.override_redirect(free);
        c.create_window(0, w, parent, 10, 10, 120, 80, 1, WindowClass::INPUT_OUTPUT, 0, &aux)?;
        c.map_window(w)?;
    }
    let formats = c.render_query_pict_formats()?.reply()?.formats;
    let format = |d: u8| formats.iter().find(|f| f.depth == d).map(|f| f.id).ok_or("no format");
    for (d, p) in pixmaps.into_iter().chain([(24, windows[0].1), (24, inside[0])]) {
        c.render_create_picture(new()?, p, format(d)?, &Default::default())?;
    }
    c.render_create_solid_fill(new()?, render::Color { red: 9999, green: 0, blue: 50000, alpha: 40000 })?;
    let glyphs = new()?;
    c.render_create_glyph_set(glyphs, format(8)?)?;
    let info = render::Glyphinfo { width: 8, height: 9, x: 1, y: 8, x_off: 9, y_off: 0 };
    c.render_add_glyphs(glyphs, &[1, 2, 3], &[info; 3], &[90; 3 * 72])?.check()?;
    c.xfixes_query_version(5, 0)?.reply()?;
    let r = Rectangle { x: 5, y: 5, width: 50, height: 20 };
    c.xfixes_create_region(new()?, &[r])?.check()?;
    let font = new()?;
    c.open_font(font, b"cursor")?;
    c.create_glyph_cursor(new()?, font, font, 60, 61, 0, 0, 0, !0, !0, !0)?;
    c.render_create_cursor(new()?, base_picture(first), 3, 3)?.check()?;
    c.dbe_allocate_back_buffer(windows[0].1, new()?, 0)?.check()?;
    c.dbe_allocate_back_buffer(inside[0], new()?, 0)?.check()?;
    c.shm_create_segment(new()?, 40 * 30 * 4, false)?.reply()?;
    Ok(first)
}

/// The second picture, which has alpha.
fn base_picture(first: u32) -> u32 {
    first + 13
}

fn nonsense(r: &mut Random, base: u32) -> Vec<u8> {
    // Drawing and RENDER have the most to go wrong.
    let (major, minor) = match r.below(10) {
        0..5 => (1 + r.below(119) as u8, r.next() as u8),
        5 => ([1, 8, 12, 53, 55, 56][r.below(6) as usize], r.next() as u8),
        6 => (128 + r.below(10) as u8, r.below(62) as u8),
        7 if r.below(8) == 0 => (139, r.below(7) as u8),
        7 if r.below(4) == 0 => (140 + r.below(4) as u8, r.below(22) as u8),
        7 if r.below(3) == 0 => (145 + r.below(6) as u8, r.below(11) as u8),
        7 => (138, r.below(37) as u8),
        _ => (131, r.below(37) as u8),
    };
    let words = match r.below(20) {
        0 => r.below(300),
        n => n,
    };
    let mut out = vec![major, minor];
    out.extend((words as u16 + 1).to_le_bytes());
    for _ in 0..words {
        let v = match r.below(12) {
            0 => r.next(),
            1 => 0x7fff_ffff,
            2 => 0x8000_8000,
            3 => 0x100,
            4 => 0x20 + r.below(24),
            5 => r.below(400) << 16 | r.below(400),
            6 => r.below(40) << 16,
            7 => r.below(33),
            _ => base + r.below(32),
        };
        out.extend(v.to_le_bytes());
    }
    out
}

/// A request with the right things in the right places, but odd numbers.
fn nearly(r: &mut Random, base: u32) -> Vec<u8> {
    // In the order `prepare` makes them.
    let depth = r.below(4);
    let (drawable, gc) = if depth == 0 && r.below(2) == 0 {
        (base + 8 + r.below(4), base + 4)
    } else {
        (base + depth, base + 4 + depth)
    };
    let window = base + 8 + r.below(4);
    let picture = |r: &mut Random| base + 12 + r.below(7);
    let (source, target) = (picture(r), base + 12 + r.below(6));
    let mask = if r.below(2) == 0 { 0 } else { picture(r) };
    let (glyphs, region) = (base + 19, base + 20);
    let odd = |r: &mut Random| match r.below(16) {
        0 => 0x7fff,
        1 => 0x8000,
        2 => r.below(65536),
        3 => 65536 - r.below(50),
        4 => 0,
        _ => r.below(90),
    };
    let pair = |r: &mut Random| odd(r) << 16 | odd(r);
    let fixed = |r: &mut Random| match r.below(12) {
        0 => r.next(),
        1 => 0x7fff_ffff,
        2 => 0x8000_0000,
        _ => (r.below(80) << 16 | r.below(65536)).wrapping_sub(20 << 16),
    };
    let op = r.below(14);
    let n = r.below(6);
    let pairs = |r: &mut Random, n: u32| (0..n).map(|_| pair(r)).collect::<Vec<_>>();
    let all = |r: &mut Random, n: u32| (0..n).map(|_| fixed(r)).collect::<Vec<_>>();
    let stops = |r: &mut Random, n: u32| {
        let at = (0..n).map(|i| i * 65536 / n);
        [vec![n], at.collect(), (0..n * 2).map(|_| r.next()).collect()].concat()
    };
    // A device, or all of them, or none that there is.
    let device = |r: &mut Random| [0, 1, 2, 3, 4, 5, 6, 0x100][r.below(8) as usize];
    let cursor = |r: &mut Random| [0, base + 22, base + 23][r.below(3) as usize];
    let (root, atom) = (0x100, 1 + r.below(200));
    // Things for SYNC, which no request above makes.
    let new = |r: &mut Random| base + 32 + r.below(6);
    let time = |r: &mut Random| [r.below(2).wrapping_neg(), [0, 5, 90, r.next()][r.below(4) as usize]];
    let (major, minor, body) = match r.below(54) {
        50 | 51 => {
            let (name, by_hand) = (new(r), r.below(3));
            match r.below(6) {
                0 => (145, 1 + r.below(2), vec![window, by_hand]),
                1 => (145, 3 + r.below(2), vec![window, by_hand]),
                2 => (145, 5, vec![region, window]),
                3 => (145, 6, vec![window, name]),
                // Drawing on what may be such a name.
                4 => (70, 0, [vec![name, gc], pairs(r, n * 2)].concat()),
                _ => (54, 0, vec![name]),
            }
        }
        52 => {
            let it = new(r);
            let part = [0, region][r.below(2) as usize];
            match r.below(6) {
                0..3 => (146, 1, vec![it, [drawable, window][r.below(2) as usize], r.below(5)]),
                3 => (146, 2, vec![it]),
                4 => (146, 3, vec![it, part, [0, region][r.below(2) as usize]]),
                _ => (146, 4, vec![drawable, region]),
            }
        }
        53 => match r.below(5) {
            0 => (148, 1 + r.below(5), vec![window, r.next(), pair(r)]),
            1 => (149, r.below(8), vec![r.below(5); r.below(3) as usize]),
            _ => {
                let what = (2 + r.below(6)) | (r.below(120) << 8);
                (147, 2, vec![what, r.below(20), root, 0, 0, pair(r), 0, r.below(3) << 24])
            }
        },
        0 => (2, 0, vec![window, 1 << 1, r.next() & 0xffffff]),
        1 => (12, 0, vec![window, 1 << r.below(5), odd(r)]),
        2 => (12, 0, vec![window, 1 << 6, r.below(5)]),
        3 => (7, 0, vec![base + 10, base + 8 + r.below(2) * 3, pair(r)]),
        4 => ([8, 10][r.below(2) as usize], 0, vec![window]),
        5 | 6 => {
            let bit = r.below(23);
            let value = match bit {
                0 => r.below(16),
                4 => [0, 1, 2, 5, 40, 3000][r.below(6) as usize],
                5 | 6 | 7 | 8 | 9 | 15 | 22 => r.below(4),
                10 => base + depth,
                11 | 19 => base + 3,
                14 => 0,
                _ => pair(r),
            };
            (56, 0, vec![gc, 1 << bit, value])
        }
        7 => (58, 0, vec![gc, odd(r) | 4 << 16, 0x0102_0301 * (1 + r.below(9))]),
        8 => (59, 0, [vec![gc, pair(r)], pairs(r, n * 2)].concat()),
        9 => (61, r.below(2), vec![window, pair(r), pair(r)]),
        10 | 11 => (62, 0, vec![drawable, base + depth, gc, pair(r), pair(r), pair(r)]),
        12 => (63, 0, vec![drawable, base + 3, gc, pair(r), pair(r), pair(r), 1]),
        13 => (64, r.below(2), [vec![drawable, gc], pairs(r, n)].concat()),
        14 | 15 => (65, r.below(2), [vec![drawable, gc], pairs(r, n)].concat()),
        16 => (66, 0, [vec![drawable, gc], pairs(r, n * 2)].concat()),
        17 => (67, 0, [vec![drawable, gc], pairs(r, n * 2)].concat()),
        18 => (68, 0, [vec![drawable, gc], pairs(r, n * 3)].concat()),
        19 => (69, 0, [vec![drawable, gc, r.below(3) | r.below(2) << 8], pairs(r, n)].concat()),
        20 => (70, 0, [vec![drawable, gc], pairs(r, n * 2)].concat()),
        21 => (71, 0, [vec![drawable, gc], pairs(r, n * 3)].concat()),
        22 => (
            72,
            r.below(3),
            vec![drawable, gc, 8 << 16 | r.below(33), pair(r), r.below(32) | (1 + r.below(32)) << 8, 7, 9, 11],
        ),
        23 => (73, 1 + r.below(2), vec![drawable, pair(r), pair(r), r.next()]),
        24 => (76, 8, vec![drawable, gc, pair(r), 0x4142_4344, 0x4546_4748]),
        25 => (74, 0, vec![drawable, gc, pair(r), 0x4142_0008, 0x4344_4546, 0x4748]),
        26..29 => (131, 8, vec![op, source, mask, target, pair(r), pair(r), pair(r), pair(r)]),
        29 => (131, 10, [vec![op, source, target, 0, pair(r)], all(r, n * 10)].concat()),
        30 => (131, 11 + r.below(3), [vec![op, source, target, 0, pair(r)], all(r, n * 6)].concat()),
        31 => {
            let (m, near) = (all(r, 6), if r.below(4) == 0 { all(r, 3) } else { vec![0, 0, 65536] });
            (131, 28, [vec![source], m, near].concat())
        }
        32 => (131, 5, vec![source, 1, r.below(4)]),
        33 => (131, 23, vec![op, source, target, 0, glyphs, pair(r), 3, pair(r), 0x030201]),
        34 => {
            let new = base + 24 + r.below(8);
            match r.below(3) {
                0 => (131, 34, [vec![new], all(r, 4), stops(r, 1 + n)].concat()),
                1 => (131, 35, [vec![new], all(r, 6), stops(r, 1 + n)].concat()),
                _ => (131, 7, vec![new]),
            }
        }
        35 => (2, 0, vec![window, 1 << 14, cursor(r)]),
        // Listening, grabbing and asking with XInput.
        36 | 37 => (135, 46, vec![window, 1, device(r) | 1 << 16, r.next()]),
        38 => match r.below(6) {
            0 => (135, 51, vec![window, 0, cursor(r), device(r) | 1 << 16, r.below(2) << 16, r.next()]),
            1 => (135, 52, vec![0, device(r)]),
            2 => (135, 40, vec![window, device(r)]),
            3 => (135, 48, vec![device(r)]),
            4 => (135, 54, vec![0, window, cursor(r), r.below(3), 1 << 16 | 1, r.below(3) << 8, r.next(), odd(r)]),
            _ => (135, 59, vec![device(r), atom, 0, r.next(), r.next()]),
        },
        39 | 40 => match r.below(8) {
            0 => (137, 0, vec![1]),
            1 => (137, 1, vec![device(r) | 4 << 16, 0, 0, r.next()]),
            2 => (137, 8, vec![device(r) | r.next() << 16, r.next(), r.next(), r.next(), r.next(), r.next()]),
            3 => (137, 17, vec![device(r), r.next()]),
            4 => (137, 21, vec![device(r), 1, r.next(), 0, 0, 0]),
            5 => (137, [4, 6, 10, 12, 19][r.below(5) as usize], vec![device(r)]),
            6 => (137, 13, vec![device(r), r.next()]),
            _ => (137, 24, vec![device(r), r.next(), 0]),
        },
        // Selections, and dragging, with itself and with others.
        41 => (22, 0, vec![window, atom, 0]),
        42 => (24, 0, vec![window, atom, 1 + r.below(200), 1 + r.below(200), 0]),
        44 | 45 => {
            let (a, b) = (new(r), new(r));
            let [hi, lo] = time(r);
            match r.below(12) {
                0 => (140, 2, vec![a, hi, lo]),
                1 => (140, 3 + r.below(2), vec![a, hi, lo]),
                2 => (140, 6, vec![a]),
                3 => (140, 8 + r.below(2), vec![a, 63, b, r.below(2), hi, lo, r.below(5), hi, lo, 1]),
                4 => (140, 11, vec![a]),
                5 => (140, 14, vec![window, a, r.below(2)]),
                6 => (140, 15 + r.below(3), vec![a]),
                7 => (140, 18, vec![a]),
                // Waiting for the time, but not for long.
                8 => (140, 7, vec![0x120, 1, 0, r.below(9), 2, hi, lo]),
                // The first is given at once.
                9 => (140, 19, vec![b, a]),
                _ => (140, 3, vec![a, hi, lo]),
            }
        }
        46..50 => {
            let (wait, idle) = ([0, 0, 0, new(r)][r.below(4) as usize], [0, new(r)][r.below(2) as usize]);
            let update = [0, region][r.below(2) as usize];
            let when = [0, r.below(5), 0, [0, 3, r.next()][r.below(3) as usize], 0, r.below(4), 0];
            match r.below(6) {
                0 => (142, 3, vec![new(r), window, r.below(16)]),
                1 => (142, 2, [vec![window, 1, 0], when[1..].to_vec()].concat()),
                2 => (141, [2, 3, 5, 6, 8][r.below(5) as usize], vec![drawable, window, 0x2018, 0]),
                _ => {
                    let what = vec![window, base, 1, 0, update, pair(r), 0, wait, idle, r.below(8)];
                    (142, 1, [what, when.to_vec(), vec![window; 2 * r.below(2) as usize]].concat())
                }
            }
        }
        43 => {
            // Messages, mostly to the window that stands for apps that don't use
            // X11. All tests have made the atoms for dragging by now.
            let to = [root + 2, window, root][r.below(3) as usize];
            let kind = 69 + r.below(130);
            let data = [window, r.next(), pair(r), r.next(), atom];
            (25, 0, [vec![to, 0, 33 | 32 << 8, to, kind], data.to_vec()].concat())
        }
        _ => match r.below(5) {
            0 => (132, 11, [vec![region], pairs(r, n * 2)].concat()),
            1 => (132, 17, vec![region, pair(r)]),
            2 => (132, 28, vec![region, region, pair(r), pair(r)]),
            3 => (132, 20, vec![gc, region, pair(r)]),
            _ => (133, 1, [vec![r.below(4) << 8 | r.below(3), window, pair(r)], pairs(r, n * 2)].concat()),
        },
    };
    let mut out = vec![major, minor as u8];
    out.extend((body.len() as u16 + 1).to_le_bytes());
    body.iter().for_each(|v| out.extend(v.to_le_bytes()));
    out
}

fn noise(seed: u64, rounds: u32) -> Res<(u32, u32)> {
    let mut r = Random(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
    let (c, _) = x11rb::connect(None)?;
    let base = prepare(&c)?;
    let (mut done, mut wrong) = (0, 0);
    for _ in 0..rounds {
        for _ in 0..200 {
            let out = if r.below(4) == 0 { nonsense(&mut r, base) } else { nearly(&mut r, base) };
            // Losing the things it has is boring, and ending other apps isn't
            // part of the test. That is allowed, as all tests are the same app.
            if [4, 5, 10, 54, 60, 113].contains(&out[0]) && r.below(20) > 0 || out[0] == 113 {
                continue;
            }
            c.send_request_without_reply(&[IoSlice::new(&out)], vec![])?;
            done += 1;
        }
        // Being thrown out is fine for some.
        if c.sync().is_err() {
            break;
        }
        while let Some(e) = c.poll_for_event()? {
            wrong += matches!(e, Event::Error(_)) as u32;
        }
    }
    Ok((done, wrong))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
    let result = match args.first() {
        Some(&"states") => late_state().and_then(|_| states()),
        Some(&"spy") => spy(number(1).unwrap_or(1)),
        Some(&"noise") => {
            let (first, count) = (number(1).unwrap_or(1), number(2).unwrap_or(1));
            let rounds = number(3).unwrap_or(10) as u32;
            (first..first + count).try_for_each(|seed| {
                let start = Instant::now();
                let (n, wrong) = noise(seed, rounds)?;
                println!("seed {seed}: {n} requests, {wrong} errors, {} ms", start.elapsed().as_millis());
                Ok(())
            })
        }
        _ => Err("usage: bw-rogue-x11 states, bw-rogue-x11 spy SECONDS or bw-rogue-x11 noise".into()),
    };
    if let Err(e) = result {
        println!("bw-rogue-x11: {e}");
        std::process::exit(1);
    }
}
