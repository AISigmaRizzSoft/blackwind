// SPDX-License-Identifier: MIT
//! The computer's own screen, keyboard and mouse, for a program that has them
//! to itself. Linux: logind or seatd through libseat, KMS and libinput.
//!
//! Other sessions can take turns, such as a text console after Ctrl+Alt+F3. Then
//! this has no screen and no input until it is back.
use crate::gpu::{GraphicsMemory, Layout, RenderDevice};
use crate::{SharedMemory, Wait};
use drm::buffer::{self, Buffer, DrmFourcc};
use drm::control::dumbbuffer::{DumbBuffer, DumbMapping};
use drm::control::{connector, crtc, framebuffer, Device as _, Mode, ModeTypeFlags, PageFlipFlags};
use drm::{Device as _, DriverCapability};
use input::event::keyboard::{KeyState, KeyboardEventTrait};
use input::event::pointer::{Axis, ButtonState, PointerScrollEvent};
use input::event::{DeviceEvent, EventTrait, KeyboardEvent, PointerEvent};
use input::{Libinput, LibinputInterface};
use libseat::{Seat, SeatEvent};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// How long another session may take to let go.
const PATIENCE: Duration = Duration::from_secs(10);
/// A wheel has 24 notches, and touchpads move by about as much per notch.
const PER_NOTCH: f64 = 15.0;

/// What happened. Keys have evdev codes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Key {
        code: u32,
        pressed: bool,
    },
    /// The mouse moved by this much.
    Move {
        x: f64,
        y: f64,
    },
    /// Something that points at places did, from 0 to 1 across the screen.
    MoveTo {
        x: f64,
        y: f64,
    },
    /// 1 is left, 2 middle, 3 right.
    Button {
        button: u32,
        pressed: bool,
    },
    /// 120 is one notch of a wheel; down and right are positive.
    Scroll {
        x: f64,
        y: f64,
    },
    /// Another session has the screen and input. Nothing is held any more.
    Away,
    /// This one has them again.
    Back,
    /// [`Console::size`] may be different.
    Screen,
}

fn other(what: &str, e: impl std::fmt::Display) -> Error {
    Error::other(format!("{what}: {e}"))
}

/// Losing the screen this very moment is no error. The news is on its way.
fn not_lost(result: Result<()>) -> Result<()> {
    result.or_else(|e| if e.raw_os_error() == Some(libc::EACCES) { Ok(()) } else { Err(e) })
}

struct Fd(RawFd);

impl crate::Source for Fd {
    fn raw(&self) -> RawFd {
        self.0
    }
}

/// Opens devices without being root, as long as it is our turn.
struct Devices {
    seat: Seat,
    open: HashMap<RawFd, libseat::Device>,
}

impl Devices {
    fn open(&mut self, path: &Path) -> std::result::Result<OwnedFd, i32> {
        if path.to_str().is_none_or(|p| p.contains('\0')) {
            return Err(libc::EINVAL);
        }
        let device = self.seat.open_device(&path).map_err(|e| e.0)?;
        // Ours to close, and libseat knows the device by it until then.
        let fd = unsafe { OwnedFd::from_raw_fd(device.as_fd().as_raw_fd()) };
        self.open.insert(fd.as_raw_fd(), device);
        Ok(fd)
    }

    fn close(&mut self, fd: OwnedFd) {
        if let Some(device) = self.open.remove(&fd.as_raw_fd()) {
            let _ = self.seat.close_device(device);
        }
    }
}

struct Access(Rc<RefCell<Devices>>);

impl LibinputInterface for Access {
    fn open_restricted(&mut self, path: &Path, _: i32) -> std::result::Result<OwnedFd, i32> {
        self.0.borrow_mut().open(path)
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        self.0.borrow_mut().close(fd)
    }
}

struct Card(OwnedFd);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

struct Frame {
    buffer: DumbBuffer,
    pixels: DumbMapping<'static>,
    id: framebuffer::Handle,
}

/// Memory that something else has drawn on.
struct Drawn(buffer::Handle, Layout);

impl Buffer for Drawn {
    fn size(&self) -> (u32, u32) {
        (self.1.width as u32, self.1.height as u32)
    }
    fn format(&self) -> DrmFourcc {
        DrmFourcc::Xrgb8888
    }
    fn pitch(&self) -> u32 {
        self.1.stride as u32
    }
    fn handle(&self) -> buffer::Handle {
        self.0
    }
}

/// Two frames for a monitor, one of which can be seen, unless something else draws.
struct Monitor {
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: Mode,
    frames: Vec<Frame>,
    seen: usize,
    /// What is on the monitor, or is about to be.
    showing: framebuffer::Handle,
    /// The same, if it isn't one of the frames.
    drawn: Option<framebuffer::Handle>,
    /// Not needed once a change can be seen.
    old: Vec<framebuffer::Handle>,
    /// The last change can't be seen yet.
    changing: bool,
    pointer: Option<DumbBuffer>,
}

/// A monitor and what to show on it, before anything is set up.
type Choice = (connector::Handle, crtc::Handle, Mode);

pub fn name_of(c: &connector::Info) -> String {
    format!("{}-{}", c.interface().as_str(), c.interface_id())
}

impl Card {
    /// The monitor with this name, or else the first that is connected.
    fn choose(&self, wanted: Option<&str>) -> Result<Option<Choice>> {
        let all = self.resource_handles()?;
        let mut found = vec![];
        for c in all.connectors() {
            let c = self.get_connector(*c, true)?;
            if c.state() == connector::State::Connected && !c.modes().is_empty() {
                found.push(c);
            }
        }
        found.sort_by_key(|c| Some(name_of(c).as_str()) != wanted);
        for c in found {
            let preferred = c.modes().iter().find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED));
            let mode = *preferred.unwrap_or(&c.modes()[0]);
            // The one it uses already avoids a flicker.
            let current = c.current_encoder().and_then(|e| self.get_encoder(e).ok()).and_then(|e| e.crtc());
            let possible = c.encoders().iter().filter_map(|e| self.get_encoder(*e).ok());
            let first = possible.flat_map(|e| all.filter_crtcs(e.possible_crtcs())).next();
            if let Some(crtc) = current.or(first) {
                return Ok(Some((c.handle(), crtc, mode)));
            }
        }
        Ok(None)
    }

    fn frame(&self, size: (u32, u32)) -> Result<Frame> {
        let buffer = self.create_dumb_buffer(size, DrmFourcc::Xrgb8888, 32)?;
        let rest = || {
            let id = self.add_framebuffer(&buffer, 24, 32)?;
            // A few bytes that stay, each time a monitor is set up.
            match self.map_dumb_buffer(Box::leak(Box::new(buffer))) {
                Ok(pixels) => Ok((id, pixels)),
                Err(e) => {
                    let _ = self.destroy_framebuffer(id);
                    Err(e)
                }
            }
        };
        match rest() {
            Ok((id, mut pixels)) => {
                pixels.fill(0);
                Ok(Frame { buffer, pixels, id })
            }
            Err(e) => {
                let _ = self.destroy_dumb_buffer(buffer);
                Err(e)
            }
        }
    }

    fn start(&self, (connector, crtc, mode): Choice) -> Result<Monitor> {
        let size = (mode.size().0 as u32, mode.size().1 as u32);
        let first = self.frame(size)?;
        let showing = first.id;
        let frames = vec![first];
        let mut m = Monitor {
            connector,
            crtc,
            mode,
            frames,
            seen: 0,
            showing,
            drawn: None,
            old: vec![],
            changing: false,
            pointer: None,
        };
        match self.frame(size).map(|f| m.frames.push(f)).and_then(|_| self.light(&m)) {
            Ok(()) => {
                // Another session may have left one.
                let _ = self.point(&mut m, None);
                Ok(m)
            }
            Err(e) => {
                self.stop(m);
                Err(e)
            }
        }
    }

    /// Turn on this monitor, and no other.
    fn light(&self, m: &Monitor) -> Result<()> {
        for c in self.resource_handles()?.crtcs() {
            if *c != m.crtc && self.get_crtc(*c)?.mode().is_some() {
                self.set_crtc(*c, None, (0, 0), &[], None)?;
            }
        }
        self.set_crtc(m.crtc, Some(m.showing), (0, 0), &[m.connector], Some(m.mode))
    }

    /// Change what a monitor shows. False if it can't right now.
    fn change(&self, m: &mut Monitor, id: framebuffer::Handle, drawn: bool) -> Result<bool> {
        match self.page_flip(m.crtc, id, PageFlipFlags::EVENT, None) {
            Ok(()) => m.changing = true,
            // Lost it this very moment. The news is on its way.
            Err(e) if e.raw_os_error() == Some(libc::EACCES) => return Ok(false),
            // It was off, or can't do that.
            Err(_) => self.set_crtc(m.crtc, Some(id), (0, 0), &[m.connector], Some(m.mode))?,
        }
        m.showing = id;
        m.old.extend(std::mem::replace(&mut m.drawn, drawn.then_some(id)));
        if !m.changing {
            self.changed(m);
        }
        Ok(true)
    }

    /// The last change can be seen.
    fn changed(&self, m: &mut Monitor) {
        m.changing = false;
        m.old.drain(..).for_each(|id| drop(self.destroy_framebuffer(id)));
    }

    /// The longest side of a pointer that the card can show.
    fn largest_pointer(&self) -> u32 {
        let side = |c| self.get_driver_capability(c).ok().filter(|s| *s > 0).unwrap_or(64) as u32;
        side(DriverCapability::CursorWidth).min(side(DriverCapability::CursorHeight))
    }

    /// Show this as the pointer, or none. These old calls work with every driver,
    /// and unlike newer ones they needn't wait for the next picture.
    #[allow(deprecated)]
    fn point(&self, m: &mut Monitor, look: Option<&Pointer>) -> Result<()> {
        let Some(p) = look else {
            self.set_cursor(m.crtc, None::<&DumbBuffer>)?;
            m.pointer.take().map(|b| self.destroy_dumb_buffer(b));
            return Ok(());
        };
        let side = self.largest_pointer();
        if p.width == 0 || p.width > side || p.height > side || p.pixels.len() != (p.width * p.height) as usize {
            return Err(Error::other("the pointer has a wrong size"));
        }
        let mut buffer = self.create_dumb_buffer((side, side), DrmFourcc::Argb8888, 32)?;
        let result = (|| {
            // The call has no place for anything else.
            if buffer.pitch() != side * 4 {
                return Err(ErrorKind::Unsupported.into());
            }
            let mut to = self.map_dumb_buffer(&mut buffer)?;
            to.fill(0);
            for (row, from) in to.chunks_mut(side as usize * 4).zip(p.pixels.chunks(p.width as usize)) {
                row.chunks_mut(4).zip(from).for_each(|(to, p)| to.copy_from_slice(&p.to_le_bytes()));
            }
            drop(to);
            self.set_cursor2(m.crtc, Some(&buffer), (p.hot.0 as i32, p.hot.1 as i32))
        })();
        let old = match result {
            Ok(()) => m.pointer.replace(buffer),
            Err(_) => Some(buffer),
        };
        old.map(|b| self.destroy_dumb_buffer(b));
        result
    }

    fn stop(&self, mut m: Monitor) {
        let _ = self.point(&mut m, None);
        m.pointer.take().map(|b| self.destroy_dumb_buffer(b));
        m.old.into_iter().chain(m.drawn).for_each(|id| drop(self.destroy_framebuffer(id)));
        for f in m.frames {
            let _ = self.destroy_framebuffer(f.id);
            drop(f.pixels);
            let _ = self.destroy_dumb_buffer(f.buffer);
        }
    }
}

/// What the pointer looks like: 0xAARRGGBB, premultiplied.
pub struct Pointer {
    pub width: u32,
    pub height: u32,
    /// The point in it that points.
    pub hot: (u32, u32),
    pub pixels: Vec<u32>,
}

pub struct Console {
    devices: Rc<RefCell<Devices>>,
    turns: Rc<RefCell<Vec<SeatEvent>>>,
    /// Whether it is our turn.
    here: bool,
    input: Libinput,
    changes: udev::MonitorSocket,
    card: Option<Card>,
    monitor: Option<Monitor>,
    wanted: Option<String>,
    /// The corner of the pointer relative to where it points, and where that is.
    hot: (i32, i32),
    at: (i32, i32),
}

impl Console {
    /// Take the screen and input. If there are several monitors, use the one with
    /// this name, such as `HDMI-A-1`. There may be none yet.
    pub fn open(monitor: Option<String>) -> Result<Console> {
        let turns = Rc::new(RefCell::new(vec![]));
        let heard = turns.clone();
        let mut seat = Seat::open(move |_, e| heard.borrow_mut().push(e))
            .map_err(|e| other("no access to the screen. Start this from a greeter or a text console", e))?;
        // It is our turn once the seat says so.
        while !matches!(turns.borrow().last(), Some(SeatEvent::Enable)) {
            if seat.dispatch(PATIENCE.as_millis() as i32).map_err(|e| other("seat", e))? == 0 {
                return Err(Error::new(ErrorKind::TimedOut, "another session has the screen"));
            }
        }
        turns.borrow_mut().clear();
        let name = seat.name().to_string();
        let devices = Rc::new(RefCell::new(Devices { seat, open: HashMap::new() }));
        let mut input = Libinput::new_with_udev(Access(devices.clone()));
        input.udev_assign_seat(&name).map_err(|_| Error::other("no access to keyboards and mice"))?;
        // Before looking for monitors, to miss none.
        let changes = udev::MonitorBuilder::new()?.match_subsystem("drm")?.listen()?;
        let mut c = Console {
            devices,
            turns,
            here: true,
            input,
            changes,
            card: None,
            monitor: None,
            wanted: monitor,
            hot: (0, 0),
            at: (0, 0),
        };
        c.find_monitor()?;
        if c.card.is_none() {
            return Err(Error::new(ErrorKind::NotFound, "there is no graphics card that can show something"));
        }
        Ok(c)
    }

    /// Of the monitor, in pixels. None if there is no monitor.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.monitor.as_ref().map(|m| (m.mode.size().0 as u32, m.mode.size().1 as u32))
    }

    /// Whether [`Console::show`] would show something now.
    pub fn can_show(&self) -> bool {
        self.here && self.monitor.as_ref().is_some_and(|m| !m.changing)
    }

    /// Show a picture of this size that begins at a word of the memory. It is a
    /// copy. What doesn't fit isn't shown.
    pub fn show(&mut self, memory: &SharedMemory, start: usize, (w, h): (u32, u32)) -> Result<()> {
        let (true, Some(card), Some(m)) = (self.can_show(), &self.card, &mut self.monitor) else { return Ok(()) };
        let next = 1 - m.seen;
        let frame = &mut m.frames[next];
        let pitch = frame.buffer.pitch() as usize;
        let (across, down) = (w.min(m.mode.size().0 as u32) as usize, h.min(m.mode.size().1 as u32) as usize);
        for (y, row) in frame.pixels.chunks_mut(pitch).take(down).enumerate() {
            // Memory of a graphics card starts at a page, and rows at a pixel.
            let (_, row, _) = unsafe { row.align_to_mut::<u32>() };
            memory.copy_out(start + y * w as usize, &mut row[..across]);
        }
        let id = frame.id;
        if card.change(m, id, false)? {
            m.seen = next;
        }
        Ok(())
    }

    /// Show memory of the graphics card as it is, which has the monitor's size.
    /// The card may still be drawing there. Nothing should change there until
    /// something else is shown, and that is when [`Console::can_show`] again.
    pub fn show_drawn(&mut self, memory: &GraphicsMemory) -> Result<()> {
        let (true, Some(card), Some(m)) = (self.can_show(), &self.card, &mut self.monitor) else { return Ok(()) };
        let handle = card.prime_fd_to_buffer(memory.raw_handle().as_fd())?;
        // The framebuffer keeps the memory.
        let id = card.add_framebuffer(&Drawn(handle, memory.layout()), 24, 32);
        let _ = card.close_buffer(handle);
        let id = id?;
        let changed = card.change(m, id, true);
        if !matches!(changed, Ok(true)) {
            let _ = card.destroy_framebuffer(id);
        }
        changed.map(drop)
    }

    /// The longest side of a pointer for [`Console::set_pointer`]. Zero if there
    /// can't be one now.
    pub fn largest_pointer(&self) -> u32 {
        self.card.as_ref().filter(|_| self.monitor.is_some()).map_or(0, Card::largest_pointer)
    }

    /// Let the graphics card show a pointer over everything else, or none. It is
    /// gone after [`Event::Screen`]. Does nothing if it isn't our turn.
    pub fn set_pointer(&mut self, look: Option<&Pointer>) -> Result<()> {
        let (true, Some(card), Some(m)) = (self.here, &self.card, &mut self.monitor) else { return Ok(()) };
        self.hot = look.map_or((0, 0), |p| (p.hot.0 as i32, p.hot.1 as i32));
        not_lost(card.point(m, look))?;
        self.place_pointer()
    }

    /// Put it somewhere else, at once.
    pub fn move_pointer(&mut self, to: (i32, i32)) -> Result<()> {
        if std::mem::replace(&mut self.at, to) == to {
            return Ok(());
        }
        self.place_pointer()
    }

    #[allow(deprecated)]
    fn place_pointer(&self) -> Result<()> {
        match (&self.card, &self.monitor) {
            (Some(card), Some(m)) if self.here && m.pointer.is_some() => {
                not_lost(card.move_cursor(m.crtc, (self.at.0 - self.hot.0, self.at.1 - self.hot.1)))
            }
            _ => Ok(()),
        }
    }

    /// The graphics card that the monitor is connected to, for drawing.
    pub fn render_device(&self) -> Result<RenderDevice> {
        let card = self.card.as_ref().ok_or(ErrorKind::NotFound)?;
        let number = std::fs::File::from(card.0.try_clone()?).metadata()?.rdev();
        let about = format!("/sys/dev/char/{}:{}/device/drm", libc::major(number), libc::minor(number));
        for f in std::fs::read_dir(about)?.flatten() {
            if f.file_name().as_encoded_bytes().starts_with(b"renderD") {
                return RenderDevice::usable(&Path::new("/dev/dri").join(f.file_name()));
            }
        }
        Err(Error::new(ErrorKind::NotFound, "it only shows pictures"))
    }

    /// Give another session its turn, by the number of its text console.
    pub fn switch_to(&mut self, number: u32) {
        let _ = self.devices.borrow_mut().seat.switch_session(number as i32);
    }

    /// What to wait for before [`Console::events`].
    pub fn sources(&self) -> Result<Vec<impl crate::Source>> {
        let seat = self.devices.borrow_mut().seat.get_fd().map_err(|e| other("seat", e))?.as_raw_fd();
        let mut all = vec![Fd(seat), Fd(self.input.as_fd().as_raw_fd()), Fd(self.changes.as_fd().as_raw_fd())];
        all.extend(self.card.iter().map(|c| Fd(c.0.as_raw_fd())));
        Ok(all)
    }

    /// What happened since the last time.
    pub fn events(&mut self) -> Result<Vec<Event>> {
        let mut events = vec![];
        self.devices.borrow_mut().seat.dispatch(0).map_err(|e| other("seat", e))?;
        for turn in self.turns.take() {
            match turn {
                SeatEvent::Disable => {
                    self.here = false;
                    self.input.suspend();
                    // Text consoles don't know of it. This may be too late.
                    if let (Some(card), Some(m)) = (&self.card, &mut self.monitor) {
                        let _ = card.point(m, None);
                    }
                    let _ = self.devices.borrow_mut().seat.disable();
                    events.push(Event::Away);
                }
                SeatEvent::Enable => {
                    self.here = true;
                    self.input.resume().map_err(|_| Error::other("can't use keyboards and mice again"))?;
                    if let (Some(card), Some(m)) = (&self.card, &mut self.monitor) {
                        card.changed(m);
                    }
                    // Monitors may have come and gone.
                    if !self.find_monitor()? {
                        if let (Some(card), Some(m)) = (&self.card, &self.monitor) {
                            card.light(m)?;
                        }
                    }
                    events.extend([Event::Back, Event::Screen]);
                }
            }
        }
        if let (Some(card), Some(m)) = (&self.card, &mut self.monitor) {
            if crate::wait(&[Wait::read(&Fd(card.0.as_raw_fd()))], Some(Duration::ZERO))?[0] {
                for e in card.receive_events()? {
                    if matches!(e, drm::control::Event::PageFlip(f) if f.crtc == m.crtc) {
                        card.changed(m);
                    }
                }
            }
        }
        // All of them at once, since there are several for one cable.
        if self.changes.iter().count() > 0 && self.here && self.find_monitor()? {
            events.push(Event::Screen);
        }
        self.input.dispatch()?;
        for e in &mut self.input {
            translate(e, &mut events);
        }
        Ok(events)
    }

    /// Use the right monitor. True if that is another one now, or another size.
    fn find_monitor(&mut self) -> Result<bool> {
        if let Some(card) = &self.card {
            let choice = card.choose(self.wanted.as_deref());
            if let Ok(Some(new)) = choice {
                if self.monitor.as_ref().is_some_and(|m| (m.connector, m.mode) == (new.0, new.2)) {
                    return Ok(false);
                }
                let old = self.monitor.take();
                self.monitor = Some(card.start(new)?);
                old.into_iter().for_each(|m| card.stop(m));
                return Ok(true);
            }
        }
        // Another card may have one.
        let mut cards: Vec<PathBuf> =
            std::fs::read_dir("/dev/dri").map(|all| all.flatten().map(|f| f.path()).collect()).unwrap_or_default();
        cards.retain(|p| p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"card")));
        cards.sort();
        let had = self.monitor.is_some();
        self.let_go();
        let mut spare = None;
        for path in cards {
            let Ok(fd) = self.devices.borrow_mut().open(&path) else { continue };
            let card = Card(fd);
            match card.choose(self.wanted.as_deref()) {
                Ok(Some(new)) => match card.start(new) {
                    Ok(m) => {
                        (self.card, self.monitor) = (Some(card), Some(m));
                        break;
                    }
                    Err(e) => {
                        eprintln!("{}: {e}", path.display());
                        self.devices.borrow_mut().close(card.0);
                    }
                },
                // It has places for monitors, but none is there.
                Ok(None) if spare.is_none() => spare = Some(card),
                _ => self.devices.borrow_mut().close(card.0),
            }
        }
        match self.card {
            None => self.card = spare,
            Some(_) => spare.into_iter().for_each(|c| self.devices.borrow_mut().close(c.0)),
        }
        Ok(had || self.monitor.is_some())
    }

    fn let_go(&mut self) {
        if let Some(card) = self.card.take() {
            self.monitor.take().into_iter().for_each(|m| card.stop(m));
            self.devices.borrow_mut().close(card.0);
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.let_go();
        self.input.suspend();
    }
}

fn translate(event: input::Event, to: &mut Vec<Event>) {
    let mut scroll = |e: &dyn Fn(Axis) -> f64, scale: f64| {
        to.push(Event::Scroll { x: e(Axis::Horizontal) * scale, y: e(Axis::Vertical) * scale })
    };
    match event {
        input::Event::Device(DeviceEvent::Added(e)) => {
            let mut device = e.device();
            // A touchpad.
            if device.config_tap_finger_count() > 0 {
                let _ = device.config_tap_set_enabled(true);
                let _ = device.config_scroll_set_natural_scroll_enabled(true);
            }
        }
        input::Event::Keyboard(KeyboardEvent::Key(e)) => {
            to.push(Event::Key { code: e.key(), pressed: e.key_state() == KeyState::Pressed })
        }
        input::Event::Pointer(e) => match e {
            PointerEvent::Motion(e) => to.push(Event::Move { x: e.dx(), y: e.dy() }),
            PointerEvent::MotionAbsolute(e) => {
                to.push(Event::MoveTo { x: e.absolute_x_transformed(1), y: e.absolute_y_transformed(1) })
            }
            PointerEvent::Button(e) => {
                let button = match e.button() {
                    0x110 => 1,
                    0x111 => 3,
                    0x112 => 2,
                    _ => return,
                };
                to.push(Event::Button { button, pressed: e.button_state() == ButtonState::Pressed });
            }
            PointerEvent::ScrollWheel(e) => scroll(&|a| if e.has_axis(a) { e.scroll_value_v120(a) } else { 0.0 }, 1.0),
            PointerEvent::ScrollFinger(e) => {
                scroll(&|a| if e.has_axis(a) { e.scroll_value(a) } else { 0.0 }, 120.0 / PER_NOTCH)
            }
            PointerEvent::ScrollContinuous(e) => {
                scroll(&|a| if e.has_axis(a) { e.scroll_value(a) } else { 0.0 }, 120.0 / PER_NOTCH)
            }
            _ => {}
        },
        _ => {}
    }
}
