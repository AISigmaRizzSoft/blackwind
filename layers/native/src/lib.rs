// SPDX-License-Identifier: MIT
//! Windows for BlackWind's own components: the shell, the greeter and tests.
//!
//! Each program using this is an interface layer of its own, with memory no
//! other layer can touch. It needs the `layer` grant in the session file.
//! Ordinary apps go through the Wayland, X11 and win32 layers instead.
mod streams;

use bwbus::{map, Bus};
use bwos::gpu::GraphicsMemory;
use bwos::{wait, Handle, SharedMemory, Wait};
use bwwm::changes::{catch_up, difference, write};
pub use bwwm::Area;
pub use bwwm::MAXIMIZED;
pub use bwwm::MAX_SIZE;
use bwwm::{Client, MAX_WINDOWS};
pub use bwwm::{Event, Inlay, Kind, Level, Order, Paste, Place, Popup, Record, Shape, Shell};
use std::any::Any;
use std::collections::BTreeSet;
use std::io::{Error, Result};
use std::rc::Rc;
use std::time::Duration;
pub use streams::{Incoming, Outgoing};

pub struct Display {
    client: Client,
    windows: Vec<Option<Window>>,
    /// Records of closed windows that can't be used yet.
    closing: BTreeSet<u32>,
    next_buffer: u32,
}

struct Window {
    record: Record,
    buffers: [(u32, SharedMemory); 2],
    /// Which buffer the record shows.
    front: usize,
    presented: bool,
    /// Whether the front buffer has a picture with this size, and where the other
    /// one is different if it has one too.
    drawn: bool,
    behind: Option<Area>,
    /// Buffers of the previous size, to give back after the next draw.
    old: Vec<u32>,
}

impl Display {
    pub fn open(bus: &mut Bus) -> Result<Display> {
        let (_, handles) = bus.call("compositor", "connect-layer", map([]), &[])?;
        Ok(Display { client: Client::new(handles)?, windows: vec![], closing: BTreeSet::new(), next_buffer: 0 })
    }

    fn buffers(&mut self, width: u32, height: u32) -> Result<[(u32, SharedMemory); 2]> {
        if width == 0 || height == 0 || width > MAX_SIZE || height > MAX_SIZE {
            return Err(Error::other("window size out of range"));
        }
        let mut buffer = || {
            self.next_buffer += 1;
            let memory = SharedMemory::create((width * height * 4) as usize)?;
            self.client.attach(self.next_buffer, &memory)?;
            Ok::<_, Error>((self.next_buffer, memory))
        };
        Ok([buffer()?, buffer()?])
    }

    /// Create a window. It appears after the first [`Display::draw`].
    pub fn create(&mut self, title: &str, width: u32, height: u32) -> Result<u32> {
        let free = |(i, w): (usize, &Option<Window>)| w.is_none() && !self.closing.contains(&(i as u32));
        let slot = self.windows.iter().enumerate().position(free).unwrap_or(self.windows.len());
        if slot == MAX_WINDOWS {
            return Err(Error::other("too many windows"));
        }
        let buffers = self.buffers(width, height)?;
        let record = Record { buffer: buffers[0].0, title: title.into(), ..Record::plain(width, height) };
        let window =
            Some(Window { record, buffers, front: 0, presented: true, drawn: false, behind: None, old: vec![] });
        if slot == self.windows.len() {
            self.windows.push(window);
        } else {
            self.windows[slot] = window;
        }
        Ok(slot as u32)
    }

    /// Make this a part of the desktop shell, or move it. Shows with the next
    /// [`Display::draw`]. Needs the `shell` grant.
    pub fn place(&mut self, window: u32, place: Shell) -> Result<()> {
        self.get(window)?.record.shell = Some(place);
        Ok(())
    }

    /// Everything about a window, for layers that serve apps. Changes show with
    /// the next [`Display::draw`]. The size and buffer aren't theirs to change.
    pub fn record(&mut self, window: u32) -> Result<&mut Record> {
        Ok(&mut self.get(window)?.record)
    }

    /// Pixels have transparency from now on: 0xAARRGGBB, premultiplied.
    pub fn set_transparent(&mut self, window: u32) -> Result<()> {
        self.get(window)?.record.alpha = true;
        Ok(())
    }

    fn get(&mut self, window: u32) -> Result<&mut Window> {
        let w = self.windows.get_mut(window as usize).and_then(Option::as_mut);
        w.ok_or_else(|| Error::other("no such window"))
    }

    /// Change the size. The next [`Display::draw`] must have the new one, and
    /// until then the old content stays.
    pub fn resize(&mut self, window: u32, width: u32, height: u32) -> Result<()> {
        let r = &self.get(window)?.record;
        if (r.width, r.height) == (width, height) {
            return Ok(());
        }
        let buffers = self.buffers(width, height)?;
        let w = self.get(window)?;
        w.old.extend(w.buffers.iter().map(|b| b.0));
        w.buffers = buffers;
        (w.drawn, w.behind) = (false, None);
        w.record = Record { width, height, geometry: Record::plain(width, height).geometry, ..w.record.clone() };
        w.record.input = w.record.geometry;
        Ok(())
    }

    /// Let the user drag the window. Only works while a button is down on it.
    pub fn start_move(&mut self, window: u32) -> Result<()> {
        self.client.start_move(window as usize)
    }

    /// The same for the size, by these edges.
    pub fn start_resize(&mut self, window: u32, edges: u32) -> Result<()> {
        self.client.start_resize(window as usize, edges)
    }

    /// Ask to be in these states. See [`bwwm::MAXIMIZED`] and the others.
    pub fn set_state(&mut self, window: u32, state: u32) -> Result<()> {
        self.client.set_state(window as usize, state)
    }

    /// Bring to the front with the keyboard, if this program has it already.
    pub fn activate(&mut self, window: u32) -> Result<()> {
        self.client.activate(window as usize)
    }

    pub fn order(&mut self, window: u32, order: Order) -> Result<()> {
        self.client.order(window as usize, order)
    }

    /// Whether [`Display::draw`] would show something now.
    pub fn is_ready(&self, window: u32) -> bool {
        self.windows.get(window as usize).and_then(Option::as_ref).is_some_and(|w| w.presented)
    }

    /// Show new content: `width * height` pixels, 0xRRGGBB. Returns false and
    /// does nothing if the previous frame isn't on screen yet. Try again after
    /// [`Event::Presented`].
    pub fn draw(&mut self, window: u32, pixels: &[u32]) -> Result<bool> {
        let r = &self.get(window)?.record;
        let all = Area { x: 0, y: 0, w: r.width, h: r.height };
        self.draw_part(window, all, pixels, None)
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
        let w = self.get(window)?;
        let fits = |at: u32, size: u32, all: u32| size > 0 && at.checked_add(size).is_some_and(|end| end <= all);
        let all = Area { x: 0, y: 0, w: w.record.width, h: w.record.height };
        if !fits(part.x, part.w, all.w) || !fits(part.y, part.h, all.h) || !w.drawn && part != all {
            return Err(Error::other("no such part"));
        }
        if pixels.len() != (part.w * part.h) as usize {
            return Err(Error::other("wrong number of pixels"));
        }
        if !w.presented {
            return Ok(false);
        }
        let width = w.record.width as usize;
        let changed = if w.drawn { difference(&w.buffers[w.front].1, width, part, pixels) } else { Some(all) };
        if let Some(c) = changed {
            w.front ^= 1;
            let (id, memory) = &w.buffers[w.front];
            if w.drawn {
                catch_up(&w.buffers[w.front ^ 1].1, memory, width, w.behind.unwrap_or(all));
            }
            write(memory, width, c, part, pixels);
            w.record.buffer = *id;
            w.record.content = w.record.content.wrapping_add(1);
            w.record.changed = c;
            (w.behind, w.drawn) = (w.drawn.then_some(c), true);
        }
        self.show(window, inlay)?;
        Ok(true)
    }

    /// The same, but only the inlay is new.
    pub fn draw_inlay(&mut self, window: u32, inlay: (Inlay, Rc<dyn Any>)) -> Result<bool> {
        if !self.get(window)?.presented {
            return Ok(false);
        }
        self.show(window, Some(inlay))?;
        Ok(true)
    }

    fn show(&mut self, window: u32, inlay: Option<(Inlay, Rc<dyn Any>)>) -> Result<()> {
        let w = self.get(window)?;
        w.record.serial = w.record.serial.wrapping_add(1);
        w.presented = false;
        w.record.inlay = inlay.as_ref().map(|i| i.0);
        let (record, old) = (w.record.clone(), std::mem::take(&mut w.old));
        self.client.write(window as usize, &record);
        self.client.keep(window as usize, record.serial, inlay.map(|i| i.1));
        self.client.commit(window as usize)?;
        old.into_iter().try_for_each(|b| self.client.detach(b))
    }

    /// See [`Client::lend`].
    pub fn lend(&mut self, memory: &Rc<GraphicsMemory>) -> Result<Option<u32>> {
        self.client.lend(memory)
    }

    pub fn destroy(&mut self, window: u32) -> Result<()> {
        if let Some(w) = self.windows.get_mut(window as usize).and_then(Option::take) {
            self.client.remove(window as usize)?;
            self.closing.insert(window);
            for id in w.buffers.iter().map(|b| b.0).chain(w.old) {
                self.client.detach(id)?;
            }
        }
        Ok(())
    }

    /// The next event. Call until None, then [`Display::wait`].
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        let event = self.client.next_event()?;
        if let Some(Event::Removed { window }) = event {
            self.closing.remove(&window);
        }
        if let Some(Event::Presented { window, serial }) = event {
            if let Some(Some(w)) = self.windows.get_mut(window as usize) {
                w.presented |= w.record.serial == serial;
            }
        }
        Ok(event)
    }

    // What can be copied, pasted and dragged. See [`Client`].

    pub fn offer(&self, kind: Kind, source: u32, formats: &[String]) -> Result<()> {
        self.client.offer(kind, source, formats)
    }

    pub fn formats(&self, kind: Kind, offer: u32) -> Option<Vec<String>> {
        self.client.formats(kind, offer)
    }

    pub fn paste(&self, offer: u32, format: &str, to: &Handle) -> Result<()> {
        self.client.paste(offer, format, to)
    }

    /// Look after [`Display::next_event`] has returned None.
    pub fn next_paste(&mut self) -> Option<Paste> {
        self.client.next_paste()
    }

    pub fn accept(&self, offer: u32, action: u32) -> Result<()> {
        self.client.accept(offer, action)
    }

    pub fn finish(&self, offer: u32, action: u32) -> Result<()> {
        self.client.finish(offer, action)
    }

    pub fn pointer(&self, shape: Shape) -> Result<()> {
        self.client.pointer(shape)
    }

    /// A picture for the pointer, `size.0 * size.1` pixels.
    pub fn pointer_image(&mut self, pixels: &[u32], size: (u32, u32), hot: (u32, u32)) -> Result<()> {
        self.next_buffer += 1;
        let memory = SharedMemory::create(pixels.len() * 4)?;
        memory.copy_in(0, pixels);
        self.client.attach(self.next_buffer, &memory)?;
        self.client.pointer_image(self.next_buffer, size, hot)?;
        self.client.detach(self.next_buffer)
    }

    /// Wakes when there may be events.
    pub fn source(&self) -> &dyn bwos::Source {
        self.client.source()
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
        let all: Vec<Wait> =
            more.into_iter().chain([Wait::read(self.client.source()), Wait::read(bus.source())]).collect();
        wait(&all, time).map(|_| ())
    }
}
