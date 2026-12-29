// SPDX-License-Identifier: MIT
//! A Wayland app that shows a film for some seconds, during which the screen shouldn't lock. The film has a surface of
//! its own inside of the window, as in browsers.
//!
//!     bw-test-film-wayland SECONDS
use std::error::Error;
use std::time::Duration;
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_registry, wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::XdgToplevel,
    xdg_wm_base::{self, XdgWmBase},
};

struct App;

fn main() -> Result<(), Box<dyn Error>> {
    let seconds: u64 = std::env::args().nth(1).ok_or("for how long?")?.parse()?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = &queue.handle();
    let compositor: WlCompositor = globals.bind(q, 4..=5, ())?;
    let shell: XdgWmBase = globals.bind(q, 1..=1, ())?;
    let colors: WpSinglePixelBufferManagerV1 = globals.bind(q, 1..=1, ())?;
    let views: WpViewporter = globals.bind(q, 1..=1, ())?;
    let awake: ZwpIdleInhibitManagerV1 = globals.bind(q, 1..=1, ())?;
    let subs: WlSubcompositor = globals.bind(q, 1..=1, ())?;
    let paint = |s: &WlSurface, green: u32, w, h| {
        s.attach(Some(&colors.create_u32_rgba_buffer(0, green, 1 << 30, u32::MAX, q, ())), 0, 0);
        views.get_viewport(s, q, ()).set_destination(w, h);
        s.commit();
    };

    let window = compositor.create_surface(q, ());
    let toplevel = shell.get_xdg_surface(&window, q, ()).get_toplevel(q, ());
    toplevel.set_title("Film".into());
    window.commit();
    // Before anything is shown.
    let whole = awake.create_inhibitor(&window, q, ());
    queue.roundtrip(&mut App)?;
    let film = compositor.create_surface(q, ());
    let sub = subs.get_subsurface(&film, &window, q, ());
    let _inside = awake.create_inhibitor(&film, q, ());
    paint(&film, 1 << 31, 100, 50);
    paint(&window, 0, 120, 80);
    queue.roundtrip(&mut App)?;
    std::thread::sleep(Duration::from_secs(1));
    // The other one is enough.
    whole.destroy();
    queue.roundtrip(&mut App)?;
    std::thread::sleep(Duration::from_secs(seconds - 1));
    // Its inhibitor is still there, for nothing.
    sub.destroy();
    film.destroy();
    loop {
        queue.blocking_dispatch(&mut App)?;
    }
}

impl Dispatch<XdgSurface, ()> for App {
    fn event(
        _: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
        }
    }
}

impl Dispatch<XdgWmBase, ()> for App {
    fn event(_: &mut Self, shell: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            shell.pong(serial);
        }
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

delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlSubcompositor);
delegate_noop!(App: WlSubsurface);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore WlBuffer);
delegate_noop!(App: ignore XdgToplevel);
delegate_noop!(App: WpSinglePixelBufferManagerV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: ZwpIdleInhibitManagerV1);
delegate_noop!(App: ZwpIdleInhibitorV1);
