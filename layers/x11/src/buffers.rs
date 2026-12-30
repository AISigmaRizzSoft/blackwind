// SPDX-License-Identifier: MIT
//! DOUBLE-BUFFER: a window with a second set of pixels, which an app draws on and then shows all at once. Old programs use
//! it, such as those with Motif.
use crate::region::Region;
use crate::server::*;
use crate::surface::{copy, fill, Mode, Paint, Shared, Surface};
use crate::window::{pull, Background};
use std::cell::RefCell;
use std::rc::Rc;
use x11rb_protocol::protocol::dbe::*;
use x11rb_protocol::protocol::Request as R;

const BAD_BUFFER: u8 = DOUBLE_BUFFER.error;

impl Server {
    /// The second pixels of a window, which all their names share.
    fn back_of(&self, window: u32) -> Option<Shared> {
        self.backs.iter().find(|b| b.0 == window).map(|b| b.1.clone())
    }

    /// The background of a window all over some pixels of its size.
    fn fill_background(&self, window: u32, to: &mut Surface) {
        let mut owner = window;
        while let (Background::Parent, true) = (&self.windows[&owner].background, owner != ROOT) {
            owner = self.windows[&owner].parent;
        }
        let ([a, b], all) = ([owner, window].map(|w| self.screen_origin(w)), to.bounds());
        match &self.windows[&owner].background {
            Background::Color(c) => fill(to, &all.into(), &[all], &Paint::Color(*c), Mode::COPY),
            Background::Pixmap(p) => {
                fill(to, &all.into(), &[all], &Paint::Tile(&p.borrow(), a.0 - b.0, a.1 - b.1), Mode::COPY)
            }
            _ => {}
        }
    }

    /// They always have the size of their window. What was on them stays where the window says that its own pixels do, and
    /// by default is lost.
    pub fn fit_buffers(&mut self) {
        for (window, back) in self.backs.clone() {
            let w = &self.windows[&window];
            let (size, old) = ((w.w, w.h), (back.borrow().w, back.borrow().h));
            let more = (size.0 as usize * size.1 as usize).saturating_sub(old.0 as usize * old.1 as usize);
            if size == old || self.used_pixels(Self::owner(window)) + more > MAX_PIXELS {
                continue;
            }
            let mut new = Surface::new(size.0, size.1, w.depth);
            self.fill_background(window, &mut new);
            if let Some((px, py)) = pull(w.bit_gravity) {
                let (x, y) = ((size.0 - old.0) * px / 2, (size.1 - old.1) * py / 2);
                let all: Region = new.bounds().into();
                let there = all.within(&back.borrow().bounds().moved(x, y));
                copy(&mut new, &there, &back.borrow(), x, y, Mode::COPY);
            }
            *back.borrow_mut() = new;
        }
    }

    pub fn forget_buffers(&mut self, window: u32) {
        self.backs.retain(|b| b.0 != window);
        self.things.retain(|_, t| !matches!(t, Thing::Back(_, w) if *w == window));
    }

    /// Some names may be gone, and with the last one the pixels.
    pub fn drop_buffers(&mut self) {
        let named = |w: u32| self.things.values().any(|t| matches!(t, Thing::Back(_, of) if *of == w));
        let gone: Vec<u32> = self.backs.iter().map(|b| b.0).filter(|w| !named(*w)).collect();
        self.backs.retain(|b| !gone.contains(&b.0));
    }

    fn allocate_buffer(&mut self, c: u32, r: AllocateBackBufferRequest) -> Res {
        let w = self.window(r.window)?;
        if w.input_only || r.window == ROOT {
            return Err(Fail(BAD_MATCH, r.window));
        }
        if !self.may_change(c, r.window) {
            return Err(Fail(BAD_ACCESS, r.window));
        }
        if r.swap_action > u8::from(SwapAction::COPIED) {
            return Err(Fail(BAD_VALUE, r.swap_action.into()));
        }
        self.check_new(c, r.buffer)?;
        let back = match self.back_of(r.window) {
            Some(b) => b,
            None => {
                let (width, height, depth) = (w.w, w.h, w.depth);
                if self.used_pixels(c) + width as usize * height as usize > MAX_PIXELS {
                    return Err(Fail(BAD_ALLOC, r.window));
                }
                let mut new = Surface::new(width, height, depth);
                self.fill_background(r.window, &mut new);
                let new = Rc::new(RefCell::new(new));
                self.backs.push((r.window, new.clone()));
                new
            }
        };
        self.insert(c, r.buffer, Thing::Back(back, r.window))
    }

    fn swap(&mut self, window: u32, action: SwapAction) -> Res {
        let Some(back) = self.back_of(window) else { return Err(Fail(BAD_MATCH, window)) };
        let t = self.target(window, false)?;
        let all = back.borrow().bounds();
        let shown = t.clip.within(&all.moved(t.x, t.y));
        let old = (action == SwapAction::UNTOUCHED).then(|| t.surface.borrow().part(all.moved(t.x, t.y)));
        copy(&mut t.surface.borrow_mut(), &shown, &back.borrow(), t.x, t.y, Mode::COPY);
        self.drew(&t, &all.moved(t.x, t.y));
        // Undefined pixels may as well be the same ones.
        if let Some(old) = old {
            copy(&mut back.borrow_mut(), &shown.moved(-t.x, -t.y), &old, 0, 0, Mode::COPY);
        } else if action == SwapAction::BACKGROUND {
            self.fill_background(window, &mut back.borrow_mut());
        }
        Ok(())
    }

    pub fn double_buffer_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::DbeQueryVersion(_) => {
                self.reply(c, QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 0 });
                Ok(())
            }
            R::DbeAllocateBackBuffer(r) => self.allocate_buffer(c, r),
            R::DbeDeallocateBackBuffer(r) => {
                self.free(r.buffer, BAD_BUFFER, |t| matches!(t, Thing::Back(..)))?;
                self.drop_buffers();
                Ok(())
            }
            R::DbeSwapBuffers(r) => {
                // All or none.
                for (i, a) in r.actions.iter().enumerate() {
                    self.window(a.window)?;
                    if self.back_of(a.window).is_none() || r.actions[..i].iter().any(|b| b.window == a.window) {
                        return Err(Fail(BAD_MATCH, a.window));
                    }
                    if !self.may_change(c, a.window) {
                        return Err(Fail(BAD_ACCESS, a.window));
                    }
                    if u8::from(a.swap_action) > u8::from(SwapAction::COPIED) {
                        return Err(Fail(BAD_VALUE, u8::from(a.swap_action).into()));
                    }
                }
                r.actions.iter().try_for_each(|a| self.swap(a.window, a.swap_action))
            }
            // These say what belongs together, for hardware that can do it at once.
            R::DbeBeginIdiom(_) | R::DbeEndIdiom(_) => Ok(()),
            R::DbeGetVisualInfo(r) => {
                r.drawables.iter().try_for_each(|d| self.drawable_depth(*d).map(drop))?;
                let info = |(depth, visual_id)| VisualInfo { visual_id, depth, perf_level: 0 };
                let screen = VisualInfos { infos: VISUALS.map(info).to_vec() };
                // One for each drawable, or without any, for each screen.
                let supported_visuals = vec![screen; r.drawables.len().max(1)];
                self.reply(c, GetVisualInfoReply { sequence: 0, length: 0, supported_visuals });
                Ok(())
            }
            R::DbeGetBackBufferAttributes(r) => {
                let window = match self.things.get(&r.buffer) {
                    Some(Thing::Back(_, w)) => *w,
                    _ => 0,
                };
                let attributes = BufferAttributes { window };
                self.reply(c, GetBackBufferAttributesReply { sequence: 0, length: 0, attributes });
                Ok(())
            }
            r => self.screens(c, r),
        }
    }
}
