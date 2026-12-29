// SPDX-License-Identifier: MIT
//! Uses what Wayland apps can ask for beyond the basics, and checks the answers:
//! sizes, scales, monitors, when pictures were seen, and who may come to the
//! front. Then it leaves its two windows, of two apps, until one is closed.
use bwos::unix::{sealed_file, uptime};
use std::collections::BTreeMap;
use std::error::Error;
use std::os::fd::AsFd;
use std::time::Duration;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_output::{self, WlOutput},
    wl_registry,
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, EventQueue, QueueHandle};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    presentation_time::client::{
        wp_presentation::{self, WpPresentation},
        wp_presentation_feedback::{self, WpPresentationFeedback},
    },
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::{
    activation::v1::client::{
        xdg_activation_token_v1::{self, XdgActivationTokenV1},
        xdg_activation_v1::XdgActivationV1,
    },
    shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::XdgWmBase,
    },
    xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    },
};

type Res<T = ()> = Result<T, Box<dyn Error>>;

macro_rules! check {
    ($ok:expr, $($what:tt)*) => {
        if $ok { println!("ok    {}", format!($($what)*)) } else { return Err(format!($($what)*).into()) }
    };
}

/// What it was told so far.
#[derive(Default)]
struct Heard {
    scale: Option<u32>,
    clock: Option<u32>,
    /// What came of each picture: when it was seen, and whether on a monitor.
    seen: BTreeMap<u32, Option<(Duration, bool)>>,
    on_monitor: bool,
    monitor: Vec<String>,
    token: Option<String>,
    active: bool,
    closed: bool,
}

struct App {
    queue: EventQueue<Heard>,
    heard: Heard,
    globals: GlobalList,
    surface: WlSurface,
    toplevel: XdgToplevel,
    view: WpViewport,
    colors: WpSinglePixelBufferManagerV1,
    activation: XdgActivationV1,
}

impl App {
    /// A window of one color. It isn't there yet.
    fn new(title: &str) -> Res<App> {
        let connection = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Heard>(&connection)?;
        let q = queue.handle();
        let compositor: WlCompositor = globals.bind(&q, 4..=5, ())?;
        let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
        let viewporter: WpViewporter = globals.bind(&q, 1..=1, ())?;
        let surface = compositor.create_surface(&q, ());
        let toplevel = shell.get_xdg_surface(&surface, &q, ()).get_toplevel(&q, ());
        toplevel.set_title(title.into());
        let view = viewporter.get_viewport(&surface, &q, ());
        surface.commit();
        let (colors, activation) = (globals.bind(&q, 1..=1, ())?, globals.bind(&q, 1..=1, ())?);
        let mut app = App { queue, heard: Heard::default(), globals, surface, toplevel, view, colors, activation };
        app.sync()?;
        Ok(app)
    }

    fn sync(&mut self) -> Res {
        self.queue.roundtrip(&mut self.heard)?;
        Ok(())
    }

    fn until(&mut self, done: impl Fn(&Heard) -> bool) -> Res {
        while !done(&self.heard) {
            self.queue.blocking_dispatch(&mut self.heard)?;
        }
        Ok(())
    }

    fn fill(&self, [r, g, b]: [u32; 3], size: (i32, i32)) {
        let buffer = self.colors.create_u32_rgba_buffer(r << 24, g << 24, b << 24, u32::MAX, &self.queue.handle(), ());
        self.surface.attach(Some(&buffer), 0, 0);
        self.view.set_destination(size.0, size.1);
    }

    fn token(&mut self) -> Res<String> {
        let token = self.activation.get_activation_token(&self.queue.handle(), ());
        token.set_surface(&self.surface);
        token.commit();
        self.until(|h| h.token.is_some())?;
        token.destroy();
        Ok(self.heard.token.take().unwrap_or_default())
    }

    /// Whether it still has the keyboard, or not, after some time.
    fn stays(&mut self, active: bool) -> Res<bool> {
        std::thread::sleep(Duration::from_millis(200));
        self.sync()?;
        Ok(self.heard.active == active)
    }
}

fn run() -> Res {
    let mut one = App::new("Extras")?;
    let q = one.queue.handle();

    let scales: WpFractionalScaleManagerV1 = one.globals.bind(&q, 1..=1, ())?;
    scales.get_fractional_scale(&one.surface, &q, ());
    let output: WlOutput = one.globals.bind(&q, 4..=4, ())?;
    one.sync()?;
    check!(one.heard.scale == Some(120), "says the scale of a surface");
    one.heard.monitor.clear();
    let logical: ZxdgOutputManagerV1 = one.globals.bind(&q, 3..=3, ())?;
    logical.get_xdg_output(&output, &q, ());
    one.sync()?;
    check!(one.heard.monitor == ["at 0 0", "size 640 400", "name BW-1", "done"], "describes the monitor");

    let presentation: WpPresentation = one.globals.bind(&q, 1..=2, ())?;
    let before = uptime();
    one.fill([0x24, 0x40, 0x5c], (240, 160));
    presentation.feedback(&one.surface, &q, 1);
    one.surface.commit();
    one.until(|h| h.seen.contains_key(&1))?;
    check!(one.heard.clock == Some(1), "names the clock");
    let seen = one.heard.seen[&1];
    check!(seen.is_some_and(|(t, on)| before < t && t < uptime() && on), "says when a picture was seen, and where");
    for n in 2..4 {
        presentation.feedback(&one.surface, &q, n);
        one.surface.commit();
    }
    one.until(|h| h.seen.len() == 3)?;
    check!(one.heard.seen[&2].is_none() && one.heard.seen[&3].is_some(), "says which picture wasn't seen");

    // Squares, of which only those in the middle are shown.
    let compositor: WlCompositor = one.globals.bind(&q, 4..=5, ())?;
    let subcompositor: WlSubcompositor = one.globals.bind(&q, 1..=1, ())?;
    let viewporter: WpViewporter = one.globals.bind(&q, 1..=1, ())?;
    let shm: WlShm = one.globals.bind(&q, 1..=1, ())?;
    let color = |x: u32, y: u32| match (x, y) {
        (2..6, 2..6) if (x + y).is_multiple_of(2) => 0xffff_8c5c,
        (2..6, 2..6) => 0xfff4_f2ff,
        _ => 0xffff_0000u32,
    };
    let bytes: Vec<u8> = (0..64).flat_map(|i| color(i % 8, i / 8).to_le_bytes()).collect();
    let pool = shm.create_pool(sealed_file(&bytes)?.as_fd(), 256, &q, ());
    let squares = pool.create_buffer(0, 8, 8, 32, Format::Argb8888, &q, ());
    let mut views = vec![];
    for (x, size) in [(10, None), (30, Some((80, 80))), (120, Some((100, 30))), (120, Some((9, 9)))] {
        let part = compositor.create_surface(&q, ());
        let sub = subcompositor.get_subsurface(&part, &one.surface, &q, ());
        sub.set_position(x, if size == Some((9, 9)) { 60 } else { 10 });
        sub.set_desync();
        let view = viewporter.get_viewport(&part, &q, ());
        view.set_source(2.0, 2.0, 4.0, 4.0);
        part.attach(Some(&squares), 0, 0);
        part.commit();
        views.push((part, view, size));
    }
    one.surface.commit();
    one.sync()?;
    // Without another buffer, long after it was given back.
    for (part, view, size) in &views {
        if let Some((w, h)) = size {
            view.set_destination(*w, *h);
            part.commit();
        }
    }
    one.until(|h| h.active)?;

    let mut two = App::new("Other")?;
    two.fill([0x7c, 0x5c, 0xff], (120, 80));
    two.surface.commit();
    two.until(|h| h.active)?;
    one.until(|h| !h.active)?;
    let useless = one.token()?;
    one.activation.activate(useless, &one.surface);
    check!(one.stays(false)?, "nobody comes to the front on their own");
    let token = two.token()?;
    one.activation.activate(token.clone(), &one.surface);
    one.until(|h| h.active)?;
    two.until(|h| !h.active)?;
    two.activation.activate(token, &two.surface);
    check!(two.stays(false)? && one.stays(true)?, "one lets another come to the front, once");

    one.toplevel.set_title("Checked".into());
    one.surface.commit();
    // The other keeps to the rules too, but has nothing more to do.
    one.until(|h| h.closed)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("extras: {e}");
        std::process::exit(1);
    }
}

macro_rules! hears {
    ($kind:ty, $about:ty, |$heard:ident, $from:pat_param, $event:pat_param, $data:pat_param| $do:expr) => {
        impl Dispatch<$kind, $about> for Heard {
            fn event(
                $heard: &mut Self,
                $from: &$kind,
                $event: <$kind as wayland_client::Proxy>::Event,
                $data: &$about,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                $do
            }
        }
    };
}
hears!(XdgSurface, (), |_heard, xdg, event, _| {
    if let xdg_surface::Event::Configure { serial } = event {
        xdg.ack_configure(serial);
    }
});
hears!(XdgToplevel, (), |heard, _, event, _| match event {
    xdg_toplevel::Event::Configure { states, .. } => {
        heard.active = states.chunks(4).any(|s| s == (xdg_toplevel::State::Activated as u32).to_ne_bytes());
    }
    xdg_toplevel::Event::Close => heard.closed = true,
    _ => {}
});
hears!(WpFractionalScaleV1, (), |heard, _, event, _| {
    if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
        heard.scale = Some(scale);
    }
});
hears!(WpPresentation, (), |heard, _, event, _| {
    if let wp_presentation::Event::ClockId { clk_id } = event {
        heard.clock = Some(clk_id);
    }
});
hears!(WpPresentationFeedback, u32, |heard, _, event, n| match event {
    wp_presentation_feedback::Event::SyncOutput { .. } => heard.on_monitor = true,
    wp_presentation_feedback::Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, .. } => {
        let at = Duration::new((tv_sec_hi as u64) << 32 | tv_sec_lo as u64, tv_nsec);
        heard.seen.insert(*n, Some((at, std::mem::take(&mut heard.on_monitor))));
    }
    wp_presentation_feedback::Event::Discarded => drop(heard.seen.insert(*n, None)),
    _ => {}
});
hears!(WlOutput, (), |heard, _, event, _| {
    if let wl_output::Event::Done = event {
        heard.monitor.push("done".into());
    }
});
hears!(ZxdgOutputV1, (), |heard, _, event, _| heard.monitor.push(match event {
    zxdg_output_v1::Event::LogicalPosition { x, y } => format!("at {x} {y}"),
    zxdg_output_v1::Event::LogicalSize { width, height } => format!("size {width} {height}"),
    zxdg_output_v1::Event::Name { name } => format!("name {name}"),
    other => format!("{other:?}"),
}));
hears!(XdgActivationTokenV1, (), |heard, _, event, _| {
    if let xdg_activation_token_v1::Event::Done { token } = event {
        heard.token = Some(token);
    }
});
hears!(wl_registry::WlRegistry, GlobalListContents, |_heard, _, _, _| ());

delegate_noop!(Heard: ignore WlBuffer);
delegate_noop!(Heard: ignore WlSurface);
delegate_noop!(Heard: ignore WlShm);
delegate_noop!(Heard: ignore XdgWmBase);
delegate_noop!(Heard: WlCompositor);
delegate_noop!(Heard: WlShmPool);
delegate_noop!(Heard: WlSubcompositor);
delegate_noop!(Heard: WlSubsurface);
delegate_noop!(Heard: WpFractionalScaleManagerV1);
delegate_noop!(Heard: WpSinglePixelBufferManagerV1);
delegate_noop!(Heard: WpViewport);
delegate_noop!(Heard: WpViewporter);
delegate_noop!(Heard: XdgActivationV1);
delegate_noop!(Heard: ZxdgOutputManagerV1);
