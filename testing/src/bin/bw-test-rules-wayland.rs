// SPDX-License-Identifier: MIT
//! A Wayland app that looks at the finer rules: what its windows are told when things around them change, and that an
//! app that breaks a rule hears which one.
#[path = "../mouse.rs"]
mod mouse;

use mouse::Mouse;
use std::error::Error;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_output::WlOutput,
    wl_pointer::{self, WlPointer},
    wl_registry,
    wl_seat::WlSeat,
    wl_surface::{self, WlSurface},
};
use wayland_client::{
    delegate_noop, event_created_child, globals::*, Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::wp::{
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    zxdg_toplevel_decoration_v1::{self as decoration, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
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
#[derive(Default)]
struct Heard {
    /// The last configure, and whether to agree to them.
    serial: u32,
    stubborn: bool,
    /// Where the popup is, seen from its parent.
    popup: Option<(i32, i32)>,
    is_on: Vec<WlOutput>,
    /// The surface that has the pointer.
    under: Option<WlSurface>,
    /// What can be pasted, and whether what this app copied was refused or replaced.
    offered: Vec<String>,
    cancelled: bool,
}

struct App {
    connection: Connection,
    queue: EventQueue<Heard>,
    q: QueueHandle<Heard>,
    heard: Heard,
    compositor: WlCompositor,
    shell: XdgWmBase,
    decorations: ZxdgDecorationManagerV1,
    colors: WpSinglePixelBufferManagerV1,
    viewporter: WpViewporter,
    clipboard: WlDataDeviceManager,
    device: WlDataDevice,
}

impl App {
    fn new() -> Res<App> {
        let connection = Connection::connect_to_env()?;
        let (globals, queue) = registry_queue_init::<Heard>(&connection)?;
        let q = queue.handle();
        let seat: WlSeat = globals.bind(&q, 5..=7, ())?;
        seat.get_pointer(&q, ());
        let clipboard: WlDataDeviceManager = globals.bind(&q, 1..=3, ())?;
        let device = clipboard.get_data_device(&seat, &q, ());
        let _output: WlOutput = globals.bind(&q, 1..=4, ())?;
        Ok(App {
            compositor: globals.bind(&q, 4..=5, ())?,
            shell: globals.bind(&q, 3..=5, ())?,
            decorations: globals.bind(&q, 1..=1, ())?,
            colors: globals.bind(&q, 1..=1, ())?,
            viewporter: globals.bind(&q, 1..=1, ())?,
            clipboard,
            device,
            heard: Heard::default(),
            connection,
            queue,
            q,
        })
    }

    fn sync(&mut self) -> Res {
        self.queue.roundtrip(&mut self.heard)?;
        Ok(())
    }

    fn window(&self) -> (WlSurface, XdgSurface, XdgToplevel) {
        let surface = self.compositor.create_surface(&self.q, ());
        let xdg = self.shell.get_xdg_surface(&surface, &self.q, ());
        let toplevel = xdg.get_toplevel(&self.q, ());
        (surface, xdg, toplevel)
    }

    fn color(&self) -> WlBuffer {
        self.colors.create_u32_rgba_buffer(1 << 30, 1 << 30, 1 << 31, u32::MAX, &self.q, ())
    }

    fn sized(&self, surface: &WlSurface, size: (i32, i32)) {
        self.viewporter.get_viewport(surface, &self.q, ()).set_destination(size.0, size.1);
    }

    /// First without anything drawn, as is the rule.
    fn show(&mut self, surface: &WlSurface) -> Res {
        surface.commit();
        self.sync()?;
        surface.attach(Some(&self.color()), 0, 0);
        surface.commit();
        self.sync()
    }

    /// Until this is so, or for a second.
    fn until(&mut self, mouse: &mut Mouse, is_so: impl Fn(&Heard) -> bool) -> Res<bool> {
        for _ in 0..6 {
            self.sync()?;
            if is_so(&self.heard) {
                return Ok(true);
            }
            mouse.settle()?;
        }
        Ok(false)
    }
}

/// The first app, as the layer counts them.
fn moves() -> Res {
    let mouse = &mut Mouse::connect()?;
    mouse.settle()?;
    let app = &mut App::new()?;
    let (surface, xdg, _toplevel) = app.window();
    app.sized(&surface, (200, 100));
    app.show(&surface)?;
    check!(app.until(mouse, |h| h.is_on.len() == 1)?, "a window hears which monitor it is on");
    mouse.place(1, &surface, (100, 100))?;

    let place = app.shell.create_positioner(&app.q, ());
    place.set_size(100, 100);
    place.set_anchor_rect(150, 50, 10, 10);
    place.set_anchor(Anchor::TopLeft);
    place.set_gravity(Gravity::BottomRight);
    place.set_constraint_adjustment(ConstraintAdjustment::SlideX);
    place.set_reactive();
    let menu = app.compositor.create_surface(&app.q, ());
    let popup = app.shell.get_xdg_surface(&menu, &app.q, ()).get_popup(Some(&xdg), &place, &app.q, ());
    app.sized(&menu, (100, 100));
    app.show(&menu)?;
    check!(app.heard.popup == Some((150, 50)), "a popup is where it should be");
    mouse.settle()?;
    mouse.place(1, &surface, (440, 100))?;
    check!(app.until(mouse, |h| h.popup == Some((100, 50)))?, "a popup gets out of the way of the edge of the screen");

    mouse.go_to((560, 160))?;
    check!(app.until(mouse, |h| h.under.as_ref() == Some(&menu))?, "the pointer is on the popup");
    place.set_anchor_rect(0, 0, 10, 10);
    popup.reposition(&place, 7);
    check!(app.until(mouse, |h| h.popup == Some((0, 0)))?, "the popup goes where the app wants it");
    // Nothing new is drawn.
    check!(app.until(mouse, |h| h.under.as_ref() == Some(&surface))?, "the pointer isn't on it any more");

    popup.destroy();
    surface.attach(None, 0, 0);
    surface.commit();
    check!(app.until(mouse, |h| h.under.is_none())?, "the pointer leaves a window that is hidden");
    check!(app.heard.is_on.is_empty(), "which isn't on any monitor");
    app.show(&surface)?;
    check!(app.until(mouse, |h| h.is_on.len() == 1)?, "until it is back");

    // This has no window, so it is never in use.
    let mut unseen = App::new()?;
    let source = unseen.clipboard.create_data_source(&unseen.q, ());
    source.offer("text/secret".into());
    unseen.device.set_selection(Some(&source), 0);
    unseen.sync()?;
    let is_offered = |h: &Heard| h.offered.iter().any(|t| t == "text/secret");
    check!(app.until(mouse, is_offered)?, "an app can copy while another is in use");
    unseen.sync()?;
    check!(!unseen.heard.cancelled, "and it isn't refused");
    unseen.device.set_selection(None, 0);
    unseen.sync()?;
    check!(app.until(mouse, |h| h.offered.is_empty())?, "and it can clear that again");
    Ok(())
}

/// What a new app hears when it does something.
fn breaks(rule: &str, code: u32, of: &str, how: impl Fn(&mut App) -> Res) -> Res {
    let mut app = App::new()?;
    how(&mut app)?;
    let _ = app.sync();
    let error = app.connection.protocol_error().ok_or(format!("nothing happens: {rule}"))?;
    check!((error.code, error.object_interface.as_str()) == (code, of), "{rule}: {}", error.message);
    Ok(())
}

fn rules() -> Res {
    breaks("agrees to what it wasn't sent", xdg_surface::Error::InvalidSerial as u32, "xdg_surface", |app| {
        app.heard.stubborn = true;
        let (surface, xdg, _) = app.window();
        surface.commit();
        app.sync()?;
        xdg.ack_configure(app.heard.serial.wrapping_add(1));
        Ok(())
    })?;
    breaks("agrees twice", xdg_surface::Error::InvalidSerial as u32, "xdg_surface", |app| {
        let (surface, xdg, _) = app.window();
        surface.commit();
        app.sync()?;
        xdg.ack_configure(app.heard.serial);
        Ok(())
    })?;
    breaks("draws too early", xdg_surface::Error::UnconfiguredBuffer as u32, "xdg_surface", |app| {
        let (surface, ..) = app.window();
        surface.attach(Some(&app.color()), 0, 0);
        surface.commit();
        Ok(())
    })?;
    breaks("is its own parent", xdg_toplevel::Error::InvalidParent as u32, "xdg_toplevel", |app| {
        let ((a, _, one), (b, _, other)) = (app.window(), app.window());
        app.show(&a)?;
        app.show(&b)?;
        one.set_parent(Some(&other));
        app.sync()?;
        other.set_parent(Some(&one));
        Ok(())
    })?;
    breaks("drew before it was a window", xdg_wm_base::Error::InvalidSurfaceState as u32, "xdg_wm_base", |app| {
        let surface = app.compositor.create_surface(&app.q, ());
        surface.attach(Some(&app.color()), 0, 0);
        surface.commit();
        app.shell.get_xdg_surface(&surface, &app.q, ());
        Ok(())
    })?;
    let of = "zxdg_toplevel_decoration_v1";
    breaks("leaves its title bar behind", decoration::Error::Orphaned as u32, of, |app| {
        let (.., toplevel) = app.window();
        app.decorations.get_toplevel_decoration(&toplevel, &app.q, ());
        toplevel.destroy();
        Ok(())
    })
}

fn main() {
    if let Err(e) = moves().and_then(|_| rules()) {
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
                $event: <$kind as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                $do
            }
        }
    };
}
hears!(XdgSurface, |heard, xdg, event| {
    if let xdg_surface::Event::Configure { serial } = event {
        heard.serial = serial;
        if !heard.stubborn {
            xdg.ack_configure(serial);
        }
    }
});
hears!(XdgPopup, |heard, _, event| {
    if let xdg_popup::Event::Configure { x, y, .. } = event {
        heard.popup = Some((x, y));
    }
});
hears!(XdgWmBase, |_heard, base, event| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        base.pong(serial);
    }
});
hears!(WlPointer, |heard, _, event| match event {
    wl_pointer::Event::Enter { surface, .. } => heard.under = Some(surface),
    wl_pointer::Event::Leave { .. } => heard.under = None,
    _ => {}
});
hears!(WlDataSource, |heard, _, event| {
    if let wl_data_source::Event::Cancelled = event {
        heard.cancelled = true;
    }
});
hears!(WlDataOffer, |heard, _, event| {
    if let wl_data_offer::Event::Offer { mime_type } = event {
        heard.offered.push(mime_type);
    }
});
impl Dispatch<WlDataDevice, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The types of an offer come after it, and then that it can be pasted.
        match event {
            wl_data_device::Event::DataOffer { .. } | wl_data_device::Event::Selection { id: None } => {
                heard.offered.clear()
            }
            _ => {}
        }
    }
    event_created_child!(Heard, WlDataDevice, [0 => (WlDataOffer, ())]);
}
/// Of all windows together. Each is on one, as there is only one.
impl Dispatch<WlSurface, ()> for Heard {
    fn event(heard: &mut Self, _: &WlSurface, event: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_surface::Event::Enter { output } => heard.is_on.push(output),
            wl_surface::Event::Leave { output } => {
                if let Some(i) = heard.is_on.iter().position(|o| *o == output) {
                    heard.is_on.remove(i);
                }
            }
            _ => {}
        }
    }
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

macro_rules! ignore { ($($t:ty),*) => { $(delegate_noop!(Heard: ignore $t);)* } }
ignore!(
    WlBuffer,
    WlCompositor,
    WlDataDeviceManager,
    WlOutput,
    WlSeat,
    WpSinglePixelBufferManagerV1,
    WpViewport,
    WpViewporter
);
ignore!(XdgPositioner, XdgToplevel, ZxdgDecorationManagerV1, ZxdgToplevelDecorationV1);
