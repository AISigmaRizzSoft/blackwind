// SPDX-License-Identifier: MIT
//! The computer's own screen, keyboard and mouse, for a program that has them
//! to itself. Linux: logind or seatd through libseat, KMS and libinput.
//!
//! Other sessions can take turns, such as a text console after Ctrl+Alt+F3. Then
//! this has no screen and no input until it is back.
use crate::gpu::{GraphicsMemory, Layout, RenderDevice};
use crate::{SharedMemory, Touch, Wait};
use drm::buffer::{self, Buffer, DrmFourcc};
use drm::control::dumbbuffer::{DumbBuffer, DumbMapping};
use drm::control::{connector, crtc, framebuffer, Device as _, Mode, ModeTypeFlags, PageFlipFlags};
use drm::{Device as _, DriverCapability};
use input::event::gesture::{
    GestureEndEvent, GestureEventCoordinates, GestureEventTrait, GestureHoldEvent, GesturePinchEvent,
    GesturePinchEventTrait, GestureSwipeEvent,
};
use input::event::keyboard::{KeyState, KeyboardEventTrait};
use input::event::pointer::{Axis, ButtonState, PointerScrollEvent};
use input::event::{DeviceEvent, EventTrait, GestureEvent, KeyboardEvent, PointerEvent};
use input::{Device, DeviceCapability, Led, Libinput, LibinputInterface};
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
    /// The mouse moved by this much. Raw is without acceleration.
    Move {
        x: f64,
        y: f64,
        raw: (f64, f64),
    },
    /// Something that points at places did, from 0 to 1 across a monitor.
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
    /// This many fingers began to do something on a touchpad.
    Began {
        touch: Touch,
        fingers: u32,
    },
    /// They went on by this much, as with [`Event::Move`].
    Went {
        x: f64,
        y: f64,
        raw: (f64, f64),
        /// Only if they pinch: how far apart they are compared to the beginning, and by how many degrees they turned
        /// clockwise since the last time.
        pinch: Option<(f64, f64)>,
    },
    /// They are done, or it was something else after all.
    Ended {
        cancelled: bool,
    },
    /// Another session has the screen and input. Nothing is held any more.
    Away,
    /// This one has them again.
    Back,
    /// [`Console::monitors`] may be different, and what they show is gone.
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
    name: String,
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
    pointer: Option<Arrow>,
    /// Its place on the whole screen.
    at: (i32, i32),
}

/// The pointer in the card's memory.
struct Arrow {
    buffer: DumbBuffer,
    size: (i32, i32),
    hot: (i32, i32),
    /// Whether it is on this monitor.
    seen: bool,
}

/// A monitor and what to show on it, before anything is set up.
#[derive(Clone, PartialEq)]
struct Choice {
    name: String,
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: Mode,
}

/// A monitor that is connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Such as `HDMI-A-1`.
    pub name: String,
    /// The size that it likes best.
    pub size: (u32, u32),
}

fn size_of_mode(mode: &Mode) -> (u32, u32) {
    (mode.size().0 as u32, mode.size().1 as u32)
}

/// Give each a different one of those that it can have, the first ones first, and
/// as many as possible. It likes what comes first in its list best.
fn share_out<T: Copy + PartialEq>(can: &[Vec<T>]) -> Vec<Option<T>> {
    fn find<T: Copy + PartialEq>(can: &[Vec<T>], i: usize, has: &mut [Option<T>], tried: &mut Vec<T>) -> bool {
        for c in &can[i] {
            if tried.contains(c) {
                continue;
            }
            tried.push(*c);
            // The one that has it may be fine with another one.
            let owner = has.iter().position(|h| *h == Some(*c));
            if owner.is_none_or(|o| find(can, o, has, tried)) {
                has[i] = Some(*c);
                return true;
            }
        }
        false
    }
    let mut has = vec![None; can.len()];
    for i in 0..can.len() {
        find(can, i, &mut has, &mut vec![]);
    }
    has
}

pub fn name_of(c: &connector::Info) -> String {
    format!("{}-{}", c.interface().as_str(), c.interface_id())
}

impl Card {
    /// The monitors that are connected.
    fn find(&self) -> Result<Vec<(Found, connector::Info, Mode)>> {
        let mut found = vec![];
        for c in self.resource_handles()?.connectors() {
            let c = self.get_connector(*c, true)?;
            if c.state() != connector::State::Connected || c.modes().is_empty() {
                continue;
            }
            let preferred = c.modes().iter().find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED));
            let mode = *preferred.unwrap_or(&c.modes()[0]);
            found.push((Found { name: name_of(&c), size: size_of_mode(&mode) }, c, mode));
        }
        Ok(found)
    }

    /// How to show something on these. The card may not be able to do it for all.
    fn choose<'a>(&self, wanted: impl Iterator<Item = &'a (Found, connector::Info, Mode)>) -> Result<Vec<Choice>> {
        let all = self.resource_handles()?;
        let wanted: Vec<_> = wanted.collect();
        let can = |c: &connector::Info| {
            // The one it uses already avoids a flicker.
            let current = c.current_encoder().and_then(|e| self.get_encoder(e).ok()).and_then(|e| e.crtc());
            let possible = c.encoders().iter().filter_map(|e| self.get_encoder(*e).ok());
            let mut list: Vec<_> = current.into_iter().collect();
            for crtc in possible.flat_map(|e| all.filter_crtcs(e.possible_crtcs())) {
                if !list.contains(&crtc) {
                    list.push(crtc);
                }
            }
            list
        };
        let shared = share_out(&wanted.iter().map(|w| can(&w.1)).collect::<Vec<_>>());
        let mut choices = vec![];
        for ((found, connector, mode), crtc) in wanted.into_iter().zip(shared) {
            match crtc {
                Some(crtc) => {
                    choices.push(Choice { name: found.name.clone(), connector: connector.handle(), crtc, mode: *mode })
                }
                None => eprintln!("{}: the graphics card can't show something on so many monitors", found.name),
            }
        }
        Ok(choices)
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

    fn start(&self, choice: Choice) -> Result<Monitor> {
        let Choice { name, connector, crtc, mode } = choice;
        let size = size_of_mode(&mode);
        let first = self.frame(size)?;
        let showing = first.id;
        let frames = vec![first];
        let mut m = Monitor {
            name,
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
            at: (0, 0),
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

    /// Turn off all that aren't among these.
    fn dark(&self, except: &[crtc::Handle]) -> Result<()> {
        for c in self.resource_handles()?.crtcs() {
            if !except.contains(c) && self.get_crtc(*c)?.mode().is_some() {
                self.set_crtc(*c, None, (0, 0), &[], None)?;
            }
        }
        Ok(())
    }

    fn light(&self, m: &Monitor) -> Result<()> {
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
            m.pointer.take().map(|a| self.destroy_dumb_buffer(a.buffer));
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
            // Even if it isn't there now, to know whether this works.
            self.set_cursor2(m.crtc, Some(&buffer), (p.hot.0 as i32, p.hot.1 as i32))
        })();
        let old = match result {
            Ok(()) => {
                let (size, hot) = ((p.width as i32, p.height as i32), (p.hot.0 as i32, p.hot.1 as i32));
                m.pointer.replace(Arrow { buffer, size, hot, seen: true }).map(|a| a.buffer)
            }
            Err(_) => Some(buffer),
        };
        old.map(|b| self.destroy_dumb_buffer(b));
        result
    }

    /// Move the pointer to this place on the whole screen, if any of it is on this
    /// monitor.
    #[allow(deprecated)]
    fn place(&self, m: &mut Monitor, to: (i32, i32)) -> Result<()> {
        let (w, h) = size_of_mode(&m.mode);
        let Some(a) = &mut m.pointer else { return Ok(()) };
        let (x, y) = (to.0 - m.at.0 - a.hot.0, to.1 - m.at.1 - a.hot.1);
        let seen = x > -a.size.0 && y > -a.size.1 && x < w as i32 && y < h as i32;
        if std::mem::replace(&mut a.seen, seen) != seen {
            // First where, so that it isn't at the old place for a moment.
            if seen {
                self.move_cursor(m.crtc, (x, y))?;
                return self.set_cursor2(m.crtc, Some(&a.buffer), a.hot);
            }
            return self.set_cursor(m.crtc, None::<&DumbBuffer>);
        }
        if seen {
            self.move_cursor(m.crtc, (x, y))?;
        }
        Ok(())
    }

    fn stop(&self, mut m: Monitor) {
        let _ = self.point(&mut m, None);
        m.pointer.take().map(|a| self.destroy_dumb_buffer(a.buffer));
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
    /// Devices with keys, whose lights show this.
    keyboards: Vec<Device>,
    lights: Led,
    changes: udev::MonitorSocket,
    card: Option<Card>,
    /// Those that show something.
    monitors: Vec<Monitor>,
    /// All that are connected.
    found: Vec<Found>,
    /// If any of these is connected, others aren't used.
    only: Vec<String>,
    /// These are, but nobody wants to look at them.
    off: Vec<String>,
    /// Where the pointer is on the whole screen.
    at: (i32, i32),
}

impl Console {
    /// Take the screen and input. Names of monitors, such as `HDMI-A-1`, say which
    /// ones to use: only these if one of them is there, and not those that are off.
    /// There may be none yet.
    pub fn open(only: Vec<String>, off: Vec<String>) -> Result<Console> {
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
            keyboards: vec![],
            lights: Led::empty(),
            changes,
            card: None,
            monitors: vec![],
            found: vec![],
            only,
            off,
            at: (0, 0),
        };
        c.find_monitors()?;
        if c.card.is_none() {
            return Err(Error::new(ErrorKind::NotFound, "there is no graphics card that can show something"));
        }
        Ok(c)
    }

    /// Those that show something. Others count them in this order, until
    /// [`Event::Screen`].
    pub fn monitors(&self) -> Vec<Found> {
        self.monitors.iter().map(|m| Found { name: m.name.clone(), size: size_of_mode(&m.mode) }).collect()
    }

    /// All that are connected.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    /// Turn off the monitors with these names, and turn on the rest. If that would be
    /// none, all of them stay on. True if that changed something, like
    /// [`Event::Screen`].
    pub fn set_off(&mut self, off: Vec<String>) -> Result<bool> {
        self.off = off;
        // Otherwise it happens when it is our turn again.
        Ok(self.here && self.find_monitors()?)
    }

    /// Where a monitor is on the whole screen, for the pointer.
    pub fn set_place(&mut self, monitor: usize, at: (i32, i32)) -> Result<()> {
        if let Some(m) = self.monitors.get_mut(monitor) {
            m.at = at;
        }
        self.place_pointer()
    }

    /// Whether [`Console::show`] would show something now.
    pub fn can_show(&self, monitor: usize) -> bool {
        self.here && self.monitors.get(monitor).is_some_and(|m| !m.changing)
    }

    /// Show a part of a picture that begins at a word of the memory and has rows of
    /// this length. It is a copy. What doesn't fit isn't shown.
    pub fn show(
        &mut self,
        monitor: usize,
        memory: &SharedMemory,
        start: usize,
        stride: usize,
        (w, h): (u32, u32),
    ) -> Result<()> {
        let true = self.can_show(monitor) else { return Ok(()) };
        let (Some(card), Some(m)) = (&self.card, self.monitors.get_mut(monitor)) else { return Ok(()) };
        let next = 1 - m.seen;
        let frame = &mut m.frames[next];
        let pitch = frame.buffer.pitch() as usize;
        let size = size_of_mode(&m.mode);
        let (across, down) = (w.min(size.0) as usize, h.min(size.1) as usize);
        for (y, row) in frame.pixels.chunks_mut(pitch).take(down).enumerate() {
            // Memory of a graphics card starts at a page, and rows at a pixel.
            let (_, row, _) = unsafe { row.align_to_mut::<u32>() };
            memory.copy_out(start + y * stride, &mut row[..across]);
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
    pub fn show_drawn(&mut self, monitor: usize, memory: &GraphicsMemory) -> Result<()> {
        let true = self.can_show(monitor) else { return Ok(()) };
        let (Some(card), Some(m)) = (&self.card, self.monitors.get_mut(monitor)) else { return Ok(()) };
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
        self.card.as_ref().filter(|_| !self.monitors.is_empty()).map_or(0, Card::largest_pointer)
    }

    /// Let the graphics card show a pointer over everything else, or none. It is
    /// gone after [`Event::Screen`]. Does nothing if it isn't our turn.
    pub fn set_pointer(&mut self, look: Option<&Pointer>) -> Result<()> {
        if let (true, Some(card)) = (self.here, &self.card) {
            for m in &mut self.monitors {
                not_lost(card.point(m, look))?;
            }
        }
        self.place_pointer()
    }

    /// Put it somewhere else, at once.
    pub fn move_pointer(&mut self, to: (i32, i32)) -> Result<()> {
        if std::mem::replace(&mut self.at, to) == to {
            return Ok(());
        }
        self.place_pointer()
    }

    fn place_pointer(&mut self) -> Result<()> {
        if let (true, Some(card)) = (self.here, &self.card) {
            for m in &mut self.monitors {
                not_lost(card.place(m, self.at))?;
            }
        }
        Ok(())
    }

    /// The graphics card that the monitors are connected to, for drawing.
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
                    if let Some(card) = &self.card {
                        self.monitors.iter_mut().for_each(|m| drop(card.point(m, None)));
                    }
                    let _ = self.devices.borrow_mut().seat.disable();
                    events.push(Event::Away);
                }
                SeatEvent::Enable => {
                    self.here = true;
                    self.input.resume().map_err(|_| Error::other("can't use keyboards and mice again"))?;
                    if let Some(card) = &self.card {
                        self.monitors.iter_mut().for_each(|m| card.changed(m));
                    }
                    // Monitors may have come and gone, and the others show something else.
                    self.find_monitors()?;
                    if let Some(card) = &self.card {
                        card.dark(&self.monitors.iter().map(|m| m.crtc).collect::<Vec<_>>())?;
                        self.monitors.iter().try_for_each(|m| card.light(m))?;
                    }
                    events.extend([Event::Back, Event::Screen]);
                }
            }
        }
        if let Some(card) = &self.card {
            if crate::wait(&[Wait::read(&Fd(card.0.as_raw_fd()))], Some(Duration::ZERO))?[0] {
                for e in card.receive_events()? {
                    let drm::control::Event::PageFlip(f) = e else { continue };
                    self.monitors.iter_mut().filter(|m| m.crtc == f.crtc).for_each(|m| card.changed(m));
                }
            }
        }
        // All of them at once, since there are several for one cable.
        if self.changes.iter().count() > 0 && self.here && self.find_monitors()? {
            events.push(Event::Screen);
        }
        self.input.dispatch()?;
        for e in &mut self.input {
            match &e {
                input::Event::Device(DeviceEvent::Added(new)) => {
                    let mut device = new.device();
                    if device.has_capability(DeviceCapability::Keyboard) {
                        device.led_update(self.lights);
                        self.keyboards.push(device);
                    }
                }
                input::Event::Device(DeviceEvent::Removed(old)) => self.keyboards.retain(|k| *k != old.device()),
                _ => {}
            }
            translate(e, &mut events);
        }
        Ok(events)
    }

    /// Turn the lights of keyboards on or off, those that come later too.
    pub fn set_lights(&mut self, caps: bool, num: bool, scroll: bool) {
        self.lights = Led::empty();
        self.lights.set(Led::CAPSLOCK, caps);
        self.lights.set(Led::NUMLOCK, num);
        self.lights.set(Led::SCROLLLOCK, scroll);
        self.keyboards.iter_mut().for_each(|k| k.led_update(self.lights));
    }

    fn is_wanted(&self, found: &[(Found, connector::Info, Mode)]) -> Vec<bool> {
        let only = found.iter().any(|f| self.only.contains(&f.0.name));
        let may = |f: &Found| !only || self.only.contains(&f.name);
        let on = |f: &Found| may(f) && !self.off.contains(&f.name);
        // Somebody has to see how to turn them on again.
        let any = found.iter().any(|f| on(&f.0));
        found.iter().map(|f| if any { on(&f.0) } else { may(&f.0) }).collect()
    }

    /// Use the right monitors. True if something is different now.
    fn find_monitors(&mut self) -> Result<bool> {
        if let Some(card) = &self.card {
            let found = card.find().unwrap_or_default();
            if !found.is_empty() {
                let wanted = self.is_wanted(&found);
                return self.use_monitors(found, wanted);
            }
        }
        // Another card may have some.
        let mut paths: Vec<PathBuf> =
            std::fs::read_dir("/dev/dri").map(|all| all.flatten().map(|f| f.path()).collect()).unwrap_or_default();
        paths.retain(|p| p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"card")));
        paths.sort();
        let had = !self.found.is_empty();
        self.let_go();
        let mut cards = vec![];
        for path in paths {
            let Ok(fd) = self.devices.borrow_mut().open(&path) else { continue };
            let card = Card(fd);
            match card.find() {
                Ok(found) => cards.push((path, card, found)),
                // It only draws.
                Err(_) => self.devices.borrow_mut().close(card.0),
            }
        }
        // The one with the most monitors, or else one that has places for them.
        cards.sort_by_key(|c| std::cmp::Reverse(c.2.len()));
        for (path, card, found) in cards {
            if self.found.is_empty() {
                self.let_go();
                let wanted = self.is_wanted(&found);
                self.card = Some(card);
                if let Err(e) = self.use_monitors(found, wanted) {
                    eprintln!("{}: {e}", path.display());
                    self.let_go();
                }
                continue;
            }
            for f in found {
                eprintln!("{}: not used, since it is connected to another graphics card", f.0.name);
            }
            self.devices.borrow_mut().close(card.0);
        }
        Ok(had || !self.found.is_empty())
    }

    /// Show something on those that are wanted.
    fn use_monitors(&mut self, found: Vec<(Found, connector::Info, Mode)>, wanted: Vec<bool>) -> Result<bool> {
        let Some(card) = &self.card else { return Ok(false) };
        let choices = card.choose(found.iter().zip(wanted).filter(|(_, w)| *w).map(|(f, _)| f))?;
        let found: Vec<Found> = found.into_iter().map(|f| f.0).collect();
        let is_same = |m: &Monitor, c: &Choice| (m.connector, m.crtc, m.mode) == (c.connector, c.crtc, c.mode);
        let same =
            self.monitors.len() == choices.len() && self.monitors.iter().zip(&choices).all(|(m, c)| is_same(m, c));
        if same {
            return Ok(std::mem::replace(&mut self.found, found.clone()) != found);
        }
        card.dark(&choices.iter().map(|c| c.crtc).collect::<Vec<_>>())?;
        let mut old = std::mem::take(&mut self.monitors);
        let mut wrong = None;
        for c in choices {
            if let Some(i) = old.iter().position(|m| is_same(m, &c)) {
                self.monitors.push(old.swap_remove(i));
                continue;
            }
            let name = c.name.clone();
            match card.start(c) {
                Ok(m) => self.monitors.push(m),
                // The others may still work.
                Err(e) => wrong = Some(other(&name, e)),
            }
        }
        old.into_iter().for_each(|m| card.stop(m));
        match wrong {
            Some(e) if self.monitors.is_empty() => return Err(e),
            Some(e) => eprintln!("{e}"),
            None => {}
        }
        self.found = found;
        Ok(true)
    }

    fn let_go(&mut self) {
        if let Some(card) = self.card.take() {
            self.monitors.drain(..).for_each(|m| card.stop(m));
            self.found.clear();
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
            PointerEvent::Motion(e) => {
                let raw = (e.dx_unaccelerated(), e.dy_unaccelerated());
                to.push(Event::Move { x: e.dx(), y: e.dy(), raw })
            }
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
        input::Event::Gesture(e) => to.extend(gesture(e)),
        _ => {}
    }
}

fn gesture(event: GestureEvent) -> Option<Event> {
    let fingers = event.finger_count().max(0) as u32;
    let began = |touch| Some(Event::Began { touch, fingers });
    fn went(e: &impl GestureEventCoordinates, pinch: Option<(f64, f64)>) -> Option<Event> {
        Some(Event::Went { x: e.dx(), y: e.dy(), raw: (e.dx_unaccelerated(), e.dy_unaccelerated()), pinch })
    }
    fn ended(e: &impl GestureEndEvent) -> Option<Event> {
        Some(Event::Ended { cancelled: e.cancelled() })
    }
    match event {
        GestureEvent::Swipe(GestureSwipeEvent::Begin(_)) => began(Touch::Swipe),
        GestureEvent::Swipe(GestureSwipeEvent::Update(e)) => went(&e, None),
        GestureEvent::Swipe(GestureSwipeEvent::End(e)) => ended(&e),
        GestureEvent::Pinch(GesturePinchEvent::Begin(_)) => began(Touch::Pinch),
        GestureEvent::Pinch(GesturePinchEvent::Update(e)) => went(&e, Some((e.scale(), e.angle_delta()))),
        GestureEvent::Pinch(GesturePinchEvent::End(e)) => ended(&e),
        GestureEvent::Hold(GestureHoldEvent::Begin(_)) => began(Touch::Hold),
        GestureEvent::Hold(GestureHoldEvent::End(e)) => ended(&e),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::share_out;

    #[test]
    fn everyone_gets_one() {
        assert_eq!(share_out(&[vec![1, 2], vec![1]]), [Some(2), Some(1)]);
        assert_eq!(share_out(&[vec![1, 2, 3], vec![1, 2], vec![1]]), [Some(3), Some(2), Some(1)]);
        assert_eq!(share_out(&[vec![2, 1], vec![1, 2]]), [Some(2), Some(1)]);
        // Too many, so the last one is left out.
        assert_eq!(share_out(&[vec![1, 2], vec![2, 1], vec![1, 2]]), [Some(1), Some(2), None]);
        assert_eq!(share_out::<u8>(&[vec![]]), [None]);
    }
}
