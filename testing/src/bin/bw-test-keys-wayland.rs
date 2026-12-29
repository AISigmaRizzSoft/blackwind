// SPDX-License-Identifier: MIT
//! A Wayland app that wants all keys, also those of shortcuts. It writes to a file which keys are pressed, and what it
//! hears about its wish. On A it takes that back, and asks again right away.
//!
//!     bw-test-keys-wayland FILE
use std::error::Error;
use std::fs::File;
use std::io::Write;
use wayland_client::protocol::{
    wl_buffer::WlBuffer, wl_compositor::WlCompositor, wl_keyboard, wl_keyboard::WlKeyboard, wl_registry,
    wl_seat::WlSeat, wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

const A: u32 = 30;

struct App {
    file: File,
    lines: usize,
    manager: ZwpKeyboardShortcutsInhibitManagerV1,
    seat: WlSeat,
    surface: WlSurface,
    inhibitor: ZwpKeyboardShortcutsInhibitorV1,
    closed: bool,
}

impl App {
    /// Numbered, so that none is too much.
    fn say(&mut self, text: &str) {
        self.lines += 1;
        writeln!(self.file, "{} {text}", self.lines).unwrap();
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let file = File::create(std::env::args().nth(1).ok_or("which file?")?)?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let q = &queue.handle();
    let compositor: WlCompositor = globals.bind(q, 4..=5, ())?;
    let shell: XdgWmBase = globals.bind(q, 1..=1, ())?;
    let colors: WpSinglePixelBufferManagerV1 = globals.bind(q, 1..=1, ())?;
    let views: WpViewporter = globals.bind(q, 1..=1, ())?;
    let seat: WlSeat = globals.bind(q, 1..=1, ())?;
    let manager: ZwpKeyboardShortcutsInhibitManagerV1 = globals.bind(q, 1..=1, ())?;
    let _keyboard = seat.get_keyboard(q, ());

    let surface = compositor.create_surface(q, ());
    let toplevel = shell.get_xdg_surface(&surface, q, ()).get_toplevel(q, ());
    toplevel.set_title("Machine".into());
    surface.commit();
    // Before anything is shown.
    let inhibitor = manager.inhibit_shortcuts(&surface, &seat, q, ());
    let mut app = App { file, lines: 0, manager, seat, surface, inhibitor, closed: false };
    queue.roundtrip(&mut app)?;
    app.surface.attach(Some(&colors.create_u32_rgba_buffer(0, 1 << 30, 1 << 31, u32::MAX, q, ())), 0, 0);
    views.get_viewport(&app.surface, q, ()).set_destination(160, 100);
    app.surface.commit();
    while !app.closed {
        queue.blocking_dispatch(&mut app)?;
    }
    Ok(())
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        app.say(match event {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => "active",
            _ => "inactive",
        });
    }
}

impl Dispatch<WlKeyboard, ()> for App {
    fn event(app: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = event {
            app.say(&format!("key {key}"));
            if key == A {
                app.inhibitor.destroy();
                app.inhibitor = app.manager.inhibit_shortcuts(&app.surface, &app.seat, q, ());
            }
        }
    }
}

impl Dispatch<XdgToplevel, ()> for App {
    fn event(app: &mut Self, _: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_toplevel::Event::Close = e {
            app.say("closed");
            app.closed = true;
        }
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
delegate_noop!(App: ignore WlSeat);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: ignore WlBuffer);
delegate_noop!(App: WpSinglePixelBufferManagerV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: ZwpKeyboardShortcutsInhibitManagerV1);
