// SPDX-License-Identifier: MIT
//! Layers and their windows: what is where, and who gets input.
//!
//! Window management policy, small on purpose: new windows cascade from the
//! center, and a click raises and focuses.
//!
//! | Shortcut | Action |
//! |---|---|
//! | Alt+Tab | Go through windows, most recent first |
//! | Super+Q | Close |
//! | Super+M | Maximize or restore |
//! | Super+left drag | Move |
//! | Super+right drag | Resize by the nearest corner |
use crate::screen::{Picture, Rect, Screen};
use bwos::{Handle, SharedMemory, Source};
use bwwm::{Area, Event, Record, Request, Server, Slot, MAX_BUFFERS, MAX_BUFFER_WORDS, MAX_SIZE, MAX_WINDOWS};
use bwwm::{BOTTOM, FULLSCREEN, LEFT, MAXIMIZED, RESIZING, RIGHT, TOP};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CASCADE: i32 = 32;
const MIN_SIZE: i32 = 40;
/// An app that hasn't changed size by now probably won't.
const RESIZE_TIME: Duration = Duration::from_millis(200);

mod key {
    pub const TAB: u32 = 15;
    pub const Q: u32 = 16;
    pub const M: u32 = 50;
    pub const ALT: [u32; 2] = [56, 100];
    pub const SUPER: [u32; 2] = [125, 126];
    /// Keys that change what other keys mean while held.
    pub const MODIFIERS: [u32; 8] = [29, 97, 42, 54, 56, 100, 125, 126];
}

struct Layer {
    name: String,
    server: Server,
    buffers: BTreeMap<u32, Rc<SharedMemory>>,
}

/// Layer number and record index.
type Key = (u32, u32);

pub struct Window {
    key: Key,
    /// The geometry, on screen.
    pub rect: Rect,
    pub record: Record,
    buffer: Rc<SharedMemory>,
    presented: Option<u32>,
    pub state: u32,
    /// Where to go back to from maximized or full screen.
    restore: Option<Rect>,
    /// Position to take once the window has its new size.
    place: Option<(i32, i32)>,
    /// While resizing by the left or top, the opposite edges stay put.
    anchor: Option<(u32, Rect)>,
    /// A size asked for that has not been drawn yet, and when.
    asked: Option<(Instant, (i32, i32))>,
    /// Position its layer knows about.
    told: Option<(i32, i32)>,
    /// Size to ask for next.
    want: Option<(i32, i32)>,
}

enum Drag {
    Move { window: Key, dx: i32, dy: i32 },
    Resize { window: Key, edges: u32, from: (i32, i32), rect: Rect },
}

#[derive(Default)]
pub struct Desktop {
    layers: BTreeMap<u32, Layer>,
    next_layer: u32,
    /// Back to front. Popups are always above their parent.
    windows: Vec<Window>,
    placed: i32,
    focus: Option<Key>,
    pointer: (i32, i32),
    /// Where the pointer was when the button went down.
    pressed_at: (i32, i32),
    /// The window that believes the pointer is on it.
    hover: Option<Key>,
    /// The window a button was pressed on keeps the pointer until all buttons
    /// are released.
    grab: Option<Key>,
    drag: Option<Drag>,
    buttons: u32,
    keys: BTreeSet<u32>,
    /// Keys used for a shortcut; their release isn't passed on either.
    swallowed: BTreeSet<u32>,
    /// While Alt+Tab is held: the order it started with, and how far along.
    cycle: Option<(Vec<Key>, usize)>,
    dirty: bool,
}

impl Window {
    fn is_popup(&self) -> bool {
        self.record.popup.is_some()
    }

    /// Where all its pixels go, shadows included.
    fn pixels(&self) -> Rect {
        let (r, g) = (self.rect, self.record.geometry);
        Rect { x: r.x - g.x as i32, y: r.y - g.y as i32, w: self.record.width as i32, h: self.record.height as i32 }
    }

    fn takes(&self, x: i32, y: i32) -> bool {
        let (p, i) = (self.pixels(), self.record.input);
        Rect { x: p.x + i.x as i32, y: p.y + i.y as i32, w: i.w as i32, h: i.h as i32 }.contains(x, y)
    }
}

impl Desktop {
    pub fn add_layer(&mut self, name: &str, screen: &Screen) -> std::io::Result<Vec<Handle>> {
        let (mut server, handles) = Server::new()?;
        // The ring is new, so there is room.
        let _ = server.push(Event::Screen { width: screen.w as u32, height: screen.h as u32 });
        self.next_layer += 1;
        self.layers.insert(self.next_layer, Layer { name: name.into(), server, buffers: BTreeMap::new() });
        Ok(handles)
    }

    pub fn sources(&self) -> impl Iterator<Item = (u32, &dyn Source)> {
        self.layers.iter().map(|(id, l)| (*id, l.server.source()))
    }

    /// Back to front.
    pub fn windows(&self) -> impl Iterator<Item = (&Window, bool)> {
        self.windows.iter().map(|w| (w, self.focus == Some(w.key)))
    }

    fn find(&self, key: Key) -> Option<&Window> {
        self.windows.iter().find(|w| w.key == key)
    }

    fn find_mut(&mut self, key: Key) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.key == key)
    }

    /// The window itself, then its parent, and so on.
    fn ancestors(&self, key: Key) -> Vec<Key> {
        let mut chain = vec![key];
        while let Some(p) = self.find(chain[chain.len() - 1]).and_then(|w| w.record.popup) {
            // Parents are older than their popups and can't change, so this ends.
            chain.push((key.0, p.parent));
        }
        chain
    }

    fn root(&self, key: Key) -> Key {
        *self.ancestors(key).last().unwrap()
    }

    /// Handle what a layer sent, dropping the layer if it breaks the rules.
    pub fn read_layer(&mut self, id: u32, screen: &Screen) {
        // A limited number, so a busy layer can't starve the others.
        for _ in 0..64 {
            let Some(layer) = self.layers.get_mut(&id) else { return };
            let result = match layer.server.next_request() {
                Ok(None) => return,
                Ok(Some(request)) => self.serve(id, request, screen),
                Err(e) => Err(e.to_string()),
            };
            if let Err(why) = result {
                return self.drop_layer(id, &why);
            }
        }
    }

    fn serve(&mut self, id: u32, request: Request, screen: &Screen) -> Result<(), String> {
        let layer = self.layers.get_mut(&id).unwrap();
        match request {
            Request::Commit { window } if window < MAX_WINDOWS as u32 => return self.update((id, window), screen),
            Request::Commit { .. } => return Err("window number out of range".into()),
            Request::Remove { window } => {
                self.remove(|w| w.key == (id, window));
                self.send((id, window), Event::Removed { window });
            }
            // Windows showing it keep it alive until they change.
            Request::Detach { buffer } => drop(layer.buffers.remove(&buffer).ok_or("detached an unknown buffer")?),
            Request::Attach { buffer, memory } => {
                let total: usize = layer.buffers.values().map(|b| b.words()).sum();
                if layer.buffers.len() >= MAX_BUFFERS || memory.words() > MAX_BUFFER_WORDS - total {
                    return Err("too many buffers".into());
                }
                if layer.buffers.insert(buffer, Rc::new(memory)).is_some() {
                    return Err("attached a buffer twice".into());
                }
            }
            Request::Move { window } => {
                if self.holds((id, window)) {
                    self.start_move((id, window));
                }
            }
            Request::Resize { window, edges } => {
                if self.holds((id, window)) {
                    self.start_resize((id, window), edges);
                }
            }
            Request::SetState { window, state } => self.set_state((id, window), state, screen),
        }
        Ok(())
    }

    /// Whether the user is holding a button on this window.
    fn holds(&self, key: Key) -> bool {
        self.grab.is_some_and(|g| self.root(g) == key)
    }

    fn update(&mut self, key: Key, screen: &Screen) -> Result<(), String> {
        let layer = &self.layers[&key.0];
        let record = match layer.server.read(key.1 as usize) {
            // Another commit or a remove is on its way.
            Slot::Busy | Slot::Unused => return Ok(()),
            Slot::Used(r) => r,
        };
        let old = self.find(key);
        if old.is_some_and(|w| w.record == record) {
            return Ok(());
        }
        let (w, h) = (record.width, record.height);
        if w == 0 || h == 0 || w > MAX_SIZE || h > MAX_SIZE {
            return Err(format!("window size {w}x{h}"));
        }
        let inside = |a: Area| a.x <= w && a.y <= h && a.w <= w - a.x && a.h <= h - a.y;
        if !inside(record.geometry) || record.geometry.w == 0 || record.geometry.h == 0 || !inside(record.input) {
            return Err("geometry or input is outside the window".into());
        }
        let buffer = layer.buffers.get(&record.buffer).ok_or("window shows an unknown buffer")?.clone();
        if buffer.words() < (w * h) as usize {
            return Err("window is larger than its buffer".into());
        }
        if old.is_some_and(|w| w.record.popup.map(|p| p.parent) != record.popup.map(|p| p.parent)) {
            return Err("window changed its parent".into());
        }
        let (gw, gh) = (record.geometry.w as i32, record.geometry.h as i32);
        let parent = match record.popup {
            Some(p) => match self.find((key.0, p.parent)) {
                Some(w) if w.key != key => Some((w.rect.x, w.rect.y, p)),
                // The parent was closed first. The popup will follow.
                _ => return Ok(()),
            },
            None => None,
        };
        let new = old.is_none();
        self.dirty = true;
        if new {
            let rect = match parent {
                Some(_) => Rect { x: 0, y: 0, w: gw, h: gh },
                None => {
                    let step = self.placed % 8 * CASCADE;
                    self.placed += 1;
                    let start = |room: i32, size: i32| ((room - size) / 2 + step).min(room - size).max(0);
                    Rect { x: start(screen.w, gw), y: start(screen.h, gh), w: gw, h: gh }
                }
            };
            self.windows.push(Window {
                key,
                rect,
                record,
                buffer,
                presented: None,
                state: 0,
                restore: None,
                place: None,
                anchor: None,
                asked: None,
                told: None,
                want: None,
            });
            if parent.is_none() {
                self.set_focus(Some(key));
            }
            self.raise(self.root(key));
        } else {
            let window = self.find_mut(key).unwrap();
            (window.rect.w, window.rect.h) = (gw, gh);
            window.record = record;
            window.buffer = buffer;
            window.asked = None;
            let mut to = window.place.take().unwrap_or((window.rect.x, window.rect.y));
            if let Some((edges, r)) = window.anchor {
                if edges & LEFT != 0 {
                    to.0 = r.x + r.w - gw;
                }
                if edges & TOP != 0 {
                    to.1 = r.y + r.h - gh;
                }
            }
            if parent.is_none() {
                self.move_to(key, to.0, to.1);
            }
            self.ask(key);
        }
        self.place_popups(key);
        Ok(())
    }

    /// Put popups where they belong, for this window and everything on it.
    fn place_popups(&mut self, changed: Key) {
        // Parents come before their popups in the list.
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let Some(p) = w.record.popup else { continue };
            if !self.ancestors(w.key).contains(&changed) {
                continue;
            }
            if let Some(parent) = self.find((w.key.0, p.parent)).map(|w| w.rect) {
                let w = &mut self.windows[i];
                // Saturate, since the layer chose the offset.
                (w.rect.x, w.rect.y) = (parent.x.saturating_add(p.x), parent.y.saturating_add(p.y));
                let limit = 4 * MAX_SIZE as i32;
                (w.rect.x, w.rect.y) = (w.rect.x.clamp(-limit, limit), w.rect.y.clamp(-limit, limit));
            }
        }
    }

    fn move_to(&mut self, key: Key, x: i32, y: i32) {
        let Some(w) = self.find_mut(key) else { return };
        if (w.rect.x, w.rect.y) != (x, y) {
            (w.rect.x, w.rect.y) = (x, y);
            self.dirty = true;
            self.place_popups(key);
        }
    }

    /// Ask for the wanted size, one request at a time so that a slow app isn't
    /// buried while the user drags.
    fn ask(&mut self, key: Key) {
        let resizing = matches!(self.drag, Some(Drag::Resize { window, .. }) if window == key);
        let Some(w) = self.find_mut(key) else { return };
        if w.asked.is_some_and(|(t, _)| t.elapsed() < RESIZE_TIME) {
            return;
        }
        if let Some((width, height)) = w.want.take() {
            w.asked = Some((Instant::now(), (width, height)));
            let state = w.state | if resizing { RESIZING } else { 0 };
            let (width, height) = (width as u32, height as u32);
            self.send(key, Event::Configure { window: key.1, width, height, state });
        }
    }

    fn set_state(&mut self, key: Key, state: u32, screen: &Screen) {
        let state = state & (MAXIMIZED | FULLSCREEN);
        let Some(w) = self.find_mut(key).filter(|w| !w.is_popup()) else { return };
        let was = std::mem::replace(&mut w.state, state);
        w.anchor = None;
        if state != 0 {
            if was == 0 {
                w.restore = Some(w.rect);
            }
            w.want = Some((screen.w, screen.h));
            w.place = Some((0, 0));
        } else {
            let r = w.restore.take().unwrap_or(w.rect);
            // It was this large from the start, so let the app choose.
            let full = (r.w, r.h) == (screen.w, screen.h);
            w.want = Some(if full { (0, 0) } else { (r.w, r.h) });
            w.place = Some((r.x, r.y));
        }
        // Answer even if a request is outstanding; the states changed.
        w.asked = None;
        self.ask(key);
    }

    fn start_move(&mut self, key: Key) {
        // Apps ask a little after the press. Catch up with what they missed.
        let ((x, y), (now_x, now_y)) = (self.pressed_at, self.pointer);
        let Some(w) = self.find_mut(key).filter(|w| w.state == 0) else { return };
        w.anchor = None;
        let to = (w.rect.x + now_x - x, w.rect.y + now_y - y);
        self.drag = Some(Drag::Move { window: key, dx: x - w.rect.x, dy: y - w.rect.y });
        self.grab = None;
        self.move_to(key, to.0, to.1);
    }

    fn start_resize(&mut self, key: Key, edges: u32) {
        let from = self.pressed_at;
        let Some(w) = self.find_mut(key).filter(|w| w.state == 0) else { return };
        let rect = w.rect;
        w.anchor = Some((edges, rect));
        self.drag = Some(Drag::Resize { window: key, edges, from, rect });
        self.grab = None;
        self.continue_drag();
    }

    fn end_drag(&mut self) {
        if let Some(Drag::Resize { window, .. }) = self.drag.take() {
            // Say once more, without the resizing state.
            if let Some(w) = self.find_mut(window) {
                let size = w.want.or(w.asked.map(|(_, size)| size)).unwrap_or((w.rect.w, w.rect.h));
                w.want = Some(size);
                w.asked = None;
            }
            self.ask(window);
        }
    }

    fn remove(&mut self, gone: impl Fn(&Window) -> bool) {
        let gone: Vec<Key> = self.windows.iter().filter(|w| gone(w)).map(|w| w.key).collect();
        if gone.is_empty() {
            return;
        }
        // Popups go with their parent.
        let keep: Vec<bool> =
            self.windows.iter().map(|w| !self.ancestors(w.key).iter().any(|k| gone.contains(k))).collect();
        let mut keep = keep.into_iter();
        self.windows.retain(|_| keep.next().unwrap());
        self.dirty = true;
        let exists = |k: &Key| self.windows.iter().any(|w| w.key == *k);
        self.grab = self.grab.filter(exists);
        self.hover = self.hover.filter(exists);
        if let Some(Drag::Move { window, .. } | Drag::Resize { window, .. }) = &self.drag {
            if !exists(window) {
                self.drag = None;
            }
        }
        if !self.focus.as_ref().is_some_and(exists) {
            self.focus = None;
            self.set_focus(self.windows.iter().rfind(|w| !w.is_popup()).map(|w| w.key));
        }
    }

    fn drop_layer(&mut self, id: u32, why: &str) {
        let Some(layer) = self.layers.remove(&id) else { return };
        eprintln!("compositor: dropped layer {}: {why}", layer.name);
        self.remove(|w| w.key.0 == id);
    }

    /// Queue an event for a window's layer, dropping the layer if it has
    /// stopped reading.
    fn send(&mut self, key: Key, event: Event) {
        if let Some(l) = self.layers.get_mut(&key.0) {
            if !l.server.push(event) {
                self.drop_layer(key.0, "stopped reading events");
            }
        }
    }

    fn set_focus(&mut self, to: Option<Key>) {
        if self.focus == to {
            return;
        }
        let from = std::mem::replace(&mut self.focus, to);
        if let Some(k) = from {
            self.send(k, Event::Focus { window: k.1, focused: false });
        }
        if let Some(k) = to {
            self.send(k, Event::Focus { window: k.1, focused: true });
            for code in key::MODIFIERS {
                if self.keys.contains(&code) {
                    self.send(k, Event::Held { window: k.1, code });
                }
            }
        }
    }

    /// Bring a window and its popups to the front.
    fn raise(&mut self, root: Key) {
        let above: Vec<bool> = self.windows.iter().map(|w| self.root(w.key) == root).collect();
        let (mut front, mut back) = (vec![], vec![]);
        for (w, up) in std::mem::take(&mut self.windows).into_iter().zip(above) {
            if up { &mut front } else { &mut back }.push(w);
        }
        back.append(&mut front);
        self.windows = back;
        self.dirty = true;
    }

    /// The window under the pointer, or the one holding on to it.
    fn target(&self) -> Option<Key> {
        let (x, y) = self.pointer;
        self.grab.or_else(|| self.windows.iter().rev().find(|w| w.takes(x, y)).map(|w| w.key))
    }

    /// Pointer position within a window's pixels.
    fn inside(&self, key: Key) -> (i32, i32) {
        let origin = self.find(key).map_or((0, 0), |w| (w.pixels().x, w.pixels().y));
        (self.pointer.0 - origin.0, self.pointer.1 - origin.1)
    }

    /// Tell windows about the pointer entering, leaving or moving.
    fn update_pointer(&mut self, moved: bool) {
        let target = if self.drag.is_some() { None } else { self.target() };
        let entered = target != self.hover;
        if let Some(k) = self.hover.filter(|_| entered) {
            self.send(k, Event::PointerLeave { window: k.1 });
        }
        self.hover = target;
        if let Some(k) = target.filter(|_| moved || entered) {
            let (x, y) = self.inside(k);
            self.send(k, Event::PointerMove { window: k.1, x, y });
        }
    }

    /// Bring the dragged window up to date with the pointer.
    fn continue_drag(&mut self) {
        let (x, y) = self.pointer;
        match self.drag {
            Some(Drag::Move { window, dx, dy }) => self.move_to(window, x - dx, y - dy),
            Some(Drag::Resize { window, edges, from, rect }) => {
                let size = |less: u32, more: u32, start: i32, by: i32| {
                    let change = if edges & more != 0 { by } else { 0 } - if edges & less != 0 { by } else { 0 };
                    (start + change).clamp(MIN_SIZE, MAX_SIZE as i32)
                };
                let want = (size(LEFT, RIGHT, rect.w, x - from.0), size(TOP, BOTTOM, rect.h, y - from.1));
                if let Some(w) = self.find_mut(window) {
                    w.want = Some(want);
                }
                self.ask(window);
            }
            None => {}
        }
    }

    /// Whether the user is moving or resizing this window.
    pub fn is_dragged(&self, w: &Window) -> bool {
        matches!(self.drag, Some(Drag::Move { window, .. } | Drag::Resize { window, .. }) if window == w.key)
    }

    pub fn move_pointer(&mut self, x: i32, y: i32, screen: &Screen) {
        self.pointer = (x.clamp(0, screen.w - 1), y.clamp(0, screen.h - 1));
        self.continue_drag();
        self.update_pointer(true);
    }

    pub fn press_button(&mut self, button: u32, pressed: bool) {
        self.update_pointer(false);
        let bit = 1 << (button & 31);
        if !pressed {
            self.buttons &= !bit;
            let target = self.hover;
            if self.buttons == 0 {
                self.grab = None;
                self.end_drag();
            }
            if let Some(k) = target {
                let (x, y) = self.inside(k);
                self.send(k, Event::Button { window: k.1, button, pressed, x, y });
            }
            return self.update_pointer(false);
        }
        self.buttons |= bit;
        if self.drag.is_some() {
            return;
        }
        // Clicking anywhere else closes menus.
        let spared = self.hover.map(|k| self.ancestors(k)).unwrap_or_default();
        let popups: Vec<Key> = self.windows.iter().filter(|w| w.is_popup()).map(|w| w.key).collect();
        for k in popups.into_iter().rev().filter(|k| !spared.contains(k)) {
            self.send(k, Event::Close { window: k.1 });
        }
        let Some(k) = self.hover else { return };
        if self.grab.is_none() {
            let root = self.root(k);
            self.grab = Some(k);
            self.pressed_at = self.pointer;
            self.raise(root);
            self.set_focus(Some(root));
            if key::SUPER.iter().any(|s| self.keys.contains(s)) && (button == 1 || button == 3) {
                if button == 1 {
                    self.start_move(root);
                } else {
                    // Its layer may just have been dropped.
                    let Some(r) = self.find(root).map(|w| w.rect) else { return };
                    let (x, y) = self.pointer;
                    let side = if x < r.x + r.w / 2 { LEFT } else { RIGHT };
                    self.start_resize(root, side | if y < r.y + r.h / 2 { TOP } else { BOTTOM });
                }
                return self.update_pointer(false);
            }
        }
        let (x, y) = self.inside(k);
        self.send(k, Event::Button { window: k.1, button, pressed, x, y });
    }

    pub fn scroll(&mut self, x: i32, y: i32) {
        self.update_pointer(false);
        if let Some(k) = self.hover {
            self.send(k, Event::Scroll { window: k.1, x, y });
        }
    }

    pub fn press_key(&mut self, code: u32, pressed: bool, screen: &Screen) {
        let held = |set: &BTreeSet<u32>, keys: [u32; 2]| keys.iter().any(|k| set.contains(k));
        if pressed {
            self.keys.insert(code);
            if self.shortcut(code, held(&self.keys, key::SUPER), held(&self.keys, key::ALT), screen) {
                self.swallowed.insert(code);
                return;
            }
        } else {
            self.keys.remove(&code);
            if !held(&self.keys, key::ALT) {
                self.cycle = None;
            }
            if self.swallowed.remove(&code) {
                return;
            }
        }
        if let Some(k) = self.focus {
            self.send(k, Event::Key { window: k.1, code, pressed });
        }
    }

    fn shortcut(&mut self, code: u32, sup: bool, alt: bool, screen: &Screen) -> bool {
        match code {
            key::TAB if alt => {
                let (order, at) = self.cycle.get_or_insert_with(|| {
                    (self.windows.iter().rev().filter(|w| !w.is_popup()).map(|w| w.key).collect(), 0)
                });
                if !order.is_empty() {
                    *at = (*at + 1) % order.len();
                    let next = order[*at];
                    // It may have closed since.
                    if self.find(next).is_some() {
                        self.raise(next);
                        self.set_focus(Some(next));
                    }
                }
            }
            key::Q if sup => {
                if let Some(k) = self.focus {
                    self.send(k, Event::Close { window: k.1 });
                }
            }
            key::M if sup => {
                if let Some(w) = self.focus.and_then(|k| self.find(k)) {
                    self.set_state(w.key, if w.state == 0 { MAXIMIZED } else { 0 }, screen);
                }
            }
            _ => return false,
        }
        true
    }

    /// Ask windows with this title to close. Returns how many there were.
    pub fn close(&mut self, title: &str) -> usize {
        let keys: Vec<Key> = self.windows.iter().filter(|w| w.record.title == title).map(|w| w.key).collect();
        keys.iter().for_each(|k| self.send(*k, Event::Close { window: k.1 }));
        keys.len()
    }

    pub fn needs_drawing(&self) -> bool {
        self.dirty
    }

    /// Draw, and tell layers what is now on screen.
    pub fn present(&mut self, screen: &mut Screen) {
        self.dirty = false;
        // Windows may have moved under the pointer.
        self.update_pointer(false);
        let picture = |w: &Window| (w.pixels(), w.buffer.clone(), w.record.alpha);
        let list: Vec<_> = self.windows.iter().map(picture).collect();
        let list: Vec<_> =
            list.iter().map(|(rect, b, alpha)| Picture { rect: *rect, pixels: b, alpha: *alpha }).collect();
        screen.draw(&list);
        let mut news = Vec::new();
        for w in &mut self.windows {
            if w.presented.replace(w.record.serial) != Some(w.record.serial) {
                news.push((w.key, Event::Presented { window: w.key.1, serial: w.record.serial }));
            }
            let at = (w.rect.x, w.rect.y);
            if !w.is_popup() && w.told.replace(at) != Some(at) {
                news.push((w.key, Event::Moved { window: w.key.1, x: at.0, y: at.1 }));
            }
        }
        for (k, event) in news {
            self.send(k, event);
        }
    }

    /// Wake layers that have news.
    pub fn flush(&mut self) {
        self.layers.values_mut().for_each(|l| l.server.flush());
    }
}
