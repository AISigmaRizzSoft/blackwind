// SPDX-License-Identifier: MIT
//! Layout, drawing and input for both toolkit interfaces. See knight.h.
//! Single-threaded, X11 only, software drawn.
#![allow(clippy::missing_safety_doc)]
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::fd::AsRawFd;
use x11rb::connection::Connection;
use x11rb::protocol::{xproto::*, Event};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

mod draw;
use draw::Canvas;

const LABEL: c_int = 1;
const BUTTON: c_int = 2;
const PAD: (i32, i32) = (16, 8); // inside a button

pub struct Node {
    kind: c_int,
    owner: *mut c_void,
    text: String,
    spacing: i32,
    margins: [i32; 4],
    min: (i32, i32),
    rect: [i32; 4],
    parent: *mut Node,
    children: Vec<*mut Node>,
}

pub struct Window {
    id: u32,
    root: *mut Node,
    size: (i32, i32),
    pressed: *mut Node,
}

#[repr(C)]
pub struct KnEvent {
    kind: c_int,
    owner: *mut c_void,
}

struct Display {
    conn: RustConnection,
    screen: usize,
    delete: u32,
    protocols: u32,
    windows: Vec<*mut Window>,
    dirty: bool,
}

thread_local!(static DISPLAY: RefCell<Option<Display>> = const { RefCell::new(None) });

fn with<T: Default>(f: impl FnOnce(&mut Display) -> T) -> T {
    DISPLAY.with_borrow_mut(|d| d.as_mut().map(f).unwrap_or_default())
}

fn dirty() {
    with(|d| d.dirty = true)
}

impl Node {
    /// Natural size, including margins.
    unsafe fn measure(&self) -> (i32, i32) {
        let (w, h) = match self.kind {
            LABEL => draw::text_size(&self.text),
            BUTTON => {
                let (w, h) = draw::text_size(&self.text);
                (w + 2 * PAD.0, h + 2 * PAD.1)
            }
            _ => {
                let gaps = self.spacing * (self.children.len() as i32 - 1).max(0);
                self.children.iter().map(|c| (**c).measure())
                    .fold((0, gaps), |(w, h), (cw, ch)| (w.max(cw), h + ch))
            }
        };
        let [l, t, r, b] = self.margins;
        (w.max(self.min.0) + l + r, h.max(self.min.1) + t + b)
    }

    unsafe fn arrange(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let [l, t, r, b] = self.margins;
        self.rect = [x + l, y + t, w - l - r, h - t - b];
        let [x, mut y, w, _] = self.rect;
        for c in &self.children {
            let ch = (**c).measure().1;
            (**c).arrange(x, y, w, ch);
            y += ch + self.spacing;
        }
    }

    unsafe fn button_at(&mut self, x: i32, y: i32) -> *mut Node {
        let [rx, ry, w, h] = self.rect;
        if self.kind == BUTTON && (rx..rx + w).contains(&x) && (ry..ry + h).contains(&y) {
            return self;
        }
        self.children.iter().map(|c| (**c).button_at(x, y)).find(|n| !n.is_null())
            .unwrap_or(std::ptr::null_mut())
    }

    unsafe fn paint(&self, c: &mut Canvas, pressed: *const Node) {
        let [x, y, w, h] = self.rect;
        if self.kind == BUTTON {
            let fill = if std::ptr::eq(self, pressed) { 0x5b3fd6 } else { 0x7c5cff };
            c.round_rect(self.rect, 8.0, fill);
        }
        let (tw, th) = draw::text_size(&self.text);
        c.text(&self.text, x + (w - tw) / 2, y + (h - th) / 2, 0xf4f2ff);
        for n in &self.children {
            (**n).paint(c, pressed);
        }
    }

    unsafe fn dump(&self, depth: usize) {
        let kind = ["box", "label", "button"][self.kind as usize];
        eprintln!("layout {:depth$}{kind} {:?} {:?}", "", self.rect, self.text, depth = depth * 2);
        self.children.iter().for_each(|c| (**c).dump(depth + 1));
    }
}

#[no_mangle]
pub extern "C" fn kn_node_new(kind: c_int, owner: *mut c_void) -> *mut Node {
    Box::into_raw(Box::new(Node {
        kind, owner, text: String::new(), spacing: 0, margins: [0; 4], min: (0, 0),
        rect: [0; 4], parent: std::ptr::null_mut(), children: vec![],
    }))
}

unsafe fn detach(n: *mut Node) {
    if let Some(p) = (*n).parent.as_mut() {
        p.children.retain(|c| *c != n);
    }
    (*n).parent = std::ptr::null_mut();
}

#[no_mangle]
pub unsafe extern "C" fn kn_node_free(n: *mut Node) {
    if n.is_null() {
        return;
    }
    detach(n);
    for c in &(*n).children {
        (**c).parent = std::ptr::null_mut();
    }
    with(|d| for w in &d.windows {
        if (**w).pressed == n { (**w).pressed = std::ptr::null_mut() }
    });
    drop(Box::from_raw(n));
    dirty();
}

#[no_mangle]
pub unsafe extern "C" fn kn_append(parent: *mut Node, child: *mut Node) {
    detach(child);
    (*child).parent = parent;
    (*parent).children.push(child);
    dirty();
}

#[no_mangle]
pub unsafe extern "C" fn kn_set_text(n: *mut Node, s: *const c_char) {
    (*n).text = CStr::from_ptr(s).to_string_lossy().into_owned();
    dirty();
}

#[no_mangle]
pub unsafe extern "C" fn kn_set_spacing(n: *mut Node, v: c_int) {
    (*n).spacing = v;
    dirty();
}

#[no_mangle]
pub unsafe extern "C" fn kn_set_margins(n: *mut Node, l: c_int, t: c_int, r: c_int, b: c_int) {
    (*n).margins = [l, t, r, b];
    dirty();
}

#[no_mangle]
pub unsafe extern "C" fn kn_set_min_size(n: *mut Node, w: c_int, h: c_int) {
    if (*n).min != (w, h) {
        (*n).min = (w, h);
        dirty();
    }
}

#[no_mangle]
pub unsafe extern "C" fn kn_measure(n: *mut Node, w: *mut c_int, h: *mut c_int) {
    (*w, *h) = (*n).measure();
}

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn connect() -> Res<Display> {
    let (conn, screen) = RustConnection::connect(None)?;
    let delete = conn.intern_atom(false, b"WM_DELETE_WINDOW")?.reply()?.atom;
    let protocols = conn.intern_atom(false, b"WM_PROTOCOLS")?.reply()?.atom;
    Ok(Display { conn, screen, delete, protocols, windows: vec![], dirty: true })
}

impl Display {
    fn open(&mut self, title: &[u8], (w, h): (i32, i32)) -> Res<u32> {
        let id = self.conn.generate_id()?;
        let s = &self.conn.setup().roots[self.screen];
        let aux = CreateWindowAux::new().event_mask(
            EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::STRUCTURE_NOTIFY);
        self.conn.create_window(s.root_depth, id, s.root, 0, 0, w as u16, h as u16, 0,
            WindowClass::INPUT_OUTPUT, s.root_visual, &aux)?;
        self.conn.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, title)?;
        self.conn.change_property32(PropMode::REPLACE, id, self.protocols, AtomEnum::ATOM, &[self.delete])?;
        self.conn.map_window(id)?;
        self.conn.flush()?;
        Ok(id)
    }

    unsafe fn draw(&mut self) -> Res<()> {
        for w in &self.windows {
            let w = &mut **w;
            let (nw, nh) = (*w.root).measure();
            if nw > w.size.0 || nh > w.size.1 {
                w.size = (nw.max(w.size.0), nh.max(w.size.1));
                let aux = ConfigureWindowAux::new().width(w.size.0 as u32).height(w.size.1 as u32);
                self.conn.configure_window(w.id, &aux)?;
            }
            (*w.root).arrange(0, 0, w.size.0, w.size.1);
            if std::env::var_os("KNIGHT_DUMP").is_some() {
                (*w.root).dump(0);
            }
            let mut c = Canvas::new(w.size.0, w.size.1, 0x1b1828);
            (*w.root).paint(&mut c, w.pressed);
            let gc = self.conn.generate_id()?;
            self.conn.create_gc(gc, w.id, &CreateGCAux::new())?;
            self.conn.put_image(ImageFormat::Z_PIXMAP, w.id, gc, w.size.0 as u16, w.size.1 as u16, 0, 0, 0, 24, &c.data)?;
            self.conn.free_gc(gc)?;
        }
        self.conn.flush()?;
        Ok(())
    }

    /// Returns None when no more events are waiting.
    unsafe fn next(&mut self) -> Res<Option<KnEvent>> {
        while let Some(e) = self.conn.poll_for_event()? {
            let id = match &e {
                Event::Expose(e) => e.window,
                Event::ConfigureNotify(e) => e.window,
                Event::ButtonPress(e) | Event::ButtonRelease(e) => e.event,
                Event::ClientMessage(e) => e.window,
                _ => continue,
            };
            let Some(w) = self.windows.iter().find(|w| (***w).id == id) else { continue };
            let w = &mut **w;
            match e {
                Event::Expose(_) => self.dirty = true,
                Event::ConfigureNotify(e) => {
                    let size = (e.width as i32, e.height as i32);
                    self.dirty |= size != w.size;
                    w.size = size;
                }
                Event::ButtonPress(e) if e.detail == 1 => {
                    w.pressed = (*w.root).button_at(e.event_x as i32, e.event_y as i32);
                    self.dirty = true;
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    let over = (*w.root).button_at(e.event_x as i32, e.event_y as i32);
                    let was = std::mem::replace(&mut w.pressed, std::ptr::null_mut());
                    self.dirty = true;
                    if !over.is_null() && over == was {
                        return Ok(Some(KnEvent { kind: 1, owner: (*over).owner }));
                    }
                }
                Event::ClientMessage(e) if e.data.as_data32()[0] == self.delete => {
                    return Ok(Some(KnEvent { kind: 2, owner: (*w.root).owner }));
                }
                _ => {}
            }
        }
        Ok(None)
    }
}

/// The display is gone or refused us; nothing useful can continue.
fn fatal<T>(r: Res<T>) -> T {
    r.unwrap_or_else(|e| {
        eprintln!("libknight: display error: {e}");
        std::process::exit(1)
    })
}

#[no_mangle]
pub unsafe extern "C" fn kn_window_new(root: *mut Node, title: *const c_char) -> *mut Window {
    DISPLAY.with_borrow_mut(|slot| {
        let d = slot.get_or_insert_with(|| fatal(connect()));
        let size = (*root).measure();
        let id = fatal(d.open(CStr::from_ptr(title).to_bytes(), size));
        let w = Box::into_raw(Box::new(Window { id, root, size, pressed: std::ptr::null_mut() }));
        d.windows.push(w);
        d.dirty = true;
        w
    })
}

#[no_mangle]
pub unsafe extern "C" fn kn_window_free(w: *mut Window) {
    if w.is_null() {
        return;
    }
    with(|d| {
        d.windows.retain(|x| *x != w);
        let _ = d.conn.destroy_window((*w).id);
        let _ = d.conn.flush();
    });
    drop(Box::from_raw(w));
}

#[no_mangle]
pub extern "C" fn kn_fd() -> c_int {
    DISPLAY.with_borrow(|d| d.as_ref().map_or(-1, |d| d.conn.stream().as_raw_fd()))
}

#[no_mangle]
pub unsafe extern "C" fn kn_next_event(out: *mut KnEvent) -> c_int {
    match with(|d| fatal(d.next())) {
        Some(e) => {
            *out = e;
            1
        }
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn kn_update() -> c_int {
    with(|d| {
        let was = std::mem::take(&mut d.dirty);
        if was {
            fatal(d.draw());
        }
        was as c_int
    })
}
