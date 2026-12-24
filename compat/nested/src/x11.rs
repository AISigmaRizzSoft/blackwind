// SPDX-License-Identifier: MIT
//! The window on X11.
use crate::{title, Desktop, Frame};
use bwos::unix::Watch;
use bwos::{Access, SharedMemory};
use bwwm::output::{Input, Show, FRAMES};
use std::io::{Error, Result};
use std::os::fd::OwnedFd;
use x11rb::connection::Connection;
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _NET_WM_NAME,
        UTF8_STRING,
    }
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::other(format!("X11: {e}"))
}

enum Pixels {
    /// The X server reads it itself.
    Shared(shm::Seg),
    /// It can't, for example because it is on another machine.
    Sent(SharedMemory),
}

struct Memory {
    number: u32,
    size: (u32, u32),
    pixels: Pixels,
}

struct View {
    c: RustConnection,
    desktop: Desktop,
    window: Window,
    gc: Gcontext,
    atoms: Atoms,
    depth: u8,
    can_share: bool,
    memory: Option<Memory>,
    /// What the window shows, kept for when it has to be drawn again.
    front: Option<Frame>,
    /// Frames that the server may still be reading, oldest first.
    reading: Vec<Frame>,
    has_keys: bool,
}

impl View {
    fn new_memory(&mut self, number: u32, size: (u32, u32), handle: bwos::Handle) -> Result<()> {
        if let Some(Memory { pixels: Pixels::Shared(seg), .. }) = self.memory.take() {
            self.c.shm_detach(seg).map_err(failed)?;
        }
        (self.front, self.reading) = (None, vec![]);
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        let mut pixels = None;
        if self.can_share {
            let seg = self.c.generate_id().map_err(failed)?;
            let fd = OwnedFd::from(memory.handle()?);
            let attached = self.c.shm_attach_fd(seg, fd, false).map_err(failed)?.check();
            pixels = attached.is_ok().then_some(Pixels::Shared(seg));
        }
        let pixels = pixels.unwrap_or(Pixels::Sent(memory));
        self.memory = Some(Memory { number, size, pixels });
        Ok(())
    }

    fn draw(&mut self, frame: Frame) -> Result<()> {
        let Some(m) = self.memory.as_ref().filter(|m| m.number == frame.0 && frame.1 < FRAMES) else {
            return Ok(());
        };
        let (w, h) = (m.size.0 as u16, m.size.1 as u16);
        let words = m.size.0 as usize * m.size.1 as usize;
        let start = frame.1 as usize * words;
        match &m.pixels {
            Pixels::Shared(seg) => {
                let format = ImageFormat::Z_PIXMAP.into();
                let at = start as u32 * 4;
                self.c
                    .shm_put_image(self.window, self.gc, w, h, 0, 0, w, h, 0, 0, self.depth, format, true, *seg, at)
                    .map_err(failed)?;
                self.reading.push(frame);
            }
            Pixels::Sent(memory) => {
                // In parts that fit in a request.
                let width = m.size.0 as usize;
                let rows = ((1 << 17) / width).max(1);
                let mut part = vec![0; width * rows];
                for y in (0..m.size.1 as usize).step_by(rows) {
                    let rows = rows.min(m.size.1 as usize - y);
                    let part = &mut part[..rows * width];
                    memory.copy_out(start + y * width, part);
                    let bytes: Vec<u8> = part.iter().flat_map(|p| p.to_ne_bytes()).collect();
                    let format = ImageFormat::Z_PIXMAP;
                    self.c
                        .put_image(format, self.window, self.gc, w, rows as u16, 0, y as i16, 0, self.depth, &bytes)
                        .map_err(failed)?;
                }
            }
        }
        let old = self.front.replace(frame).filter(|old| *old != frame);
        match old {
            Some(old) => self.give_back(old),
            None => Ok(()),
        }
    }

    /// Return a frame if nothing needs it any more.
    fn give_back(&mut self, frame: Frame) -> Result<()> {
        if self.front == Some(frame) || self.reading.contains(&frame) {
            return Ok(());
        }
        self.desktop.send(Input::Done { memory: frame.0, frame: frame.1 })
    }

    fn show_title(&self) -> Result<()> {
        let title = title(self.has_keys).as_bytes();
        let set = |name, kind| self.c.change_property8(PropMode::REPLACE, self.window, name, kind, title).map(drop);
        set(self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING).map_err(failed)?;
        set(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()).map_err(failed)
    }

    fn key(&mut self, code: u8, pressed: bool) -> Result<()> {
        if !self.desktop.key(u32::from(code).saturating_sub(8), pressed)? {
            return Ok(());
        }
        if self.has_keys {
            self.c.ungrab_keyboard(x11rb::CURRENT_TIME).map_err(failed)?;
            self.has_keys = false;
        } else {
            let mode = GrabMode::ASYNC;
            let grab = self.c.grab_keyboard(true, self.window, x11rb::CURRENT_TIME, mode, mode).map_err(failed)?;
            self.has_keys = grab.reply().map_err(failed)?.status == GrabStatus::SUCCESS;
        }
        self.show_title()
    }

    /// False if the user has closed the window.
    fn happened(&mut self, event: Event) -> Result<bool> {
        match event {
            Event::ClientMessage(e) if e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW => return Ok(false),
            Event::DestroyNotify(_) => return Ok(false),
            Event::ConfigureNotify(e) => {
                self.desktop.send(Input::Size { width: e.width.into(), height: e.height.into() })?
            }
            Event::Expose(e) if e.count == 0 => {
                if let Some(f) = self.front {
                    self.draw(f)?;
                }
            }
            Event::ShmCompletion(e) => {
                let current = self.memory.as_ref().map(|m| &m.pixels);
                if matches!(current, Some(Pixels::Shared(seg)) if *seg == e.shmseg) && !self.reading.is_empty() {
                    let frame = self.reading.remove(0);
                    self.give_back(frame)?;
                }
            }
            Event::MotionNotify(e) => self.desktop.send(Input::Pointer { x: e.event_x.into(), y: e.event_y.into() })?,
            Event::EnterNotify(e) => self.desktop.send(Input::Pointer { x: e.event_x.into(), y: e.event_y.into() })?,
            Event::LeaveNotify(_) => self.desktop.pointer_away()?,
            Event::ButtonPress(e) | Event::ButtonRelease(e) => {
                let pressed = e.response_type & 0x7f == BUTTON_PRESS_EVENT;
                let notch = match e.detail {
                    b @ 1..=3 => return self.desktop.button(b.into(), pressed).map(|_| true),
                    4 => (0, -120),
                    5 => (0, 120),
                    6 => (-120, 0),
                    7 => (120, 0),
                    _ => return Ok(true),
                };
                if pressed {
                    self.desktop.send(Input::Scroll { x: notch.0, y: notch.1 })?;
                }
            }
            Event::KeyPress(e) => self.key(e.detail, true)?,
            Event::KeyRelease(e) => self.key(e.detail, false)?,
            // Also while a window manager handles a shortcut.
            Event::FocusOut(_) => self.desktop.keys_away()?,
            Event::Error(e) => eprintln!("nested: X11: {e:?}"),
            _ => {}
        }
        Ok(true)
    }
}

/// Usually that of the root window, but that could have more bits per color.
fn visual(screen: &Screen) -> Option<Visualid> {
    let good = |v: &&Visualtype| {
        v.class == VisualClass::TRUE_COLOR && (v.red_mask, v.green_mask, v.blue_mask) == (0xff0000, 0xff00, 0xff)
    };
    let all = &screen.allowed_depths.iter().find(|d| d.depth == 24)?.visuals;
    all.iter().filter(good).find(|v| v.visual_id == screen.root_visual).or(all.iter().find(good)).map(|v| v.visual_id)
}

pub fn run(desktop: Desktop) -> Result<()> {
    let (c, screen) = x11rb::connect(None).map_err(failed)?;
    let screen = c.setup().roots[screen].clone();
    let visual = visual(&screen).ok_or_else(|| failed("the display has no 24-bit color"))?;
    let little = c.setup().image_byte_order == ImageOrder::LSB_FIRST;
    if little != cfg!(target_endian = "little") {
        return Err(failed("the display orders bytes differently"));
    }
    let mut desktop = desktop;
    // The first thing the compositor says is how large the screen is.
    let (first, handle) = loop {
        match desktop.next()? {
            Some((Show::Memory { number, width, height }, Some(handle))) => break ((number, width, height), handle),
            Some(_) => return Err(Error::other("the compositor sent no memory")),
            None => drop(desktop.wait(&Watch(c.stream()), false)?),
        }
    };
    let atoms = Atoms::new(&c).map_err(failed)?.reply().map_err(failed)?;
    let id = || c.generate_id().map_err(failed);
    let (window, gc, colors, nothing, cursor) = (id()?, id()?, id()?, id()?, id()?);
    let setup = || -> std::result::Result<(), Box<dyn std::error::Error>> {
        c.create_colormap(ColormapAlloc::NONE, colors, screen.root, visual)?;
        c.create_pixmap(1, nothing, screen.root, 1, 1)?;
        let mask = c.generate_id()?;
        c.create_gc(mask, nothing, &CreateGCAux::new().foreground(0))?;
        c.poly_fill_rectangle(nothing, mask, &[Rectangle { x: 0, y: 0, width: 1, height: 1 }])?;
        c.create_cursor(cursor, nothing, nothing, 0, 0, 0, 0, 0, 0, 0, 0)?;
        let events = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::FOCUS_CHANGE;
        // We draw the pointer ourselves. No background, so that it doesn't flash.
        let how = CreateWindowAux::new().colormap(colors).border_pixel(0).event_mask(events).cursor(cursor);
        let (w, h) = (first.1 as u16, first.2 as u16);
        c.create_window(24, window, screen.root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, visual, &how)?;
        c.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
        c.change_property32(PropMode::REPLACE, window, atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[atoms.WM_DELETE_WINDOW])?;
        let class = b"blackwind\0BlackWind\0";
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, class)?;
        let mut hints = x11rb::properties::WmSizeHints::new();
        hints.min_size = Some(bwwm::output::possible(0, 0)).map(|(w, h)| (w as i32, h as i32));
        hints.set_normal_hints(&c, window)?;
        Ok(())
    };
    setup().map_err(failed)?;
    let can_share = {
        let version = c.shm_query_version().ok().and_then(|v| v.reply().ok());
        // Passing file descriptors came with 1.2.
        version.is_some_and(|v| (v.major_version, v.minor_version) >= (1, 2))
    };
    // A held key is then pressed again and again without being let go.
    if c.xkb_use_extension(1, 0).ok().and_then(|v| v.reply().ok()).is_some_and(|v| v.supported) {
        let flag = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let none = xkb::BoolCtrl::default();
        let set = c.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(), flag, flag, none, none, none);
        drop(set.map_err(failed)?.reply());
    }
    let mut v = View {
        c,
        desktop,
        window,
        gc,
        atoms,
        depth: 24,
        can_share,
        memory: None,
        front: None,
        reading: vec![],
        has_keys: false,
    };
    v.show_title()?;
    v.new_memory(first.0, (first.1, first.2), handle)?;
    v.c.map_window(window).map_err(failed)?;
    v.desktop.ready()?;
    loop {
        while let Some(event) = v.c.poll_for_event().map_err(failed)? {
            if !v.happened(event)? {
                return Ok(());
            }
        }
        while let Some((show, handle)) = v.desktop.next()? {
            match (show, handle) {
                (Show::Memory { number, width, height }, Some(h)) => v.new_memory(number, (width, height), h)?,
                (Show::Memory { .. }, None) => return Err(Error::other("the compositor sent no memory")),
                (Show::Frame { memory, frame }, _) => v.draw((memory, frame))?,
            }
        }
        v.c.flush().map_err(failed)?;
        // Replies that were waited for may have brought events along.
        if let Some(event) = v.c.poll_for_event().map_err(failed)? {
            if !v.happened(event)? {
                return Ok(());
            }
            continue;
        }
        let View { c, desktop, .. } = &mut v;
        desktop.wait(&Watch(c.stream()), false)?;
    }
}
