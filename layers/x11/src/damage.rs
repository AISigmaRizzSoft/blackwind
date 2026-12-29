// SPDX-License-Identifier: MIT
//! DAMAGE: tells an app which parts of a window or pixmap of its own were drawn on.
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::Shared;
use bw_abi::keep;
use std::rc::Rc;
use x11rb_protocol::protocol::damage::*;
use x11rb_protocol::protocol::xproto::Rectangle;
use x11rb_protocol::protocol::Request as R;

const BAD_DAMAGE: u8 = DAMAGE.error + BAD_DAMAGE_ERROR;
/// Somebody has to look at all of them for each thing that is drawn.
const MOST: usize = 1000;
/// An app that never looks gets one large area instead of many small ones.
const MAX_PARTS: usize = 256;
/// Marks events that have more after them.
const MORE: u8 = 0x80;

pub struct Damage {
    drawable: u32,
    level: ReportLevel,
    /// What was drawn since the app last took some away. Counted from the corner
    /// of the drawable.
    area: Region,
}
keep!(struct Damage { drawable, level as u8, area });

fn rectangle(r: &Rect) -> Rectangle {
    let short = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32);
    Rectangle { x: short(r.x0) as i16, y: short(r.y0) as i16, width: r.w() as u16, height: r.h() as u16 }
}

impl Server {
    fn damage(&mut self, id: u32) -> Res<&mut Damage> {
        match self.things.get_mut(&id) {
            Some(Thing::Damage(d)) => Ok(d),
            _ => Err(Fail(BAD_DAMAGE, id)),
        }
    }

    pub fn damage_request(&mut self, c: u32, request: R) -> Res {
        match request {
            R::DamageQueryVersion(_) => {
                self.reply(c, QueryVersionReply { sequence: 0, length: 0, major_version: 1, minor_version: 1 });
                Ok(())
            }
            R::DamageCreate(r) => {
                self.drawable_depth(r.drawable)?;
                if self.windows.contains_key(&r.drawable) && !self.may_watch(c, r.drawable) {
                    return Err(Fail(BAD_ACCESS, r.drawable));
                }
                if u8::from(r.level) > ReportLevel::NON_EMPTY.into() {
                    return Err(Fail(BAD_VALUE, u8::from(r.level) as u32));
                }
                if self.damages.len() >= MOST {
                    return Err(Fail(BAD_ALLOC, r.damage));
                }
                let new = Damage { drawable: r.drawable, level: r.level, area: Region::default() };
                self.insert(c, r.damage, Thing::Damage(Box::new(new)))?;
                self.damages.push(r.damage);
                // A window counts as new, but nobody gets to see the screen.
                if r.drawable != ROOT && self.windows.contains_key(&r.drawable) {
                    let (x, y) = self.origin(r.drawable);
                    let all = self.visible(r.drawable, true).moved(-x, -y);
                    self.add_damage(r.damage, &all);
                }
                Ok(())
            }
            R::DamageDestroy(r) => {
                self.free(r.damage, BAD_DAMAGE, |t| matches!(t, Thing::Damage(_)))?;
                self.damages.retain(|d| *d != r.damage);
                Ok(())
            }
            R::DamageSubtract(r) => {
                let repair = if r.repair == 0 { None } else { Some(self.region(r.repair)?.clone()) };
                if r.parts != 0 {
                    self.region(r.parts)?;
                }
                let d = self.damage(r.damage)?;
                let old = std::mem::take(&mut d.area);
                let (taken, left) = match &repair {
                    Some(r) => (old.meet(r), old.minus(r)),
                    None => (old, Region::default()),
                };
                if r.parts != 0 {
                    self.things.insert(r.parts, Thing::Region(taken));
                }
                // What is left counts as new.
                self.add_damage(r.damage, &left);
                Ok(())
            }
            R::DamageAdd(r) => {
                let area = self.region(r.region)?.clone();
                self.drawable_depth(r.drawable)?;
                match self.windows.contains_key(&r.drawable) {
                    true if r.drawable == ROOT => {}
                    true if !self.may_change(c, r.drawable) => return Err(Fail(BAD_ACCESS, r.drawable)),
                    true => {
                        let (x, y) = self.origin(r.drawable);
                        self.hurt(Some(self.canvas_root(r.drawable)), None, &area.moved(x, y));
                    }
                    false => {
                        let p = self.pixmap(r.drawable)?;
                        self.hurt(None, Some(&p), &area);
                    }
                }
                Ok(())
            }
            other => self.composite_request(c, other),
        }
    }

    /// Something was drawn: in the pixels of a window that has its own, or on a
    /// pixmap.
    pub fn hurt(&mut self, root: Option<u32>, surface: Option<&Shared>, area: &Region) {
        // Hardly any app wants to know.
        if self.damages.is_empty() || area.is_empty() {
            return;
        }
        let canvas = root.and_then(|r| self.canvas(r));
        let surface = canvas.as_ref().or(surface);
        let mut all = vec![];
        for id in &self.damages {
            let Some(Thing::Damage(d)) = self.things.get(id) else { continue };
            let on = match self.things.get(&d.drawable) {
                Some(Thing::Pixmap(p)) if surface.is_some_and(|s| Rc::ptr_eq(s, p)) => {
                    area.within(&p.borrow().bounds())
                }
                // What is drawn in its children counts.
                None if d.drawable != ROOT
                    && self.windows.contains_key(&d.drawable)
                    && root == Some(self.canvas_root(d.drawable)) =>
                {
                    let (x, y) = self.origin(d.drawable);
                    area.meet(&self.visible(d.drawable, true)).moved(-x, -y)
                }
                _ => continue,
            };
            if !on.is_empty() {
                all.push((*id, on));
            }
        }
        all.into_iter().for_each(|(id, on)| self.add_damage(id, &on));
    }

    fn add_damage(&mut self, id: u32, new: &Region) {
        if new.is_empty() {
            return;
        }
        let Ok(d) = self.damage(id) else { return };
        let before = std::mem::take(&mut d.area);
        let (none, bounds) = (before.is_empty(), before.bounds());
        let tell = match d.level {
            ReportLevel::RAW_RECTANGLES => new.rects().to_vec(),
            ReportLevel::DELTA_RECTANGLES => new.clone().minus(&before).rects().to_vec(),
            _ => vec![],
        };
        d.area = before.union(new);
        if d.area.rects().len() > MAX_PARTS {
            d.area = d.area.bounds().into();
        }
        let now = d.area.bounds();
        let (drawable, level) = (d.drawable, d.level);
        let tell = match level {
            ReportLevel::BOUNDING_BOX if none || now != bounds => vec![now],
            ReportLevel::NON_EMPTY if none => vec![now],
            _ => tell,
        };
        let geometry = match self.windows.get(&drawable) {
            Some(w) => Rect::new(w.x, w.y, w.w, w.h),
            None => self.pixmap(drawable).map_or_else(|_| Rect::default(), |p| p.borrow().bounds()),
        };
        let timestamp = self.time();
        for (i, area) in tell.iter().enumerate() {
            let more = if i + 1 < tell.len() { MORE } else { 0 };
            let e = NotifyEvent {
                response_type: DAMAGE.event,
                level: (u8::from(level) | more).into(),
                sequence: 0,
                drawable,
                damage: id,
                timestamp,
                area: rectangle(area),
                geometry: rectangle(&geometry),
            };
            self.event(Self::owner(id), e);
        }
    }
}
