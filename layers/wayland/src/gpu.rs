// SPDX-License-Identifier: MIT
//! linux-dmabuf: apps draw with the graphics card and hand over its memory.
//!
//! As in the X11 layer, we ask for memory with the pixels line by line. If the
//! card also draws the screen, the compositor gets the memory as it is. Otherwise
//! we copy each picture when its window is drawn. Until the card has finished,
//! the window waits, and other apps don't.
use crate::earlier::{object, Globals};
use crate::surface::{shrink, BufferInfo, Rect};
use crate::view::Making;
use crate::{Id, State};
use bw_abi::{keep, In, Keep, Out, State as Written};
use bwos::gpu::{GraphicsMemory, Layout, RenderDevice};
use bwos::unix::sealed_file;
use bwwm::{Inlay, MAX_SIZE};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::io::Result;
use std::os::fd::{AsFd, OwnedFd};
use std::rc::{Rc, Weak};
use std::sync::{Mutex, Once};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self as params, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{self as feedback, TrancheFlags, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self as dmabuf, ZwpLinuxDmabufV1},
};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::{
    backend::ClientId, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

const WITH_ALPHA: u32 = u32::from_le_bytes(*b"AR24");
const OPAQUE: u32 = u32::from_le_bytes(*b"XR24");
const FORMATS: [u32; 2] = [WITH_ALPHA, OPAQUE];
/// The name for memory without any tricks.
const LINEAR: u64 = 0;

/// The graphics card for apps, and what they made with it.
pub struct Card {
    device: RenderDevice,
    /// The system's number for it.
    number: u64,
    /// The formats, as apps want to have them.
    table: OwnedFd,
    memory: HashMap<u32, Rc<GraphicsMemory>>,
    last: u32,
    /// How many lines went to the log.
    said: u32,
    /// What apps wait for.
    lent: RefCell<Vec<Weak<Lent>>>,
    /// What the version before this one hadn't given back.
    old: Vec<Rc<Lent>>,
}

impl Keep for Card {
    fn write(&self, out: &mut Out) -> Written {
        let lent: Vec<Rc<Lent>> = self.lent.borrow().iter().filter_map(Weak::upgrade).collect();
        Written::List(vec![
            self.device.write(out),
            self.memory.write(out),
            self.last.write(out),
            self.said.write(out),
            lent.write(out),
        ])
    }
    fn read(state: &Written, from: &mut In) -> std::result::Result<Self, String> {
        let [device, memory, last, said, lent] = state.list()? else { return Err("not a graphics card".into()) };
        let mut card = Card::new(Keep::read(device, from)?).map_err(|e| e.to_string())?;
        (card.memory, card.last, card.said) =
            (Keep::read(memory, from)?, Keep::read(last, from)?, Keep::read(said, from)?);
        card.old = Keep::read(lent, from)?;
        card.lent = card.old.iter().map(Rc::downgrade).collect::<Vec<_>>().into();
        Ok(card)
    }
}

impl Card {
    pub fn new(device: RenderDevice) -> Result<Card> {
        let entry = |f: &u32| [&f.to_ne_bytes()[..], &[0; 4], &LINEAR.to_ne_bytes()].concat();
        let table = sealed_file(&FORMATS.iter().flat_map(entry).collect::<Vec<u8>>())?;
        let number = device.number()?;
        let (memory, lent, old) = Default::default();
        Ok(Card { number, device, table, memory, last: 0, said: 0, lent, old })
    }

    /// Take what an app has drawn there, until nobody has it any more.
    pub fn lend(&self, n: u32, buffer: &WlBuffer) -> Option<Rc<Lent>> {
        let lent = Rc::new(Lent { memory: self.memory.get(&n)?.clone(), buffer: buffer.clone(), scale: 1 });
        let mut all = self.lent.borrow_mut();
        all.retain(|l| l.strong_count() > 0);
        all.push(Rc::downgrade(&lent));
        Some(lent)
    }

    /// After an update. If something can't be read, it stays invisible, as it would have been before.
    pub fn resume(&self) {
        for memory in self.memory.values().chain(self.old.iter().map(|l| &l.memory)) {
            let _ = self.device.adopt(memory);
        }
    }

    /// The compositor may still have shown some of what was lent before the update. Now it doesn't.
    pub fn give_back(&mut self) {
        self.old.clear();
    }

    pub fn has_old(&self) -> bool {
        !self.old.is_empty()
    }

    pub fn forget(&mut self, n: u32) {
        self.memory.remove(&n);
    }
}

/// A picture that the app gets back once nobody needs it any more.
pub struct Lent {
    pub memory: Rc<GraphicsMemory>,
    buffer: WlBuffer,
    scale: usize,
}
keep!(struct Lent { memory, buffer with object, scale });

impl Drop for Lent {
    fn drop(&mut self) {
        self.buffer.release();
    }
}

/// The pixels of a surface. Those from the graphics card are copied when they
/// are needed.
pub struct Pixels {
    here: OnceCell<Vec<u32>>,
    lent: RefCell<Option<Rc<Lent>>>,
    /// What else they come from.
    made: Option<(Rc<Pixels>, Making)>,
}
keep!(struct Pixels { here, lent, made = None });

impl Pixels {
    pub fn here(pixels: Vec<u32>) -> Pixels {
        Pixels { here: pixels.into(), lent: RefCell::default(), made: None }
    }

    pub fn lent(lent: Rc<Lent>) -> Pixels {
        Pixels { here: OnceCell::new(), lent: Some(lent).into(), made: None }
    }

    pub fn made(from: Rc<Pixels>, how: Making) -> Pixels {
        Pixels { here: OnceCell::new(), lent: RefCell::default(), made: Some((from, how)) }
    }

    /// To change them, if they aren't the graphics card's.
    pub fn get_mut(&mut self) -> Option<&mut [u32]> {
        self.here.get_mut().map(Vec::as_mut_slice)
    }

    /// Waits for the card, if it hasn't finished.
    pub fn get(&self) -> &[u32] {
        self.here.get_or_init(|| {
            if let Some((from, how)) = &self.made {
                return how.make(from.get());
            }
            let Some(l) = self.lent.take() else { return vec![] };
            let Layout { width: w, height: h, .. } = l.memory.layout();
            let mut all = vec![0; w * h];
            if let Err(e) = l.memory.read(0, all.chunks_exact_mut(w).enumerate()) {
                static SAID: Once = Once::new();
                SAID.call_once(|| eprintln!("wayland: an app shows something that we can't read: {e}"));
            }
            shrink(all, w, h, w, l.scale)
        })
    }

    /// The picture as it is, if it was never copied.
    pub fn uncopied(&self) -> Option<Rc<Lent>> {
        self.lent.borrow().clone().filter(|l| l.scale == 1)
    }

    /// What to wait for before `get` returns at once.
    pub fn unfinished(&self) -> Option<Rc<GraphicsMemory>> {
        if let Some((from, _)) = self.made.as_ref().filter(|_| self.here.get().is_none()) {
            return from.unfinished();
        }
        let lent = self.lent.borrow();
        lent.as_ref().map(|l| &l.memory).filter(|m| !m.is_finished()).cloned()
    }
}

impl State {
    /// The part of a window that can go to the screen without a copy: its number,
    /// where it goes within `area`, and the memory. The others are below it, or
    /// beside it.
    pub fn uncopied(&mut self, parts: &[(Id, i32, i32)], area: Rect) -> Option<(usize, Inlay, Rc<Lent>)> {
        if !self.direct {
            return None;
        }
        let content = |i: usize| self.surfaces[&parts[i].0].content.as_ref();
        let rect = |i: usize| content(i).map(|c| Rect { x: parts[i].1, y: parts[i].2, w: c.w, h: c.h });
        let i = (0..parts.len()).rev().find(|i| content(*i).is_some_and(|c| c.pixels.uncopied().is_some()))?;
        let r = rect(i)?;
        let covered = (i + 1..parts.len()).any(|above| rect(above).is_some_and(|a| a.overlap(&r).is_some()));
        if covered || area.overlap(&r) != Some(r) {
            return None;
        }
        let c = content(i)?;
        let (lent, alpha) = (c.pixels.uncopied()?, !c.opaque);
        match self.compositor.lend(&lent.memory) {
            Ok(n) => Some((i, Inlay { buffer: n?, x: (r.x - area.x) as u32, y: (r.y - area.y) as u32, alpha }, lent)),
            Err(e) => {
                self.sent(Err(e));
                None
            }
        }
    }

    /// What the graphics card still has to finish before a window can be drawn.
    /// Nothing if the app doesn't wait for that either, but has brought another
    /// picture since. The newest would never be finished then.
    pub fn unfinished(&self, id: Id) -> Vec<Rc<GraphicsMemory>> {
        let parts = self.parts(id);
        let waiting = parts.iter().map(|(p, ..)| &self.surfaces[p]).filter(|s| !s.hurry);
        waiting.filter_map(|s| s.content.as_ref()?.pixels.unfinished()).collect()
    }
}

/// Memory for a picture that an app described so far.
#[derive(Default)]
pub struct Parts {
    /// With the offset, the stride and the arrangement.
    plane: Option<(OwnedFd, u32, u32, u64)>,
    used: bool,
}
keep!(struct Parts { plane, used });

/// Only with a graphics card.
pub const NAME: &str = "zwp_linux_dmabuf_v1";
pub const GLOBALS: Globals = &[(NAME, |d, _| d.create_global::<State, ZwpLinuxDmabufV1, ()>(4, ()))];

impl GlobalDispatch<ZwpLinuxDmabufV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpLinuxDmabufV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let d = init.init(new, ());
        // Newer ones ask.
        for f in FORMATS.into_iter().filter(|_| d.version() < 4) {
            d.format(f);
            if d.version() == 3 {
                d.modifier(f, (LINEAR >> 32) as u32, LINEAR as u32);
            }
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpLinuxDmabufV1,
        request: dmabuf::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            dmabuf::Request::CreateParams { params_id } => drop(init.init(params_id, Mutex::default())),
            // The same for all surfaces, and it never changes.
            dmabuf::Request::GetDefaultFeedback { id } | dmabuf::Request::GetSurfaceFeedback { id, .. } => {
                let f = init.init(id, ());
                let Some(card) = &state.card else { return };
                let device = card.number.to_ne_bytes().to_vec();
                f.format_table(card.table.as_fd(), FORMATS.len() as u32 * 16);
                f.main_device(device.clone());
                f.tranche_target_device(device);
                f.tranche_flags(TrancheFlags::empty());
                f.tranche_formats((0..FORMATS.len() as u16).flat_map(u16::to_ne_bytes).collect());
                f.tranche_done();
                f.done();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpLinuxDmabufFeedbackV1,
        _: feedback::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, Mutex<Parts>> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpLinuxBufferParamsV1,
        request: params::Request,
        parts: &Mutex<Parts>,
        display: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let mut parts = parts.lock().unwrap();
        if parts.used && !matches!(request, params::Request::Destroy) {
            return resource.post_error(params::Error::AlreadyUsed, "made a buffer already");
        }
        match request {
            params::Request::Add { fd, plane_idx, offset, stride, modifier_hi, modifier_lo } => {
                // Others are for formats that we don't have.
                if plane_idx != 0 {
                    return resource.post_error(params::Error::PlaneIdx, "our formats have one plane");
                }
                if parts.plane.is_some() {
                    return resource.post_error(params::Error::PlaneSet, "has this plane already");
                }
                parts.plane = Some((fd, offset, stride, (modifier_hi as u64) << 32 | modifier_lo as u64));
            }
            params::Request::Create { width, height, format, flags } => {
                match state.import(resource, &mut parts, (width, height), format, flags) {
                    Some(Ok(info)) => match client.create_resource::<WlBuffer, _, State>(display, 1, info) {
                        Ok(buffer) => resource.created(&buffer),
                        Err(_) => resource.failed(),
                    },
                    Some(Err(e)) => {
                        state.complain(&e);
                        resource.failed();
                    }
                    None => {}
                }
            }
            params::Request::CreateImmed { buffer_id, width, height, format, flags } => {
                match state.import(resource, &mut parts, (width, height), format, flags) {
                    Some(Ok(info)) => drop(init.init(buffer_id, info)),
                    Some(Err(e)) => {
                        state.complain(&e);
                        resource.post_error(params::Error::InvalidWlBuffer, e);
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}

impl State {
    /// Say in the log why an app doesn't get what it wants, but not forever.
    fn complain(&mut self, why: &str) {
        let Some(card) = self.card.as_mut().filter(|c| c.said < 100) else { return };
        card.said += 1;
        eprintln!("wayland: an app has graphics memory that we can't use: {why}");
    }

    /// None if the app has broken the rules, and was told so.
    fn import(
        &mut self,
        resource: &ZwpLinuxBufferParamsV1,
        parts: &mut Parts,
        (w, h): (i32, i32),
        format: u32,
        flags: WEnum<params::Flags>,
    ) -> Option<std::result::Result<BufferInfo, String>> {
        parts.used = true;
        let Some((fd, offset, stride, modifier)) = parts.plane.take() else {
            resource.post_error(params::Error::Incomplete, "has no memory");
            return None;
        };
        if !FORMATS.contains(&format) {
            resource.post_error(params::Error::InvalidFormat, "unsupported pixel format");
            return None;
        }
        if w < 1 || h < 1 {
            resource.post_error(params::Error::InvalidDimensions, "has no pixels");
            return None;
        }
        let layout = Layout { width: w as usize, height: h as usize, offset: offset as usize, stride: stride as usize };
        if (stride as usize) < layout.width * 4 {
            resource.post_error(params::Error::OutOfBounds, "lines overlap");
            return None;
        }
        let card = self.card.as_mut()?;
        if modifier != LINEAR || flags != WEnum::Value(params::Flags::empty()) {
            return Some(Err("its arrangement is another one".into()));
        }
        if w.max(h) > MAX_SIZE as i32 {
            return Some(Err("it is too large".into()));
        }
        let memory = match card.device.open(fd, layout) {
            Ok(m) => m,
            Err(e) => return Some(Err(e.to_string())),
        };
        card.last = card.last.wrapping_add(1);
        card.memory.insert(card.last, Rc::new(memory));
        Some(Ok(BufferInfo::on_card(card.last, w, h, format == OPAQUE)))
    }
}

/// Buffers go when the app destroys them, or leaves.
pub fn buffer_gone(state: &mut State, _: ClientId, n: u32) {
    if let Some(c) = &mut state.card {
        c.forget(n);
    }
}
