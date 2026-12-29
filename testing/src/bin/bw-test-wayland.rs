// SPDX-License-Identifier: MIT
//! A Wayland app that uses most of what real ones do, with a picture that is
//! the same everywhere.
//!
//!     bw-test-wayland [TITLE]
//!
//! It has a see-through shadow, a title bar to drag, a corner to resize by, and
//! a button on a surface of its own. The button opens a menu with two items;
//! each adds a square in its color, and so does the key A.
//!
//! With `ICON` set it has one of its own, which changes with each square.
#[path = "../icon.rs"]
mod icon;

use bwos::unix::sealed_file;
use std::os::fd::AsFd;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_keyboard::{self, KeyState, WlKeyboard},
    wl_pointer::{self, ButtonState, WlPointer},
    wl_registry,
    wl_seat::WlSeat,
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, ResizeEdge, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1,
};

const SHADOW: i32 = 12;
const TITLE_BAR: i32 = 24;
const BUTTON: (i32, i32) = (100, 30);
const BUTTON_AT: (i32, i32) = (20, 60);
const ITEM: (i32, i32) = (90, 24);
const COLORS: [u32; 3] = [0xffff8c5c, 0xff5cffb0, 0xffffffff];

type Queue = QueueHandle<App>;

struct Menu {
    surface: WlSurface,
    xdg: XdgSurface,
    popup: XdgPopup,
}

struct App {
    compositor: WlCompositor,
    shm: WlShm,
    shell: XdgWmBase,
    seat: WlSeat,
    surface: WlSurface,
    xdg: XdgSurface,
    toplevel: XdgToplevel,
    button: WlSurface,
    menu: Option<Menu>,
    /// Without the shadow.
    size: (i32, i32),
    active: bool,
    squares: Vec<u32>,
    pointer: Option<(WlSurface, i32, i32)>,
    done: bool,
    icons: Option<XdgToplevelIconManagerV1>,
}

struct Picture {
    w: i32,
    h: i32,
    pixels: Vec<u32>,
}

impl Picture {
    fn new(w: i32, h: i32) -> Picture {
        Picture { w, h, pixels: vec![0; (w * h) as usize] }
    }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        for y in y.max(0)..(y + h).min(self.h) {
            self.pixels[(y * self.w + x) as usize..][..w.min(self.w - x).max(0) as usize].fill(color);
        }
    }
}

impl App {
    fn set_icon(&self, q: &Queue) {
        let Some(icons) = &self.icons else { return };
        let icon = icons.create_icon(q, ());
        for side in [16, 80, 256] {
            let premultiply = |p: u32| match p >> 24 {
                0xff => p,
                a => (0..4).map(|i| ((p >> (8 * i) & 0xff) * if i == 3 { 255 } else { a } / 255) << (8 * i)).sum(),
            };
            let pixels = icon::icon(side, self.squares.len() as u32).into_iter().map(premultiply).collect();
            let buffer = self.buffer(Picture { w: side as i32, h: side as i32, pixels }, q);
            icon.add_buffer(&buffer, 1);
        }
        icons.set_icon(&self.toplevel, Some(&icon));
        icon.destroy();
    }

    fn buffer(&self, p: Picture, q: &Queue) -> WlBuffer {
        let bytes: Vec<u8> = p.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        let file = sealed_file(&bytes).unwrap();
        let pool = self.shm.create_pool(file.as_fd(), bytes.len() as i32, q, ());
        let buffer = pool.create_buffer(0, p.w, p.h, p.w * 4, Format::Argb8888, q, ());
        pool.destroy();
        buffer
    }

    fn show(&self, surface: &WlSurface, p: Picture, q: &Queue) {
        let buffer = self.buffer(p, q);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
    }

    fn draw(&self, q: &Queue) {
        let (w, h) = self.size;
        let mut p = Picture::new(w + 2 * SHADOW, h + 2 * SHADOW);
        for i in 0..SHADOW {
            // Darker towards the window.
            let color = ((i + 1) as u32 * 8) << 24;
            p.fill(i, i, w + 2 * (SHADOW - i), h + 2 * (SHADOW - i), color);
        }
        p.fill(SHADOW, SHADOW, w, h, 0xff24405c);
        p.fill(SHADOW, SHADOW, w, TITLE_BAR, if self.active { 0xff5c9cff } else { 0xff5a6470 });
        for (i, c) in self.squares.iter().enumerate() {
            p.fill(SHADOW + 20 + i as i32 * 16, SHADOW + 36, 12, 12, *c);
        }
        self.show(&self.surface, p, q);
        self.xdg.set_window_geometry(SHADOW, SHADOW, w, h);
        let region = self.compositor.create_region(q, ());
        region.add(SHADOW, SHADOW, w, h);
        self.surface.set_input_region(Some(&region));
        region.destroy();
        self.surface.commit();
    }

    fn draw_button(&self, q: &Queue) {
        let mut p = Picture::new(BUTTON.0, BUTTON.1);
        p.fill(0, 0, BUTTON.0, BUTTON.1, 0xff7c5cff);
        self.show(&self.button, p, q);
        self.button.commit();
    }

    fn open_menu(&mut self, serial: u32, q: &Queue) {
        let place = self.shell.create_positioner(q, ());
        place.set_size(ITEM.0, ITEM.1 * 2);
        place.set_anchor_rect(BUTTON_AT.0, BUTTON_AT.1, BUTTON.0, BUTTON.1);
        place.set_anchor(Anchor::BottomLeft);
        place.set_gravity(Gravity::BottomRight);
        place.set_constraint_adjustment(ConstraintAdjustment::FlipY | ConstraintAdjustment::SlideX);
        let surface = self.compositor.create_surface(q, ());
        let xdg = self.shell.get_xdg_surface(&surface, q, ());
        let popup = xdg.get_popup(Some(&self.xdg), &place, q, ());
        place.destroy();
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

    fn clicked(&mut self, serial: u32, q: &Queue) {
        let Some((surface, x, y)) = self.pointer.clone() else { return };
        let (w, h) = (self.size.0 + SHADOW, self.size.1 + SHADOW);
        if surface == self.button {
            self.open_menu(serial, q);
        } else if self.menu.as_ref().is_some_and(|m| m.surface == surface) {
            self.squares.push(COLORS[(y / ITEM.1).clamp(0, 1) as usize]);
            self.close_menu();
            self.draw(q);
        } else if y < SHADOW + TITLE_BAR {
            self.toplevel._move(&self.seat, serial);
        } else if x > w - 20 && y > h - 20 {
            self.toplevel.resize(&self.seat, serial, ResizeEdge::BottomRight);
        }
    }
}

impl Dispatch<XdgSurface, ()> for App {
    fn event(a: &mut Self, xdg: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, q: &Queue) {
        let xdg_surface::Event::Configure { serial } = e else { return };
        xdg.ack_configure(serial);
        if *xdg == a.xdg {
            return a.draw(q);
        }
        if let Some(m) = &a.menu {
            let mut p = Picture::new(ITEM.0, ITEM.1 * 2);
            for i in 0..2 {
                p.fill(0, i * ITEM.1, ITEM.0, ITEM.1, 0xfff4f2ff);
                p.fill(6, i * ITEM.1 + 6, 12, 12, COLORS[i as usize]);
            }
            a.show(&m.surface, p, q);
            m.surface.commit();
        }
    }
}

impl Dispatch<XdgToplevel, ()> for App {
    fn event(a: &mut Self, _: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &Queue) {
        match e {
            xdg_toplevel::Event::Configure { width, height, states } => {
                if width > 0 && height > 0 {
                    a.size = (width.max(140), height.max(120));
                }
                a.active = states.chunks(4).any(|s| s == (xdg_toplevel::State::Activated as u32).to_ne_bytes());
            }
            xdg_toplevel::Event::Close => a.done = true,
            _ => {}
        }
    }
}

impl Dispatch<XdgPopup, ()> for App {
    fn event(a: &mut Self, _: &XdgPopup, e: xdg_popup::Event, _: &(), _: &Connection, _: &Queue) {
        if let xdg_popup::Event::PopupDone = e {
            a.close_menu();
        }
    }
}

impl Dispatch<WlPointer, ()> for App {
    fn event(a: &mut Self, _: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, q: &Queue) {
        match e {
            wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                a.pointer = Some((surface, surface_x as i32, surface_y as i32));
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                if let Some(p) = &mut a.pointer {
                    (p.1, p.2) = (surface_x as i32, surface_y as i32);
                }
            }
            wl_pointer::Event::Leave { .. } => a.pointer = None,
            wl_pointer::Event::Button { serial, button: 0x110, state: WEnum::Value(ButtonState::Pressed), .. } => {
                a.clicked(serial, q);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for App {
    fn event(a: &mut Self, _: &WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, q: &Queue) {
        if let wl_keyboard::Event::Key { key: 30, state: WEnum::Value(KeyState::Pressed), .. } = e {
            a.squares.push(COLORS[2]);
            a.set_icon(q);
            a.draw(q);
        }
    }
}

impl Dispatch<XdgWmBase, ()> for App {
    fn event(_: &mut Self, shell: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &Queue) {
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
        _: &Queue,
    ) {
    }
}

delegate_noop!(App: ignore XdgToplevelIconManagerV1);
delegate_noop!(App: XdgToplevelIconV1);
delegate_noop!(App: ignore WlBuffer);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: ignore WlShm);
delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlShmPool);
delegate_noop!(App: WlSubcompositor);
delegate_noop!(App: WlSubsurface);
delegate_noop!(App: XdgPositioner);
delegate_noop!(App: wayland_client::protocol::wl_region::WlRegion);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let title = std::env::args().nth(1).unwrap_or("Wayland window".into());
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = queue.handle();
    let compositor: WlCompositor = globals.bind(&q, 4..=5, ())?;
    let subcompositor: WlSubcompositor = globals.bind(&q, 1..=1, ())?;
    let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
    let seat: WlSeat = globals.bind(&q, 5..=7, ())?;
    let surface = compositor.create_surface(&q, ());
    let button = compositor.create_surface(&q, ());
    let sub = subcompositor.get_subsurface(&button, &surface, &q, ());
    sub.set_position(SHADOW + BUTTON_AT.0, SHADOW + BUTTON_AT.1);
    let xdg = shell.get_xdg_surface(&surface, &q, ());
    let toplevel = xdg.get_toplevel(&q, ());
    toplevel.set_title(title);
    seat.get_pointer(&q, ());
    seat.get_keyboard(&q, ());
    let mut app = App {
        shm: globals.bind(&q, 1..=1, ())?,
        compositor,
        shell,
        seat,
        surface,
        xdg,
        toplevel,
        button,
        menu: None,
        size: (240, 160),
        active: false,
        squares: vec![],
        pointer: None,
        done: false,
        icons: std::env::var("ICON").is_ok().then(|| globals.bind(&q, 1..=1, ())).transpose()?,
    };
    app.draw_button(&q);
    app.set_icon(&q);
    // Qt sets the title long before its first commit, so do the same.
    queue.roundtrip(&mut app)?;
    app.surface.commit();
    while !app.done {
        queue.blocking_dispatch(&mut app)?;
    }
    Ok(())
}
