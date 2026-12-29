// SPDX-License-Identifier: MIT
//! Areas made of rectangles.
use bw_abi::{keep, In, Keep, Out, State};

/// Left and top are inside, right and bottom are not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

keep!(struct Rect { x0, y0, x1, y1 });

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x0: x, y0: y, x1: x.saturating_add(w), y1: y.saturating_add(h) }
    }

    pub fn w(&self) -> i32 {
        self.x1 - self.x0
    }

    pub fn h(&self) -> i32 {
        self.y1 - self.y0
    }

    /// The smallest one that has both in it.
    pub fn around(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    pub fn meet(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }

    pub fn moved(&self, dx: i32, dy: i32) -> Rect {
        let s = i32::saturating_add;
        Rect { x0: s(self.x0, dx), y0: s(self.y0, dy), x1: s(self.x1, dx), y1: s(self.y1, dy) }
    }
}

/// Rectangles that don't overlap, in no particular order.
#[derive(Clone, Debug, Default)]
pub struct Region(Vec<Rect>);

impl Keep for Region {
    fn write(&self, out: &mut Out) -> State {
        self.0.write(out)
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        Keep::read(state, from).map(Region)
    }
}

impl From<Rect> for Region {
    fn from(r: Rect) -> Region {
        Region(if r.is_empty() { vec![] } else { vec![r] })
    }
}

impl Region {
    pub fn of(rects: impl IntoIterator<Item = Rect>) -> Region {
        let mut all = Region::default();
        rects.into_iter().for_each(|r| all.add(r));
        all
    }

    pub fn rects(&self) -> &[Rect] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.0.iter().any(|r| r.contains(x, y))
    }

    pub fn bounds(&self) -> Rect {
        self.0.iter().copied().reduce(|a, r| a.around(&r)).unwrap_or_default()
    }

    pub fn moved(&self, dx: i32, dy: i32) -> Region {
        Region(self.0.iter().map(|r| r.moved(dx, dy)).collect())
    }

    pub fn add(&mut self, r: Rect) {
        if r.is_empty() || self.0.iter().any(|o| o.meet(&r) == r) {
            return;
        }
        // Common for lists that go from top to bottom or left to right.
        if let Some(last) = self.0.last_mut() {
            if (last.x0, last.x1, last.y1) == (r.x0, r.x1, r.y0) {
                last.y1 = r.y1;
                return self.tidy_last();
            }
        }
        self.remove(&r);
        self.0.push(r);
    }

    /// The last one grew downwards, so it may overlap others now.
    fn tidy_last(&mut self) {
        let last = self.0.pop().unwrap();
        self.remove(&last);
        self.0.push(last);
    }

    pub fn remove(&mut self, cut: &Rect) {
        if cut.is_empty() || self.0.iter().all(|r| r.meet(cut).is_empty()) {
            return;
        }
        let mut out = Vec::with_capacity(self.0.len() + 3);
        for r in &self.0 {
            let m = r.meet(cut);
            if m.is_empty() {
                out.push(*r);
                continue;
            }
            let parts = [
                Rect { y1: m.y0, ..*r },
                Rect { y0: m.y1, ..*r },
                Rect { x1: m.x0, y0: m.y0, y1: m.y1, ..*r },
                Rect { x0: m.x1, y0: m.y0, y1: m.y1, ..*r },
            ];
            out.extend(parts.into_iter().filter(|p| !p.is_empty()));
        }
        self.0 = out;
    }

    pub fn union(mut self, o: &Region) -> Region {
        o.0.iter().for_each(|r| self.add(*r));
        self
    }

    pub fn minus(mut self, o: &Region) -> Region {
        o.0.iter().for_each(|r| self.remove(r));
        self
    }

    pub fn within(&self, r: &Rect) -> Region {
        Region(self.0.iter().map(|o| o.meet(r)).filter(|m| !m.is_empty()).collect())
    }

    pub fn meet(&self, o: &Region) -> Region {
        Region(o.0.iter().flat_map(|r| self.within(r).0).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare with doing it for each point.
    #[test]
    fn like_sets_of_points() {
        let mut seed = 88172645463325252u64;
        let mut random = move |n: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as i32
        };
        for _ in 0..300 {
            let mut make =
                |n| -> Vec<Rect> { (0..n).map(|_| Rect::new(random(12), random(12), random(8), random(8))).collect() };
            let (a, b) = (make(6), make(4));
            let (ra, rb) = (Region::of(a.clone()), Region::of(b.clone()));
            let results = [ra.clone().union(&rb), ra.clone().minus(&rb), ra.meet(&rb)];
            for x in 0..20 {
                for y in 0..20 {
                    let ia = a.iter().any(|r| r.contains(x, y));
                    let ib = b.iter().any(|r| r.contains(x, y));
                    for (r, want) in results.iter().zip([ia || ib, ia && !ib, ia && ib]) {
                        let n = r.rects().iter().filter(|r| r.contains(x, y)).count();
                        assert_eq!(n, want as usize, "no overlaps allowed");
                    }
                }
            }
        }
    }
}
