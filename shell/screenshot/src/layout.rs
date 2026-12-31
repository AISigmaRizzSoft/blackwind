// SPDX-License-Identifier: MIT
//! Where the buttons go around a part: tools on the left, options on the right, what is for windows above, and the common
//! controls below. What is too long for a small part goes on in more rows or columns, away from the part. What has no
//! room on its side is on the other one, behind a line. If there is no room there either, it is inside of the part.
use crate::label::BUTTON;
use crate::view::Rect;

pub const GAP: i32 = 10;
const LINE: i32 = 2;
/// Around a smaller part, there is as much room as around one with this size. Three buttons are next to that.
const LEAST: i32 = 3 * (BUTTON + GAP) - 2 * GAP;

/// The places of all buttons but the options
#[derive(Debug)]
pub struct Layout {
    pub tools: Vec<Rect>,
    pub magic: Vec<Rect>,
    pub commons: Vec<Rect>,
    /// Between what belongs on a side and what had no room on the other one
    pub lines: Vec<Rect>,
    /// The column of the options, as high as the part
    pub options: Rect,
    /// The part, or more if it is small. Nothing is on this, if all has room outside.
    pub middle: Rect,
}

/// How long that many are in a row
fn long(count: usize) -> i32 {
    count as i32 * (BUTTON + GAP) - GAP
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Own,
    Other,
    Inside,
}

/// The sides for two groups that belong on opposite ones, by the room there and how deep they are
fn sides(room: [i32; 2], deep: [i32; 2]) -> [Side; 2] {
    let has_own = [0, 1].map(|i| room[i] >= deep[i] + GAP);
    [0, 1].map(|i| match (has_own[i], has_own[1 - i]) {
        (true, _) => Side::Own,
        (_, true) if room[1 - i] >= deep[0] + deep[1] + 3 * GAP + LINE => Side::Other,
        _ => Side::Inside,
    })
}

/// One group on its way out from the part
struct Group {
    count: usize,
    /// In one row or column
    most: usize,
    /// It is above or below, not left or right.
    is_row: bool,
    /// Left or above
    is_first: bool,
}

impl Group {
    fn long(&self) -> i32 {
        long(self.most.min(self.count))
    }

    fn deep(&self) -> i32 {
        long(self.count.div_ceil(self.most))
    }

    /// The places of its buttons, and the line before it.
    fn place(
        &self,
        side: Side,
        other: &Group,
        part: Rect,
        middle: Rect,
        areas: [Rect; 2],
    ) -> (Vec<Rect>, Option<Rect>) {
        let area = areas[usize::from(self.is_first == (side == Side::Other))];
        // From here on, `x` is along the group.
        let turn = |r: Rect| if self.is_row { r } else { Rect { x: r.y, y: r.x, w: r.h, h: r.w } };
        let (part, middle, area) = (turn(part), turn(middle), turn(area));
        let goes_up = (side == Side::Own) == self.is_first;
        let from = match (side, goes_up) {
            (Side::Inside, true) => part.bottom().min(area.bottom()) - GAP,
            (Side::Inside, false) => part.y.max(area.y) + GAP,
            (_, true) => middle.y - GAP,
            (_, false) => middle.bottom() + GAP,
        };
        let after = |deep: i32| if goes_up { from - deep } else { from + deep };
        let start = if side == Side::Other { after(other.deep() + 2 * GAP + LINE) } else { from };
        let in_row = |w: i32| (middle.x + (middle.w - w) / 2).clamp(area.x, (area.right() - w).max(area.x));
        let place = |i: usize| {
            // Rows are read from top to bottom, also above the part.
            let last = self.count.div_ceil(self.most) - 1;
            let row = if goes_up && self.is_row { last - i / self.most } else { i / self.most };
            let row = row as i32 * (BUTTON + GAP);
            let here = (self.count - i / self.most * self.most).min(self.most);
            let x = in_row(long(here)) + (i % self.most) as i32 * (BUTTON + GAP);
            let y = if goes_up { start - row - BUTTON } else { start + row };
            turn(Rect { x, y, w: BUTTON, h: BUTTON })
        };
        let line = (side == Side::Other).then(|| {
            let w = self.long().max(other.long());
            let y = after(other.deep() + GAP) - if goes_up { LINE } else { 0 };
            turn(Rect { x: in_row(w), y, w, h: LINE })
        });
        ((0..self.count).map(place).collect(), line)
    }
}

/// `counts` says how many tools, buttons for windows, and common controls there are.
pub fn around(part: Rect, monitors: &[Rect], counts: [usize; 3]) -> Layout {
    // The monitor that has this point of the part
    let on = |x: i32, y: i32| {
        let under = monitors.iter().find(|m| m.has((x, y)));
        *under.or_else(|| monitors.iter().find(|m| m.overlap(part).is_some())).unwrap_or(&monitors[0])
    };
    let area = on(part.x + part.w / 2, part.y + part.h / 2);
    let least = |at: i32, size: i32, from: i32, till: i32| {
        let more = (LEAST - size).max(0);
        // What is larger is as it was, also if it goes on on another monitor.
        let at = if more > 0 { (at - more / 2).clamp(from, (till - LEAST).max(from)) } else { at };
        (at, size + more)
    };
    let (x, w) = least(part.x, part.w, area.x, area.right());
    let (y, h) = least(part.y, part.h, area.y, area.bottom());
    let middle = Rect { x, y, w, h };

    let [tools, magic, commons] = counts;
    // They only meet in the corners, so it is enough if either the rows or the columns end there.
    let fits = |count: usize, size: i32| long(count) <= size + GAP;
    let spills = !fits(commons, w) && !fits(tools, h);
    let most = |count: usize, size: i32| {
        let room = ((size + 2 * GAP) / (BUTTON + GAP)).max(1) as usize;
        if spills {
            count.min(room)
        } else {
            count
        }
    };
    let group = |count, size, is_row, is_first| Group { count, most: most(count, size), is_row, is_first };
    let place = |first: Group, second: Group, areas: [Rect; 2], room: [i32; 2]| {
        let sides = sides(room, [first.deep(), second.deep()]);
        let (a, line) = first.place(sides[0], &second, part, middle, areas);
        let (b, other) = second.place(sides[1], &first, part, middle, areas);
        (a, b, line.or(other))
    };
    let (cx, cy) = (x + w / 2, y + h / 2);
    let areas = [on(cx, y), on(cx, middle.bottom() - 1)];
    let room = [y - areas[0].y, areas[1].bottom() - middle.bottom()];
    let (magic, commons, across) = place(group(magic, w, true, true), group(commons, w, true, false), areas, room);
    let areas = [on(x, cy), on(middle.right() - 1, cy)];
    let room = [x - areas[0].x, areas[1].right() - middle.right()];
    let mut tools = group(tools, h, false, true);
    if room[0] < tools.deep() + GAP && room[0] >= BUTTON + GAP {
        // Better one long column than another side. The rows end at the part, so it is on none of them.
        tools.most = tools.count;
    }
    // Only as wide as one button, however many there are
    let (tools, column, down) = place(tools, group(1, h, false, false), areas, room);
    let options = Rect { y, h, ..column[0] };
    Layout { tools, magic, commons, lines: across.into_iter().chain(down).collect(), options, middle }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0, y: 0, w: 1280, h: 720 };

    fn all(l: &Layout) -> Vec<Rect> {
        let y = l.options.y + (l.options.h - long(3)) / 2;
        let options = Rect { y: y.clamp(0, SCREEN.h - long(3)), h: long(3), ..l.options };
        [&l.tools, &l.magic, &l.commons, &l.lines, &vec![options]].into_iter().flatten().copied().collect()
    }

    /// For parts of all sizes and at all places
    #[test]
    fn nothing_is_on_each_other() {
        let sizes = [1, 40, 90, 118, 119, 150, 200, 215, 260, 400, 600, 720, 1000, 1280];
        for (w, h) in sizes.iter().flat_map(|w| sizes.iter().map(move |h| (*w, (*h).min(SCREEN.h)))) {
            for (i, j) in (0..=20).flat_map(|i| (0..=20).map(move |j| (i, j))) {
                let part = Rect { x: (SCREEN.w - w) * i / 20, y: (SCREEN.h - h) * j / 20, w, h };
                for commons in [5, 6] {
                    let l = around(part, &[SCREEN], [5, 2, commons]);
                    let all = all(&l);
                    for (n, a) in all.iter().enumerate() {
                        assert_eq!(SCREEN.overlap(*a), Some(*a), "{part:?} {l:?}");
                        assert!(all[..n].iter().all(|b| a.overlap(*b).is_none()), "{part:?} {l:?}");
                    }
                    // A small part is never covered.
                    if w <= 400 && h <= 260 {
                        assert!(all.iter().all(|a| a.overlap(part).is_none()), "{part:?} {l:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn spilling_and_changing_sides() {
        let on = |x, y, w, h| around(Rect { x, y, w, h }, &[SCREEN], [5, 2, 5]);
        let is_row = |r: &[Rect]| r.iter().all(|b| b.y == r[0].y);
        // It is enough if one side is long.
        let l = on(500, 300, 240, 140);
        assert!(is_row(&l.commons) && l.lines.is_empty() && l.tools.iter().all(|t| t.x == l.tools[0].x));
        // Away from the part, on both
        let l = on(500, 300, 140, 140);
        assert!(l.commons[3].y > l.commons[0].y && l.tools[3].x < l.tools[0].x && l.lines.is_empty());
        // With only a little room there
        let l = on(60, 300, 140, 140);
        assert!(l.commons[3].y > l.commons[0].y && l.tools.iter().all(|t| t.x == 14) && l.lines.is_empty());
        // Without room on the left, the tools are after the options.
        let l = on(0, 300, 140, 140);
        assert!(l.lines.len() == 1 && l.lines[0].x > l.options.x && l.tools[0].x > l.lines[0].x);
        assert!(l.tools[3].x > l.tools[0].x);
        // In a corner, two of them are somewhere else.
        let l = on(1140, 580, 140, 140);
        assert!(
            l.lines.len() == 2
                && l.commons[0].y < l.commons[3].y
                && l.commons[3].y < l.magic[0].y
                && l.options.x < l.tools[4].x
        );
    }
}
