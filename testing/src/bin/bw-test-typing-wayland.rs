// SPDX-License-Identifier: MIT
//! A Wayland app with a text field, or the input method for it. The app writes to a file what it hears.
//!
//!     bw-test-typing-wayland field FILE TITLE
//!     bw-test-typing-wayland method
//!
//! The input method gets the keys and does this with them, and gives others back:
//!
//! - A: begin something. S: that is あ. D: delete the character before the cursor. F: show a window, or hide it.
//! - G: type with a keyboard that has another layout. H: crash.
use std::error::Error;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_compositor::WlCompositor,
    wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard},
    wl_registry,
    wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, globals::*, Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

type Res<T> = Result<T, Box<dyn Error>>;

/// It has one key, for Ω.
const OTHER_LAYOUT: &str = "xkb_keymap {
    xkb_keycodes { minimum = 8; maximum = 255; <A> = 9; };
    xkb_types { include \"complete\" };
    xkb_compatibility { include \"complete\" };
    xkb_symbols { key <A> { [ U03A9 ] }; };
};\0";

struct Field {
    file: File,
    lines: usize,
    surface: WlSurface,
    /// What is in the field. The cursor is at the end.
    text: String,
    /// What comes with the next `done`
    coming: Vec<String>,
    commits: u32,
    /// The size of the layout that it had first
    layout: u32,
    closed: bool,
}

impl Field {
    /// Numbered, so that none is too much.
    fn say(&mut self, text: &str) {
        self.lines += 1;
        writeln!(self.file, "{} {text}", self.lines).unwrap();
    }

    fn tell(&mut self, input: &ZwpTextInputV3, cause: ChangeCause) {
        let end = self.text.len() as i32;
        input.set_surrounding_text(self.text.clone(), end, end);
        input.set_text_change_cause(cause);
        input.set_content_type(ContentHint::Spellcheck, ContentPurpose::Normal);
        input.set_cursor_rectangle(20, 30, 2, 16);
        input.commit();
        self.commits += 1;
    }
}

struct Method {
    method: ZwpInputMethodV2,
    keyboard: ZwpVirtualKeyboardV1,
    other: ZwpVirtualKeyboardV1,
    /// How often it was told something
    count: u32,
    activated: bool,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    surface: WlSurface,
    popup: Option<ZwpInputPopupSurfaceV2>,
    color: WlBuffer,
    view: WpViewport,
}

fn connect<A>() -> Res<(GlobalList, EventQueue<A>)>
where
    A: Dispatch<wl_registry::WlRegistry, GlobalListContents> + 'static,
{
    Ok(registry_queue_init::<A>(&Connection::connect_to_env()?)?)
}

fn field(file: &str, title: &str) -> Res<()> {
    let (globals, mut queue) = connect::<Field>()?;
    let q = &queue.handle();
    let compositor: WlCompositor = globals.bind(q, 4..=5, ())?;
    let shell: XdgWmBase = globals.bind(q, 1..=1, ())?;
    let colors: WpSinglePixelBufferManagerV1 = globals.bind(q, 1..=1, ())?;
    let views: WpViewporter = globals.bind(q, 1..=1, ())?;
    let seat: WlSeat = globals.bind(q, 1..=1, ())?;
    let inputs: ZwpTextInputManagerV3 = globals.bind(q, 1..=1, ())?;
    let _keyboard = seat.get_keyboard(q, ());
    let _input = inputs.get_text_input(&seat, q, ());

    let surface = compositor.create_surface(q, ());
    let toplevel = shell.get_xdg_surface(&surface, q, ()).get_toplevel(q, ());
    toplevel.set_title(title.into());
    surface.commit();
    let (file, text) = (File::create(file)?, "αβ".to_string());
    let mut app = Field { file, lines: 0, surface, text, coming: vec![], commits: 0, layout: 0, closed: false };
    queue.roundtrip(&mut app)?;
    app.surface.attach(Some(&colors.create_u32_rgba_buffer(0, 1 << 30, 1 << 31, u32::MAX, q, ())), 0, 0);
    views.get_viewport(&app.surface, q, ()).set_destination(160, 100);
    app.surface.commit();
    while !app.closed {
        queue.blocking_dispatch(&mut app)?;
    }
    Ok(())
}

fn method() -> Res<()> {
    let (globals, mut queue) = connect::<Method>()?;
    let q = &queue.handle();
    let compositor: WlCompositor = globals.bind(q, 4..=5, ())?;
    let colors: WpSinglePixelBufferManagerV1 = globals.bind(q, 1..=1, ())?;
    let views: WpViewporter = globals.bind(q, 1..=1, ())?;
    let seat: WlSeat = globals.bind(q, 1..=1, ())?;
    let methods: ZwpInputMethodManagerV2 = globals.bind(q, 1..=1, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(q, 1..=1, ())?;
    let method = methods.get_input_method(&seat, q, ());
    let (keyboard, other) =
        (keyboards.create_virtual_keyboard(&seat, q, ()), keyboards.create_virtual_keyboard(&seat, q, ()));
    let layout = bwos::unix::sealed_file(OTHER_LAYOUT.as_bytes())?;
    other.keymap(KeymapFormat::XkbV1 as u32, layout.as_fd(), OTHER_LAYOUT.len() as u32);
    let surface = compositor.create_surface(q, ());
    let view = views.get_viewport(&surface, q, ());
    let color = colors.create_u32_rgba_buffer(u32::MAX, 3 << 30, 0, u32::MAX, q, ());
    let (count, activated, grab, popup) = (0, false, None, None);
    let mut app = Method { method, keyboard, other, count, activated, grab, surface, popup, color, view };
    loop {
        queue.blocking_dispatch(&mut app)?;
    }
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["field", file, title] => field(file, title),
        ["method"] => method(),
        _ => Err("usage: bw-test-typing-wayland field FILE TITLE | method".into()),
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Field {
    fn event(
        app: &mut Self,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event::*;
        match event {
            Enter { surface } => {
                assert!(surface == app.surface);
                app.say("enter");
                input.enable();
                app.tell(input, ChangeCause::Other);
            }
            Leave { .. } => {
                app.say("leave");
                input.disable();
                input.commit();
                app.commits += 1;
            }
            PreeditString { text, cursor_begin, cursor_end } => {
                app.coming.push(format!("preedit {} {cursor_begin}-{cursor_end}", text.unwrap_or_default()));
            }
            CommitString { text } => {
                let text = text.unwrap_or_default();
                app.coming.push(format!("commit {text}"));
                app.text += &text;
            }
            DeleteSurroundingText { before_length, after_length } => {
                app.coming.push(format!("delete {before_length} {after_length}"));
                app.text.truncate(app.text.len() - before_length as usize);
            }
            Done { serial } => {
                let late = if serial == app.commits { "" } else { ", late" };
                let what = std::mem::take(&mut app.coming).join(", ");
                app.say(&format!("done: {what}{late}"));
                app.say(&format!("text {}", app.text.clone()));
                app.tell(input, ChangeCause::InputMethod);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Field {
    fn event(app: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { size, .. } if app.layout == 0 => app.layout = size,
            wl_keyboard::Event::Keymap { size, .. } => {
                app.say(if size == app.layout { "own layout" } else { "other layout" });
            }
            wl_keyboard::Event::Key { key, state, .. } => {
                let down = state == WEnum::Value(KeyState::Pressed);
                app.say(&format!("key {key} {}", if down { "down" } else { "up" }));
            }
            wl_keyboard::Event::Modifiers { mods_depressed: 1.., .. } => app.say("modifiers"),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for Method {
    fn event(
        app: &mut Self,
        method: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        use zwp_input_method_v2::Event::*;
        match event {
            Activate => app.activated = true,
            Deactivate => app.activated = false,
            Unavailable => panic!("there is another one"),
            Done => {
                app.count += 1;
                match (app.activated, &app.grab) {
                    (true, None) => app.grab = Some(method.grab_keyboard(q, ())),
                    (false, Some(_)) => app.grab.take().unwrap().release(),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for Method {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event::*;
        match event {
            Keymap { fd, size, .. } => {
                let mut start = [0; 10];
                File::from(OwnedFd::try_clone(&fd).unwrap()).read_exact(&mut start).unwrap();
                assert!(start == *b"xkb_keymap");
                app.keyboard.keymap(KeymapFormat::XkbV1 as u32, fd.as_fd(), size);
            }
            Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                app.keyboard.modifiers(mods_depressed, mods_latched, mods_locked, group);
            }
            Key { key, time, state, .. } => {
                let down = state == WEnum::Value(KeyState::Pressed);
                match key {
                    30..=35 if !down => return,
                    30 => app.method.set_preedit_string("a".into(), 1, 1),
                    31 => app.method.commit_string("あ".into()),
                    32 => app.method.delete_surrounding_text("あ".len() as u32, 0),
                    33 => match app.popup.take() {
                        Some(p) => p.destroy(),
                        None => {
                            app.popup = Some(app.method.get_input_popup_surface(&app.surface, q, ()));
                            app.view.set_destination(60, 40);
                            app.surface.attach(Some(&app.color), 0, 0);
                            app.surface.commit();
                        }
                    },
                    34 => {
                        app.other.key(time, 1, 1);
                        app.other.key(time, 1, 0);
                    }
                    35 => std::process::exit(1),
                    _ => return app.keyboard.key(time, key, down as u32),
                }
                app.method.commit(app.count);
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevel, ()> for Field {
    fn event(app: &mut Self, _: &XdgToplevel, e: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        app.closed |= matches!(e, xdg_toplevel::Event::Close);
    }
}

impl Dispatch<XdgSurface, ()> for Field {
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

impl Dispatch<XdgWmBase, ()> for Field {
    fn event(_: &mut Self, shell: &XdgWmBase, e: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = e {
            shell.pong(serial);
        }
    }
}

macro_rules! both {
    ($($app:ty),*) => {
        $(impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for $app {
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
        delegate_noop!($app: WlCompositor);
        delegate_noop!($app: ignore WlSeat);
        delegate_noop!($app: ignore WlSurface);
        delegate_noop!($app: ignore WlBuffer);
        delegate_noop!($app: WpSinglePixelBufferManagerV1);
        delegate_noop!($app: WpViewporter);
        delegate_noop!($app: WpViewport);)*
    };
}
both!(Field, Method);
delegate_noop!(Field: ZwpTextInputManagerV3);
delegate_noop!(Method: ZwpInputMethodManagerV2);
delegate_noop!(Method: ignore ZwpInputPopupSurfaceV2);
delegate_noop!(Method: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Method: ZwpVirtualKeyboardV1);
