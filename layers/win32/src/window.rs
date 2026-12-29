// SPDX-License-Identifier: MIT
//! Windows of programs, and how they look on the desktop.
//!
//! Win32 counts the frame as a part of the window, and the program draws it. We
//! put a title bar of the desktop over the caption. Borders at the other sides
//! aren't shown but still take the pointer, as on Windows itself. A window whose
//! client part reaches into its caption draws its own title bar, so it stays as
//! it is.
//!
//! Both sides can move and resize a window. Each [`Notice::Configure`] has a
//! number, and a program says which one it has seen last. What it says about its
//! position before that is old news.
use crate::view::{Picture, View};
use crate::{Id, Key, Layer};
use bw32::{ex_style, style, Drag, Layered, Notice, Rect, Show, State, MAX_ICON, STACK_BACK, STACK_FRONT};
use bw_app::titlebar::{Button, TitleBar};
use bw_native::{Order, Place, Popup};
use bwos::{Access, Handle, SharedMemory};
use bwwm::{Area, FULLSCREEN, MAXIMIZED, MAX_SIZE, MINIMIZED};
use std::time::{Duration, Instant};

/// How far outside a window its edges can be taken.
pub const GRIP: i32 = 6;
const MAX_WINDOWS: usize = 500;
/// Pixels in all windows of a session together.
const MAX_AREA: i64 = 120 << 20;
/// How long to wait for pixels of a new size.
const PATIENCE: Duration = Duration::from_millis(100);
/// Where there are no pixels yet.
const EMPTY: u32 = 0xfff0_f0f0;
const OPAQUE: u32 = 0xff00_0000;

pub struct Window {
    pub program: Id,
    pub state: State,
    title: String,
    /// The parts of it that are there.
    pub shape: Option<Vec<Rect>>,
    /// None if a layered window hasn't said how yet.
    pub layered: Option<Layered>,
    /// Its size and pixels, if it has one, and whether the compositor should hear of it.
    icon: Option<((u32, u32), Vec<u32>)>,
    new_icon: bool,
    memory: Option<SharedMemory>,
    pixels: Vec<u32>,
    size: (i32, i32),
    /// Since when the pixels don't have the size of the window.
    odd: Option<Instant>,
    /// It has pixels for being visible this time.
    has_drawn: bool,
    /// The program waits for [`Notice::Shown`].
    waits: bool,
    pub dirty: bool,

    pub slot: Option<u32>,
    /// What it is a popup of.
    parent: Option<Key>,
    /// The compositor knows the slot.
    committed: bool,
    pub frame: Option<TitleBar>,
    buttons: Vec<Button>,
    /// The program wanted it to have the keyboard.
    pub wants_focus: bool,
    /// Give it the keyboard as soon as it is shown.
    activate: bool,
    /// The compositor thinks that it never wants the keyboard.
    passive: bool,
    /// The number of the last [`Notice::Configure`].
    count: u32,
    /// The rectangle that both sides know of, and the last one that was neither
    /// maximized nor full screen.
    known: Rect,
    normal: Rect,
    /// Goes to the compositor when the program moves it.
    place: Place,
    /// The compositor hasn't seen `place` yet.
    placing: bool,
    /// Maximized or full screen, as the compositor knows it, and whether that
    /// was our wish and is still unanswered.
    pub level: u32,
    asked: bool,
    pub minimized: bool,
    /// Which edges the user drags. Zero while moving.
    pub drag: Option<u32>,
}

bw_abi::keep!(
    struct Window {
        program, state, title, shape, layered, icon = None, memory, pixels, size, odd, has_drawn, waits, dirty, slot, parent, committed,
        wants_focus, activate, passive, count, known, normal, place, placing, level, asked, minimized, drag
    // The title bar comes with the next picture.
    } new { frame: None, buttons: vec![], new_icon: true }
);

/// Which parts of a window are what, on its session's screen.
pub struct Fit {
    /// What the user sees as the window.
    pub visible: Rect,
    /// Our title bar, or empty.
    pub bar: Rect,
    /// How far it can be taken outside.
    pub grip: i32,
}

impl Window {
    fn has(&self, bits: u32) -> bool {
        self.state.style & bits == bits
    }

    fn has_ex(&self, bits: u32) -> bool {
        self.state.ex_style & bits == bits
    }

    pub fn is_disabled(&self) -> bool {
        self.has(style::DISABLED)
    }

    pub fn is_visible(&self) -> bool {
        self.has(style::VISIBLE)
    }

    pub fn can_maximize(&self) -> bool {
        self.has(style::MAXIMIZEBOX)
    }

    fn is_framed(&self) -> bool {
        self.has(style::CAPTION) || self.has(style::THICKFRAME)
    }

    /// Whether the client part leaves room for the usual caption.
    fn has_caption(&self) -> bool {
        let s = &self.state;
        self.has(style::CAPTION) && s.frame_top > 0 && s.client.top - s.window.top >= s.frame_top as i32
    }

    fn side(&self) -> i32 {
        if self.is_framed() {
            self.state.frame_side as i32
        } else {
            0
        }
    }

    /// The monitor that it covers, if it is one that does so.
    pub fn full(&self, view: &View) -> Option<Rect> {
        view.covered(&self.state.window).filter(|_| !self.has_caption() && !self.has(style::MINIMIZE))
    }

    pub fn is_full(&self, view: &View) -> bool {
        self.full(view).is_some()
    }

    pub fn fit(&self, view: &View) -> Fit {
        let (s, side) = (&self.state, self.side());
        let (w, c) = (&s.window, &s.client);
        if let Some(visible) = self.full(view) {
            return Fit { visible, bar: Rect::default(), grip: 0 };
        }
        let mut v = *w;
        if self.has(style::MAXIMIZE) {
            // The borders are off the screen, unless the program did it itself.
            let work = &view.monitor(w).work;
            v.left += (work.left - w.left).clamp(0, side);
            v.top += (work.top - w.top).clamp(0, side);
            v.right -= (w.right - work.right).clamp(0, side);
            v.bottom -= (w.bottom - work.bottom).clamp(0, side);
        } else {
            let there = |border: i32| if border >= side { side } else { 0 };
            v.left += there(c.left - w.left);
            v.right -= there(w.right - c.right);
            v.bottom -= there(w.bottom - c.bottom);
            if !self.has(style::CAPTION) {
                v.top += there(c.top - w.top);
            }
        }
        if v.is_empty() {
            v = *w;
        }
        let end = (w.top + s.frame_top as i32).min(v.bottom);
        let bar = if self.has_caption() && end > v.top { Rect { bottom: end, ..v } } else { Rect::default() };
        let edges = self.has(style::THICKFRAME) && !self.has(style::MAXIMIZE) && !bar.is_empty();
        Fit { visible: v, bar, grip: if edges { GRIP } else { 0 } }
    }

    /// The whole window for the part that the user sees.
    fn around(&self, visible: Rect, view: &View) -> Rect {
        let (f, w) = (self.fit(view).visible, &self.state.window);
        Rect {
            left: visible.left - (f.left - w.left),
            top: visible.top - (f.top - w.top),
            right: visible.right + (w.right - f.right),
            bottom: visible.bottom + (w.bottom - f.bottom),
        }
    }

    /// Take another rectangle, with a frame as thick as it is.
    fn reframe(&mut self, window: Rect) {
        let (w, c) = (self.state.window, self.state.client);
        self.state.client = Rect {
            left: window.left + (c.left - w.left),
            top: window.top + (c.top - w.top),
            right: window.right - (w.right - c.right),
            bottom: window.bottom - (w.bottom - c.bottom),
        };
        self.state.window = window;
    }

    pub fn set_title(&mut self, title: String) {
        if let Some(f) = &mut self.frame {
            f.set_title(&title);
        }
        (self.title, self.dirty) = (title, true);
    }

    /// The program says that it moved the window.
    fn is_news(&self) -> bool {
        self.state.seen == self.count
    }

    /// Something that would look wrong with a title bar or a place of its own.
    fn is_plain(&self) -> bool {
        !self.has(style::CAPTION)
            && self.state.style & (style::THICKFRAME | style::SYSMENU) == 0
            && !self.has_ex(ex_style::APPWINDOW)
    }

    /// All that can be seen of the window. Popups show it as it is.
    fn paint(&mut self, fit: &Fit, active: bool) -> Picture {
        let (v, origin) = (&fit.visible, &self.state.window);
        let mut to = Picture::new(v.width() + 2 * fit.grip, v.height() + 2 * fit.grip);
        let how = self.layered.filter(|_| self.has_ex(ex_style::LAYERED)).unwrap_or_default();
        let key = how.key.map(|k| k & 0xff_ffff);
        let whole = [Rect::new(0, 0, origin.width(), origin.height())];
        let there = Rect::new(0, 0, self.size.0, self.size.1);
        // The parts of a shape don't overlap, so together they aren't larger.
        let mut left = origin.width() as i64 * origin.height() as i64;
        for r in self.shape.as_deref().unwrap_or(&whole) {
            let r = r.meet(&whole[0]).moved(origin.left, origin.top).meet(v);
            if r.is_empty() {
                continue;
            }
            left -= r.width() as i64 * r.height() as i64;
            if left < 0 {
                break;
            }
            for y in r.top..r.bottom {
                let row = (y - v.top + fit.grip) as usize * to.width;
                let start = row + (r.left - v.left + fit.grip) as usize;
                let out = &mut to.pixels[start..][..r.width() as usize];
                let from = Rect { top: y, bottom: y + 1, ..r }.moved(-origin.left, -origin.top);
                let have = from.meet(&there);
                if have.is_empty() {
                    out.fill(EMPTY);
                    continue;
                }
                let at = have.top as usize * self.size.0 as usize;
                let (out, rest) = out.split_at_mut(have.width() as usize);
                rest.fill(EMPTY);
                for (to, p) in out.iter_mut().zip(&self.pixels[at + have.left as usize..]) {
                    *to = match how.pixels {
                        true => *p,
                        false if key == Some(p & 0xff_ffff) => 0,
                        false => p | OPAQUE,
                    };
                }
            }
        }
        if how.alpha < 255 {
            let a = how.alpha as u32;
            let less = |p: u32| (0..4).fold(0, |all, i| all | ((p >> (i * 8) & 255) * a / 255) << (i * 8));
            to.pixels.iter_mut().for_each(|p| *p = less(*p));
        }
        if let Some(f) = self.frame.as_mut().filter(|_| !fit.bar.is_empty()) {
            let bar = f.draw(fit.bar.width(), active);
            let first = (fit.bar.top - v.top + fit.grip) as usize;
            for (y, row) in bar.chunks_exact(fit.bar.width() as usize).enumerate() {
                let start = (first + y) * to.width + fit.grip as usize;
                to.pixels[start..][..row.len()].copy_from_slice(row);
            }
        }
        to
    }
}

fn sane(r: &Rect) -> Rect {
    const FAR: i32 = 4 * MAX_SIZE as i32;
    let (left, top) = (r.left.clamp(-FAR, FAR), r.top.clamp(-FAR, FAR));
    let limit = MAX_SIZE as i32 - 100;
    Rect::new(left, top, r.width().clamp(0, limit), r.height().clamp(0, limit))
}

impl Layer {
    pub fn set_window(&mut self, program: Id, key: Key, mut state: State) -> Result<(), String> {
        (state.window, state.client) = (sane(&state.window), sane(&state.client));
        (state.frame_top, state.frame_side) = (state.frame_top.min(200), state.frame_side.min(100));
        let view = self.sessions[&key.0].view.clone();
        if let Some(w) = self.windows.get(&key) {
            if w.program != program {
                return Err("it changed a window of another program".into());
            }
        } else {
            let mine = self.windows.values().filter(|w| w.program == program).count();
            if key.1 == 0 {
                return Err("a window without a number".into());
            }
            if mine >= MAX_WINDOWS {
                return Err("too many windows".into());
            }
            let place = Place { x: 0, y: 0, count: 0 };
            let w = Window {
                program,
                state,
                title: String::new(),
                shape: None,
                layered: None,
                icon: None,
                new_icon: false,
                memory: None,
                pixels: vec![],
                size: (0, 0),
                odd: None,
                has_drawn: false,
                waits: false,
                dirty: true,
                slot: None,
                parent: None,
                committed: false,
                frame: None,
                buttons: vec![],
                wants_focus: false,
                activate: false,
                passive: false,
                count: state.seen,
                known: state.window,
                normal: state.window,
                place,
                placing: true,
                level: 0,
                asked: false,
                minimized: false,
                drag: None,
            };
            self.windows.insert(key, w);
        }
        let w = self.windows.get_mut(&key).unwrap();
        let at = |r: &Rect| (r.left, r.top);
        let before = at(&w.fit(&view).visible);
        let old = std::mem::replace(&mut w.state, state);
        w.dirty = true;
        let (small, was_small) = (state.style & style::MINIMIZE != 0, old.style & style::MINIMIZE != 0);
        if !small {
            if w.is_news() {
                // Without its borders, what is seen starts elsewhere in the same window.
                let moved = at(&state.window) != at(&w.known) || at(&w.fit(&view).visible) != before;
                w.placing |= moved && w.drag.is_none();
                w.known = state.window;
            }
            if state.style & style::MAXIMIZE == 0 && !w.is_full(&view) {
                w.normal = state.window;
            }
        }
        if (w.state.window.width(), w.state.window.height()) != w.size {
            w.odd.get_or_insert_with(Instant::now);
        } else {
            w.odd = None;
        }
        if !w.is_visible() || (!small && state.window.is_empty()) {
            (w.has_drawn, w.wants_focus, w.activate) = (false, w.wants_focus && w.is_visible(), false);
            return self.close_slot(key);
        }
        if let Some(slot) = w.slot {
            let (minimize, restore) = (small && !was_small && !w.minimized, !small && was_small && w.minimized);
            let r = match (minimize, restore) {
                (true, _) => self.display.set_state(slot, MINIMIZED),
                (_, true) => self.display.activate(slot),
                _ => Ok(()),
            };
            self.sent(r);
        }
        if state.style & style::DISABLED != old.style & style::DISABLED {
            self.input.check_focus();
        }
        Ok(())
    }

    pub fn destroy(&mut self, key: Key) {
        let _ = self.close_slot(key);
        self.windows.remove(&key);
        self.stacked.retain(|k| *k != key);
    }

    /// Take a window off the desktop. Its popups have to belong to something
    /// else then.
    fn close_slot(&mut self, key: Key) -> Result<(), String> {
        let Some(slot) = self.windows.get_mut(&key).and_then(|w| w.slot.take()) else { return Ok(()) };
        let popups: Vec<Key> = self.windows.iter().filter(|(_, w)| w.parent == Some(key)).map(|(k, _)| *k).collect();
        popups.into_iter().for_each(|k| drop(self.close_slot(k)));
        self.slots.remove(&slot);
        let w = self.windows.get_mut(&key).unwrap();
        (w.committed, w.parent, w.level, w.asked, w.minimized) = (false, None, 0, false, false);
        (w.placing, w.drag, w.dirty, w.new_icon) = (true, None, true, w.icon.is_some());
        self.window_gone(key);
        let r = self.display.destroy(slot);
        self.sent(r);
        Ok(())
    }

    /// New pixels from the program.
    pub fn show(&mut self, key: Key, size: (u32, u32), damage: Rect, new: Option<Handle>) -> Result<(), String> {
        let used: i64 = self.windows.iter().filter(|(k, _)| k.0 == key.0 && **k != key).map(|(_, w)| w.area()).sum();
        let w = self.windows.get_mut(&key).unwrap();
        let (width, height) = size;
        if width == 0 || height == 0 || width > MAX_SIZE || height > MAX_SIZE {
            return Err(format!("a window of {width}x{height} pixels"));
        }
        let size = (width as i32, height as i32);
        let count = width as usize * height as usize;
        if let Some(handle) = new {
            if used + count as i64 > MAX_AREA {
                return Err("too many pixels in its windows".into());
            }
            let memory = SharedMemory::open(handle, Access::ReadOnly).map_err(|e| e.to_string())?;
            if memory.words() < count {
                return Err("a window is larger than its memory".into());
            }
            (w.memory, w.size) = (Some(memory), size);
            w.pixels = vec![0; count];
        }
        let memory = w.memory.as_ref().filter(|_| w.size == size).ok_or("pixels without memory")?;
        let d = damage.meet(&Rect::new(0, 0, size.0, size.1));
        let rows = if d.is_empty() { 0..0 } else { d.top..d.bottom };
        for y in rows {
            let row = y as usize * width as usize;
            let part = row + d.left as usize..row + d.right as usize;
            memory.copy_out(part.start, &mut w.pixels[part]);
        }
        if (w.state.window.width(), w.state.window.height()) == w.size {
            w.odd = None;
        }
        (w.has_drawn, w.waits, w.dirty) = (true, true, true);
        Ok(())
    }

    pub fn stack(&mut self, key: Key, after: u32) {
        self.stacked.retain(|k| *k != key);
        let at = match after {
            STACK_FRONT => 0,
            STACK_BACK => self.stacked.len(),
            other => self.stacked.iter().position(|k| *k == (key.0, other)).map_or(0, |i| i + 1),
        };
        self.stacked.insert(at, key);
        let slot = |l: &Layer, k: Key| l.windows.get(&k).filter(|w| w.committed && w.parent.is_none())?.slot;
        let Some(mine) = slot(self, key) else { return };
        let order = match after {
            STACK_FRONT => Order::Front,
            STACK_BACK => Order::Back,
            other => match slot(self, (key.0, other)) {
                Some(s) => Order::Behind(s),
                None => return,
            },
        };
        let r = self.display.order(mine, order);
        self.sent(r);
    }

    /// A window is on the desktop now. Others may have gone in front of it since
    /// the program first showed it.
    fn catch_up(&mut self, key: Key) {
        let Some(at) = self.stacked.iter().position(|k| *k == key) else { return };
        let there = |k: &&Key| k.0 == key.0 && self.windows[*k].committed && self.windows[*k].parent.is_none();
        if let Some(front) = self.stacked[..at].iter().rev().find(there) {
            self.stack(key, front.1);
        }
    }

    /// A program wants a window to have the keyboard.
    pub fn foreground(&mut self, key: Key) {
        let Some(w) = self.windows.get_mut(&key).filter(|w| w.is_visible()) else { return };
        w.wants_focus = true;
        if w.parent.is_some() {
            // Not a menu after all.
            let _ = self.close_slot(key);
            return;
        }
        if self.input.told == Some(key) || self.input.told.is_some_and(|t| t.0 != key.0) {
            return;
        }
        match w.slot.filter(|_| w.committed) {
            // The compositor may think that it can't have it.
            Some(_) if w.passive => (w.activate, w.dirty) = (true, true),
            Some(slot) => {
                let r = self.display.activate(slot);
                self.sent(r);
            }
            None => w.activate = true,
        }
    }

    pub fn start_drag(&mut self, key: Key, how: Drag, program: bool) {
        let w = self.windows.get_mut(&key).unwrap();
        let Some(slot) = w.slot.filter(|_| w.committed && w.level == 0 && w.parent.is_none()) else { return };
        // Nothing would ever end it otherwise.
        if !self.input.is_pressed() {
            return;
        }
        let edges = match how {
            Drag::Move => 0,
            Drag::Size(e) => e & 15,
        };
        w.drag = Some(edges);
        self.input.drag_began(program.then_some(key));
        let r = match edges {
            0 => self.display.start_move(slot),
            _ => self.display.start_resize(slot, edges),
        };
        self.sent(r);
        self.tell_owner(key, Notice::Dragged { window: key.1, began: true });
    }

    /// Ask the program to change the window.
    fn configure(&mut self, key: Key, rect: Rect, show: Show, edges: u32) {
        let w = self.windows.get_mut(&key).unwrap();
        let maximized = w.has(style::MAXIMIZE);
        if w.known == rect && (show == Show::Maximized) == maximized && w.is_news() {
            return;
        }
        w.count = w.count.wrapping_add(1);
        w.known = rect;
        let count = w.count;
        self.tell_owner(key, Notice::Configure { window: key.1, rect, show, edges, count });
    }

    // From the compositor.

    pub fn configured(&mut self, slot: u32, size: (u32, u32), state: u32) {
        let Some(key) = self.slots.get(&slot).copied() else { return };
        let view = self.sessions[&key.0].view.clone();
        let w = self.windows.get_mut(&key).unwrap();
        // It wants an answer even if nothing changed.
        w.dirty = true;
        let was = std::mem::replace(&mut w.level, state & (MAXIMIZED | FULLSCREEN));
        if let Some(f) = &mut w.frame {
            f.set_maximized(w.level != 0);
        }
        // The program knows, since that was its idea.
        if std::mem::take(&mut w.asked) || w.level & FULLSCREEN != 0 {
            return;
        }
        if w.level & MAXIMIZED != 0 {
            let (work, side) = (view.monitor(&w.known).work, w.side());
            let rect = Rect::new(work.left - side, work.top - side, work.width() + 2 * side, work.height() + 2 * side);
            return self.configure(key, rect, Show::Maximized, 0);
        }
        // Back from being maximized, all of it is as it was.
        let current = if was != 0 { w.normal } else { w.known };
        let said = w.state;
        w.reframe(current);
        w.state.style &= !style::MAXIMIZE;
        let mut v = w.fit(&view).visible;
        let edges = w.drag.unwrap_or(0);
        if was == 0 && size.0 != 0 && size.1 != 0 {
            let (width, height) = (view.shrink(size.0 as i32), view.shrink(size.1 as i32));
            if edges & bwwm::LEFT != 0 {
                v.left = v.right - width;
            }
            if edges & bwwm::TOP != 0 {
                v.top = v.bottom - height;
            }
            (v.right, v.bottom) = (v.left + width, v.top + height);
        }
        let rect = w.around(v, &view);
        w.state = said;
        self.configure(key, rect, Show::Normal, edges);
    }

    pub fn moved(&mut self, slot: u32, x: i32, y: i32) {
        let Some(key) = self.slots.get(&slot).copied() else { return };
        let view = self.sessions[&key.0].view.clone();
        let w = self.windows.get_mut(&key).unwrap();
        // The program has moved it since, or it can't be moved.
        if w.placing || w.level != 0 || w.has(style::MAXIMIZE) || w.parent.is_some() {
            return;
        }
        let (x, y) = view.off_real(x, y);
        let said = w.state;
        w.reframe(w.known);
        let v = w.fit(&view).visible;
        w.state = said;
        let rect = w.known.moved(x - v.left, y - v.top);
        if rect != w.known {
            self.configure(key, rect, Show::Normal, 0);
        }
    }

    pub fn minimized(&mut self, slot: u32, minimized: bool) {
        let Some(key) = self.slots.get(&slot).copied() else { return };
        let w = self.windows.get_mut(&key).unwrap();
        (w.minimized, w.dirty) = (minimized, true);
        if w.has(style::MINIMIZE) != minimized {
            self.tell_owner(key, Notice::Minimize { window: key.1, minimized });
        }
    }

    // Showing.

    /// The window that this one can be a popup of.
    fn popup_parent(&self, key: Key) -> Option<Key> {
        let w = &self.windows[&key];
        // Nor is it a menu if it covers everything.
        if !w.is_plain() || w.wants_focus || w.has(style::MAXIMIZE) || w.is_full(&self.sessions[&key.0].view) {
            return None;
        }
        let shown = |k: &Key| *k != key && self.windows.get(k).is_some_and(|p| p.slot.is_some() && !p.minimized);
        let focus =
            self.input.told.filter(|t| t.0 == key.0 && self.windows.get(t).is_some_and(|p| p.program == w.program));
        self.owners(key).into_iter().find(shown).or(focus.filter(shown))
    }

    pub fn is_popup(&self, key: Key) -> bool {
        self.windows.get(&key).is_some_and(|w| w.parent.is_some())
    }

    /// The windows that own a window, nearest first.
    pub fn owners(&self, key: Key) -> Vec<Key> {
        let mut all = vec![];
        let mut next = self.windows.get(&key).map(|w| w.state.owner);
        while let Some(o) = next.filter(|o| *o != 0 && *o != key.1 && !all.contains(&(key.0, *o))) {
            all.push((key.0, o));
            next = self.windows.get(&(key.0, o)).map(|w| w.state.owner);
        }
        all
    }

    /// Send windows that changed to the compositor. Returns when to do it again
    /// if one has to wait.
    pub fn draw_windows(&mut self) -> Option<Instant> {
        let mut again: Option<Instant> = None;
        // Popups need what they belong to first.
        let mut due: Vec<Key> = self.windows.iter().filter(|(_, w)| w.dirty || w.waits).map(|(k, _)| *k).collect();
        due.sort_by_key(|k| (self.windows[k].is_plain(), self.owners(*k).len(), *k));
        for key in due {
            if self.windows[&key].dirty {
                let later = self.draw(key);
                again = [again, later].into_iter().flatten().min();
            }
            let w = self.windows.get_mut(&key).unwrap();
            // Whoever isn't seen needn't wait for the screen.
            let hidden = w.slot.is_none() || w.minimized || w.has(style::MINIMIZE);
            if w.waits && (!w.dirty || hidden || w.odd.is_some()) {
                w.waits = false;
                self.tell_owner(key, Notice::Shown { window: key.1 });
            }
        }
        again
    }

    fn draw(&mut self, key: Key) -> Option<Instant> {
        let w = &self.windows[&key];
        let layered_unset = w.has_ex(ex_style::LAYERED) && w.layered.is_none();
        if !w.is_visible() || !w.has_drawn || layered_unset || w.has(style::MINIMIZE) || w.state.window.is_empty() {
            return None;
        }
        // Better the old picture for a moment than half of the new one.
        if let Some(at) = w.odd.map(|t| t + PATIENCE).filter(|at| *at > Instant::now()) {
            return Some(at);
        }
        let view = self.sessions[&key.0].view.clone();
        let fit = w.fit(&view);
        let full = w.is_full(&view);
        if w.slot.is_none() {
            let parent = self.popup_parent(key);
            // It says no by itself if there are too many.
            let slot = self.display.create(&w.title, 1, 1).ok()?;
            self.slots.insert(slot, key);
            let w = self.windows.get_mut(&key).unwrap();
            (w.slot, w.parent, w.placing) = (Some(slot), parent, true);
        }
        let slot = self.windows[&key].slot.unwrap();
        if !self.display.is_ready(slot) {
            return None;
        }
        let w = &self.windows[&key];
        let mut popup = None;
        if let Some(parent) = w.parent {
            let p = &self.windows[&parent];
            let slot = p.slot.filter(|_| p.committed)?;
            let (above, mine) = (p.fit(&view).visible, fit.visible);
            let letterbox = p.is_full(&view) && view.mode.is_some();
            let corner = if letterbox { view.origin } else { view.onto_real(above.left, above.top) };
            let at = view.onto_real(mine.left, mine.top);
            popup = Some(Popup { parent: slot, x: at.0 - corner.0, y: at.1 - corner.1 });
        }
        let ordinary = |k: &Key| self.windows.get(k).filter(|o| o.committed && o.parent.is_none())?.slot;
        let owner = self.owners(key).iter().find_map(ordinary);
        let app = self.programs[&w.program].name.trim_end_matches(".exe").to_string();
        let active = self.input.told == Some(key);

        let mut buttons = vec![];
        if !fit.bar.is_empty() && w.has(style::SYSMENU) {
            let kinds = [(style::MINIMIZEBOX, Button::Minimize), (style::MAXIMIZEBOX, Button::Maximize)];
            buttons.extend(kinds.iter().filter(|(bit, _)| w.has(*bit)).map(|(_, b)| *b));
            buttons.push(Button::Close);
        }
        let w = self.windows.get_mut(&key).unwrap();
        if fit.bar.is_empty() {
            w.frame = None;
        } else if w.frame.as_ref().is_none_or(|f| f.height != fit.bar.height()) || w.buttons != buttons {
            let mut frame = TitleBar::new(&self.look, &w.title, &buttons, Some(fit.bar.height()));
            frame.set_maximized(w.level != 0);
            (w.frame, w.buttons) = (Some(frame), buttons);
        }
        let mut picture = w.paint(&fit, active);
        let mut grip = fit.grip;
        let (left, top) = view.onto_real(fit.visible.left, fit.visible.top);
        if full && view.mode.is_some() {
            let mut all = Picture::new(view.real.0, view.real.1);
            all.pixels.fill(OPAQUE);
            let (x, y) = view.corner;
            all.draw_scaled(&picture, x, y, view.real.0 - 2 * x, view.real.1 - 2 * y);
            picture = all;
        } else if view.scale != 1.0 {
            let side = |v: usize| view.grow(v as i32).clamp(1, MAX_SIZE as i32);
            let mut all = Picture::new(side(picture.width), side(picture.height));
            let (width, height) = (all.width as i32, all.height as i32);
            all.draw_scaled(&picture, 0, 0, width, height);
            grip = view.grow(grip).min((width - 1) / 2).min((height - 1) / 2);
            picture = all;
        }
        if std::mem::take(&mut w.placing) {
            w.place = Place { x: left, y: top, count: w.place.count.wrapping_add(1) };
            // Those are placed relative to it.
            self.windows.values_mut().filter(|p| p.parent == Some(key)).for_each(|p| p.dirty = true);
        }
        let w = self.windows.get_mut(&key).unwrap();
        let (width, height, grip) = (picture.width as u32, picture.height as u32, grip as u32);
        let everything = Area { x: 0, y: 0, w: width, h: height };
        let ghost = w.has_ex(ex_style::LAYERED | ex_style::TRANSPARENT);
        let shy = w.has_ex(ex_style::NOACTIVATE) || w.is_plain() && !full;
        let passive = popup.is_none() && shy && !w.wants_focus;
        let alpha = !fit.bar.is_empty() || w.shape.is_some() || w.has_ex(ex_style::LAYERED);
        // The program doesn't say how small it can be, only that it has one size.
        let is_fixed = !w.has(style::THICKFRAME);
        let (place, title, above) = (w.place, w.title.clone(), w.has_ex(ex_style::TOPMOST));
        let show = |display: &mut bw_native::Display| {
            display.resize(slot, width, height)?;
            let mut r = display.record_mut(slot)?;
            r.geometry = Area { x: grip, y: grip, w: width - 2 * grip, h: height - 2 * grip };
            r.least = if is_fixed { (r.geometry.w, r.geometry.h) } else { (0, 0) };
            r.most = r.least;
            r.input = if ghost { Area::default() } else { everything };
            (r.popup, r.owner, r.place) = (popup, owner, popup.is_none().then_some(place));
            (r.title, r.app, r.alpha, r.passive, r.above) = (title, app, alpha, passive, above);
            drop(r);
            display.draw(slot, &picture.pixels)
        };
        let r = show(&mut self.display);
        if self.sent(r) != Some(true) {
            return None;
        }
        let w = self.windows.get_mut(&key).unwrap();
        let new = !std::mem::replace(&mut w.committed, true);
        (w.dirty, w.passive) = (false, passive);
        let level = match (full, w.has(style::MAXIMIZE)) {
            _ if popup.is_some() => 0,
            (true, _) => FULLSCREEN,
            (_, true) => MAXIMIZED,
            _ => 0,
        };
        let mut wishes = vec![];
        if w.is_news() && level != w.level {
            (w.level, w.asked) = (level, true);
            wishes.push(self.display.set_state(slot, level));
        }
        if std::mem::take(&mut w.activate) && !passive {
            wishes.push(self.display.activate(slot));
        }
        for r in wishes {
            self.sent(r);
        }
        if new && passive {
            self.catch_up(key);
        }
        self.send_icon(key);
        None
    }

    /// Tell the compositor, if it has the window and that is new.
    pub fn send_icon(&mut self, key: Key) {
        let w = &self.windows[&key];
        let Some(slot) = w.slot.filter(|_| w.new_icon && w.committed && w.parent.is_none()) else { return };
        let (size, pixels) = w.icon.as_ref().map_or(((0, 0), &[][..]), |(size, pixels)| (*size, pixels));
        let r = self.display.icon(slot, size, pixels);
        if self.sent(r) == Some(true) {
            self.windows.get_mut(&key).unwrap().new_icon = false;
        }
    }
}

impl Window {
    /// Without a size, it has none.
    pub fn set_icon(&mut self, size: (u32, u32), memory: Option<Handle>) -> Result<(), String> {
        self.new_icon = true;
        if size.0 == 0 || size.1 == 0 {
            self.icon = None;
            return Ok(());
        }
        if size.0 > MAX_ICON || size.1 > MAX_ICON {
            return Err(format!("an icon of {}x{} pixels", size.0, size.1));
        }
        let memory = memory.ok_or("an icon without memory")?;
        let memory = SharedMemory::open(memory, Access::ReadOnly).map_err(|e| e.to_string())?;
        let mut pixels = vec![0; (size.0 * size.1) as usize];
        if memory.words() < pixels.len() {
            return Err("an icon is larger than its memory".into());
        }
        memory.copy_out(0, &mut pixels);
        self.icon = Some((size, pixels));
        Ok(())
    }

    fn area(&self) -> i64 {
        self.size.0 as i64 * self.size.1 as i64
    }
}
