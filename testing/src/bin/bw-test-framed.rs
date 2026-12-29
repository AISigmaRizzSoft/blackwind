// SPDX-License-Identifier: MIT
//! A Wayland app that doesn't draw a title bar unless it has to. It shows one
//! color: another one if it has been told to draw a title bar itself.
//!
//! The left button opens a menu right where the pointer is. The right one
//! changes who should draw the title bar, and the middle one switches to the whole
//! screen and back.
use std::error::Error;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_pointer::{self, ButtonState, WlPointer},
    wl_registry,
    wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::{
    single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1,
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols::xdg::{
    decoration::zv1::client::{
        zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
    },
    shell::client::{
        xdg_popup::{self, XdgPopup},
        xdg_positioner::{Anchor, Gravity, XdgPositioner},
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};

type Queue = QueueHandle<App>;
const MENU: (i32, i32) = (60, 40);

struct Menu {
    surface: WlSurface,
    xdg: XdgSurface,
    popup: XdgPopup,
}

struct App {
    compositor: WlCompositor,
    shell: XdgWmBase,
    colors: WpSinglePixelBufferManagerV1,
    viewporter: WpViewporter,
    seat: WlSeat,
    surface: WlSurface,
    view: WpViewport,
    xdg: XdgSurface,
    toplevel: XdgToplevel,
    full: bool,
    decoration: ZxdgToplevelDecorationV1,
    menu: Option<Menu>,
    size: (i32, i32),
    /// Who draws the title bar, as we were told
    mode: Option<Mode>,
    pointer: (i32, i32),
    closed: bool,
}

impl App {
    fn fill(&self, surface: &WlSurface, view: &WpViewport, color: [u32; 3], (w, h): (i32, i32), q: &Queue) {
        let [r, g, b] = color.map(|c| c << 24);
        let buffer = self.colors.create_u32_rgba_buffer(r, g, b, u32::MAX, q, ());
        surface.attach(Some(&buffer), 0, 0);
        view.set_destination(w, h);
        surface.commit();
    }

    fn open_menu(&mut self, serial: u32, q: &Queue) {
        let place = self.shell.create_positioner(q, ());
        place.set_size(MENU.0, MENU.1);
        place.set_anchor_rect(self.pointer.0, self.pointer.1, 1, 1);
        place.set_anchor(Anchor::TopLeft);
        place.set_gravity(Gravity::BottomRight);
        let surface = self.compositor.create_surface(q, ());
        let xdg = self.shell.get_xdg_surface(&surface, q, ());
        let popup = xdg.get_popup(Some(&self.xdg), &place, q, ());
        popup.grab(&self.seat, serial);
        surface.commit();
        self.menu = Some(Menu { surface, xdg, popup });
    }

    fn close_menu(&mut self) {
        if let Some(m) = self.menu.take() {
            m.popup.destroy();
            m.xdg.destroy();
            m.surface.destroy();
        }
    }
}

macro_rules! hears {
    ($kind:ty, |$app:ident, $from:pat_param, $event:pat_param, $q:pat_param| $do:expr) => {
        impl Dispatch<$kind, ()> for App {
            fn event(
                $app: &mut Self,
                $from: &$kind,
                $event: <$kind as wayland_client::Proxy>::Event,
                _: &(),
                _: &Connection,
                $q: &Queue,
            ) {
                $do
            }
        }
    };
}
hears!(XdgSurface, |app, xdg, event, q| {
    let xdg_surface::Event::Configure { serial } = event else { return };
    xdg.ack_configure(serial);
    if *xdg == app.xdg {
        let color = match app.mode {
            Some(Mode::ServerSide) => [0x24, 0x40, 0x5c],
            Some(_) => [0x5c, 0x24, 0x40],
            None => [0xff, 0, 0],
        };
        app.fill(&app.surface, &app.view, color, app.size, q);
    } else if let Some(m) = &app.menu {
        let view = app.viewporter.get_viewport(&m.surface, q, ());
        app.fill(&m.surface, &view, [0xf4, 0xf2, 0xff], MENU, q);
    }
});
hears!(XdgToplevel, |app, _, event, _| match event {
    xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => app.size = (width, height),
    xdg_toplevel::Event::Close => app.closed = true,
    _ => {}
});
hears!(ZxdgToplevelDecorationV1, |app, _, event, _| {
    if let zxdg_toplevel_decoration_v1::Event::Configure { mode: WEnum::Value(mode) } = event {
        app.mode = Some(mode);
    }
});
hears!(XdgPopup, |app, _, event, _| {
    if let xdg_popup::Event::PopupDone = event {
        app.close_menu();
    }
});
hears!(XdgWmBase, |_app, shell, event, _| {
    if let xdg_wm_base::Event::Ping { serial } = event {
        shell.pong(serial);
    }
});
hears!(WlPointer, |app, _, event, q| match event {
    wl_pointer::Event::Enter { surface_x, surface_y, .. } | wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
        app.pointer = (surface_x as i32, surface_y as i32);
    }
    wl_pointer::Event::Button { serial, button, state: WEnum::Value(ButtonState::Pressed), .. } => {
        if app.menu.is_some() {
            app.close_menu();
        } else if button == 0x110 {
            app.open_menu(serial, q);
        } else if button == 0x112 {
            app.full = !app.full;
            if app.full {
                app.toplevel.set_fullscreen(None);
            } else {
                app.toplevel.unset_fullscreen();
            }
        } else {
            let ours = app.mode == Some(Mode::ServerSide);
            app.decoration.set_mode(if ours { Mode::ClientSide } else { Mode::ServerSide });
        }
    }
    _ => {}
});

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &Queue,
    ) {
    }
}

delegate_noop!(App: ignore WlBuffer);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: WlCompositor);
delegate_noop!(App: XdgPositioner);
delegate_noop!(App: WpSinglePixelBufferManagerV1);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: ZxdgDecorationManagerV1);

fn main() -> Result<(), Box<dyn Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = queue.handle();
    let compositor: WlCompositor = globals.bind(&q, 4..=5, ())?;
    let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
    let viewporter: WpViewporter = globals.bind(&q, 1..=1, ())?;
    let decorations: ZxdgDecorationManagerV1 = globals.bind(&q, 1..=2, ())?;
    let seat: WlSeat = globals.bind(&q, 5..=7, ())?;
    seat.get_pointer(&q, ());
    let surface = compositor.create_surface(&q, ());
    let xdg = shell.get_xdg_surface(&surface, &q, ());
    let toplevel = xdg.get_toplevel(&q, ());
    toplevel.set_title("Framed".into());
    toplevel.set_min_size(120, 60);
    let mut app = App {
        colors: globals.bind(&q, 1..=1, ())?,
        view: viewporter.get_viewport(&surface, &q, ()),
        decoration: decorations.get_toplevel_decoration(&toplevel, &q, ()),
        toplevel,
        full: false,
        compositor,
        shell,
        viewporter,
        seat,
        surface,
        xdg,
        menu: None,
        size: (240, 160),
        mode: None,
        pointer: (0, 0),
        closed: false,
    };
    app.surface.commit();
    while !app.closed {
        queue.blocking_dispatch(&mut app)?;
    }
    Ok(())
}
