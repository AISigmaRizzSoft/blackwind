// SPDX-License-Identifier: MIT
//! The lists of windows: one to choose from, and one to show and hide them.
use crate::history::{short, Click, Item, Look};
use crate::layers::{Hidden, Layers};
use crate::view::Rect;
use bw_app::symbols::Symbol;

const GAP: i32 = 8;
const ROW: (i32, i32) = (300, 44);
/// Around the rows
const EDGE: i32 = 6;
/// The most rows at once
const ROWS: i32 = 8;
/// Pictures of windows are at most this large.
pub const THUMBNAIL: (i32, i32) = (56, 36);
const SWITCH: i32 = 30;

pub struct List<'a> {
    pub layers: &'a Layers,
    pub hidden: &'a Hidden,
    /// It can show and hide them. Otherwise it only has those that show.
    pub switches: bool,
    /// The first row
    pub from: usize,
    /// What the user wants to see while it is open, and the same with the buttons next to it
    pub part: Option<(Rect, Rect)>,
}

impl List<'_> {
    fn ids(&self) -> Vec<i64> {
        self.layers.ids().filter(|id| self.switches || !self.hidden.contains(id)).collect()
    }

    /// Above the row of buttons on this monitor, or else next to the part. If neither has enough room, it covers some of it.
    fn place(&self, row: Rect, area: Rect) -> (Rect, usize) {
        let count = self.ids().len().max(1) as i32;
        let (above, below) = (row.y - GAP - area.y, area.bottom() - row.bottom() - GAP);
        let wanted = count.min(ROWS) * ROW.1 + 2 * EDGE;
        let w = ROW.0 + 2 * EDGE;
        if let Some((p, all)) = self.part.filter(|_| above < wanted && wanted <= area.h) {
            // It can be on the buttons, but not on the part.
            let places = [all.right() + GAP, all.x - GAP - w, p.right() + 2 * GAP, p.x - 2 * GAP - w];
            if let Some(x) = places.into_iter().find(|x| *x >= area.x && x + w <= area.right()) {
                let y = row.y.clamp(area.y, area.bottom() - wanted);
                return (Rect { x, y, w, h: wanted }, (wanted / ROW.1) as usize);
            }
        }
        let is_above = above >= wanted || above >= below;
        let rows = ((above.max(below).min(wanted) - 2 * EDGE) / ROW.1).max(1);
        let h = rows * ROW.1 + 2 * EDGE;
        let x = (row.x + (row.w - w) / 2).clamp(area.x, (area.right() - w).max(area.x));
        let y = if is_above { row.y - GAP - h } else { row.bottom() + GAP };
        (Rect { x, y, w, h }, rows as usize)
    }

    /// The first row after the wheel went that far.
    pub fn scrolled(&self, by: i32, row: Rect, area: Rect) -> usize {
        let last = self.ids().len().saturating_sub(self.place(row, area).1);
        self.from.min(last).saturating_add_signed(by as isize).min(last)
    }

    pub fn items(&self, row: Rect, area: Rect, pointer: (i32, i32)) -> Vec<Item> {
        let (back, rows) = self.place(row, area);
        let mut items = vec![Item { look: Look::Back, at: back, click: None }];
        for (i, id) in self.ids().into_iter().skip(self.scrolled(0, row, area)).take(rows).enumerate() {
            let at = Rect { x: back.x + EDGE, y: back.y + EDGE + i as i32 * ROW.1, w: ROW.0, h: ROW.1 };
            let is_here = at.has(pointer);
            if let Some(around) = self.layers.place(id).filter(|_| is_here) {
                // Under the list
                items.insert(0, Item { look: Look::Around(0xffff_ffff), at: around, click: None });
            }
            let shows = !self.hidden.contains(&id);
            let click = Some(if self.switches { Click::Toggle(id) } else { Click::Choose(id) });
            let name = short(self.layers.name(id), if self.switches { 18 } else { 26 });
            items.push(Item { look: Look::Window(name, shows, is_here), at, click });
            let (w, h) = THUMBNAIL;
            let picture = Rect { x: at.x + 6, y: at.y + (at.h - h) / 2, w, h };
            items.push(Item { look: Look::Thumbnail(id), at: picture, click });
            if !self.switches {
                continue;
            }
            let switch = |n: i32| {
                let (x, y) = (at.right() - 4 - n * (SWITCH + 4), at.y + (at.h - SWITCH) / 2);
                Rect { x: x + 4, y, w: SWITCH, h: SWITCH }
            };
            let is_alone = *self.hidden == self.layers.others(id);
            let alone = Look::Switch(Symbol::Alone, is_alone);
            items.push(Item { look: alone, at: switch(2), click: Some(Click::Isolate(id)) });
            let eye = Look::Switch(if shows { Symbol::Eye } else { Symbol::EyeOff }, false);
            items.push(Item { look: eye, at: switch(1), click });
        }
        items
    }
}
