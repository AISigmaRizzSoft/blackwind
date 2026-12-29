// SPDX-License-Identifier: MIT
//! Windows for BlackWind's own components: the shell, the greeter and tests.
//!
//! Each program using this is an interface layer of its own, with memory no
//! other layer can touch. It needs the `layer` grant in the session file.
//! Ordinary apps go through the Wayland, X11 and win32 layers instead.
//!
//! This crate is only the interface. The rest is in `libbw_native.so`, from the folder `shared`.
#![recursion_limit = "512"]
pub mod abi;

use bw_abi::{In, Keep, Keepsake, Kept, Out, State, Wired};
use bwbus::{map, Bus};
use bwos::gpu::GraphicsMemory;
use bwos::{wait, Elsewhere, Handle, Source, Wait};
pub use bwwm::monitors;
pub use bwwm::{
    Area, Event, Inlay, Kind, Level, Order, Paste, Place, Popup, Record, Shape, Shell, BOTTOM, CAPS_LOCK, LEFT,
    MAXIMIZED, MAX_SIZE, NUM_LOCK, RIGHT, SCROLL_LOCK, TOP,
};
use std::any::Any;
use std::io::Result;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::time::Duration;

pub struct Display {
    /// In the shared library
    raw: *mut (),
    source: Elsewhere,
}

impl Drop for Display {
    fn drop(&mut self) {
        (abi::functions().drop_display)(self.raw)
    }
}

/// The next version of the program goes on with the same windows. [`Display::next_event`] and [`Display::next_paste`] must
/// have nothing more, and graphics memory can't be kept yet.
impl Keep for Display {
    fn write(&self, out: &mut Out) -> State {
        (abi::functions().keep_display)(self.raw).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let new = resume(abi::functions().resume_display, state, from)?;
        Ok(Display { raw: new.raw, source: Elsewhere::new(new.source) })
    }
}

fn resume(
    with: extern "C" fn(Kept) -> bw_abi::Outcome<abi::New>,
    state: &State,
    from: &mut In,
) -> std::result::Result<abi::New, String> {
    with(Kept::read(state, from)?).result().map_err(|e| e.to_string())
}

impl Display {
    pub fn open(bus: &mut Bus) -> Result<Display> {
        let (_, handles) = bus.call("compositor", "connect-layer", map([]), &[])?;
        let handles = handles.into_iter().map(Handle::into_number).collect();
        let new = (abi::functions().new_display)(handles).result()?;
        Ok(Display { raw: new.raw, source: Elsewhere::new(new.source) })
    }

    /// Everything about a window, for layers that serve apps. Changes show with
    /// the next [`Display::draw`]. The size and buffer aren't theirs to change.
    pub fn record_mut(&mut self, window: u32) -> Result<RecordMut<'_>> {
        Ok(RecordMut { record: self.record(window)?, display: self, window })
    }

    /// Show new content: `width * height` pixels, 0xRRGGBB. Returns false and
    /// does nothing if the previous frame isn't on screen yet. Try again after
    /// [`Event::Presented`].
    pub fn draw(&mut self, window: u32, pixels: &[u32]) -> Result<bool> {
        self.draw_with(window, None, pixels, None, None)
    }

    /// The same for a part, if the window has been drawn with this size before.
    /// The rest stays as it is. There may be a picture in graphics memory on top,
    /// with something to keep for as long as that one shows.
    pub fn draw_part(
        &mut self,
        window: u32,
        part: Area,
        pixels: &[u32],
        inlay: Option<(Inlay, Rc<dyn Any>)>,
    ) -> Result<bool> {
        let (inlay, used) = inlay.map(|(i, used)| (i, Keepsake::strong(used))).unzip();
        self.draw_with(window, Some(part), pixels, inlay, used)
    }

    /// The same, but only the inlay is new.
    pub fn draw_inlay(&mut self, window: u32, (inlay, used): (Inlay, Rc<dyn Any>)) -> Result<bool> {
        self.show_inlay(window, inlay, Keepsake::strong(used))
    }

    /// See [`bwwm::Client::lend`].
    pub fn lend(&mut self, memory: &Rc<GraphicsMemory>) -> Result<Option<u32>> {
        // The keepsake makes sure that nothing else gets this address meanwhile.
        let at = Rc::as_ptr(memory) as usize;
        match self.lent(at) {
            Some(n) => Ok(Some(n)),
            None => self.lend_new(at, &memory.to_send()?, memory.layout(), Keepsake::weak(memory)),
        }
    }

    /// Wakes when there may be events.
    pub fn source(&self) -> &dyn Source {
        &self.source
    }

    /// Sleep until there may be events or bus calls.
    pub fn wait(&self, bus: &Bus) -> Result<()> {
        self.wait_for(bus, None)
    }

    /// The same, but at most this long.
    pub fn wait_for(&self, bus: &Bus, time: Option<Duration>) -> Result<()> {
        self.wait_with(bus, vec![], time)
    }

    /// The same, but for these things too.
    pub fn wait_with(&self, bus: &Bus, more: Vec<Wait>, time: Option<Duration>) -> Result<()> {
        let all: Vec<Wait> = more.into_iter().chain([Wait::read(&self.source), Wait::read(bus.source())]).collect();
        wait(&all, time).map(|_| ())
    }
}

/// A window's record. What was changed counts once this is gone.
pub struct RecordMut<'a> {
    display: &'a mut Display,
    window: u32,
    record: Record,
}

impl Deref for RecordMut<'_> {
    type Target = Record;
    fn deref(&self) -> &Record {
        &self.record
    }
}

impl DerefMut for RecordMut<'_> {
    fn deref_mut(&mut self) -> &mut Record {
        &mut self.record
    }
}

impl Drop for RecordMut<'_> {
    fn drop(&mut self) {
        // The window was there when this was made, and nobody else had the display since.
        let _ = self.display.set_record(self.window, &self.record);
    }
}

/// Data on its way to other apps, without waiting for them.
pub struct Outgoing {
    /// In the shared library
    raw: *mut (),
    full: Vec<Elsewhere>,
}

impl Default for Outgoing {
    fn default() -> Self {
        Outgoing { raw: (abi::functions().new_outgoing)(), full: vec![] }
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        (abi::functions().drop_outgoing)(self.raw)
    }
}

impl Keep for Outgoing {
    fn write(&self, out: &mut Out) -> State {
        (abi::functions().keep_outgoing)(self.raw).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let mut new = Outgoing { raw: resume(abi::functions().resume_outgoing, state, from)?.raw, full: vec![] };
        new.look();
        Ok(new)
    }
}

impl Outgoing {
    pub fn send(&mut self, to: Handle, data: Rc<Vec<u8>>) {
        self.send_kept(to, &data, Keepsake::strong(data.clone()));
        self.look();
    }

    /// Send as much as possible now.
    pub fn go_on(&mut self) {
        self.send_more();
        self.look();
    }

    fn look(&mut self) {
        self.full = self.sources().into_iter().map(Elsewhere::new).collect();
    }

    pub fn waits(&self) -> impl Iterator<Item = Wait<'_>> {
        self.full.iter().map(|source| Wait { source, readable: false, writable: true })
    }
}

/// Data on its way to us.
pub struct Incoming {
    raw: *mut (),
    source: Elsewhere,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        (abi::functions().drop_incoming)(self.raw)
    }
}

impl Keep for Incoming {
    fn write(&self, out: &mut Out) -> State {
        (abi::functions().keep_incoming)(self.raw).write(out)
    }
    fn read(state: &State, from: &mut In) -> std::result::Result<Self, String> {
        let new = resume(abi::functions().resume_incoming, state, from)?;
        Ok(Incoming { raw: new.raw, source: Elsewhere::new(new.source) })
    }
}

impl Incoming {
    /// More than `limit` is cut off. The handle goes to whoever has the data.
    pub fn new(limit: usize) -> Result<(Incoming, Handle)> {
        let new = (abi::functions().new_incoming)(limit).result()?;
        Ok((Incoming { raw: new.raw, source: Elsewhere::new(new.source) }, Handle::keep(new.given)))
    }

    pub fn wait(&self) -> Wait<'_> {
        Wait::read(&self.source)
    }
}
