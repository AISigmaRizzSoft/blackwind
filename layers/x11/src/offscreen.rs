// SPDX-License-Identifier: MIT
//! COMPOSITE: windows inside of others that have pixels of their own, and names
//! for the pixels of windows.
//!
//! The windows of the desktop always have their own, and only the compositor
//! puts them together. So for those there is nothing to redirect, and nobody can
//! take over. What is left is about windows inside of an app's own ones, such as
//! those that Wine lets the graphics card draw on.
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::{copy, Mode, Shared, Surface};
use std::cell::RefCell;
use std::rc::Rc;
use x11rb_protocol::protocol::composite::*;
use x11rb_protocol::protocol::Request as R;

/// Whether an app puts the window into the one around it by itself.
fn is_manual(update: Redirect) -> Res<bool> {
    match update {
        Redirect::AUTOMATIC => Ok(false),
        Redirect::MANUAL => Ok(true),
        other => Err(Fail(BAD_VALUE, u8::from(other) as u32)),
    }
}

impl Server {
    /// Whether a window has its own pixels though it is in another one, and if so,
    /// whether it is up to the app to show them there.
    pub fn redirected(&self, id: u32) -> Option<bool> {
        let w = self.windows.get(&id)?;
        if w.parent == ROOT || w.parent == 0 || w.input_only {
            return None;
        }
        let around = self.windows.get(&w.parent)?;
        w.redirects.iter().chain(&around.redirects_inside).map(|r| r.1).max()
    }

    /// The window whose pixels this one is drawn on, which may be itself.
    pub fn canvas_root(&self, id: u32) -> u32 {
        self.canvas_line(id).last().copied().unwrap_or(id)
    }

    /// From a window to the one whose pixels it is drawn on.
    pub fn canvas_line(&self, id: u32) -> Vec<u32> {
        let mut line = self.line(id);
        if let Some(i) = line.iter().position(|w| self.redirected(*w).is_some()) {
            line.truncate(i + 1);
        }
        line
    }

    /// The pixels of a window that has its own.
    pub fn canvas(&self, root: u32) -> Option<Shared> {
        let w = self.windows.get(&root)?;
        w.top.as_ref().map(|t| &t.canvas).or(w.offscreen.as_ref()).cloned()
    }

    /// Something in a top is different now. Make the pixels that its windows need.
    pub fn update_offscreen(&mut self, top: u32) {
        let mut all = vec![];
        if self.windows.contains_key(&top) {
            self.below(top, &mut all);
        }
        for id in all {
            let how = self.redirected(id).filter(|_| self.windows[&id].mapped);
            let had = self.windows.get_mut(&id).unwrap().offscreen.take();
            self.composed.retain(|w| *w != id);
            if how.is_none() {
                continue;
            }
            let w = &self.windows[&id];
            let (width, height, depth) = (w.w + 2 * w.border, w.h + 2 * w.border, w.depth);
            let new = match had {
                Some(old) if (old.borrow().w, old.borrow().h) == (width, height) => old,
                old => {
                    // Without them, drawing on the window has no effect.
                    if self.used_pixels(Self::owner(id)) + width as usize * height as usize > MAX_PIXELS {
                        continue;
                    }
                    // The old ones may have a name.
                    let mut new = Surface::new(width, height, depth);
                    if let Some(old) = old {
                        let all = new.bounds().into();
                        copy(&mut new, &all, &old.borrow(), 0, 0, Mode::COPY);
                    }
                    Rc::new(RefCell::new(new))
                }
            };
            if how == Some(false) {
                // It may be somewhere else now.
                new.borrow_mut().touch(0, height);
                self.composed.push(id);
            }
            self.windows.get_mut(&id).unwrap().offscreen = Some(new);
        }
        // Those in others come first.
        let mut composed = std::mem::take(&mut self.composed);
        composed.sort_by_key(|w| std::cmp::Reverse(self.line(*w).len()));
        self.composed = composed;
    }

    /// Put windows with pixels of their own into those around them, if that is up
    /// to us.
    pub fn compose(&mut self) {
        for id in self.composed.clone() {
            let Some(from) = self.windows.get(&id).and_then(|w| w.offscreen.clone()) else { continue };
            let lines = std::mem::take(&mut from.borrow_mut().touched);
            if lines.is_empty() || !self.is_visible(id) {
                continue;
            }
            let (parent, border) = (self.windows[&id].parent, self.windows[&id].border);
            let root = self.canvas_root(parent);
            let Some(to) = self.canvas(root) else { continue };
            let (x, y) = self.place_outside(id);
            let (x, y) = (x - border, y - border);
            let line = Rect { x0: i32::MIN, x1: i32::MAX, y0: y + lines.start, y1: y + lines.end };
            let part = self.visible_outside(id).within(&line);
            to.borrow_mut().settle();
            copy(&mut to.borrow_mut(), &part, &from.borrow(), x, y, Mode::COPY);
            to.borrow().push();
            self.mark_drawn(root);
            self.hurt(Some(root), None, &part);
        }
    }

    fn redirect(&mut self, c: u32, id: u32, inside: bool, manual: bool) -> Res {
        let w = self.window(id)?;
        let screen = if inside { id == ROOT } else { id == ROOT || w.parent == ROOT };
        if screen {
            // The compositor does that already.
            return if manual { Err(Fail(BAD_ACCESS, id)) } else { Ok(()) };
        }
        let list = if inside { &w.redirects_inside } else { &w.redirects };
        if manual && list.iter().any(|r| r.1) {
            return Err(Fail(BAD_ACCESS, id));
        }
        if list.len() >= 100 {
            return Err(Fail(BAD_ALLOC, id));
        }
        self.change_redirects(id, inside, |list| list.push((c, manual)));
        Ok(())
    }

    fn change_redirects(&mut self, id: u32, inside: bool, change: impl FnOnce(&mut Vec<(u32, bool)>)) {
        let top = self.top_of(id).unwrap_or(id);
        self.rearrange(top, |s| {
            let w = s.windows.get_mut(&id).unwrap();
            change(if inside { &mut w.redirects_inside } else { &mut w.redirects });
        });
    }

    fn unredirect(&mut self, c: u32, id: u32, inside: bool, manual: bool) -> Res {
        let w = self.window(id)?;
        if id == ROOT || !inside && w.parent == ROOT {
            return Ok(());
        }
        let list = if inside { &w.redirects_inside } else { &w.redirects };
        let i = list.iter().position(|r| *r == (c, manual)).ok_or(Fail(BAD_VALUE, id))?;
        self.change_redirects(id, inside, |list| {
            list.remove(i);
        });
        Ok(())
    }

    /// An app is gone.
    pub fn forget_redirects(&mut self, c: u32) {
        for inside in [false, true] {
            let has = |w: &crate::window::Window| {
                let list = if inside { &w.redirects_inside } else { &w.redirects };
                list.iter().any(|r| r.0 == c)
            };
            let all: Vec<u32> = self.windows.iter().filter(|(_, w)| has(w)).map(|(id, _)| *id).collect();
            all.into_iter().for_each(|id| self.change_redirects(id, inside, |list| list.retain(|r| r.0 != c)));
        }
    }

    pub fn composite_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::CompositeQueryVersion(_) => {
                self.reply(c, QueryVersionReply { sequence: 0, length: 0, major_version: 0, minor_version: 4 });
                Ok(())
            }
            R::CompositeRedirectWindow(r) => self.redirect(c, r.window, false, is_manual(r.update)?),
            R::CompositeRedirectSubwindows(r) => self.redirect(c, r.window, true, is_manual(r.update)?),
            R::CompositeUnredirectWindow(r) => self.unredirect(c, r.window, false, is_manual(r.update)?),
            R::CompositeUnredirectSubwindows(r) => self.unredirect(c, r.window, true, is_manual(r.update)?),
            R::CompositeCreateRegionFromBorderClip(r) => {
                self.window(r.window)?;
                let new = if r.window == ROOT { Region::default() } else { self.border_clip(r.window) };
                self.insert(c, r.region, Thing::Region(new))
            }
            R::CompositeNameWindowPixmap(r) => {
                self.window(r.window)?;
                if r.window == ROOT || !self.may_watch(c, r.window) {
                    return Err(Fail(BAD_ACCESS, r.window));
                }
                let canvas = self.canvas(r.window).filter(|_| self.is_visible(r.window));
                self.insert(c, r.pixmap, Thing::Pixmap(canvas.ok_or(Fail(BAD_MATCH, r.window))?))
            }
            // Nothing of an app is above everything.
            R::CompositeGetOverlayWindow(r) => Err(Fail(BAD_ACCESS, r.window)),
            R::CompositeReleaseOverlayWindow(r) => Err(Fail(BAD_MATCH, r.window)),
            other => self.fake_request(c, other),
        }
    }
}
