// SPDX-License-Identifier: MIT
//! DRI3 and Present: apps draw with the graphics card and hand over its memory.
//!
//! We ask for memory with the pixels line by line, which the processor can read.
//! If the card also draws the screen, the compositor gets the memory as it is.
//! Otherwise, or if there is more in that part of the window, we copy each picture
//! into its window when it is time.
use crate::draw::Target;
use crate::manage::Top;
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::{depth_mask, Shared, Surface};
use crate::sync::Fence;
use bw_abi::{keep, In, Keep, Out, State};
use bwos::gpu::{clock, GraphicsMemory, Layout, SharedFence};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::os::fd::OwnedFd;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use x11rb_protocol::protocol::present::{
    self, Capability, CompleteKind, CompleteMode, CompleteNotifyEvent, ConfigureNotifyEvent, IdleNotifyEvent,
    PixmapRequest, QueryCapabilitiesReply, SelectInputRequest, COMPLETE_NOTIFY_EVENT, CONFIGURE_NOTIFY_EVENT,
    IDLE_NOTIFY_EVENT,
};
use x11rb_protocol::protocol::xproto::GE_GENERIC_EVENT;
use x11rb_protocol::protocol::{dri3, Request as R};

/// The name for memory without any tricks.
const LINEAR: u64 = 0;
/// The arrangement is up to the driver, which is what old programs say.
const UNSAID: u64 = 0x00ff_ffff_ffff_ffff;
/// How often there is a new picture on screen. The compositor doesn't say, and
/// this is also what RANDR answers.
const RATE: u64 = 60;
const SECOND: u64 = 1_000_000;
/// More than this at once can't be meant seriously.
const MAX_WAITING: usize = 1000;
const MAX_WATCHERS: usize = 10_000;

impl Surface {
    /// Get what the graphics card has drawn. The pixels here are only a copy of
    /// that, and showing it doesn't need them.
    pub fn pull(&mut self) {
        let Some(b) = self.buffer.clone() else { return };
        let (w, mask) = (self.w as usize, depth_mask(self.depth));
        // If that fails, there is nothing better than the pixels from before.
        let _ = b.read(0, self.pixels.chunks_exact_mut(w).enumerate());
        if mask != u32::MAX {
            self.pixels.iter_mut().for_each(|p| *p &= mask);
        }
    }

    /// Let the graphics card have what we have drawn.
    pub fn push(&self) {
        if let Some(b) = &self.buffer {
            // If it is only for reading, the app gets what it wanted.
            let _ = GraphicsMemory::write(b, 0, self.pixels.chunks_exact(self.w as usize).enumerate());
        }
    }
}

/// See [`Surface::inlay`].
pub struct Inlay {
    pub memory: Rc<GraphicsMemory>,
    /// The compositor's number for it.
    pub buffer: u32,
    pub at: Rect,
    /// It has transparency.
    pub alpha: bool,
    pub used: Rc<Used>,
}

/// Tells an app that its memory is free, once nobody has this any more.
pub struct Used {
    window: u32,
    serial: u32,
    pixmap: u32,
    idle_fence: u32,
    free: Rc<RefCell<Vec<Freed>>>,
}

/// The same without the way to tell: window, serial, pixmap and fence.
type Freed = (u32, u32, u32, u32);

/// What nobody has any more, and what somebody does.
#[derive(Default)]
struct Free {
    list: Rc<RefCell<Vec<Freed>>>,
    used: Vec<Weak<Used>>,
}

/// The compositor may still show a picture for a moment. But the next version can't know when that ends, so it gives
/// all of them back after its first pictures.
impl Keep for Free {
    fn write(&self, out: &mut Out) -> State {
        let used = self.used.iter().filter_map(Weak::upgrade).map(|u| u.what());
        self.list.borrow().iter().copied().chain(used).collect::<Vec<_>>().write(out)
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        let list: Vec<Freed> = Keep::read(state, from)?;
        Ok(Free { list: Rc::new(RefCell::new(list)), used: vec![] })
    }
}

impl Used {
    fn what(&self) -> Freed {
        (self.window, self.serial, self.pixmap, self.idle_fence)
    }
}

impl Drop for Used {
    fn drop(&mut self) {
        self.free.borrow_mut().push(self.what());
    }
}

impl Surface {
    /// Copy the inlay after all, because the pixels are needed.
    pub fn settle(&mut self) {
        let Some(i) = self.inlay.take() else { return };
        let (width, r) = (self.w as usize, i.at);
        let mask = depth_mask(self.depth);
        let opaque = if self.depth == 32 && !i.alpha { 0xff00_0000 } else { 0 };
        let rows = self.pixels.chunks_exact_mut(width).take(r.y1 as usize).skip(r.y0 as usize);
        let lines = rows.map(|row| &mut row[r.x0 as usize..r.x1 as usize]).enumerate();
        // If that fails, there is nothing better than the pixels from before.
        let _ = i.memory.read(0, lines);
        for y in r.y0..r.y1 {
            self.row_mut(y)[r.x0 as usize..r.x1 as usize].iter_mut().for_each(|p| *p = *p & mask | opaque);
        }
    }
}

struct Picture {
    surface: Shared,
    pixmap: u32,
    update: Option<Region>,
    at: (i32, i32),
    wait_fence: u32,
    idle_fence: u32,
    /// Other windows that want to know, each with a serial.
    notifies: Vec<(u32, u32)>,
}

keep!(struct Picture { surface, pixmap, update, at, wait_fence, idle_fence, notifies });

/// Something to do or say at some picture of the screen.
struct Job {
    client: u32,
    window: u32,
    serial: u32,
    target: u64,
    /// None if the app only wants to know.
    picture: Option<Picture>,
}

keep!(struct Job { client, window, serial, target, picture });

struct Watcher {
    id: u32,
    client: u32,
    window: u32,
    mask: u32,
}

keep!(struct Watcher { id, client, window, mask });

#[derive(Default)]
pub struct Presenting {
    jobs: Vec<Job>,
    watchers: Vec<Watcher>,
    /// When each window got its last picture.
    shown: HashMap<u32, u64>,
    /// The compositor takes graphics memory. See [`bwwm::Event::Direct`].
    pub direct: bool,
    free: Free,
}

keep!(struct Presenting { jobs, watchers, shown, direct, free });

impl Presenting {
    pub fn forget(&mut self, client: u32) {
        self.jobs.retain(|j| j.client != client);
        self.watchers.retain(|w| w.client != client);
    }
}

/// How many pictures the screen would have shown by now.
fn count() -> u64 {
    clock() * RATE / SECOND
}

/// When that one began. Apps start the clock of their animations from this, so it must not be just any time while it is
/// shown.
fn began(picture: u64) -> u64 {
    picture.saturating_mul(SECOND).div_ceil(RATE)
}

/// Which one is meant by a request.
fn target(asked: u64, now: u64, divisor: u64, remainder: u64, at_once: bool) -> u64 {
    if asked > now {
        return asked;
    }
    // This one has begun already.
    let next = now + !at_once as u64;
    if divisor == 0 {
        return next;
    }
    let first = (now - now % divisor).saturating_add(remainder % divisor);
    if first >= next {
        first
    } else {
        first.saturating_add(divisor)
    }
}

impl Server {
    pub fn gpu_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::Dri3QueryVersion(_) => {
                self.reply(c, dri3::QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 2 });
            }
            R::Dri3Open(r) => {
                self.drawable_depth(r.drawable)?;
                let handle = self.device.as_ref().and_then(|d| d.handle().ok()).ok_or(Fail(BAD_ALLOC, 0))?;
                self.reply_with(c, vec![handle], |length| {
                    let mut b = vec![0; length];
                    b[1] = 1;
                    b
                });
            }
            R::Dri3GetSupportedModifiers(r) => {
                self.window(r.window)?;
                let list = if matches!((r.depth, r.bpp), (24 | 32, 32)) { vec![LINEAR] } else { vec![] };
                let r = dri3::GetSupportedModifiersReply {
                    sequence: 0,
                    length: 0,
                    window_modifiers: list.clone(),
                    screen_modifiers: list,
                };
                self.reply(c, r);
            }
            R::Dri3PixmapFromBuffer(r) => {
                self.drawable_depth(r.drawable)?;
                let size = (r.width, r.height, r.depth, r.bpp);
                self.pixmap_from(c, r.pixmap, size, vec![r.pixmap_fd], r.stride as u32, 0)?;
            }
            R::Dri3PixmapFromBuffers(r) => {
                self.window(r.window)?;
                if ![LINEAR, UNSAID].contains(&r.modifier) {
                    return Err(Fail(BAD_VALUE, r.modifier as u32));
                }
                let size = (r.width, r.height, r.depth, r.bpp);
                self.pixmap_from(c, r.pixmap, size, r.buffers, r.stride0, r.offset0)?;
            }
            R::Dri3BufferFromPixmap(r) => {
                let (surface, buffer) = self.buffer_of(r.pixmap)?;
                let handle = buffer.handle().map_err(|_| Fail(BAD_ALLOC, r.pixmap))?;
                let (w, h, depth) = (surface.borrow().w, surface.borrow().h, surface.borrow().depth);
                // The older request has no room for all of these.
                let stride = u16::try_from(buffer.layout().stride).map_err(|_| Fail(BAD_ALLOC, r.pixmap))?;
                self.reply_with(c, vec![handle], |length| {
                    let mut b = vec![0; length];
                    b[1] = 1;
                    b[8..12].copy_from_slice(&(buffer.size() as u32).to_le_bytes());
                    b[12..14].copy_from_slice(&(w as u16).to_le_bytes());
                    b[14..16].copy_from_slice(&(h as u16).to_le_bytes());
                    b[16..18].copy_from_slice(&stride.to_le_bytes());
                    (b[18], b[19]) = (depth, 32);
                    b
                });
            }
            R::Dri3BuffersFromPixmap(r) => {
                let (surface, buffer) = self.buffer_of(r.pixmap)?;
                let handle = buffer.handle().map_err(|_| Fail(BAD_ALLOC, r.pixmap))?;
                let (w, h, depth) = (surface.borrow().w, surface.borrow().h, surface.borrow().depth);
                self.reply_with(c, vec![handle], |length| {
                    let mut b = vec![0; length];
                    b[1] = 1;
                    b[8..10].copy_from_slice(&(w as u16).to_le_bytes());
                    b[10..12].copy_from_slice(&(h as u16).to_le_bytes());
                    b[16..24].copy_from_slice(&LINEAR.to_le_bytes());
                    (b[24], b[25]) = (depth, 32);
                    b.extend((buffer.layout().stride as u32).to_le_bytes());
                    b.extend((buffer.layout().offset as u32).to_le_bytes());
                    b
                });
            }
            R::Dri3FenceFromFD(r) => {
                self.drawable_depth(r.drawable)?;
                let fence = SharedFence::new(r.fence_fd).map_err(|_| Fail(BAD_VALUE, r.fence))?;
                if r.initially_triggered {
                    fence.give();
                }
                self.insert(c, r.fence, Thing::Fence(Fence::Shared(fence)))?;
            }
            R::Dri3FDFromFence(r) => {
                self.drawable_depth(r.drawable)?;
                let fail = |_| Fail(BAD_ALLOC, r.fence);
                let fence = self.fence(c, r.fence)?;
                if let Fence::Own(given) = fence {
                    *fence = Fence::Shared(SharedFence::create(*given).map_err(fail)?);
                }
                let Fence::Shared(shared) = fence else { return Ok(()) };
                let handle = shared.handle().map_err(fail)?;
                self.reply_with(c, vec![handle], |length| {
                    let mut b = vec![0; length];
                    b[1] = 1;
                    b
                });
            }

            R::PresentQueryVersion(_) => {
                let r = present::QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 2 };
                self.reply(c, r);
            }
            R::PresentQueryCapabilities(_) => {
                let capabilities = u32::from(Capability::ASYNC) | u32::from(Capability::FENCE);
                self.reply(c, QueryCapabilitiesReply { sequence: 0, length: 0, capabilities });
            }
            R::PresentSelectInput(r) => self.watch_pictures(c, r)?,
            R::PresentPixmap(r) => self.present(c, r)?,
            R::PresentNotifyMSC(r) => {
                self.window(r.window)?;
                if r.divisor != 0 && r.remainder >= r.divisor {
                    return Err(Fail(BAD_VALUE, r.remainder as u32));
                }
                let target = target(r.target_msc, count(), r.divisor, r.remainder, r.divisor == 0);
                self.add_job(Job { client: c, window: r.window, serial: r.serial, target, picture: None })?;
            }
            r => return self.extension(c, r),
        }
        Ok(())
    }

    /// An answer that comes with handles. The bytes start with a normal answer's
    /// length, and may be longer.
    pub fn reply_with(&mut self, c: u32, handles: Vec<OwnedFd>, bytes: impl FnOnce(usize) -> Vec<u8>) {
        if let Some(client) = self.clients.get_mut(&c) {
            client.enclose(handles);
        }
        let mut bytes = bytes(32);
        (bytes[0], bytes[1]) = (1, 1);
        self.reply_bytes(c, bytes);
    }

    fn pixmap_from(
        &mut self,
        c: u32,
        id: u32,
        (w, h, depth, bits): (u16, u16, u8, u8),
        mut handles: Vec<OwnedFd>,
        stride: u32,
        offset: u32,
    ) -> Res {
        self.check_new(c, id)?;
        if w == 0 || h == 0 || handles.len() != 1 {
            return Err(Fail(BAD_VALUE, 0));
        }
        if !matches!((depth, bits), (24 | 32, 32)) {
            return Err(Fail(BAD_MATCH, depth as u32));
        }
        let (offset, stride) = (offset as usize, stride as usize);
        let layout = Layout { width: w as usize, height: h as usize, offset, stride };
        let device = self.device.as_ref().ok_or(Fail(BAD_ALLOC, id))?;
        let opened = device.open(handles.remove(0), layout);
        let memory = opened.map_err(|e| {
            self.say(c, format!("has graphics memory that we can't read: {e}"));
            Fail(BAD_ALLOC, id)
        })?;
        self.new_pixmap(c, id, w, h, depth)?;
        self.pixmap(id)?.borrow_mut().buffer = Some(Rc::new(memory));
        Ok(())
    }

    /// A pixmap's graphics memory. If it has none yet, it gets some.
    fn buffer_of(&mut self, id: u32) -> Res<(Shared, Rc<GraphicsMemory>)> {
        let surface = self.pixmap(id)?;
        surface.borrow_mut().settle();
        let (w, h, depth) = (surface.borrow().w, surface.borrow().h, surface.borrow().depth);
        if ![24, 32].contains(&depth) {
            return Err(Fail(BAD_MATCH, id));
        }
        if let Some(b) = surface.borrow().buffer.clone() {
            return Ok((surface.clone(), b));
        }
        let fail = |_| Fail(BAD_ALLOC, id);
        let device = self.device.as_ref().ok_or(Fail(BAD_ALLOC, id))?;
        let buffer = Rc::new(device.allocate(w as u32, h as u32, depth == 32).map_err(fail)?);
        surface.borrow_mut().buffer = Some(buffer.clone());
        surface.borrow().push();
        Ok((surface, buffer))
    }

    // Present.

    fn watch_pictures(&mut self, c: u32, r: SelectInputRequest) -> Res {
        self.window(r.window)?;
        let mask = u32::from(r.event_mask);
        if mask & !15 != 0 {
            return Err(Fail(BAD_VALUE, mask));
        }
        let list = &mut self.presenting.watchers;
        if let Some(i) = list.iter().position(|w| w.id == r.eid) {
            if list[i].client != c || list[i].window != r.window {
                return Err(Fail(BAD_MATCH, r.eid));
            }
            if mask == 0 {
                list.remove(i);
            } else {
                list[i].mask = mask;
            }
            return Ok(());
        }
        self.check_new(c, r.eid)?;
        if !self.may_watch(c, r.window) {
            return Err(Fail(BAD_ACCESS, r.window));
        }
        if mask != 0 {
            if self.presenting.watchers.len() >= MAX_WATCHERS {
                return Err(Fail(BAD_ALLOC, r.eid));
            }
            self.presenting.watchers.push(Watcher { id: r.eid, client: c, window: r.window, mask });
        }
        Ok(())
    }

    fn present(&mut self, c: u32, r: PixmapRequest) -> Res {
        let depth = self.window(r.window)?.depth;
        let surface = self.pixmap(r.pixmap)?;
        if surface.borrow().depth != depth {
            return Err(Fail(BAD_MATCH, r.pixmap));
        }
        // Drivers ask which options there are, but may set the others too.
        if r.options & !31 != 0 {
            return Err(Fail(BAD_VALUE, r.options));
        }
        if r.divisor == 0 && r.remainder != 0 || r.divisor != 0 && r.remainder >= r.divisor {
            return Err(Fail(BAD_VALUE, r.remainder as u32));
        }
        for f in [r.wait_fence, r.idle_fence].into_iter().filter(|f| *f != 0) {
            self.fence(c, f)?;
        }
        for n in &*r.notifies {
            self.window(n.window)?;
        }
        if r.valid != 0 {
            self.region(r.valid)?;
        }
        let update = if r.update == 0 { None } else { Some(self.region(r.update)?.clone()) };
        let at_once = r.options & u32::from(present::Option::ASYNC) != 0;
        let now = count();
        let mut target = target(r.target_msc, now, r.divisor, r.remainder, at_once);
        if target == now && self.presenting.shown.get(&r.window) == Some(&now) {
            // Games without a limit bring more than anyone can see. They don't
            // have to wait, but we don't copy those that are replaced till then.
            target += 1;
        }
        // An earlier one for the same moment would never be seen.
        let same = |j: &Job| j.window == r.window && j.target == target && j.picture.is_some();
        if let Some(i) = self.presenting.jobs.iter().position(same) {
            let old = self.presenting.jobs.remove(i);
            self.finish_job(old, CompleteMode::SKIP);
        }
        let picture = Picture {
            surface,
            pixmap: r.pixmap,
            update,
            at: (r.x_off as i32, r.y_off as i32),
            wait_fence: r.wait_fence,
            idle_fence: r.idle_fence,
            notifies: r.notifies.iter().map(|n| (n.window, n.serial)).collect(),
        };
        self.add_job(Job { client: c, window: r.window, serial: r.serial, target, picture: Some(picture) })
    }

    fn add_job(&mut self, job: Job) -> Res {
        if self.presenting.jobs.iter().filter(|j| j.client == job.client).count() >= MAX_WAITING {
            return Err(Fail(BAD_ALLOC, 0));
        }
        self.presenting.jobs.push(job);
        self.show_pictures();
        Ok(())
    }

    /// Whether the graphics card has finished, and the app agrees.
    fn is_ready(&self, p: &Picture) -> bool {
        let told = match self.things.get(&p.wait_fence) {
            Some(Thing::Fence(f)) => f.is_given(),
            _ => true,
        };
        told && p.surface.borrow().buffer.as_ref().is_none_or(|b| b.is_finished())
    }

    /// Do what is due. Pictures for one window stay in order.
    pub fn show_pictures(&mut self) {
        let (now, mut late) = (count(), BTreeSet::new());
        let mut i = 0;
        while let Some(j) = self.presenting.jobs.get(i) {
            let ready =
                j.target <= now && !late.contains(&j.window) && j.picture.as_ref().is_none_or(|p| self.is_ready(p));
            if !ready {
                if j.target <= now {
                    late.insert(j.window);
                }
                i += 1;
                continue;
            }
            let job = self.presenting.jobs.remove(i);
            let mut mode = CompleteMode::COPY;
            if let Some(p) = &job.picture {
                if self.show_direct(&job, p) {
                    // The app needs one more picture than with copies.
                    mode = CompleteMode::FLIP;
                } else {
                    self.show(job.client, job.window, p);
                }
                self.presenting.shown.insert(job.window, now);
            }
            self.finish_job(job, mode);
        }
    }

    /// Let the compositor have the picture itself, if nothing else is in its place.
    fn show_direct(&mut self, job: &Job, p: &Picture) -> bool {
        if !self.presenting.direct {
            return false;
        }
        let from = p.surface.borrow();
        let Some(memory) = &from.buffer else { return false };
        let Some((top, canvas, clip, (x, y))) = self.canvas_of(job.window) else { return false };
        let at = Rect::new(x + p.at.0, y + p.at.1, from.w, from.h);
        let whole = |r: &Region| r.rects() == [at];
        if !whole(&clip.within(&at)) || p.update.as_ref().is_some_and(|u| !whole(&u.moved(x, y).within(&at))) {
            return false;
        }
        // Hidden windows aren't shown, and would keep all of the app's memory.
        if self.is_hidden(top) || self.windows[&top].shape.is_some() {
            return false;
        }
        let buffer = match self.display.lend(memory) {
            Ok(Some(n)) => n,
            Ok(None) => return false,
            Err(e) => {
                self.sent::<()>(Err(e));
                return false;
            }
        };
        if canvas.borrow().buffer.is_some() {
            // Somebody reads all of the window there.
            return false;
        }
        let mut c = canvas.borrow_mut();
        let alpha = c.depth == 32 && from.depth == 32;
        let same = c.inlay.as_ref().is_some_and(|i| (i.at, i.alpha) == (at, alpha));
        if !same {
            // It may have been somewhere else.
            c.settle();
        }
        let free = self.presenting.free.list.clone();
        let used = Used { window: job.window, serial: job.serial, pixmap: p.pixmap, idle_fence: p.idle_fence, free };
        let (used, all) = (Rc::new(used), &mut self.presenting.free.used);
        all.retain(|u| u.strong_count() > 0);
        all.push(Rc::downgrade(&used));
        c.inlay = Some(Inlay { memory: memory.clone(), buffer, at, alpha, used });
        drop(c);
        self.mark_inlay(top, same);
        self.hurt(Some(top), None, &at.into());
        true
    }

    /// Whether graphics memory goes to the screen as it is.
    pub fn set_direct(&mut self, direct: bool) {
        self.presenting.direct = direct;
        if !direct {
            let all: Vec<u32> = self.windows.iter().filter(|(_, w)| w.top.is_some()).map(|(id, _)| *id).collect();
            all.into_iter().for_each(|id| self.settle(id));
        }
    }

    /// The next version can't know what the compositor still shows of graphics memory, so nothing may need that now.
    /// Returns which windows have a title bar.
    pub fn prepare(&mut self) -> Vec<u32> {
        let direct = self.presenting.direct;
        self.set_direct(false);
        self.presenting.direct = direct;
        self.windows.iter().filter(|(_, w)| w.top.as_ref().is_some_and(Top::has_frame)).map(|(id, _)| *id).collect()
    }

    /// The other side of [`Server::prepare`].
    pub fn resume(&mut self, framed: &[u32]) {
        framed.iter().for_each(|id| self.make_frame(*id));
        let all: Vec<u32> = self.windows.iter().filter(|(_, w)| w.top.is_some()).map(|(id, _)| *id).collect();
        all.into_iter().for_each(|id| self.mark(id));
        for thing in self.things.values() {
            let Thing::Pixmap(p) = thing else { continue };
            // If it can't be read, its pixels stay as they are.
            if let (Some(memory), Some(d)) = (&p.borrow().buffer, &self.device) {
                let _ = d.adopt(memory);
            }
        }
    }

    /// Copy the inlay of a top, and show that instead.
    pub fn settle(&mut self, top: u32) {
        let Some(t) = self.windows.get(&top).and_then(|w| w.top.as_ref()) else { return };
        if t.canvas.borrow().inlay.is_some() {
            t.canvas.borrow_mut().settle();
            self.mark(top);
        }
    }

    /// Give back what the compositor doesn't need any more.
    pub fn give_back(&mut self) {
        let free = std::mem::take(&mut *self.presenting.free.list.borrow_mut());
        free.into_iter().for_each(|(window, serial, pixmap, fence)| self.is_free(window, serial, pixmap, fence));
    }

    fn show(&mut self, client: u32, window: u32, p: &Picture) {
        let Ok(t) = self.target(window, false) else { return };
        let (x, y) = (t.x + p.at.0, t.y + p.at.1);
        let from = p.surface.borrow();
        let mut clip = t.clip.within(&Rect::new(x, y, from.w, from.h));
        if let Some(u) = &p.update {
            clip = clip.meet(&u.moved(x, y));
        }
        let Some(b) = &from.buffer else {
            crate::surface::copy(&mut t.surface.borrow_mut(), &clip, &from, x, y, crate::surface::Mode::COPY);
            return self.shown(&t, &clip);
        };
        // Straight to where it is needed, since this happens for each picture.
        let (mut to, mut failed) = (t.surface.borrow_mut(), None);
        let (width, mask) = (to.w as usize, depth_mask(from.depth));
        for r in clip.rects() {
            to.touch(r.y0, r.y1);
            let rows = to.pixels.chunks_exact_mut(width).enumerate().take(r.y1 as usize).skip(r.y0 as usize);
            let lines = rows.map(|(line, row)| ((line as i32 - y) as usize, &mut row[r.x0 as usize..r.x1 as usize]));
            if let Err(e) = b.read((r.x0 - x) as usize, lines) {
                failed = Some(e);
            }
            if mask != u32::MAX {
                let rows = to.pixels.chunks_exact_mut(width).take(r.y1 as usize).skip(r.y0 as usize);
                rows.for_each(|row| row[r.x0 as usize..r.x1 as usize].iter_mut().for_each(|p| *p &= mask));
            }
        }
        drop(to);
        if let Some(e) = failed {
            self.say(client, format!("showed something that we can't read: {e}"));
        }
        self.shown(&t, &clip);
    }

    fn shown(&mut self, t: &Target, area: &Region) {
        if let Some(top) = t.top.filter(|_| !area.is_empty()) {
            self.mark_drawn(top);
        }
        // Few pixels here belong to the graphics card as well.
        t.surface.borrow().push();
        self.hurt(t.top, None, area);
    }

    /// Tell who wants to know, and give the memory back.
    fn finish_job(&mut self, job: Job, mode: CompleteMode) {
        let kind = if job.picture.is_some() { CompleteKind::PIXMAP } else { CompleteKind::NOTIFY_MSC };
        let msc = count();
        let ust = began(msc);
        let mut all = vec![(job.window, job.serial)];
        all.extend(job.picture.iter().flat_map(|p| &p.notifies).copied());
        for (window, serial) in all {
            self.tell_watchers(window, present::EventMask::COMPLETE_NOTIFY, |event| CompleteNotifyEvent {
                response_type: GE_GENERIC_EVENT,
                extension: PRESENT.major,
                sequence: 0,
                length: 0,
                event_type: COMPLETE_NOTIFY_EVENT,
                kind,
                mode,
                event,
                window,
                serial,
                ust,
                msc,
            });
        }
        if let Some(p) = job.picture.filter(|_| mode != CompleteMode::FLIP) {
            self.is_free(job.window, job.serial, p.pixmap, p.idle_fence);
        }
    }

    fn is_free(&mut self, window: u32, serial: u32, pixmap: u32, idle_fence: u32) {
        if let Some(Thing::Fence(f)) = self.things.get_mut(&idle_fence) {
            f.give();
        }
        self.tell_watchers(window, present::EventMask::IDLE_NOTIFY, |event| IdleNotifyEvent {
            response_type: GE_GENERIC_EVENT,
            extension: PRESENT.major,
            sequence: 0,
            length: 0,
            event_type: IDLE_NOTIFY_EVENT,
            event,
            window,
            serial,
            pixmap,
            idle_fence,
        });
    }

    fn tell_watchers<E: x11rb_protocol::x11_utils::Serialize>(
        &mut self,
        window: u32,
        mask: present::EventMask,
        event: impl Fn(u32) -> E,
    ) {
        let wants = |w: &&Watcher| w.window == window && w.mask & u32::from(mask) != 0;
        let to: Vec<(u32, u32)> = self.presenting.watchers.iter().filter(wants).map(|w| (w.client, w.id)).collect();
        to.into_iter().for_each(|(c, id)| self.long_event(c, event(id)));
    }

    /// Drivers learn from this that they need memory of another size, or that
    /// there is nothing to wait for any more.
    pub fn tell_drivers(&mut self, id: u32, gone: bool) {
        let p = &self.presenting;
        if p.watchers.is_empty() && p.jobs.is_empty() && p.shown.is_empty() {
            return;
        }
        let Some(w) = self.windows.get(&id) else { return };
        let (x, y, width, height) = (w.x as i16, w.y as i16, w.w as u16, w.h as u16);
        self.tell_watchers(id, present::EventMask::CONFIGURE_NOTIFY, |event| ConfigureNotifyEvent {
            response_type: GE_GENERIC_EVENT,
            extension: PRESENT.major,
            sequence: 0,
            length: 0,
            event_type: CONFIGURE_NOTIFY_EVENT,
            event,
            window: id,
            x,
            y,
            width,
            height,
            off_x: 0,
            off_y: 0,
            pixmap_width: width,
            pixmap_height: height,
            pixmap_flags: gone as u32,
        });
        if gone {
            let (old, rest) = std::mem::take(&mut self.presenting.jobs).into_iter().partition(|j| j.window == id);
            self.presenting.jobs = rest;
            let old: Vec<Job> = old;
            old.into_iter().for_each(|j| self.finish_job(j, CompleteMode::SKIP));
            self.presenting.watchers.retain(|w| w.window != id);
            self.presenting.shown.remove(&id);
        }
    }

    /// Memory to wait for, and when to look again at the latest.
    pub fn pictures_wait(&self) -> (Vec<Rc<GraphicsMemory>>, Option<Instant>) {
        let (now, at) = (count(), Instant::now());
        let (mut memory, mut next) = (vec![], None);
        for j in &self.presenting.jobs {
            let time = if j.target > now {
                // When that one begins.
                began(j.target).saturating_sub(clock()).clamp(1, 3600 * SECOND)
            } else {
                let p = j.picture.as_ref();
                match p.and_then(|p| p.surface.borrow().buffer.clone()).filter(|b| !b.is_finished()) {
                    Some(b) => {
                        memory.push(b);
                        continue;
                    }
                    // Waits for a signal, which nobody will tell us about.
                    None => 2000,
                }
            };
            let time = at + Duration::from_micros(time);
            next = next.into_iter().chain([time]).min();
        }
        (memory, next)
    }
}

/// A pixmap made from nothing but graphics memory needs its pixels sometimes.
pub fn pulled(s: &Rc<RefCell<Surface>>) {
    // Those of windows can have names, too.
    if s.borrow().inlay.is_some() {
        s.borrow_mut().settle();
    }
    if s.borrow().buffer.is_some() {
        s.borrow_mut().pull();
    }
}

#[cfg(test)]
mod tests {
    use super::{began, target, RATE, SECOND};

    #[test]
    fn pictures_begin_when_they_count() {
        for n in 1..1000 {
            assert_eq!([began(n) - 1, began(n)].map(|t| t * RATE / SECOND), [n - 1, n]);
        }
    }

    #[test]
    fn targets() {
        // In the future, now and at the next one.
        assert_eq!(target(20, 10, 0, 0, false), 20);
        assert_eq!(target(0, 10, 0, 0, true), 10);
        assert_eq!(target(10, 10, 0, 0, false), 11);
        // Every fourth, plus one.
        assert_eq!(target(0, 10, 4, 1, false), 13);
        assert_eq!(target(0, 9, 4, 1, true), 9);
        assert_eq!(target(0, 9, 4, 1, false), 13);
        assert_eq!(target(0, 9, 4, 3, false), 11);
    }
}
