// SPDX-License-Identifier: MIT
//! The tree of windows: where they are, what of them can be seen, and telling
//! apps to draw what has come into view.
//!
//! Pixels are kept for windows right below the root, together with everything
//! inside of them. A window further down draws into the same pixels, limited to
//! what of it isn't covered.
use crate::cursor::Cursor;
use crate::manage::Top;
use crate::region::{Rect, Region};
use crate::server::*;
use crate::surface::{fill, Mode, Paint, Shared};
use bw_abi::keep;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use x11rb_protocol::protocol::xproto::{Property as Change, *};

/// Largest piece of data that can hang on a window.
const MAX_PROPERTY: usize = 64 << 20;

#[derive(Clone, Default)]
pub enum Background {
    #[default]
    None,
    Parent,
    Color(u32),
    Pixmap(Shared),
}

keep!(
    enum Background {
        None,
        Parent,
        Color(color),
        Pixmap(pixmap),
    }
);

pub struct Property {
    pub kind: u32,
    pub format: u8,
    pub data: Vec<u8>,
}

keep!(struct Property { kind, format, data });

#[derive(Default)]
pub struct Window {
    pub parent: u32,
    /// From back to front.
    pub children: Vec<u32>,
    /// Outer corner, counted from the parent's inside. On screen for tops.
    pub x: i32,
    pub y: i32,
    /// Size of the inside.
    pub w: i32,
    pub h: i32,
    pub border: i32,
    pub depth: u8,
    pub visual: u32,
    pub input_only: bool,
    pub mapped: bool,
    pub free: bool,
    pub background: Background,
    pub border_color: u32,
    pub bit_gravity: u32,
    pub win_gravity: u32,
    pub colormap: u32,
    pub masks: BTreeMap<u32, u32>,
    /// The same for the input extension, for each app and device.
    pub input_masks: BTreeMap<(u32, u16), u32>,
    /// None is that of the parent.
    pub cursor: Option<Cursor>,
    /// Input that isn't passed on to the parent.
    pub dont_propagate: u32,
    pub properties: BTreeMap<u32, Property>,
    /// Counted from the inside, like everything about shapes.
    pub shape: Option<Region>,
    pub clip_shape: Option<Region>,
    pub input_shape: Option<Region>,
    pub shape_watchers: Vec<u32>,
    /// For those right below the root, while they are mapped.
    pub top: Option<Top>,
    /// The pixels, border included, of others that don't use those of the window
    /// around them.
    pub offscreen: Option<Shared>,
    /// Apps that want that for this window or for all right in it, and whether
    /// they show the pixels by themselves.
    pub redirects: Vec<(u32, bool)>,
    pub redirects_inside: Vec<(u32, bool)>,
}

keep!(
    struct Window {
        parent, children, x, y, w, h, border, depth, visual, input_only, mapped, free, background, border_color,
        bit_gravity, win_gravity, colormap, masks, input_masks, cursor, dont_propagate, properties, shape,
        clip_shape, input_shape, shape_watchers, top, offscreen = None, redirects = vec![],
        redirects_inside = vec![]
    }
);

impl Window {
    pub fn outer(&self) -> Rect {
        Rect::new(self.x, self.y, self.w + 2 * self.border, self.h + 2 * self.border)
    }

    /// Wine gives windows without a size an empty shape, and version 9 doesn't
    /// always take it back when they get one.
    fn outgrow_shape(&mut self) {
        if (self.w, self.h) == (1, 1) && self.shape.as_ref().is_some_and(|s| s.rects().is_empty()) {
            self.shape = None;
        }
    }

    pub fn everyone(&self) -> u32 {
        self.masks.values().fold(0, |a, m| a | m)
    }
}

/// Which way a corner goes when the size changes, for each gravity: zero, half
/// or all of the difference.
pub fn pull(gravity: u32) -> Option<(i32, i32)> {
    (1..=9).contains(&gravity).then(|| ((gravity as i32 - 1) % 3, (gravity as i32 - 1) / 3))
}

/// What could be seen of a window, and where it was.
type Seen = HashMap<u32, (Rc<Region>, (i32, i32), (i32, i32))>;

impl Server {
    pub fn window(&self, id: u32) -> Res<&Window> {
        self.windows.get(&id).ok_or(Fail(BAD_WINDOW, id))
    }

    pub fn window_mut(&mut self, id: u32) -> Res<&mut Window> {
        self.windows.get_mut(&id).ok_or(Fail(BAD_WINDOW, id))
    }

    /// The window itself, its parent and so on, without the root.
    pub fn line(&self, id: u32) -> Vec<u32> {
        let up = |w: &u32| self.windows.get(w).map(|w| w.parent);
        std::iter::successors(Some(id), up).take_while(|w| *w != ROOT && *w != 0).collect()
    }

    pub fn top_of(&self, id: u32) -> Option<u32> {
        self.line(id).last().copied()
    }

    pub fn is_visible(&self, id: u32) -> bool {
        self.line(id).iter().all(|w| self.windows[w].mapped)
    }

    /// Where the inside of a window starts, in the pixels that it is drawn on.
    /// Those are nearly always the ones of its top.
    pub fn origin(&self, id: u32) -> (i32, i32) {
        let line = self.canvas_line(id);
        let (top, rest) = line.split_last().unwrap();
        let start = self.windows[top].border;
        rest.iter().map(|w| &self.windows[w]).fold((start, start), |a, w| (a.0 + w.x + w.border, a.1 + w.y + w.border))
    }

    /// Where the inside of a window starts on screen.
    pub fn screen_origin(&self, id: u32) -> (i32, i32) {
        self.line(id).iter().map(|w| &self.windows[w]).fold((0, 0), |a, w| (a.0 + w.x + w.border, a.1 + w.y + w.border))
    }

    /// The area a window covers, borders included, with its inside at this
    /// point.
    fn body(&self, w: &Window, (x, y): (i32, i32)) -> Region {
        let b = w.border;
        let all = Rect::new(x - b, y - b, w.w + 2 * b, w.h + 2 * b);
        w.shape.as_ref().map_or(all.into(), |s| s.moved(x, y).within(&all))
    }

    /// What can be seen of a window, in the pixels that it is drawn on. With
    /// `inferiors` that includes its children, and with `border` its border.
    fn compute_visible(&self, id: u32, inferiors: bool, border: bool) -> Region {
        self.visible_from(&self.canvas_line(id), self.origin(id), inferiors, border)
    }

    /// Where the inside of a window is in the pixels of the one around it, and
    /// what can be seen of it there, even if it has its own ones.
    pub fn place_outside(&self, id: u32) -> (i32, i32) {
        let w = &self.windows[&id];
        let (x, y) = self.origin(w.parent);
        (x + w.x + w.border, y + w.y + w.border)
    }

    pub fn visible_outside(&self, id: u32) -> Region {
        let line = [vec![id], self.canvas_line(self.windows[&id].parent)].concat();
        self.visible_from(&line, self.place_outside(id), true, true)
    }

    /// All that there is to draw on for a window and its border, counted from its
    /// inside.
    pub fn border_clip(&self, id: u32) -> Region {
        let (x, y) = self.origin(id);
        self.compute_visible(id, true, true).moved(-x, -y)
    }

    /// The same for the first in a line of windows, each in the next one.
    fn visible_from(&self, line: &[u32], mut at: (i32, i32), inferiors: bool, border: bool) -> Region {
        let id = line[0];
        if !self.is_visible(id) || self.windows[&id].input_only {
            return Region::default();
        }
        let w = &self.windows[&id];
        let inside = Rect::new(at.0, at.1, w.w, w.h);
        let mut left = self.body(w, at);
        if !border {
            left = left.within(&inside);
            if let Some(s) = &w.clip_shape {
                left = left.meet(&s.moved(at.0, at.1));
            }
        }
        let cover = |left: Region, children: &[u32], (x, y): (i32, i32)| {
            // What an app shows by itself is only there where it says so.
            let there = children.iter().filter(|c| self.redirected(**c) != Some(true)).map(|c| &self.windows[c]);
            there.filter(|c| c.mapped && !c.input_only).fold(left, |left, c| {
                let to = (x + c.x + c.border, y + c.y + c.border);
                if left.bounds().meet(&c.outer().moved(x, y)).is_empty() {
                    left
                } else {
                    left.minus(&self.body(c, to))
                }
            })
        };
        if !inferiors {
            left = cover(left, &w.children, at);
        }
        for pair in line.windows(2) {
            let (child, parent) = (&self.windows[&pair[0]], &self.windows[&pair[1]]);
            at = (at.0 - child.x - child.border, at.1 - child.y - child.border);
            left = left.within(&Rect::new(at.0, at.1, parent.w, parent.h));
            for s in [&parent.shape, &parent.clip_shape].into_iter().flatten() {
                left = left.meet(&s.moved(at.0, at.1));
            }
            let above = parent.children.iter().position(|c| *c == pair[0]).map_or(0, |i| i + 1);
            left = cover(left, &parent.children[above..], at);
        }
        left
    }

    pub fn visible(&self, id: u32, inferiors: bool) -> Rc<Region> {
        if let Some(r) = self.visible.borrow().get(&(id, inferiors)) {
            return r.clone();
        }
        let r = Rc::new(self.compute_visible(id, inferiors, false));
        self.visible.borrow_mut().insert((id, inferiors), r.clone());
        r
    }

    /// The parts of a transparent window that show others in it which aren't.
    pub fn opaque_parts(&self, top: u32) -> Vec<Rc<Region>> {
        let mut all = vec![];
        if self.windows[&top].depth == 32 {
            self.below(top, &mut all);
        }
        all.retain(|w| self.windows[w].depth != 32 && !self.windows[w].input_only && self.is_visible(*w));
        let on_top = |w: u32| match self.canvas_root(w) == top {
            true => Some(self.visible(w, false)),
            // Those that we put there.
            false if self.redirected(w) == Some(false) && self.canvas_root(self.windows[&w].parent) == top => {
                Some(Rc::new(self.visible_outside(w)))
            }
            false => None,
        };
        all.into_iter().filter_map(on_top).collect()
    }

    pub fn below(&self, id: u32, out: &mut Vec<u32>) {
        out.push(id);
        self.windows[&id].children.iter().for_each(|c| self.below(*c, out));
    }

    fn seen(&self, top: u32) -> Seen {
        let mut all = vec![];
        if self.windows.get(&top).is_some_and(|w| w.mapped) {
            self.below(top, &mut all);
        }
        let of = |id: u32| {
            let w = &self.windows[&id];
            (id, (self.visible(id, false), self.origin(id), (w.w, w.h)))
        };
        all.into_iter().filter(|w| self.is_visible(*w)).map(of).collect()
    }

    /// Change something about the windows in a top. What comes into view gets
    /// its background, and the apps are told to draw it.
    pub fn rearrange(&mut self, top: u32, change: impl FnOnce(&mut Server)) {
        // Not everything that gets another place is cleared.
        self.settle(top);
        let before = self.seen(top);
        change(self);
        self.visible.borrow_mut().clear();
        self.update_offscreen(top);
        let after = self.seen(top);
        // Parents first, so that a border drawn for a child stays.
        let mut order: Vec<u32> = after.keys().copied().collect();
        order.sort_by_key(|w| self.line(*w).len());
        for id in order {
            let (now, at, size) = &after[&id];
            let keep = before.get(&id).filter(|(_, was, old)| {
                was == at && (old == size || self.windows[&id].bit_gravity == Gravity::NORTH_WEST.into())
            });
            let new = match keep {
                Some((old, ..)) => (**now).clone().minus(old),
                None => (**now).clone(),
            };
            if !before.get(&id).is_some_and(|b| b.1 == *at && b.2 == *size) || !new.is_empty() {
                self.draw_border(id);
            }
            self.expose(id, &new, true);
        }
        self.mark(top);
        self.pointer_maybe_moved();
    }

    /// Clear a part of a window, given in the pixels that it is drawn on.
    pub fn expose(&mut self, id: u32, part: &Region, tell: bool) {
        if part.is_empty() {
            return;
        }
        self.clear(id, part);
        if tell {
            let (x, y) = self.origin(id);
            let n = part.rects().len();
            for (i, r) in part.rects().iter().enumerate() {
                let e = ExposeEvent {
                    response_type: EXPOSE_EVENT,
                    sequence: 0,
                    window: id,
                    x: (r.x0 - x) as u16,
                    y: (r.y0 - y) as u16,
                    width: r.w() as u16,
                    height: r.h() as u16,
                    count: (n - 1 - i) as u16,
                };
                self.tell(id, EventMask::EXPOSURE, e);
            }
        }
    }

    pub fn clear(&mut self, id: u32, part: &Region) {
        // Whose background it is, and where its pattern starts.
        let mut owner = id;
        while let Background::Parent = self.windows[&owner].background {
            owner = self.windows[&owner].parent;
            if owner == ROOT || owner == 0 {
                return;
            }
        }
        // These may be drawn on other pixels.
        let ([a, b], at) = ([owner, id].map(|w| self.screen_origin(w)), self.origin(id));
        let (x, y) = (at.0 + a.0 - b.0, at.1 + a.1 - b.1);
        let root = self.canvas_root(id);
        let Some(canvas) = self.canvas(root) else { return };
        canvas.borrow_mut().settle();
        match &self.windows[&owner].background {
            Background::Color(c) => {
                fill(&mut canvas.borrow_mut(), part, &[part.bounds()], &Paint::Color(*c), Mode::COPY)
            }
            Background::Pixmap(p) => {
                fill(&mut canvas.borrow_mut(), part, &[part.bounds()], &Paint::Tile(&p.borrow(), x, y), Mode::COPY)
            }
            _ => return,
        }
        canvas.borrow().push();
        self.mark_drawn(root);
        self.hurt(Some(root), None, part);
    }

    fn draw_border(&mut self, id: u32) {
        let w = &self.windows[&id];
        if w.border == 0 {
            return;
        }
        let (x, y) = self.origin(id);
        let mut ring = self.compute_visible(id, true, true);
        ring.remove(&Rect::new(x, y, w.w, w.h));
        let root = self.canvas_root(id);
        if let Some(canvas) = self.canvas(root) {
            canvas.borrow_mut().settle();
            fill(&mut canvas.borrow_mut(), &ring, &[ring.bounds()], &Paint::Color(w.border_color), Mode::COPY);
            canvas.borrow().push();
        }
        self.mark_drawn(root);
        self.hurt(Some(root), None, &ring);
    }

    // Requests.

    pub fn create_window(&mut self, c: u32, r: CreateWindowRequest) -> Res {
        self.check_new(c, r.wid)?;
        let parent = self.window(r.parent)?;
        let input_only =
            r.class == WindowClass::INPUT_ONLY || r.class == WindowClass::COPY_FROM_PARENT && parent.input_only;
        if r.width == 0 || r.height == 0 {
            return Err(Fail(BAD_VALUE, 0));
        }
        if !input_only && parent.input_only || input_only && (r.border_width != 0 || r.depth != 0) {
            return Err(Fail(BAD_MATCH, r.wid));
        }
        let depth = if r.depth == 0 && !input_only { parent.depth } else { r.depth };
        let visual = if r.visual == 0 { parent.visual } else { r.visual };
        if !input_only && !VISUALS.contains(&(depth, visual)) {
            return Err(Fail(BAD_MATCH, visual));
        }
        let colormap = parent.colormap;
        // With another depth, there is no sensible border to take over.
        if depth != parent.depth
            && !input_only
            && r.value_list.border_pixel.is_none()
            && r.value_list.border_pixmap.is_none()
        {
            return Err(Fail(BAD_MATCH, r.wid));
        }
        let window = Window {
            parent: r.parent,
            x: r.x as i32,
            y: r.y as i32,
            w: r.width as i32,
            h: r.height as i32,
            border: r.border_width as i32,
            depth,
            visual,
            input_only,
            win_gravity: Gravity::NORTH_WEST.into(),
            colormap,
            ..Default::default()
        };
        self.windows.insert(r.wid, window);
        if let Err(e) = self.change_attributes(c, r.wid, &create_as_change(&r.value_list)) {
            self.windows.remove(&r.wid);
            return Err(e);
        }
        self.windows.get_mut(&r.parent).unwrap().children.push(r.wid);
        let e = CreateNotifyEvent {
            response_type: CREATE_NOTIFY_EVENT,
            sequence: 0,
            parent: r.parent,
            window: r.wid,
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
            border_width: r.border_width,
            override_redirect: self.windows[&r.wid].free,
        };
        self.tell(r.parent, EventMask::SUBSTRUCTURE_NOTIFY, e);
        Ok(())
    }

    pub fn change_attributes(&mut self, c: u32, id: u32, a: &ChangeWindowAttributesAux) -> Res {
        let w = self.window(id)?;
        let depth = w.depth;
        // Everything that can fail comes first.
        let background = match (a.background_pixmap, a.background_pixel) {
            (_, Some(p)) => Some(Background::Color(p)),
            (Some(0), _) => Some(Background::None),
            (Some(1), _) if self.windows.get(&w.parent).is_some_and(|p| p.depth != depth) => {
                return Err(Fail(BAD_MATCH, id));
            }
            (Some(1), _) => Some(Background::Parent),
            (Some(p), _) => {
                let p = self.pixmap(p)?;
                if p.borrow().depth != depth {
                    return Err(Fail(BAD_MATCH, id));
                }
                Some(Background::Pixmap(p))
            }
            _ => None,
        };
        // Patterns in borders went out of fashion, so take one color of it.
        let border = match (a.border_pixmap, a.border_pixel) {
            (_, Some(p)) => Some(p),
            (Some(0), _) => self.windows.get(&w.parent).map(|p| p.border_color),
            (Some(p), _) => Some(self.pixmap(p)?.borrow().get(0, 0)),
            _ => None,
        };
        let cursor = match a.cursor {
            None => None,
            Some(0) => Some(None),
            Some(id) => Some(Some(self.cursor(id)?)),
        };
        let mask = a.event_mask.map(u32::from);
        if let Some(m) = mask {
            let exclusive =
                u32::from(EventMask::SUBSTRUCTURE_REDIRECT | EventMask::RESIZE_REDIRECT | EventMask::BUTTON_PRESS);
            let taken = w.masks.iter().any(|(o, old)| *o != c && old & m & exclusive != 0);
            // We manage windows ourselves.
            let manages = id == ROOT && m & u32::from(EventMask::SUBSTRUCTURE_REDIRECT) != 0;
            if taken || manages || m & INPUT != 0 && !self.may_watch(c, id) {
                return Err(Fail(BAD_ACCESS, id));
            }
        }
        let owned = Self::owner(id) != 0;
        let w = self.windows.get_mut(&id).unwrap();
        if let Some(m) = mask {
            w.masks.insert(c, m);
            w.masks.retain(|_, m| *m != 0);
        }
        // The look of the root is ours.
        if !owned {
            return Ok(());
        }
        if let Some(c) = cursor {
            w.cursor = c;
        }
        if let Some(b) = background {
            w.background = b;
        }
        if let Some(g) = a.bit_gravity {
            w.bit_gravity = g.into();
        }
        if let Some(g) = a.win_gravity {
            w.win_gravity = g.into();
        }
        if let Some(o) = a.override_redirect {
            w.free = o != 0;
        }
        if let Some(m) = a.do_not_propogate_mask {
            w.dont_propagate = m.into();
        }
        if let Some(c) = a.colormap.filter(|c| *c != 0) {
            w.colormap = c;
        }
        if let Some(b) = border {
            w.border_color = b;
            self.draw_border(id);
        }
        Ok(())
    }

    pub fn get_attributes(&mut self, c: u32, id: u32) -> Res {
        let w = self.window(id)?;
        let map_state = match (w.mapped, self.is_visible(id)) {
            (false, _) => MapState::UNMAPPED,
            (true, false) => MapState::UNVIEWABLE,
            _ => MapState::VIEWABLE,
        };
        let r = GetWindowAttributesReply {
            backing_store: BackingStore::NOT_USEFUL,
            sequence: 0,
            length: 0,
            visual: w.visual,
            class: if w.input_only { WindowClass::INPUT_ONLY } else { WindowClass::INPUT_OUTPUT },
            bit_gravity: w.bit_gravity.into(),
            win_gravity: w.win_gravity.into(),
            backing_planes: u32::MAX,
            backing_pixel: 0,
            save_under: false,
            map_is_installed: true,
            map_state,
            override_redirect: w.free,
            colormap: w.colormap,
            all_event_masks: w.everyone().into(),
            your_event_mask: w.masks.get(&c).copied().unwrap_or(0).into(),
            do_not_propagate_mask: w.dont_propagate.into(),
        };
        self.reply(c, r);
        Ok(())
    }

    pub fn drawable_depth(&self, id: u32) -> Res<u8> {
        match self.windows.get(&id) {
            Some(w) => Ok(w.depth),
            None => self.pixmap(id).map(|p| p.borrow().depth).map_err(|_| Fail(BAD_DRAWABLE, id)),
        }
    }

    pub fn get_geometry(&mut self, c: u32, id: u32) -> Res {
        let depth = self.drawable_depth(id)?;
        let (x, y, w, h, border) = match self.windows.get(&id) {
            Some(w) => (w.x, w.y, w.w, w.h, w.border),
            None => {
                let p = self.pixmap(id)?;
                let p = p.borrow();
                (0, 0, p.w, p.h, 0)
            }
        };
        let r = GetGeometryReply {
            depth,
            sequence: 0,
            length: 0,
            root: ROOT,
            x: x as i16,
            y: y as i16,
            width: w as u16,
            height: h as u16,
            border_width: border as u16,
        };
        self.reply(c, r);
        Ok(())
    }

    pub fn destroy(&mut self, id: u32) {
        self.unmap(id);
        self.destroy_rest(id);
    }

    fn destroy_rest(&mut self, id: u32) {
        for c in self.windows[&id].children.clone() {
            self.destroy_rest(c);
        }
        let parent = self.windows[&id].parent;
        for (event, mask) in [(id, EventMask::STRUCTURE_NOTIFY), (parent, EventMask::SUBSTRUCTURE_NOTIFY)] {
            let e = DestroyNotifyEvent { response_type: DESTROY_NOTIFY_EVENT, sequence: 0, event, window: id };
            self.tell(event, mask, e);
        }
        self.tell_drivers(id, true);
        self.windows.remove(&id);
        if let Some(p) = self.windows.get_mut(&parent) {
            p.children.retain(|c| *c != id);
        }
        self.visible.borrow_mut().clear();
        self.window_gone(id);
        self.drop_selections(|s| s.window == id, 1);
        self.selections.watchers.retain(|w| w.1 != id);
        self.screen_watchers.retain(|w| w.1 != id);
        self.monitor_watchers.retain(|w| w.1 != id);
        self.forget_buffers(id);
    }

    pub fn map(&mut self, id: u32) {
        let Some(w) = self.windows.get(&id).filter(|w| !w.mapped) else { return };
        let (parent, free) = (w.parent, w.free);
        if parent == ROOT {
            self.prepare_top(id);
        }
        for (event, mask) in [(id, EventMask::STRUCTURE_NOTIFY), (parent, EventMask::SUBSTRUCTURE_NOTIFY)] {
            let window = id;
            let override_redirect = free;
            let e = MapNotifyEvent { response_type: MAP_NOTIFY_EVENT, sequence: 0, event, window, override_redirect };
            self.tell(event, mask, e);
        }
        let top = self.top_of(id).unwrap_or(id);
        self.rearrange(top, |s| s.windows.get_mut(&id).unwrap().mapped = true);
        let mut all = vec![];
        self.below(id, &mut all);
        all.retain(|w| self.is_visible(*w));
        for w in all {
            // Being covered in part makes no difference to anybody.
            let state = Visibility::UNOBSCURED;
            let e = VisibilityNotifyEvent { response_type: VISIBILITY_NOTIFY_EVENT, sequence: 0, window: w, state };
            self.tell(w, EventMask::VISIBILITY_CHANGE, e);
        }
    }

    pub fn unmap(&mut self, id: u32) {
        let Some(w) = self.windows.get(&id).filter(|w| w.mapped && id != ROOT) else { return };
        let parent = w.parent;
        let top = self.top_of(id).unwrap_or(id);
        self.rearrange(top, |s| s.windows.get_mut(&id).unwrap().mapped = false);
        for (event, mask) in [(id, EventMask::STRUCTURE_NOTIFY), (parent, EventMask::SUBSTRUCTURE_NOTIFY)] {
            let (window, from_configure) = (id, false);
            let e = UnmapNotifyEvent { response_type: UNMAP_NOTIFY_EVENT, sequence: 0, event, window, from_configure };
            self.tell(event, mask, e);
        }
        if parent == ROOT {
            self.close_top(id);
        }
        self.window_hidden(id);
    }

    pub fn reparent(&mut self, r: ReparentWindowRequest) -> Res {
        let (w, parent) = (self.window(r.window)?, self.window(r.parent)?);
        if r.window == ROOT || self.line(r.parent).contains(&r.window) || parent.input_only && !w.input_only {
            return Err(Fail(BAD_MATCH, r.window));
        }
        let (old, mapped, free) = (w.parent, w.mapped, w.free);
        self.unmap(r.window);
        self.windows.get_mut(&old).unwrap().children.retain(|c| *c != r.window);
        self.windows.get_mut(&r.parent).unwrap().children.push(r.window);
        let w = self.windows.get_mut(&r.window).unwrap();
        (w.parent, w.x, w.y) = (r.parent, r.x as i32, r.y as i32);
        self.visible.borrow_mut().clear();
        let all = [
            (r.window, EventMask::STRUCTURE_NOTIFY),
            (old, EventMask::SUBSTRUCTURE_NOTIFY),
            (r.parent, EventMask::SUBSTRUCTURE_NOTIFY),
        ];
        for (event, mask) in all {
            let e = ReparentNotifyEvent {
                response_type: REPARENT_NOTIFY_EVENT,
                sequence: 0,
                event,
                window: r.window,
                parent: r.parent,
                x: r.x,
                y: r.y,
                override_redirect: free,
            };
            self.tell(event, mask, e);
        }
        if mapped {
            self.map(r.window);
        }
        Ok(())
    }

    pub fn configure_window(&mut self, id: u32, a: &ConfigureWindowAux) -> Res {
        let w = self.window(id)?;
        let small = |v: Option<u32>, old: i32| {
            v.map_or(Ok(old), |v| if (1..=65535).contains(&v) { Ok(v as i32) } else { Err(Fail(BAD_VALUE, v)) })
        };
        let (width, height) = (small(a.width, w.w)?, small(a.height, w.h)?);
        let border = a.border_width.map_or(w.border, |b| b.min(1000) as i32);
        let place = |v: Option<i32>, old: i32| v.map_or(old, |v| v as i16 as i32);
        let (x, y) = (place(a.x, w.x), place(a.y, w.y));
        let parent = w.parent;
        if a.sibling.is_some_and(|s| self.windows.get(&s).is_none_or(|s| s.parent != parent)) {
            return Err(Fail(BAD_MATCH, a.sibling.unwrap_or(0)));
        }
        if id == ROOT {
            return Ok(());
        }
        let free = w.free;
        if parent == ROOT && w.mapped {
            if free {
                self.move_free_top(id, x, y);
            } else if (x, y) != (self.windows[&id].x, self.windows[&id].y) {
                self.place_top(id, x, y);
            }
            self.resize_top(id, width, height);
            if let Some(mode) = a.stack_mode {
                self.restack(id, a.sibling, mode);
                if !free && a.sibling.is_none() {
                    self.order_top(id, mode);
                }
            }
            return Ok(());
        }
        let top = self.top_of(parent).unwrap_or(id);
        self.rearrange(top, |s| {
            s.resize_inside(id, width, height);
            let w = s.windows.get_mut(&id).unwrap();
            (w.x, w.y, w.border) = (x, y, border);
            if let Some(mode) = a.stack_mode {
                s.restack(id, a.sibling, mode);
            }
        });
        self.tell_configured(id);
        Ok(())
    }

    /// Change the size, moving children the way they want to.
    pub fn resize_inside(&mut self, id: u32, width: i32, height: i32) {
        self.windows.get_mut(&id).unwrap().outgrow_shape();
        let w = self.windows.get_mut(&id).unwrap();
        let (dx, dy) = (width - w.w, height - w.h);
        (w.w, w.h) = (width, height);
        for c in w.children.clone() {
            let c = self.windows.get_mut(&c).unwrap();
            if let Some((px, py)) = pull(c.win_gravity) {
                c.x += dx * px / 2;
                c.y += dy * py / 2;
            }
        }
    }

    fn restack(&mut self, id: u32, sibling: Option<u32>, mode: StackMode) {
        let parent = self.windows[&id].parent;
        let Some(p) = self.windows.get_mut(&parent) else { return };
        p.children.retain(|c| *c != id);
        let at = sibling.and_then(|s| p.children.iter().position(|c| *c == s));
        let to = match mode {
            StackMode::BELOW | StackMode::BOTTOM_IF => at.unwrap_or(0),
            _ => at.map_or(p.children.len(), |i| i + 1),
        };
        p.children.insert(to, id);
    }

    pub fn tell_configured(&mut self, id: u32) {
        let w = &self.windows[&id];
        let siblings = self.windows.get(&w.parent).map(|p| &p.children[..]).unwrap_or_default();
        let above_sibling = siblings.iter().take_while(|c| **c != id).last().copied().unwrap_or(0);
        let e = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: id,
            window: id,
            above_sibling,
            x: w.x as i16,
            y: w.y as i16,
            width: w.w as u16,
            height: w.h as u16,
            border_width: w.border as u16,
            override_redirect: w.free,
        };
        let parent = w.parent;
        self.tell(id, EventMask::STRUCTURE_NOTIFY, e);
        self.tell(parent, EventMask::SUBSTRUCTURE_NOTIFY, ConfigureNotifyEvent { event: parent, ..e });
        self.tell_drivers(id, false);
    }

    // Properties.

    pub fn set_property(&mut self, id: u32, atom: u32, kind: u32, format: u8, data: Vec<u8>) {
        let Some(w) = self.windows.get_mut(&id) else { return };
        w.properties.insert(atom, Property { kind, format, data });
        self.tell_property(id, atom, CHANGED);
    }

    /// The same with numbers.
    pub fn set_numbers(&mut self, id: u32, name: &str, kind: &str, numbers: &[u32]) {
        let (atom, kind) = (self.atom(name), self.atom(kind));
        self.set_property(id, atom, kind, 32, numbers.iter().flat_map(|n| n.to_le_bytes()).collect());
    }

    fn tell_property(&mut self, window: u32, atom: u32, state: Change) {
        let time = self.time();
        let e = PropertyNotifyEvent { response_type: PROPERTY_NOTIFY_EVENT, sequence: 0, window, atom, time, state };
        self.tell(window, EventMask::PROPERTY_CHANGE, e);
    }

    pub fn change_property(&mut self, c: u32, r: ChangePropertyRequest) -> Res {
        self.window(r.window)?;
        self.check_atom(r.property)?;
        self.check_atom(r.type_)?;
        if ![8, 16, 32].contains(&r.format) {
            return Err(Fail(BAD_VALUE, r.format as u32));
        }
        // What other programs read from the root is ours to say, except for the
        // user's preferences.
        if r.window == ROOT && self.atom_name(r.property).starts_with(b"_NET_") {
            return Ok(());
        }
        if r.window == BRIDGE {
            self.bridge_property(c, r);
            return Ok(());
        }
        let w = self.windows.get_mut(&r.window).unwrap();
        match w.properties.get_mut(&r.property).filter(|_| r.mode != PropMode::REPLACE) {
            Some(p) => {
                if (p.kind, p.format) != (r.type_, r.format) {
                    return Err(Fail(BAD_MATCH, r.property));
                }
                if p.data.len() + r.data.len() > MAX_PROPERTY {
                    return Err(Fail(BAD_ALLOC, 0));
                }
                if r.mode == PropMode::APPEND {
                    p.data.extend_from_slice(&r.data);
                } else {
                    p.data.splice(..0, r.data.iter().copied());
                }
            }
            None => {
                let data = r.data.into_owned();
                w.properties.insert(r.property, Property { kind: r.type_, format: r.format, data });
            }
        }
        self.tell_property(r.window, r.property, CHANGED);
        self.hint_changed(r.window, r.property);
        Ok(())
    }

    pub fn delete_property(&mut self, id: u32, atom: u32) {
        if self.windows.get_mut(&id).is_some_and(|w| w.properties.remove(&atom).is_some()) {
            self.tell_property(id, atom, DELETED);
            self.hint_changed(id, atom);
        }
    }

    pub fn get_property(&mut self, c: u32, r: GetPropertyRequest) -> Res {
        self.check_atom(r.property)?;
        if r.type_ != 0 {
            self.check_atom(r.type_)?;
        }
        let Some(p) = self.window(r.window)?.properties.get(&r.property) else {
            self.reply(c, GetPropertyReply { value_len: 0, ..Default::default() });
            return Ok(());
        };
        let total = p.data.len();
        if r.type_ != 0 && r.type_ != p.kind {
            let (type_, format, bytes_after) = (p.kind, p.format, total as u32);
            self.reply(c, GetPropertyReply { type_, format, bytes_after, ..Default::default() });
            return Ok(());
        }
        let start = r.long_offset as usize * 4;
        if start > total {
            return Err(Fail(BAD_VALUE, r.long_offset));
        }
        let end = total.min(start + r.long_length as usize * 4);
        let value = p.data[start..end].to_vec();
        let reply = GetPropertyReply {
            type_: p.kind,
            format: p.format,
            bytes_after: (total - end) as u32,
            value_len: (value.len() / (p.format as usize / 8)) as u32,
            value,
            ..Default::default()
        };
        self.reply(c, reply);
        if r.delete && end == total {
            self.delete_property(r.window, r.property);
        }
        Ok(())
    }

    pub fn rotate_properties(&mut self, r: RotatePropertiesRequest) -> Res {
        let w = self.window(r.window)?;
        let n = r.atoms.len();
        let unique = (1..n).all(|i| !r.atoms[..i].contains(&r.atoms[i]));
        if !unique || r.atoms.iter().any(|a| !w.properties.contains_key(a)) {
            return Err(Fail(BAD_MATCH, r.window));
        }
        if n == 0 || (r.delta as i32).rem_euclid(n as i32) == 0 {
            return Ok(());
        }
        let w = self.windows.get_mut(&r.window).unwrap();
        let old: Vec<Property> = r.atoms.iter().map(|a| w.properties.remove(a).unwrap()).collect();
        for (i, p) in old.into_iter().enumerate() {
            let to = (i as i32 + r.delta as i32).rem_euclid(n as i32) as usize;
            w.properties.insert(r.atoms[to], p);
        }
        r.atoms.iter().for_each(|a| self.tell_property(r.window, *a, CHANGED));
        Ok(())
    }
}

const CHANGED: Change = Change::NEW_VALUE;
const DELETED: Change = Change::DELETE;

/// Events that say what the user types and does with the pointer.
const INPUT: u32 = 0x3f | 0x7fc0;

fn create_as_change(a: &CreateWindowAux) -> ChangeWindowAttributesAux {
    ChangeWindowAttributesAux {
        background_pixmap: a.background_pixmap,
        background_pixel: a.background_pixel,
        border_pixmap: a.border_pixmap,
        border_pixel: a.border_pixel,
        bit_gravity: a.bit_gravity,
        win_gravity: a.win_gravity,
        backing_store: a.backing_store,
        backing_planes: a.backing_planes,
        backing_pixel: a.backing_pixel,
        override_redirect: a.override_redirect,
        save_under: a.save_under,
        event_mask: a.event_mask,
        do_not_propogate_mask: a.do_not_propogate_mask,
        colormap: a.colormap,
        cursor: a.cursor,
    }
}
