// SPDX-License-Identifier: MIT
//! The window on X11.
use crate::{open_card, title, Desktop, Frame};
use bw_crash::render;
use bwos::gpu::GraphicsMemory;
use bwos::unix::Watch;
use bwos::{Access, SharedMemory};
use bwwm::output::{Input, Show, FRAMES};
use bwwm::scene::Card;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::OwnedFd;
use std::path::Path;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::dri3::ConnectionExt as _;
use x11rb::protocol::present::{self, ConnectionExt as _};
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
    /// The graphics card draws there. The frames are for when it doesn't.
    Card(Vec<Pixmap>, SharedMemory),
}

struct Memory {
    number: u32,
    size: (u32, u32),
    pixels: Pixels,
}

struct View {
    c: RustConnection,
    desktop: Desktop,
    card: Option<Card>,
    /// Counts what the card has drawn.
    serial: u32,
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
    fn crash(&mut self, detail: &str) -> Result<()> {
        let geometry = self.c.get_geometry(self.window).map_err(failed)?.reply().map_err(failed)?;
        let (w, h) = (u32::from(geometry.width), u32::from(geometry.height));
        let pixels = render(w, h, "SESSION STOPPED", detail);
        let title = b"BlackWind: Session stopped";
        self.c
            .change_property8(PropMode::REPLACE, self.window, self.atoms._NET_WM_NAME, self.atoms.UTF8_STRING, title)
            .map_err(failed)?;
        self.c
            .change_property8(PropMode::REPLACE, self.window, AtomEnum::WM_NAME, AtomEnum::STRING, title)
            .map_err(failed)?;
        let rows = ((1 << 15) / (w as usize * 4).max(1)).max(1);
        for y in (0..h as usize).step_by(rows) {
            let down = rows.min(h as usize - y);
            let bytes: Vec<u8> =
                pixels[y * w as usize..(y + down) * w as usize].iter().flat_map(|p| p.to_ne_bytes()).collect();
            self.c
                .put_image(
                    ImageFormat::Z_PIXMAP,
                    self.window,
                    self.gc,
                    w as u16,
                    down as u16,
                    0,
                    y as i16,
                    0,
                    self.depth,
                    &bytes,
                )
                .map_err(failed)?;
        }
        self.c.flush().map_err(failed)?;
        loop {
            while let Some(event) = self.c.poll_for_event().map_err(failed)? {
                if matches!(event, Event::DestroyNotify(_))
                    || matches!(event, Event::ClientMessage(ref e) if e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW)
                {
                    return Ok(());
                }
            }
            drop(bwos::wait(&[bwos::Wait::read(&Watch(self.c.stream()))], None)?);
        }
    }

    fn new_memory(&mut self, number: u32, size: (u32, u32), handle: bwos::Handle) -> Result<()> {
        match self.memory.take().map(|m| m.pixels) {
            Some(Pixels::Shared(seg)) => self.c.shm_detach(seg).map(drop).map_err(failed)?,
            Some(Pixels::Card(pixmaps, _)) => {
                pixmaps.iter().try_for_each(|p| self.c.free_pixmap(*p).map(drop)).map_err(failed)?
            }
            _ => {}
        }
        (self.front, self.reading) = (None, vec![]);
        let memory = SharedMemory::open(handle, Access::ReadOnly)?;
        let mut pixels = None;
        if let Some(card) = &mut self.card {
            let made = card.resize(size).and_then(|_| {
                card.canvases.iter().map(|c| pixmap(&self.c, self.window, c)).collect::<Result<Vec<_>>>()
            });
            match made {
                Ok(pixmaps) => {
                    self.memory = Some(Memory { number, size, pixels: Pixels::Card(pixmaps, memory) });
                    // Nobody will see this one, but the desktop waits for it.
                    return self.seen();
                }
                Err(e) => self.lose_card(e)?,
            }
        }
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

    /// The compositor draws from now on.
    fn lose_card(&mut self, why: Error) -> Result<()> {
        eprintln!("nested: draws without the graphics card from now on: {why}");
        self.card = None;
        self.desktop.send(Input::Compose { scenes: false })
    }

    /// The scene that was drawn last can be seen, or never will be.
    fn seen(&mut self) -> Result<()> {
        match self.card.as_mut().and_then(|c| c.take_drawn(0)) {
            Some(scene) => self.desktop.send(Input::Shown { scene }),
            None => Ok(()),
        }
    }

    /// Let the card draw what the desktop wants to show.
    fn draw_scene(&mut self) -> Result<()> {
        let (Some(card), Some(Memory { number, pixels: Pixels::Card(pixmaps, _), .. })) =
            (&mut self.card, &self.memory)
        else {
            return Ok(());
        };
        match card.draw() {
            Ok(None) => Ok(()),
            Ok(Some(i)) => {
                self.serial = self.serial.wrapping_add(1);
                self.front = Some((*number, i as u32));
                let (window, pixmap) = (self.window, pixmaps[i]);
                self.c
                    .present_pixmap(window, pixmap, self.serial, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, &[])
                    .map(drop)
                    .map_err(failed)
            }
            Err(e) => {
                self.lose_card(e)?;
                match self.memory.take() {
                    Some(Memory { number, size, pixels: Pixels::Card(pixmaps, memory) }) => {
                        pixmaps.iter().try_for_each(|p| self.c.free_pixmap(*p).map(drop)).map_err(failed)?;
                        self.new_memory(number, size, memory.handle()?)
                    }
                    _ => Ok(()),
                }
            }
        }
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
            // Only when the window has to be drawn again.
            Pixels::Card(pixmaps, _) => {
                let from = pixmaps[frame.1 as usize];
                self.c.copy_area(from, self.window, self.gc, 0, 0, 0, 0, w, h).map_err(failed)?;
                return Ok(());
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
            Event::PresentCompleteNotify(e) if e.serial == self.serial => self.seen()?,
            Event::PresentIdleNotify(e) => {
                if let (Some(card), Some(Memory { pixels: Pixels::Card(all, _), .. })) = (&mut self.card, &self.memory)
                {
                    if let Some(i) = all.iter().position(|p| *p == e.pixmap) {
                        card.give_back(i);
                    }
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

/// The card's memory, for the X server.
fn pixmap(c: &RustConnection, window: Window, memory: &GraphicsMemory) -> Result<Pixmap> {
    let (layout, id) = (memory.layout(), c.generate_id().map_err(failed)?);
    let (w, h, stride) = (layout.width as u16, layout.height as u16, layout.stride as u32);
    let offset = layout.offset as u32;
    // Line by line, which is number 0 of the arrangements.
    c.dri3_pixmap_from_buffers(id, window, w, h, stride, offset, 0, 0, 0, 0, 0, 0, 24, 32, 0, vec![memory.handle()?])
        .map_err(failed)?
        .check()
        .map_err(failed)?;
    Ok(id)
}

/// Whether the X server takes pictures from the graphics card.
fn takes_card(c: &RustConnection) -> Result<bool> {
    let there = |name| c.extension_information(name).map(|e| e.is_some()).map_err(failed);
    if !there(x11rb::protocol::dri3::X11_EXTENSION_NAME)? || !there(present::X11_EXTENSION_NAME)? {
        return Ok(false);
    }
    let dri3 = c.dri3_query_version(1, 2).map_err(failed)?.reply().map_err(failed)?;
    c.present_query_version(1, 0).map_err(failed)?.reply().map_err(failed)?;
    Ok((dri3.major_version, dri3.minor_version) >= (1, 2))
}

pub fn run(desktop: Desktop, device: Option<&Path>) -> Result<()> {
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
            Some((Show::Memory { number, width, height }, Some(handle), _)) => break ((number, width, height), handle),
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
    let mut card = if takes_card(&c)? { open_card(device) } else { None };
    if let Some(k) = &card {
        let first = k.canvases.first().ok_or_else(|| std::io::ErrorKind::Unsupported.into());
        match first.and_then(|m| pixmap(&c, window, m)) {
            Ok(p) => {
                c.free_pixmap(p).map_err(failed)?;
                let events = present::EventMask::COMPLETE_NOTIFY | present::EventMask::IDLE_NOTIFY;
                c.present_select_input(c.generate_id().map_err(failed)?, window, events).map_err(failed)?;
                eprintln!("nested: draws with the graphics card: {}", k.name());
                desktop.send(Input::Compose { scenes: true })?;
            }
            Err(e) => {
                eprintln!("nested: draws without the graphics card: {e}");
                card = None;
            }
        }
    }
    let mut v = View {
        c,
        desktop,
        card,
        serial: 0,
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
    let result = (|| -> Result<()> {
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
            while let Some((show, handle, pictures)) = v.desktop.next()? {
                match (show, handle) {
                    (Show::Memory { number, width, height }, Some(h)) => v.new_memory(number, (width, height), h)?,
                    (Show::Memory { .. }, None) => return Err(Error::other("the compositor sent no memory")),
                    // From before it knew that the card draws.
                    (Show::Frame { memory, frame }, _) if v.card.is_some() => {
                        v.desktop.send(Input::Done { memory, frame })?
                    }
                    (Show::Frame { memory, frame }, _) => v.draw((memory, frame))?,
                    (Show::Scene { number, .. }, _) => {
                        if let Some(card) = &mut v.card {
                            card.set_scene(number, &pictures);
                        }
                    }
                    (show, handle) => {
                        if let Some(card) = &mut v.card {
                            card.buffer(show, handle)?;
                        }
                    }
                }
            }
            v.draw_scene()?;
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
    })();
    if let Err(e) = result {
        if e.kind() == ErrorKind::BrokenPipe {
            return Ok(());
        }
        return v.crash(&format!("{e}"));
    }
    Ok(())
}
