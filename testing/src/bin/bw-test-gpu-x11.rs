// SPDX-License-Identifier: MIT
//! Does what graphics drivers do on X11: draws in memory of its own, and hands
//! that over. Checks all answers, then leaves a picture until a key is pressed.
//!
//! The memory is not a graphics card's, so that this works without one. With the
//! card's device as an argument, it is. With `direct` as the last one, the screen
//! is supposed to take that memory without a copy.
use bwos::gpu::{GraphicsMemory, Layout, RenderDevice, SharedFence};
use std::error::Error;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::dri3::ConnectionExt as _;
use x11rb::protocol::present::{self, CompleteKind, CompleteMode, ConnectionExt as _, Notify};
use x11rb::protocol::sync::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::{xproto::*, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;
const W: usize = 240;
const H: usize = 160;
const OFFSET: usize = 64;
const STRIDE: usize = 1024;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

struct App {
    c: RustConnection,
    window: u32,
    eid: u32,
    layout: Layout,
}

/// Memory with room for a picture, as a driver would arrange it.
fn memory() -> Res<GraphicsMemory> {
    if let Some(card) = std::env::args().nth(1).filter(|a| a != "direct") {
        return Ok(RenderDevice::at(card.as_ref())?.allocate(W as u32, H as u32, false)?);
    }
    Ok(GraphicsMemory::plain(Layout { width: W, height: H, offset: OFFSET, stride: STRIDE })?)
}

fn paint(m: &GraphicsMemory, color: impl Fn(usize, usize) -> u32) -> Res {
    let rows: Vec<Vec<u32>> = (0..H).map(|y| (0..W).map(|x| color(x, y)).collect()).collect();
    Ok(m.write(0, rows.iter().map(|r| &r[..]).enumerate())?)
}

fn pixel(m: &GraphicsMemory, x: usize, y: usize) -> Res<u32> {
    let mut p = [0];
    m.read(x, [(y, &mut p[..])].into_iter())?;
    Ok(p[0])
}

impl App {
    /// The next event about pictures.
    fn next(&self) -> Res<Event> {
        let start = Instant::now();
        loop {
            match self.c.poll_for_event()? {
                Some(Event::Error(e)) => return Err(format!("{e:?}").into()),
                Some(
                    e @ (Event::PresentCompleteNotify(_)
                    | Event::PresentIdleNotify(_)
                    | Event::PresentConfigureNotify(_)
                    | Event::SyncAlarmNotify(_)
                    | Event::SyncCounterNotify(_)),
                ) => return Ok(e),
                Some(_) => {}
                None if start.elapsed() > Duration::from_secs(5) => return Err("no event came".into()),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    fn quiet(&self) -> Res<bool> {
        std::thread::sleep(Duration::from_millis(60));
        self.c.sync()?;
        while let Some(e) = self.c.poll_for_event()? {
            if matches!(e, Event::PresentCompleteNotify(_) | Event::PresentIdleNotify(_)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn completed(&self, serial: u32, mode: CompleteMode) -> Res<u64> {
        match self.next()? {
            Event::PresentCompleteNotify(e) if (e.serial, e.mode, e.event) == (serial, mode, self.eid) => Ok(e.msc),
            e => Err(format!("wanted {serial} to complete with {mode:?}, got {e:?}").into()),
        }
    }

    fn idle(&self, serial: u32, pixmap: u32) -> Res {
        match self.next()? {
            Event::PresentIdleNotify(e) if (e.serial, e.pixmap) == (serial, pixmap) => Ok(()),
            e => Err(format!("wanted {serial} to be idle, got {e:?}").into()),
        }
    }

    fn pixmap(&self, m: OwnedFd, (w, h): (usize, usize), stride: usize, depth: u8, modifier: u64) -> Res<Option<u32>> {
        let (id, w, h) = (self.c.generate_id()?, w as u16, h as u16);
        let (offset, stride) = (self.layout.offset as u32, stride as u32);
        let sent = self.c.dri3_pixmap_from_buffers(
            id,
            self.window,
            w,
            h,
            stride,
            offset,
            0,
            0,
            0,
            0,
            0,
            0,
            depth,
            32,
            modifier,
            vec![m],
        )?;
        match sent.check() {
            Ok(()) => Ok(Some(id)),
            Err(ReplyError::X11Error(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn present(&self, pixmap: u32, serial: u32, update: u32, wait: u32, idle: u32, target: u64, n: &[Notify]) -> Res {
        let (w, at, crtc) = (self.window, 0, 0);
        self.c.present_pixmap(w, pixmap, serial, 0, update, at, at, crtc, wait, idle, 0, target, 0, 0, n)?.check()?;
        Ok(())
    }

    fn seen(&self, drawable: u32, x: i16, y: i16) -> Res<u32> {
        let i = self.c.get_image(ImageFormat::Z_PIXMAP, drawable, x, y, 1, 1, !0)?.reply()?;
        Ok(u32::from_le_bytes(i.data[..4].try_into()?) & 0xffffff)
    }
}

/// The screen shows our memory itself, so we get it back later.
fn direct(a: &App) -> Res {
    let (c, window, stride) = (&a.c, a.window, a.layout.stride);
    let all = present::EventMask::COMPLETE_NOTIFY | present::EventMask::IDLE_NOTIFY;
    c.present_select_input(a.eid, window, all)?.check()?;
    let memory = [memory()?, memory()?, memory()?];
    let mut p = vec![];
    for (i, m) in memory.iter().enumerate() {
        paint(m, |x, _| 0x330000 + (i as u32) * 0x4000 + x as u32)?;
        p.push(a.pixmap(m.handle()?, (W, H), stride, 24, 0)?.ok_or("refused good memory")?);
    }
    let gc = c.generate_id()?;
    c.create_gc(gc, window, &CreateGCAux::new().foreground(0xffcc00))?;
    let bar = |y| c.poly_fill_rectangle(window, gc, &[Rectangle { x: 0, y, width: 50, height: 10 }]);

    // Once it is shown, which may take until the screen is there.
    let mut serial = 0;
    loop {
        serial += 1;
        a.present(p[0], serial, 0, 0, 0, 0, &[])?;
        match a.next()? {
            Event::PresentCompleteNotify(e) if e.mode == CompleteMode::FLIP => break,
            Event::PresentCompleteNotify(_) => a.idle(serial, p[0])?,
            e => return Err(format!("{e:?}").into()),
        }
        check!(serial < 100, "waits for the screen");
        std::thread::sleep(Duration::from_millis(50));
    }
    check!(a.quiet()?, "keeps what it shows");
    for i in 1..30 {
        a.present(p[i % 3], serial + i as u32, 0, 0, 0, 0, &[])?;
        a.completed(serial + i as u32, CompleteMode::FLIP)?;
        a.idle(serial + i as u32 - 1, p[(i - 1) % 3])?;
    }
    serial += 29;
    check!(a.quiet()?, "gives back the one before");

    // Reading and drawing go on from what it shows.
    check!(a.seen(window, 100, 50)? == 0x338064, "reads the window");
    check!(a.quiet()?, "still shows the same memory");
    a.present(p[1], serial + 1, 0, 0, 0, 0, &[])?;
    a.completed(serial + 1, CompleteMode::FLIP)?;
    a.idle(serial, p[2])?;
    bar(20)?.check()?;
    a.idle(serial + 1, p[1])?;
    check!(a.seen(window, 9, 25)? == 0xffcc00 && a.seen(window, 9, 35)? == 0x334009, "draws over it");

    // Not everything can go there as it is.
    let region = c.generate_id()?;
    c.xfixes_create_region(region, &[Rectangle { x: 100, y: 100, width: 50, height: 40 }])?;
    a.present(p[0], serial + 2, region, 0, 0, 0, &[])?;
    a.completed(serial + 2, CompleteMode::COPY)?;
    a.idle(serial + 2, p[0])?;
    check!(a.seen(window, 100, 100)? == 0x330064 && a.seen(window, 99, 100)? == 0x334063, "copies parts");
    a.present(p[2], serial + 3, 0, 0, 0, 0, &[])?;
    a.completed(serial + 3, CompleteMode::FLIP)?;
    let child = c.generate_id()?;
    let aux = CreateWindowAux::new().background_pixel(0x00aa55);
    c.create_window(0, child, window, 20, 20, 60, 40, 0, WindowClass::INPUT_OUTPUT, 0, &aux)?;
    c.map_window(child)?.check()?;
    a.idle(serial + 3, p[2])?;
    a.present(p[0], serial + 4, 0, 0, 0, 0, &[])?;
    a.completed(serial + 4, CompleteMode::COPY)?;
    a.idle(serial + 4, p[0])?;
    check!(a.seen(window, 19, 30)? == 0x330013 && a.seen(child, 5, 5)? == 0x00aa55, "leaves windows inside alone");
    c.destroy_window(child)?.check()?;

    // The last word is a picture straight from memory.
    paint(&memory[1], |x, y| if (x / 20 + y / 20) % 2 == 0 { 0x3366cc } else { 0xf0f0f0 })?;
    a.present(p[1], serial + 5, 0, 0, 0, 0, &[])?;
    a.completed(serial + 5, CompleteMode::FLIP)?;
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Checked X11")?.check()?;
    while !matches!(c.wait_for_event()?, Event::KeyPress(_)) {}
    Ok(())
}

fn run() -> Res {
    let (c, n) = x11rb::connect(None)?;
    let (root, visual) = (c.setup().roots[n].root, c.setup().roots[n].root_visual);
    for name in ["DRI3", "Present", "SYNC"] {
        check!(c.extension_information(name)?.is_some(), "has {name}");
    }
    let v = c.dri3_query_version(1, 4)?.reply()?;
    check!((v.major_version, v.minor_version) == (1, 2), "DRI3 1.2");
    let v = c.present_query_version(1, 4)?.reply()?;
    check!((v.major_version, v.minor_version) == (1, 2), "Present 1.2");
    c.sync_initialize(3, 1)?.reply()?;
    c.xfixes_query_version(5, 0)?.reply()?;

    let (window, eid) = (c.generate_id()?, c.generate_id()?);
    let aux = CreateWindowAux::new().background_pixel(0x102030).event_mask(EventMask::KEY_PRESS | EventMask::EXPOSURE);
    let (w, h) = (W as u16, H as u16);
    c.create_window(24, window, root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, visual, &aux)?;
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Graphics")?;
    c.map_window(window)?;
    c.flush()?;
    while !matches!(c.wait_for_event()?, Event::Expose(_)) {}
    let m = memory()?;
    let layout = m.layout();
    let a = App { c, window, eid, layout };
    let c = &a.c;

    if std::env::args().next_back().is_some_and(|a| a == "direct") {
        return direct(&a);
    }
    let device: OwnedFd = c.dri3_open(root, 0)?.reply()?.device_fd;
    check!(std::fs::File::from(device).metadata().is_ok(), "gave us its device");
    let kinds = c.dri3_get_supported_modifiers(window, 24, 32)?.reply()?;
    check!((&kinds.window_modifiers[..], &kinds.screen_modifiers[..]) == (&[0], &[0]), "wants plain memory");

    // Memory that isn't what it should be.
    check!(a.pixmap(m.handle()?, (W, H), 100, 24, 0)?.is_none(), "refuses lines that overlap");
    check!(a.pixmap(m.handle()?, (W, H + 99), layout.stride, 24, 0)?.is_none(), "refuses less memory than needed");
    check!(a.pixmap(m.handle()?, (W, H), 1 << 31, 24, 0)?.is_none(), "refuses enormous lines");
    check!(a.pixmap(m.handle()?, (W, H), layout.stride, 24, 5)?.is_none(), "refuses unknown arrangements");
    check!(a.pixmap(m.handle()?, (W, H), layout.stride, 8, 0)?.is_none(), "refuses unknown depths");
    let zero = std::fs::File::open("/dev/zero")?;
    check!(a.pixmap(zero.into(), (W, H), layout.stride, 24, 0)?.is_none(), "refuses other files");

    // With other bits where a window has none, as drivers leave them.
    paint(&m, |x, y| 0xab00_0000 | (x as u32) << 16 | (y as u32) << 8)?;
    let one = a.pixmap(m.handle()?, (W, H), layout.stride, 24, 0)?.ok_or("refused good memory")?;
    check!(a.seen(one, 100, 50)? == 0x643200, "reads the picture");
    let gc = c.generate_id()?;
    c.create_gc(gc, one, &CreateGCAux::new().foreground(0xffcc00))?;
    c.poly_fill_rectangle(one, gc, &[Rectangle { x: 20, y: 20, width: 60, height: 30 }])?.check()?;
    check!(pixel(&m, 20, 20)? == 0xffcc00 && pixel(&m, 19, 20)? & 0xffffff == 0x131400, "draws in our memory");
    let back = c.dri3_buffers_from_pixmap(one)?.reply()?;
    check!(
        (&back.strides[..], &back.offsets[..]) == (&[layout.stride as u32], &[layout.offset as u32]),
        "says how it is arranged"
    );
    let (ours, theirs) = (std::fs::File::from(m.handle()?), back.buffers.into_iter().next().ok_or("no memory")?);
    let same = ours.metadata()?.ino() == std::fs::File::from(theirs).metadata()?.ino();
    check!(same, "gives the same memory back");

    // One picture, with signals.
    let all =
        present::EventMask::CONFIGURE_NOTIFY | present::EventMask::COMPLETE_NOTIFY | present::EventMask::IDLE_NOTIFY;
    c.present_select_input(eid, window, all)?.check()?;
    let (wait, idle) = (SharedFence::create(false)?, SharedFence::create(false)?);
    let (wait_id, idle_id) = (c.generate_id()?, c.generate_id()?);
    c.dri3_fence_from_fd(window, wait_id, false, wait.handle()?)?.check()?;
    c.dri3_fence_from_fd(window, idle_id, false, idle.handle()?)?.check()?;
    a.present(one, 1, 0, wait_id, idle_id, 0, &[Notify { window, serial: 77 }])?;
    check!(a.quiet()? && !idle.is_given() && a.seen(window, 30, 30)? == 0x102030, "waits for our signal");
    wait.give();
    let first = a.completed(1, CompleteMode::COPY)?;
    a.completed(77, CompleteMode::COPY)?;
    a.idle(1, one)?;
    check!(idle.is_given() && a.seen(window, 30, 30)? == 0xffcc00, "shows it and gives ours");
    check!(c.sync_query_fence(idle_id)?.reply()?.triggered, "knows that itself");
    c.sync_reset_fence(idle_id)?.check()?;
    check!(!idle.is_given(), "takes a signal back");

    // At the right moment, in order, and not two at once.
    a.present(one, 2, 0, 0, 0, first + 30, &[])?;
    a.present(one, 3, 0, 0, 0, first + 30, &[])?;
    a.completed(2, CompleteMode::SKIP)?;
    a.idle(2, one)?;
    let second = a.completed(3, CompleteMode::COPY)?;
    a.idle(3, one)?;
    check!((first + 30..first + 60).contains(&second), "shows pictures when they are due");
    c.present_notify_msc(window, 4, 0, 10, 3)?.check()?;
    match a.next()? {
        Event::PresentCompleteNotify(e) => {
            check!(e.kind == CompleteKind::NOTIFY_MSC && e.serial == 4 && e.msc % 10 >= 3, "tells the time");
            // Chromium starts the clock of its animations from this.
            let begins = |e: &present::CompleteNotifyEvent| e.ust == (e.msc * 1_000_000).div_ceil(60);
            check!(begins(&e), "says when a picture of the screen began");
            for serial in 10..15 {
                std::thread::sleep(Duration::from_millis(7));
                c.present_notify_msc(window, serial, 0, 0, 0)?.check()?;
                match a.next()? {
                    Event::PresentCompleteNotify(e) if e.serial == serial && begins(&e) => {}
                    e => return Err(format!("not when it began: {e:?}").into()),
                }
            }
        }
        e => return Err(format!("{e:?}").into()),
    }

    let two = a.pixmap(m.handle()?, (W, H), layout.stride, 24, 0)?.ok_or("refused good memory")?;
    // Only a part.
    paint(&m, |_, _| 0x00ff00)?;
    let region = c.generate_id()?;
    c.xfixes_create_region(region, &[Rectangle { x: 100, y: 100, width: 50, height: 40 }])?;
    a.present(one, 5, region, 0, 0, 0, &[])?;
    a.completed(5, CompleteMode::COPY)?;
    a.idle(5, one)?;
    check!(a.seen(window, 100, 100)? == 0xff00 && a.seen(window, 99, 100)? == 0x636400, "shows only a part");
    let deep = a.pixmap(m.handle()?, (W, H), layout.stride, 32, 0)?.ok_or("refused depth 32")?;
    check!(a.present(deep, 6, 0, 0, 0, 0, &[]).is_err(), "refuses another depth");

    // The memory is still ours if the pixmap goes before the picture is due.
    let short = a.pixmap(m.handle()?, (30, 30), layout.stride, 24, 0)?.ok_or("refused small picture")?;
    a.present(short, 7, 0, 0, 0, second + 60, &[])?;
    c.free_pixmap(short)?.check()?;
    a.completed(7, CompleteMode::COPY)?;
    a.idle(7, short)?;
    check!(a.seen(window, 29, 29)? == 0xff00 && a.seen(window, 30, 29)? == 0xffcc00, "keeps what it needs");

    // Far more than the screen could show, with two pixmaps in turns.
    let start = Instant::now();
    let (mut copied, mut skipped) = (0, 0);
    for serial in 1000..1500 {
        let (w, p) = (window, if serial % 2 == 0 { one } else { two });
        c.present_pixmap(w, p, serial, 0, 0, 0, 0, 0, 0, 0, present::Option::ASYNC.into(), 0, 0, 0, &[])?;
    }
    c.flush()?;
    while copied + skipped < 500 {
        match a.next()? {
            Event::PresentCompleteNotify(e) if e.mode == CompleteMode::SKIP => skipped += 1,
            Event::PresentCompleteNotify(_) => copied += 1,
            _ => {}
        }
    }
    a.idle(1499, two)?;
    let most = start.elapsed().as_millis() / 16 + 2;
    check!(copied >= 1 && copied <= most, "copies {copied} of 500 pictures without a limit");

    // Counters and alarms.
    let (counter, alarm) = (c.generate_id()?, c.generate_id()?);
    let number = |lo: u32| sync::Int64 { hi: 0, lo };
    c.sync_create_counter(counter, number(1))?.check()?;
    let aux = sync::CreateAlarmAux::new().counter(counter).value(number(10)).delta(number(10));
    c.sync_create_alarm(alarm, &aux)?.check()?;
    c.sync_set_counter(counter, number(25))?.check()?;
    match a.next()? {
        Event::SyncAlarmNotify(e) => {
            check!(e.counter_value.lo == 25 && e.alarm_value.lo == 10, "gives alarms")
        }
        e => return Err(format!("{e:?}").into()),
    }
    let next = c.sync_query_alarm(alarm)?.reply()?.trigger.wait_value.lo;
    check!(next == 30, "sets them again");
    let time = c.sync_list_system_counters()?.reply()?.counters;
    let time = time.iter().find(|t| t.name == b"SERVERTIME").ok_or("no time")?.counter;
    let start = Instant::now();
    let trigger = sync::Trigger {
        counter: time,
        wait_type: sync::VALUETYPE::RELATIVE,
        wait_value: number(100),
        test_type: sync::TESTTYPE::POSITIVE_COMPARISON,
    };
    c.sync_await_(&[sync::Waitcondition { trigger, event_threshold: number(0) }])?;
    c.sync()?;
    check!(start.elapsed() >= Duration::from_millis(95), "lets an app wait for a time");
    check!(matches!(a.next()?, Event::SyncCounterNotify(_)), "and says that it did");
    c.sync_reset_fence(wait_id)?.check()?;
    c.sync_await_fence(&[wait_id, wait_id])?;
    let answer = c.get_input_focus()?;
    c.flush()?;
    std::thread::sleep(Duration::from_millis(50));
    let start = Instant::now();
    wait.give();
    answer.reply()?;
    check!(start.elapsed() < Duration::from_millis(500), "and for a signal");

    // Far more than fits, sent by another connection that waits meanwhile.
    let flood = std::thread::spawn(|| -> Result<(), String> {
        let (c, _) = x11rb::connect(None).map_err(|e| e.to_string())?;
        let run = || -> Res {
            let (pixmap, gc) = (c.generate_id()?, c.generate_id()?);
            let root = c.setup().roots[0].root;
            c.create_pixmap(24, pixmap, root, 200, 200)?;
            c.create_gc(gc, pixmap, &Default::default())?;
            let time = sync::Trigger {
                counter: 0x120,
                wait_type: sync::VALUETYPE::RELATIVE,
                wait_value: sync::Int64 { hi: 0, lo: 300 },
                test_type: sync::TESTTYPE::POSITIVE_COMPARISON,
            };
            c.sync_await_(&[sync::Waitcondition { trigger: time, event_threshold: sync::Int64 { hi: 0, lo: 0 } }])?;
            for _ in 0..200 {
                c.put_image(ImageFormat::Z_PIXMAP, pixmap, gc, 200, 200, 0, 0, 0, 24, &[1; 160_000])?;
            }
            Ok(c.sync()?)
        };
        run().map_err(|e| e.to_string())
    });
    check!(flood.join().map_err(|_| "flood panicked")? == Ok(()), "goes on after a lot was sent while waiting");

    // What drivers watch the window for.
    c.configure_window(window, &ConfigureWindowAux::new().width(300))?.check()?;
    match a.next()? {
        Event::PresentConfigureNotify(e) => {
            check!((e.width, e.height, e.pixmap_flags) == (300, h, 0), "tells drivers the size")
        }
        e => return Err(format!("{e:?}").into()),
    }
    let (inner, inner_eid) = (c.generate_id()?, c.generate_id()?);
    c.create_window(0, inner, window, 0, 0, 9, 9, 0, WindowClass::INPUT_OUTPUT, 0, &Default::default())?;
    c.present_select_input(inner_eid, inner, all)?.check()?;
    c.destroy_window(inner)?.check()?;
    match a.next()? {
        Event::PresentConfigureNotify(e) => {
            check!((e.event, e.pixmap_flags) == (inner_eid, 1), "tells them when it is gone")
        }
        e => return Err(format!("{e:?}").into()),
    }

    paint(&m, |x, y| if (x / 20 + y / 20) % 2 == 0 { 0x3366cc } else { 0xf0f0f0 })?;
    a.present(one, 8, 0, 0, 0, 0, &[])?;
    a.completed(8, CompleteMode::COPY)?;
    // Now the test can go on.
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"Checked")?.check()?;
    while !matches!(c.wait_for_event()?, Event::KeyPress(_)) {}
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}
