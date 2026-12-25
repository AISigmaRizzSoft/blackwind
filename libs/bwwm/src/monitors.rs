// SPDX-License-Identifier: MIT
//! The monitors, as the desktop sees them: parts of one large screen that begins at 0, 0. There can be holes between
//! them, where nobody sees anything.
use crate::{Area, Event};
use bw_abi::keep;

/// Nobody has more.
pub const MAX_MONITORS: usize = 16;

/// A place on the large screen: left, top, width and height
pub type Place = (i32, i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// By which it is known again. 0 if it has no name.
    pub id: u32,
    pub area: Area,
    /// The part that isn't taken by panels
    pub work: Area,
}

/// All of them. The first one is the main one, and there always is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitors {
    all: Vec<Monitor>,
    /// Those that were announced, until all of them were.
    coming: Vec<Monitor>,
}

keep!(struct Monitor { id, area, work });
keep!(struct Monitors { all, coming });

/// A small one, until the real ones are known
impl Default for Monitors {
    fn default() -> Monitors {
        Monitors::one(1, 1)
    }
}

/// The id of a monitor with this name, such as `HDMI-A-1`.
pub fn id_of(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

fn place(a: Area) -> Place {
    (a.x as i32, a.y as i32, a.w as i32, a.h as i32)
}

impl Monitor {
    pub fn place(&self) -> Place {
        place(self.area)
    }

    pub fn work(&self) -> Place {
        place(self.work)
    }

    fn nearest(&self, x: i32, y: i32) -> (i32, i32) {
        let (mx, my, w, h) = self.place();
        (x.clamp(mx, mx + w - 1), y.clamp(my, my + h - 1))
    }

    fn whole(id: u32, area: Area) -> Monitor {
        Monitor { id, area, work: area }
    }
}

/// Whether these make sense: as many as there can be, not empty, and close enough to 0.
pub fn are_possible(areas: &[Area]) -> bool {
    let fits = |at: u32, size: u32| (1..=crate::MAX_SIZE).contains(&size) && at <= crate::MAX_SCREEN - size;
    (1..=MAX_MONITORS).contains(&areas.len()) && areas.iter().all(|a| fits(a.x, a.w) && fits(a.y, a.h))
}

impl Monitors {
    /// The main one comes first.
    pub fn new(areas: &[Area]) -> Monitors {
        Monitors::with_ids(areas.iter().map(|a| (0, *a)))
    }

    /// The same, for those that have a name.
    pub fn with_ids(all: impl IntoIterator<Item = (u32, Area)>) -> Monitors {
        let all: Vec<Monitor> = all.into_iter().map(|(id, area)| Monitor::whole(id, area)).collect();
        assert!(!all.is_empty(), "there is always a monitor");
        Monitors { all, coming: vec![] }
    }

    /// One that is as large as the screen
    pub fn one(width: u32, height: u32) -> Monitors {
        Monitors::new(&[Area { x: 0, y: 0, w: width, h: height }])
    }

    /// Learn from an event. True if something is different now.
    pub fn hear(&mut self, event: &Event) -> bool {
        match *event {
            Event::Monitor { number, count, id, area } => {
                self.coming.truncate(number as usize);
                self.coming.push(Monitor::whole(id, area));
                if self.coming.len() < count as usize {
                    return false;
                }
                // Their free parts follow, and stay until then if nothing else changed.
                let new = std::mem::take(&mut self.coming);
                if self.all.iter().map(|m| (m.id, m.area)).eq(new.iter().map(|m| (m.id, m.area))) {
                    return false;
                }
                self.all = new;
                true
            }
            Event::Workspace { monitor, x, y, width, height } => {
                let work = Area { x: x.max(0) as u32, y: y.max(0) as u32, w: width, h: height };
                let m = self.all.get_mut(monitor as usize);
                m.is_some_and(|m| std::mem::replace(&mut m.work, work) != work)
            }
            _ => false,
        }
    }

    pub fn all(&self) -> &[Monitor] {
        &self.all
    }

    pub fn main(&self) -> &Monitor {
        &self.all[0]
    }

    /// How large the screen is that all of them are on.
    pub fn around(&self) -> (i32, i32) {
        let end = |f: fn(Place) -> i32| self.all.iter().map(|m| f(m.place())).max().unwrap_or(0);
        (end(|p| p.0 + p.2), end(|p| p.1 + p.3))
    }

    /// The nearest place to this one that can be seen.
    pub fn nearest(&self, x: i32, y: i32) -> (i32, i32) {
        let on = |m: &Monitor| m.nearest(x, y);
        let far = |(a, b): (i32, i32)| (a as i64 - x as i64).pow(2) + (b as i64 - y as i64).pow(2);
        self.all.iter().map(on).min_by_key(|p| far(*p)).expect("there is always a monitor")
    }

    /// The nearest place to one that is on the same monitor as another one.
    pub fn on(&self, (x, y): (i32, i32), to: (i32, i32)) -> (i32, i32) {
        self.all[self.at(x, y)].nearest(to.0, to.1)
    }

    /// The number of the monitor that this place is on, or nearest to.
    pub fn at(&self, x: i32, y: i32) -> usize {
        let (x, y) = self.nearest(x, y);
        let on = |m: &Monitor| {
            let (mx, my, w, h) = m.place();
            (mx..mx + w).contains(&x) && (my..my + h).contains(&y)
        };
        self.all.iter().position(on).unwrap_or(0)
    }

    /// The number of the monitor that shows most of this. None if none shows any.
    pub fn showing(&self, (x, y, w, h): Place) -> Option<usize> {
        let seen = |m: &Monitor| {
            let (mx, my, mw, mh) = m.place();
            let side = |a: i32, size: i32, b: i32, room: i32| {
                (a.saturating_add(size).min(b + room) as i64 - a.max(b) as i64).max(0)
            };
            side(x, w, mx, mw) * side(y, h, my, mh)
        };
        let best = self.all.iter().map(seen).enumerate().rev().max_by_key(|s| s.1)?;
        (best.1 > 0).then_some(best.0)
    }

    /// The same, or else the nearest one.
    pub fn of(&self, at: Place) -> usize {
        self.showing(at).unwrap_or_else(|| self.at(at.0.saturating_add(at.2 / 2), at.1.saturating_add(at.3 / 2)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: u32, y: u32, w: u32, h: u32) -> Area {
        Area { x, y, w, h }
    }

    /// The main one on the right, and lower.
    fn two() -> Monitors {
        Monitors::with_ids([(7, area(100, 50, 200, 100)), (id_of("DP-1"), area(0, 0, 100, 80))])
    }

    #[test]
    fn places() {
        let m = two();
        assert_eq!(m.around(), (300, 150));
        assert_eq!((m.at(0, 0), m.at(100, 50), m.at(99, 79), m.at(9999, -5)), (1, 0, 1, 0));
        // In the hole above the main one.
        assert_eq!((m.nearest(250, 10), m.nearest(103, 10)), ((250, 50), (99, 10)));
        assert_eq!(m.showing((90, 40, 20, 20)), Some(1));
        assert_eq!(m.showing((90, 60, 30, 20)), Some(0));
        assert_eq!((m.showing((0, 100, 50, 50)), m.of((0, 100, 50, 50))), (None, 1));
        assert_eq!(m.of((i32::MAX, i32::MAX, 5, 5)), 0);
    }

    #[test]
    fn news() {
        let mut m = Monitors::one(10, 10);
        let new = two();
        let event = |i: usize| Event::Monitor { number: i as u32, count: 2, id: new.all[i].id, area: new.all[i].area };
        assert!(!m.hear(&event(0)) && m.hear(&event(1)));
        assert_eq!(m, new);
        let work = Event::Workspace { monitor: 1, x: 0, y: 5, width: 100, height: 75 };
        assert!(m.hear(&work) && !m.hear(&work));
        assert_eq!(m.all()[1].work(), (0, 5, 100, 75));
        // Saying the same again keeps the free part.
        assert!(!m.hear(&event(0)) && !m.hear(&event(1)));
        assert_eq!(m.all()[1].work(), (0, 5, 100, 75));
        assert!(!m.hear(&Event::Workspace { monitor: 7, x: 0, y: 0, width: 1, height: 1 }));
    }

    #[test]
    fn nonsense() {
        assert!(are_possible(&two().all.iter().map(|m| m.area).collect::<Vec<_>>()));
        assert!(!are_possible(&[]) && !are_possible(&[area(0, 0, 0, 5)]) && !are_possible(&[area(u32::MAX, 0, 5, 5)]));
        assert!(!are_possible(&[area(0, 0, 5, 5); MAX_MONITORS + 1]));
    }
}
