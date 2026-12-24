// SPDX-License-Identifier: MIT
//! Does what graphics drivers do on Wayland: draws in memory of its own, and
//! hands that over. Checks the answers, then leaves a picture until it is closed.
//!
//! The memory is not a graphics card's, so that this works without one. With the
//! card's device as an argument, it is. With `direct` as the last one, the screen
//! is supposed to take that memory without a copy.
use bwos::gpu::{GraphicsMemory, Layout, RenderDevice};
use std::collections::BTreeSet;
use std::error::Error;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_registry,
    wl_surface::WlSurface,
};
use wayland_client::{
    delegate_noop, event_created_child, globals::*, Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self as params, Flags, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{self as feedback, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self as dmabuf, ZwpLinuxDmabufV1},
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::XdgWmBase,
};

type Res<T = ()> = Result<T, Box<dyn Error>>;
const W: usize = 240;
const H: usize = 160;
const FORMAT: u32 = u32::from_le_bytes(*b"XR24");

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

/// What it was told so far.
#[derive(Default)]
struct App {
    formats: Vec<(u32, u64)>,
    device: Option<u64>,
    chosen: Vec<(u32, u64)>,
    made: Vec<Option<WlBuffer>>,
    released: BTreeSet<u32>,
    frames: u32,
    closed: bool,
}

fn memory() -> Res<GraphicsMemory> {
    if let Some(card) = std::env::args().nth(1).filter(|a| a != "direct") {
        return Ok(RenderDevice::at(card.as_ref())?.allocate(W as u32, H as u32, false)?);
    }
    Ok(GraphicsMemory::plain(Layout { width: W, height: H, offset: 64, stride: 1024 })?)
}

fn paint(m: &GraphicsMemory, color: impl Fn(usize, usize) -> u32) -> Res {
    let rows: Vec<Vec<u32>> = (0..H).map(|y| (0..W).map(|x| color(x, y)).collect()).collect();
    Ok(m.write(0, rows.iter().map(|r| &r[..]).enumerate())?)
}

fn describe(
    d: &ZwpLinuxDmabufV1,
    q: &QueueHandle<App>,
    fd: OwnedFd,
    l: Layout,
    modifier: u32,
) -> ZwpLinuxBufferParamsV1 {
    let p = d.create_params(q, ());
    p.add(fd.as_fd(), 0, l.offset as u32, l.stride as u32, 0, modifier);
    p
}

fn until(queue: &mut EventQueue<App>, app: &mut App, done: impl Fn(&App) -> bool) -> Res {
    while !done(app) {
        queue.blocking_dispatch(app)?;
    }
    Ok(())
}

fn run() -> Res {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = queue.handle();
    let mut app = App::default();
    let compositor: WlCompositor = globals.bind(&q, 4..=5, ())?;
    let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;

    let older: ZwpLinuxDmabufV1 = globals.bind(&q, 3..=3, ())?;
    queue.roundtrip(&mut app)?;
    let wanted = [*b"AR24", *b"XR24"].map(|f| (u32::from_le_bytes(f), 0));
    check!(app.formats == wanted, "tells older apps the formats");
    older.destroy();
    let d: ZwpLinuxDmabufV1 = globals.bind(&q, 4..=4, ())?;
    d.get_default_feedback(&q, ());
    queue.roundtrip(&mut app)?;
    check!(app.chosen == wanted, "tells newer apps the formats");
    check!(app.device.is_some(), "names the graphics card");

    let memory = [memory()?, memory()?];
    let layout = memory[0].layout();
    let (w, h, none) = (W as i32, H as i32, Flags::empty());
    // Refused, but no reason to end the connection.
    describe(&d, &q, memory[0].handle()?, layout, 5).create(w, h, FORMAT, none);
    describe(&d, &q, memory[0].handle()?, layout, 0).create(w, h + 99, FORMAT, none);
    describe(&d, &q, memory[0].handle()?, layout, 0).create(w, h, FORMAT, Flags::YInvert);
    describe(&d, &q, std::fs::File::open("/dev/zero")?.into(), layout, 0).create(w, h, FORMAT, none);
    describe(&d, &q, memory[0].handle()?, layout, 0).create(w, h, FORMAT, none);
    queue.roundtrip(&mut app)?;
    let good: Vec<bool> = app.made.iter().map(|b| b.is_some()).collect();
    check!(good == [false, false, false, false, true], "takes only memory that it can read");
    let one = app.made.pop().flatten().ok_or("no buffer")?;
    let two = describe(&d, &q, memory[1].handle()?, layout, 0).create_immed(w, h, FORMAT, none, &q, ());

    let surface = compositor.create_surface(&q, ());
    let xdg = shell.get_xdg_surface(&surface, &q, ());
    let toplevel = xdg.get_toplevel(&q, ());
    toplevel.set_title("Drawing".into());
    surface.commit();
    queue.roundtrip(&mut app)?;
    if std::env::args().next_back().is_some_and(|a| a == "direct") {
        let id = |b: &WlBuffer| b.id().protocol_id();
        let mut n = 0;
        let mut show = |app: &mut App, queue: &mut EventQueue<App>, m, b: &WlBuffer, color| -> Res {
            paint(m, |x, _| color + x as u32)?;
            app.released.remove(&id(b));
            surface.frame(&q, ());
            surface.attach(Some(b), 0, 0);
            surface.commit();
            n += 1;
            until(queue, app, |a| a.frames == n)?;
            queue.roundtrip(app)?;
            Ok(())
        };
        // Copied until the screen is there.
        let mut tries = 0;
        loop {
            show(&mut app, &mut queue, &memory[0], &one, 0x3300)?;
            if !app.released.contains(&id(&one)) {
                break;
            }
            tries += 1;
            check!(tries < 100, "waits for the screen");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for i in 0..20 {
            let (m, b, before) = if i % 2 == 0 { (&memory[1], &two, &one) } else { (&memory[0], &one, &two) };
            show(&mut app, &mut queue, m, b, 0x3300 + i)?;
            until(&mut queue, &mut app, |a| a.released.contains(&id(before)))?;
            if app.released.contains(&id(b)) {
                return Err("gave back what it shows".into());
            }
        }
        println!("ok    shows memory without a copy, and gives back the one before");
        paint(&memory[1], |x, y| if (x / 20 + y / 20) % 2 == 0 { 0xcc6633 } else { 0xf0f0f0 })?;
        surface.attach(Some(&two), 0, 0);
        toplevel.set_title("Checked Wayland".into());
        surface.commit();
        two.destroy();
        return until(&mut queue, &mut app, |a| a.closed);
    }
    // In turns, each when it isn't in use any more, as drivers do it.
    paint(&memory[0], |_, _| 0xcc3300)?;
    let id = |b: &WlBuffer| b.id().protocol_id();
    for n in 0..20u32 {
        let (m, b) = if n % 2 == 0 { (&memory[0], &one) } else { (&memory[1], &two) };
        app.released.remove(&id(b));
        paint(m, |x, _| 0x3300 + n + x as u32)?;
        surface.frame(&q, ());
        surface.attach(Some(b), 0, 0);
        surface.commit();
        until(&mut queue, &mut app, |a| a.frames > n && a.released.contains(&id(b)))?;
    }
    println!("ok    shows pictures and gives them back");
    // Those that were replaced come back too.
    app.released.clear();
    for b in [&one, &two, &one] {
        surface.attach(Some(b), 0, 0);
        surface.commit();
    }
    until(&mut queue, &mut app, |a| a.released.len() == 2)?;
    println!("ok    gives back what was never shown");

    paint(&memory[1], |x, y| if (x / 20 + y / 20) % 2 == 0 { 0x3366cc } else { 0xf0f0f0 })?;
    surface.attach(Some(&two), 0, 0);
    toplevel.set_title("Checked".into());
    surface.commit();
    // It is still needed after the buffer has gone.
    two.destroy();
    until(&mut queue, &mut app, |a| a.closed)
}

fn main() {
    if let Err(e) = run() {
        println!("FAIL  {e}");
        std::process::exit(1);
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for App {
    fn event(app: &mut Self, _: &ZwpLinuxDmabufV1, e: dmabuf::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let dmabuf::Event::Modifier { format, modifier_hi, modifier_lo } = e {
            app.formats.push((format, (modifier_hi as u64) << 32 | modifier_lo as u64));
        }
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        e: feedback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            feedback::Event::FormatTable { fd, size } => {
                let mut all = vec![0; size as usize];
                std::fs::File::from(fd).read_exact_at(&mut all, 0).unwrap();
                let entry = |e: &[u8]| {
                    (u32::from_ne_bytes(e[..4].try_into().unwrap()), u64::from_ne_bytes(e[8..].try_into().unwrap()))
                };
                app.formats = all.chunks_exact(16).map(entry).collect();
            }
            feedback::Event::MainDevice { device } => app.device = device.try_into().ok().map(u64::from_ne_bytes),
            feedback::Event::TrancheFormats { indices } => {
                let index = |i: &[u8]| u16::from_ne_bytes([i[0], i[1]]) as usize;
                app.chosen = indices.chunks_exact(2).map(|i| app.formats[index(i)]).collect();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpLinuxBufferParamsV1,
        e: params::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        app.made.push(if let params::Event::Created { buffer } = e { Some(buffer) } else { None });
    }
    event_created_child!(App, ZwpLinuxBufferParamsV1, [params::EVT_CREATED_OPCODE => (WlBuffer, ())]);
}

impl Dispatch<WlBuffer, ()> for App {
    fn event(app: &mut Self, b: &WlBuffer, _: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        app.released.insert(b.id().protocol_id());
    }
}

impl Dispatch<WlCallback, ()> for App {
    fn event(app: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        app.frames += 1;
    }
}

impl Dispatch<XdgSurface, ()> for App {
    fn event(_: &mut Self, x: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
        }
    }
}

impl Dispatch<XdgToplevel, ()> for App {
    fn event(app: &mut Self, _: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        app.closed |= matches!(e, xdg_toplevel::Event::Close);
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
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

delegate_noop!(App: ignore WlCompositor);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore XdgWmBase);
