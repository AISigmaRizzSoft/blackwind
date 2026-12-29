// SPDX-License-Identifier: MIT
//! A small X11 app for tests: shows what was typed and chosen, and has a menu.
//! The right button opens a dialog that takes its input through XInput 2.
//!
//!     bw-test-x11 TITLE [WIDTH HEIGHT TIMES]
//!
//! With a size, it wants that one, as apps do that remember it: right after it opens, and whenever it gets another,
//! this often. Without TIMES, it can't be smaller than that,
//! but only says so when something is typed.
//!
//! With `ICON` set it has one of its own, as `_NET_WM_ICON`, or as pixmaps if that is `old`. Typing changes it.
#[path = "../icon.rs"]
mod icon;

use icon::icon;
use std::error::Error;
use x11rb::connection::Connection;
use x11rb::protocol::render::{self, ConnectionExt as _, PictOp, Pointfix};
use x11rb::protocol::xinput::{self, ConnectionExt as _, XIEventMask};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T = ()> = Result<T, Box<dyn Error>>;
const ITEMS: [&str; 3] = ["First", "Second", "Third"];
const ITEM: i16 = 20;
const DIALOG: (u16, u16) = (150, 60);
const MENU: (u16, u16) = (90, 3 * ITEM as u16);

struct App {
    c: RustConnection,
    window: u32,
    menu: u32,
    dialog: u32,
    /// Keys typed into the dialog, and how far the wheel went there.
    counts: (u32, i32),
    gc: u32,
    size: (u16, u16),
    /// The size that it wants, and how often it still says so.
    wants: ((u16, u16), u32),
    typed: String,
    chosen: usize,
    open: bool,
    /// Which item the pointer is on.
    over: Option<usize>,
    keys: GetKeyboardMappingReply,
    format: u32,
}

impl App {
    fn draw(&self) -> Res {
        let (c, w) = (&self.c, self.window);
        c.clear_area(false, w, 0, 0, 0, 0)?;
        c.change_gc(self.gc, &ChangeGCAux::new().foreground(0xffffff).background(0x2d4a66))?;
        c.image_text8(w, self.gc, 12, 24, format!("Typed: {}", self.typed).as_bytes())?;
        c.image_text8(w, self.gc, 12, 44, format!("Chosen: {}", ITEMS[self.chosen]).as_bytes())?;
        c.image_text8(w, self.gc, 12, 64, format!("Size: {}x{}", self.size.0, self.size.1).as_bytes())?;
        c.poly_rectangle(w, self.gc, &[Rectangle { x: 0, y: 0, width: self.size.0 - 1, height: self.size.1 - 1 }])?;
        // A half transparent triangle in the lower right corner.
        let (source, target) = (c.generate_id()?, c.generate_id()?);
        c.render_create_picture(target, w, self.format, &Default::default())?;
        c.render_create_solid_fill(source, render::Color { red: 0x8000, green: 0x4000, blue: 0, alpha: 0x8000 })?;
        let (x, y) = (self.size.0 as i32 * 65536, self.size.1 as i32 * 65536);
        let side = 40 * 65536;
        let p = |x, y| Pointfix { x, y };
        let triangle = render::Triangle { p1: p(x, y), p2: p(x - side, y), p3: p(x, y - side) };
        c.render_triangles(PictOp::OVER, source, target, 0u32, 0, 0, &[triangle])?;
        c.render_free_picture(source)?;
        c.render_free_picture(target)?;
        Ok(())
    }

    fn draw_menu(&self) -> Res {
        for (i, text) in ITEMS.iter().enumerate() {
            let y = i as i16 * ITEM;
            let color = if self.over == Some(i) { 0x3b82f6 } else { 0xf0f0f0 };
            self.c.change_gc(self.gc, &ChangeGCAux::new().foreground(color))?;
            let item = Rectangle { x: 0, y, width: MENU.0, height: ITEM as u16 };
            self.c.poly_fill_rectangle(self.menu, self.gc, &[item])?;
            self.c.change_gc(self.gc, &ChangeGCAux::new().foreground(0).background(color))?;
            self.c.image_text8(self.menu, self.gc, 8, y + 14, text.as_bytes())?;
        }
        Ok(())
    }

    fn draw_dialog(&self) -> Res {
        let (c, w) = (&self.c, self.dialog);
        c.clear_area(false, w, 0, 0, 0, 0)?;
        c.change_gc(self.gc, &ChangeGCAux::new().foreground(0).background(0xd8d8d8))?;
        c.image_text8(w, self.gc, 12, 24, format!("Keys: {}", self.counts.0).as_bytes())?;
        c.image_text8(w, self.gc, 12, 44, format!("Wheel: {}", self.counts.1).as_bytes())?;
        Ok(())
    }

    fn set_icon(&self) -> Res {
        let Ok(kind) = std::env::var("ICON") else { return Ok(()) };
        let (c, w, n) = (&self.c, self.window, self.typed.len() as u32);
        if kind != "old" {
            let atom = |name: &[u8]| Ok::<_, Box<dyn Error>>(c.intern_atom(false, name)?.reply()?.atom);
            let one = |side: u32| [vec![side, side], icon(side, n)].concat();
            // The largest one that is needed isn't the first or the last.
            let all = [one(16), one(80), one(256)].concat();
            c.change_property32(PropMode::REPLACE, w, atom(b"_NET_WM_ICON")?, AtomEnum::CARDINAL, &all)?;
            return Ok(());
        }
        let (picture, mask, gc, bits) = (c.generate_id()?, c.generate_id()?, c.generate_id()?, c.generate_id()?);
        c.create_pixmap(24, picture, w, 40, 40)?;
        c.create_pixmap(1, mask, w, 40, 40)?;
        c.create_gc(gc, picture, &CreateGCAux::new().foreground(0x3b82f6 + n * 0x400000))?;
        c.create_gc(bits, mask, &CreateGCAux::new().foreground(0))?;
        let all = Rectangle { x: 0, y: 0, width: 40, height: 40 };
        c.poly_fill_rectangle(picture, gc, &[all])?;
        c.poly_fill_rectangle(mask, bits, &[all])?;
        c.change_gc(bits, &ChangeGCAux::new().foreground(1))?;
        c.poly_fill_arc(mask, bits, &[Arc { x: 0, y: 0, width: 40, height: 40, angle1: 0, angle2: 360 * 64 }])?;
        let hints = [4 | 32, 0, 0, picture, 0, 0, 0, mask, 0];
        c.change_property32(PropMode::REPLACE, w, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, &hints)?;
        Ok(())
    }

    fn insist(&mut self) -> Res {
        let ((w, h), times) = self.wants;
        if times > 0 && self.size != (w, h) {
            self.wants.1 -= 1;
            self.c.configure_window(self.window, &ConfigureWindowAux::new().width(w as u32).height(h as u32))?;
        }
        Ok(())
    }

    fn close_menu(&mut self) -> Res {
        self.open = false;
        self.c.ungrab_pointer(x11rb::CURRENT_TIME)?;
        self.c.unmap_window(self.menu)?;
        Ok(())
    }

    fn item_at(&self, x: i16, y: i16) -> Option<usize> {
        let inside = (0..MENU.0 as i16).contains(&x) && (0..MENU.1 as i16).contains(&y);
        inside.then_some((y / ITEM) as usize)
    }

    /// False if it should end.
    fn handle(&mut self, event: Event, delete: u32) -> Res<bool> {
        match event {
            Event::Expose(e) if e.count == 0 && e.window == self.window => self.draw()?,
            Event::Expose(e) if e.count == 0 && e.window == self.dialog => self.draw_dialog()?,
            Event::Expose(e) if e.count == 0 => self.draw_menu()?,
            Event::ConfigureNotify(e) if e.window == self.window => {
                if self.size != (e.width, e.height) {
                    self.size = (e.width, e.height);
                    self.insist()?;
                    self.draw()?;
                }
            }
            Event::ButtonPress(e) if self.open => {
                if let Some(i) = self.item_at(e.event_x, e.event_y) {
                    self.chosen = i;
                }
                self.close_menu()?;
                self.draw()?;
            }
            Event::ButtonPress(e) if e.detail == 1 => {
                self.open = true;
                self.over = None;
                let at = ConfigureWindowAux::new().x(e.root_x as i32).y(e.root_y as i32);
                self.c.configure_window(self.menu, &at)?;
                self.c.map_window(self.menu)?;
                let events = EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                let grab = self.c.grab_pointer(
                    false,
                    self.menu,
                    events,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    0u32,
                    0u32,
                    e.time,
                )?;
                if grab.reply()?.status != GrabStatus::SUCCESS {
                    return Err("can't have the pointer for a menu".into());
                }
            }
            Event::ButtonPress(e) if e.detail == 3 => {
                self.c.map_window(self.dialog)?;
            }
            Event::XinputKeyPress(_) => {
                self.counts.0 += 1;
                self.draw_dialog()?;
            }
            // The third axis is the wheel.
            Event::XinputMotion(e) if e.valuator_mask[0] & 4 != 0 => {
                let i = (e.valuator_mask[0] & 3).count_ones() as usize;
                self.counts.1 = e.axisvalues[i].integral;
                self.draw_dialog()?;
            }
            Event::ButtonPress(e) if (4..=5).contains(&e.detail) => {
                self.typed.push(if e.detail == 4 { '^' } else { 'v' });
                self.draw()?;
            }
            Event::MotionNotify(e) if self.open => {
                self.over = self.item_at(e.event_x, e.event_y);
                self.draw_menu()?;
            }
            Event::KeyPress(e) => {
                if let ((w @ 1.., h), 0) = self.wants {
                    let mut hints = [0; 18];
                    (hints[0], hints[5], hints[6]) = (16, w as u32, h as u32);
                    let (hint, kind) = (AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS);
                    self.c.change_property32(PropMode::REPLACE, self.window, hint, kind, &hints)?;
                    // Nothing else changes, and nothing is drawn.
                    return Ok(true);
                }
                let n = self.keys.keysyms_per_keycode as usize;
                let shift = e.state.contains(KeyButMask::SHIFT) as usize;
                let symbol = self.keys.keysyms[(e.detail as usize - 8) * n + shift];
                if let Some(c) = u8::try_from(symbol).ok().filter(|c| (32..127).contains(c)) {
                    self.typed.push(c as char);
                    self.set_icon()?;
                    self.draw()?;
                }
            }
            Event::ClientMessage(e) if e.window == self.dialog => {
                self.c.unmap_window(self.dialog)?;
            }
            Event::ClientMessage(e) if e.data.as_data32()[0] == delete => return Ok(false),
            Event::Error(e) => return Err(format!("{e:?}").into()),
            _ => {}
        }
        Ok(true)
    }
}

fn run() -> Res {
    let title = std::env::args().nth(1).unwrap_or_default();
    let number = |n| std::env::args().nth(n).and_then(|a| a.parse::<u32>().ok()).unwrap_or(0);
    let wants = ((number(2) as u16, number(3) as u16), number(4));
    let (c, n) = x11rb::connect(None)?;
    let screen = c.setup().roots[n].clone();
    let atom = |name: &str| Ok::<_, Box<dyn Error>>(c.intern_atom(false, name.as_bytes())?.reply()?.atom);
    let (protocols, delete) = (atom("WM_PROTOCOLS")?, atom("WM_DELETE_WINDOW")?);
    let (window, menu, gc) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
    let size = (240, 120);
    let events = EventMask::EXPOSURE | EventMask::KEY_PRESS | EventMask::BUTTON_PRESS | EventMask::STRUCTURE_NOTIFY;
    let aux = CreateWindowAux::new().background_pixel(0x2d4a66).event_mask(events);
    let class = WindowClass::INPUT_OUTPUT;
    c.create_window(24, window, screen.root, 0, 0, size.0, size.1, 0, class, screen.root_visual, &aux)?;
    c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    c.change_property32(PropMode::REPLACE, window, protocols, AtomEnum::ATOM, &[delete])?;
    // Not smaller than this.
    let mut hints = [0; 18];
    (hints[0], hints[5], hints[6]) = (16, 180, 90);
    c.change_property32(PropMode::REPLACE, window, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints)?;
    let aux = CreateWindowAux::new().override_redirect(1).border_pixel(0).event_mask(EventMask::EXPOSURE);
    c.create_window(24, menu, screen.root, 0, 0, MENU.0, MENU.1, 1, class, screen.root_visual, &aux)?;
    // Two ways to a pointer: from the font, and drawn.
    let (font, text, drawn) = (c.generate_id()?, c.generate_id()?, c.generate_id()?);
    c.open_font(font, b"cursor")?;
    c.create_glyph_cursor(text, font, font, 152, 153, 0, 0, 0, !0, !0, !0)?;
    c.change_window_attributes(window, &ChangeWindowAttributesAux::new().cursor(text))?;
    let formats = c.render_query_pict_formats()?.reply()?.formats;
    let clear = formats.iter().find(|f| f.depth == 32).ok_or("no format")?.id;
    let (pixmap, picture) = (c.generate_id()?, c.generate_id()?);
    c.create_pixmap(32, pixmap, screen.root, 20, 20)?;
    c.render_create_picture(picture, pixmap, clear, &Default::default())?;
    let color = |red, green, blue, alpha| render::Color { red, green, blue, alpha };
    let all = Rectangle { x: 0, y: 0, width: 20, height: 20 };
    let inner = Rectangle { x: 6, y: 6, width: 8, height: 8 };
    c.render_fill_rectangles(PictOp::SRC, picture, color(0x8000, 0, 0, 0x8000), &[all])?;
    c.render_fill_rectangles(PictOp::SRC, picture, color(0xffff, 0xffff, 0, 0xffff), &[inner])?;
    c.render_create_cursor(drawn, picture, 10, 10)?;

    let dialog = c.generate_id()?;
    let aux = CreateWindowAux::new().background_pixel(0xd8d8d8).event_mask(EventMask::EXPOSURE).cursor(drawn);
    c.create_window(24, dialog, screen.root, 0, 0, DIALOG.0, DIALOG.1, 0, class, screen.root_visual, &aux)?;
    c.change_property8(PropMode::REPLACE, dialog, AtomEnum::WM_NAME, AtomEnum::STRING, b"Dialog")?;
    c.change_property32(PropMode::REPLACE, dialog, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[window])?;
    c.change_property32(PropMode::REPLACE, dialog, protocols, AtomEnum::ATOM, &[delete])?;
    c.xinput_xi_query_version(2, 2)?.reply()?;
    let mask = vec![XIEventMask::KEY_PRESS | XIEventMask::MOTION];
    c.xinput_xi_select_events(dialog, &[xinput::EventMask { deviceid: 1, mask }])?;
    c.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
    let keys = c.get_keyboard_mapping(8, 248)?.reply()?;
    let format = formats.iter().find(|f| f.depth == 24).ok_or("no format")?.id;
    let (typed, chosen, open, over) = (String::new(), 0, false, None);
    let mut app =
        App { c, window, menu, dialog, counts: (0, 0), gc, size, wants, typed, chosen, open, over, keys, format };
    app.set_icon()?;
    app.c.map_window(window)?;
    app.insist()?;
    loop {
        app.c.flush()?;
        let event = app.c.wait_for_event()?;
        if !app.handle(event, delete)? {
            return Ok(());
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("bw-test-x11: {e}");
        std::process::exit(1);
    }
}
