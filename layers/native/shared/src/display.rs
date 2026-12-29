// SPDX-License-Identifier: MIT
//! Windows for BlackWind's own components.
use bw_abi::Keepsake;
use bwos::gpu::Layout;
use bwos::{Handle, SharedMemory, Source};
use bwwm::changes::{catch_up, difference, write};
use bwwm::{Area, Client, Event, Inlay, Kind, Order, Paste, Record, Shape, Shell, MAX_SIZE, MAX_WINDOWS};
use std::collections::BTreeSet;
use std::io::{Error, Result};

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

bw_abi::keep!(struct Display { client, windows, closing, next_buffer });
bw_abi::keep!(struct Window { record, buffers, front, presented, drawn, behind, old });

impl Display {
    pub fn new(handles: Vec<Handle>) -> Result<Display> {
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

    pub fn record(&self, window: u32) -> Result<&Record> {
        let w = self.windows.get(window as usize).and_then(Option::as_ref);
        w.map(|w| &w.record).ok_or_else(|| Error::other("no such window"))
    }

    /// All but what only drawing changes.
    pub fn set_record(&mut self, window: u32, record: &Record) -> Result<()> {
        let old = &mut self.get(window)?.record;
        let mut new = record.clone();
        (new.width, new.height, new.changed, new.inlay) = (old.width, old.height, old.changed, old.inlay);
        (new.buffer, new.serial, new.content) = (old.buffer, old.serial, old.content);
        *old = new;
        Ok(())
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

    /// The whole window, or a part if it has been drawn with this size before.
    /// The rest stays as it is. There may be a picture in graphics memory on top,
    /// with something to keep for as long as that one shows.
    pub fn draw_with(
        &mut self,
        window: u32,
        part: Option<Area>,
        pixels: &[u32],
        inlay: Option<Inlay>,
        used: Option<Keepsake>,
    ) -> Result<bool> {
        let w = self.get(window)?;
        let fits = |at: u32, size: u32, all: u32| size > 0 && at.checked_add(size).is_some_and(|end| end <= all);
        let all = Area { x: 0, y: 0, w: w.record.width, h: w.record.height };
        let part = part.unwrap_or(all);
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
        self.show(window, inlay, used)?;
        Ok(true)
    }

    /// The same, but only the inlay is new.
    pub fn show_inlay(&mut self, window: u32, inlay: Inlay, used: Keepsake) -> Result<bool> {
        if !self.get(window)?.presented {
            return Ok(false);
        }
        self.show(window, Some(inlay), Some(used))?;
        Ok(true)
    }

    fn show(&mut self, window: u32, inlay: Option<Inlay>, used: Option<Keepsake>) -> Result<()> {
        let w = self.get(window)?;
        w.record.serial = w.record.serial.wrapping_add(1);
        w.presented = false;
        w.record.inlay = inlay;
        let (record, old) = (w.record.clone(), std::mem::take(&mut w.old));
        self.client.write(window as usize, &record);
        self.client.keep_it(window as usize, record.serial, used);
        self.client.commit(window as usize)?;
        old.into_iter().try_for_each(|b| self.client.detach(b))
    }

    pub fn lent(&self, at: usize) -> Option<u32> {
        self.client.lent(at)
    }

    pub fn lend_new(&mut self, at: usize, memory: &Handle, l: Layout, there: Keepsake) -> Result<Option<u32>> {
        self.client.lend_new(at, memory, l, there)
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

    pub fn watch_clipboard(&self) -> Result<bool> {
        self.client.watch_clipboard()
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

    pub fn icon(&self, window: u32, size: (u32, u32), pixels: &[u32]) -> Result<bool> {
        self.client.icon(window as usize, size, pixels)
    }

    /// What mice do comes as events, too. See [`bwwm::Client`] for this and the next.
    pub fn watch_motion(&self, on: bool) -> Result<bool> {
        self.client.watch_motion(on)
    }

    pub fn hold(&self, window: u32, hold: Option<bwwm::Hold>, area: bwwm::Area) -> Result<bool> {
        self.client.hold(window as usize, hold, area)
    }

    pub fn shift_pointer(&self, window: u32, x: i32, y: i32) -> Result<bool> {
        self.client.shift_pointer(window as usize, x, y)
    }

    /// The screen doesn't lock by itself while this window can be seen.
    pub fn stay_awake(&self, window: u32, on: bool) -> Result<bool> {
        self.client.stay_awake(window as usize, on)
    }

    pub fn take_keys(&self, window: u32, on: bool) -> Result<bool> {
        self.client.take_keys(window as usize, on)
    }

    pub fn watch_use(&self, on: bool) -> Result<bool> {
        self.client.watch_use(on)
    }

    /// Wakes when there may be events.
    pub fn source(&self) -> &dyn Source {
        self.client.source()
    }
}
