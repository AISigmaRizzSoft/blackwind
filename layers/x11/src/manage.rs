// SPDX-License-Identifier: MIT
//! What a window manager does: windows below the root become windows on the
//! desktop. The parts that only the user can decide, such as where they are, are
//! up to the compositor.
use crate::region::Rect;
use crate::server::*;
use crate::surface::{copy, Mode, Shared, Surface};
use crate::window::Window;
use bw_abi::keep;
pub use bw_app::titlebar::Look;
use bw_app::titlebar::{Button, TitleBar, Used};
use bw_native::{Order, Place, Popup, MAXIMIZED, MAX_SIZE};
use bwwm::monitors::{self, Monitors};
use bwwm::{Area, BOTTOM, FULLSCREEN, LEFT, MAX_ICON, MINIMIZED, RIGHT, TOP};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;
use x11rb_protocol::protocol::xproto::*;

/// Around windows with our title bar, for resizing with the pointer.
const MARGIN: i32 = 6;
/// How far from a corner it still resizes both ways.
const CORNER: i32 = 18;
/// Windows on screen for one app.
const MAX_TOPS: usize = 100;
/// Pixels in all windows together. The compositor has a limit for a layer, and
/// each window has two buffers, and four for a moment while it is resized.
const MAX_AREA: i64 = 120 << 20;

/// If any of this is different, some lines of the canvas aren't enough.
#[derive(Default, PartialEq)]
struct Told {
    title: String,
    app: String,
    flags: [bool; 4],
    owner: Option<u32>,
    place: Option<Popup>,
    solid: Vec<Rect>,
}

/// A window on the desktop.
pub struct Top {
    pub canvas: Shared,
    /// None if there are too many.
    slot: Option<u32>,
    /// For menus and the like: the top that it belongs to.
    parent: Option<u32>,
    /// For dialogs: the window they are about.
    owner: Option<u32>,
    frame: Option<TitleBar>,
    /// How much of each side isn't part of what the user sees as the window:
    /// left, right, top, bottom.
    extents: [i32; 4],
    state: u32,
    /// The state we asked the compositor for, until it has answered.
    asked: Option<u32>,
    /// The app chose a size right after it asked to leave full screen, so what the
    /// compositor remembers from before is out of date.
    chose: bool,
    /// What it was mapped with, until the compositor knows. Taking that away for a
    /// moment would look like the user did it, and Wine then gives the window the
    /// keyboard.
    begins: Option<u32>,
    /// The size to go back to from being maximized.
    first: (i32, i32),
    /// What the compositor asked for.
    wanted: Option<(i32, i32)>,
    /// Where the app put it, if it did.
    place: Option<Place>,
    dirty: bool,
    /// What the last picture depended on, besides the canvas.
    told: Told,
    /// Only lines that the canvas knows are new.
    drawn: bool,
    /// Only the inlay is new.
    new_inlay: bool,
    /// Whether it was ever shown.
    shown: bool,
    /// The compositor doesn't know the icon yet.
    new_icon: bool,
}

keep!(
    struct Top {
        canvas, slot, parent, owner, extents, state, asked, chose, begins, first, wanted, place, dirty, shown
    } new { frame: None, told: Told::default(), drawn: false, new_inlay: false, new_icon: true }
);

/// Which of the pictures in `_NET_WM_ICON` to use: its size, and where its pixels are. Each has its width and height in
/// front. Large enough for the compositor if there is such a one, but not larger than it has to be.
fn best_icon(all: &[[u8; 4]]) -> Option<((u32, u32), Range<usize>)> {
    let number = |i: usize| all.get(i).map(|b| u32::from_le_bytes(*b));
    let (mut at, mut best) = (0, None::<((u32, u32), _, _)>);
    while let (Some(w), Some(h)) = (number(at), number(at + 1)) {
        let end = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_add(at + 2));
        let Some(end) = end.filter(|e| *e <= all.len() && w != 0 && h != 0) else { break };
        let side = w.max(h);
        let rank = if side >= MAX_ICON { (1, u32::MAX - side) } else { (0, side) };
        if best.as_ref().is_none_or(|(r, ..)| rank > *r) {
            best = Some((rank, (w, h), at + 2..end));
        }
        at = end;
    }
    best.map(|(_, size, at)| (size, at))
}

fn premultiply(p: u32) -> u32 {
    let alpha = p >> 24;
    let part = |shift: u32| (((p >> shift & 0xff) * alpha + 127) / 255) << shift;
    alpha << 24 | part(16) | part(8) | part(0)
}

impl Top {
    /// Its slot, once the compositor has a picture there.
    pub fn shown_in(&self) -> Option<u32> {
        self.slot.filter(|_| self.shown)
    }

    /// What we add around the app's part: left, top, and in total each way.
    fn added(&self) -> (i32, i32, i32, i32) {
        let title = self.frame.as_ref().filter(|_| self.state & FULLSCREEN == 0).map_or(0, |f| f.height);
        let m = if title > 0 && self.state & MAXIMIZED == 0 { MARGIN } else { 0 };
        (m, m + title, 2 * m, 2 * m + title)
    }

    pub fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// Where the app's part starts.
    pub fn corner(&self) -> (i32, i32) {
        let (left, top, ..) = self.added();
        (left, top)
    }

    /// The part the user sees as the window, for this size of the app's part.
    fn geometry(&self, w: i32, h: i32) -> Rect {
        let (left, top, ..) = self.added();
        if self.frame.is_some() {
            return Rect { x0: left, y0: left, x1: left + w, y1: top + h };
        }
        let [l, r, t, b] = self.extents;
        let r = Rect { x0: l, y0: t, x1: w - r, y1: h - b };
        if r.is_empty() {
            Rect::new(0, 0, w, h)
        } else {
            r
        }
    }
}

fn area(r: Rect) -> Area {
    Area { x: r.x0 as u32, y: r.y0 as u32, w: r.w() as u32, h: r.h() as u32 }
}

/// Which edges a point in the margin is for.
fn edges(x: i32, y: i32, w: i32, h: i32) -> u32 {
    let near = |v: i32, all: i32, limit: i32, less: u32, more: u32| {
        if v < limit {
            less
        } else if v >= all - limit {
            more
        } else {
            0
        }
    };
    let on = near(x, w, MARGIN, LEFT, RIGHT) | near(y, h, MARGIN, TOP, BOTTOM);
    if on == 0 {
        0
    } else {
        near(x, w, CORNER, LEFT, RIGHT) | near(y, h, CORNER, TOP, BOTTOM)
    }
}

const SUPPORTED: [&str; 28] = [
    "_NET_SUPPORTED",
    "_NET_SUPPORTING_WM_CHECK",
    "_NET_WM_NAME",
    "_NET_WM_PID",
    "_NET_ACTIVE_WINDOW",
    "_NET_CLIENT_LIST",
    "_NET_WORKAREA",
    "_NET_NUMBER_OF_DESKTOPS",
    "_NET_CURRENT_DESKTOP",
    "_NET_DESKTOP_GEOMETRY",
    "_NET_DESKTOP_VIEWPORT",
    "_NET_CLOSE_WINDOW",
    "_NET_FRAME_EXTENTS",
    "_NET_REQUEST_FRAME_EXTENTS",
    "_NET_WM_MOVERESIZE",
    "_NET_WM_STATE",
    "_NET_WM_STATE_FULLSCREEN",
    "_NET_WM_STATE_MAXIMIZED_VERT",
    "_NET_WM_STATE_MAXIMIZED_HORZ",
    "_NET_WM_STATE_FOCUSED",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_STATE_ABOVE",
    "_NET_WM_STATE_SKIP_TASKBAR",
    "_NET_WM_WINDOW_TYPE",
    "_NET_WM_WINDOW_TYPE_NORMAL",
    "_NET_WM_WINDOW_TYPE_DIALOG",
    "_GTK_FRAME_EXTENTS",
    "UTF8_STRING",
];

impl Server {
    pub fn set_up_root(&mut self) {
        let (w, h) = (self.screen.0 as i32, self.screen.1 as i32);
        let plain = Window { depth: 24, visual: VISUAL, colormap: COLORMAP, mapped: true, w, h, ..Default::default() };
        self.windows.insert(ROOT, plain);
        // Never shown. Others look at it to see that somebody manages windows.
        let check = Window { parent: ROOT, w: 1, h: 1, depth: 24, visual: VISUAL, ..Default::default() };
        self.windows.insert(MANAGER, check);
        let bridge = Window { parent: ROOT, w: 1, h: 1, visual: VISUAL, input_only: true, ..Default::default() };
        self.windows.insert(BRIDGE, bridge);
        self.windows.get_mut(&ROOT).unwrap().children.push(BRIDGE);
        self.set_numbers(BRIDGE, "XdndAware", "ATOM", &[5]);
        for id in [ROOT, MANAGER] {
            self.set_numbers(id, "_NET_SUPPORTING_WM_CHECK", "WINDOW", &[MANAGER]);
        }
        let (name, utf8) = (self.atom("_NET_WM_NAME"), self.atom("UTF8_STRING"));
        self.set_property(MANAGER, name, utf8, 8, b"BlackWind".to_vec());
        let supported = SUPPORTED.map(|n| self.atom(n));
        self.set_numbers(ROOT, "_NET_SUPPORTED", "ATOM", &supported);
        self.set_numbers(ROOT, "_NET_NUMBER_OF_DESKTOPS", "CARDINAL", &[1]);
        self.set_numbers(ROOT, "_NET_CURRENT_DESKTOP", "CARDINAL", &[0]);
        self.set_numbers(ROOT, "_NET_DESKTOP_VIEWPORT", "CARDINAL", &[0, 0]);
        // Being the owner of these says that windows are managed, and that they
        // can have transparent parts.
        for name in ["WM_S0", "_NET_WM_CM_S0"] {
            self.keep_selection(name);
        }
        self.show_screen();
        self.show_active();
        self.show_list();
    }

    fn show_screen(&mut self) {
        let (w, h) = self.screen;
        self.set_numbers(ROOT, "_NET_DESKTOP_GEOMETRY", "CARDINAL", &[w, h]);
    }

    /// Where windows go when they are maximized.
    pub fn show_workspace(&mut self) {
        // There can be only one, so it is around those of all monitors.
        let all: Vec<_> = self.coming.all().iter().map(|m| m.work()).collect();
        let start = |f: fn(&monitors::Place) -> i32| all.iter().map(f).min().unwrap_or(0);
        let end = |f: fn(&monitors::Place) -> i32| all.iter().map(f).max().unwrap_or(0);
        let (x, y) = (start(|p| p.0), start(|p| p.1));
        let area = [x, y, end(|p| p.0 + p.2) - x, end(|p| p.1 + p.3) - y].map(|v| v as u32);
        self.set_numbers(ROOT, "_NET_WORKAREA", "CARDINAL", &area);
    }

    pub fn use_monitors(&mut self, monitors: Monitors) {
        let before: Vec<_> = self.monitors.all().iter().map(|m| m.place()).collect();
        self.monitors = monitors;
        let (w, h) = self.monitors.around();
        self.screen = (w as u32, h as u32);
        let root = self.windows.get_mut(&ROOT).unwrap();
        (root.w, root.h) = (w, h);
        self.show_screen();
        self.tell_configured(ROOT);
        self.screen_changed(&before);
    }

    fn show_list(&mut self) {
        let ordinary = |w: &&u32| self.windows[w].top.as_ref().is_some_and(|t| t.parent.is_none());
        let list: Vec<u32> = self.windows[&ROOT].children.iter().filter(ordinary).copied().collect();
        self.set_numbers(ROOT, "_NET_CLIENT_LIST", "WINDOW", &list);
    }

    pub fn show_active(&mut self) {
        self.set_numbers(ROOT, "_NET_ACTIVE_WINDOW", "WINDOW", &[self.input.active.unwrap_or(0)]);
        let tops: Vec<u32> = self.windows[&ROOT].children.clone();
        tops.into_iter().for_each(|t| self.show_state(t));
    }

    /// Put a window's states in its property.
    fn show_state(&mut self, id: u32) {
        let Some(top) = self.windows.get(&id).and_then(|w| w.top.as_ref()).filter(|t| t.parent.is_none()) else {
            return;
        };
        let state = top.begins.unwrap_or(top.state);
        let ours = [
            ("_NET_WM_STATE_MAXIMIZED_VERT", state & MAXIMIZED != 0),
            ("_NET_WM_STATE_MAXIMIZED_HORZ", state & MAXIMIZED != 0),
            ("_NET_WM_STATE_FULLSCREEN", state & FULLSCREEN != 0),
            ("_NET_WM_STATE_HIDDEN", state & MINIMIZED != 0),
            ("_NET_WM_STATE_FOCUSED", self.input.active == Some(id)),
        ];
        let ours = ours.map(|(n, on)| (self.atom(n), on));
        let old = self.numbers(id, "_NET_WM_STATE").unwrap_or_default();
        let mut new: Vec<u32> = old.iter().copied().filter(|a| !ours.iter().any(|(o, _)| o == a)).collect();
        new.extend(ours.iter().filter(|(_, on)| *on).map(|(a, _)| *a));
        if new != old {
            self.set_numbers(id, "_NET_WM_STATE", "ATOM", &new);
        }
    }

    // Reading what apps say about their windows.

    pub fn numbers(&mut self, id: u32, name: &str) -> Option<Vec<u32>> {
        let atom = self.atom(name);
        let p = self.windows.get(&id)?.properties.get(&atom).filter(|p| p.format == 32)?;
        Some(p.data.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect())
    }

    fn title(&mut self, id: u32) -> String {
        let read = |s: &mut Self, name| {
            let atom = s.atom(name);
            let p = s.windows.get(&id)?.properties.get(&atom).filter(|p| p.format == 8 && !p.data.is_empty())?;
            let data = &p.data[..p.data.len().min(1000)];
            // Older ones are Latin-1, unless they aren't.
            let text = match std::str::from_utf8(data) {
                Ok(t) => t.to_string(),
                Err(e) if name == "_NET_WM_NAME" => String::from_utf8_lossy(&data[..e.valid_up_to()]).into(),
                Err(_) => data.iter().map(|b| *b as char).collect(),
            };
            Some(text.trim_end_matches('\0').to_string())
        };
        read(self, "_NET_WM_NAME").or_else(|| read(self, "WM_NAME")).unwrap_or_default()
    }

    /// The name of the program, as in its `.desktop` file.
    fn app_name(&mut self, id: u32) -> String {
        let atom = self.atom("WM_CLASS");
        let class = self.windows.get(&id).and_then(|w| w.properties.get(&atom));
        let class = class.map(|p| String::from_utf8_lossy(&p.data[..p.data.len().min(200)]).into_owned());
        class.and_then(|c| c.split('\0').nth(1).map(String::from)).unwrap_or_default()
    }

    /// Whether to give a window focus, and whether to ask it to take it.
    pub fn focus_hints(&mut self, id: u32) -> (bool, bool) {
        let hints = self.numbers(id, "WM_HINTS").unwrap_or_default();
        let input = hints.len() < 2 || hints[0] & 1 == 0 || hints[1] != 0;
        (input, self.has_protocol(id, "WM_TAKE_FOCUS"))
    }

    fn has_protocol(&mut self, id: u32, name: &str) -> bool {
        let atom = self.atom(name);
        self.numbers(id, "WM_PROTOCOLS").is_some_and(|p| p.contains(&atom))
    }

    pub fn send_protocol(&mut self, id: u32, name: &str, time: u32) {
        let (type_, what) = (self.atom("WM_PROTOCOLS"), self.atom(name));
        let data = ClientMessageData::from([what, time, 0, 0, 0]);
        let e = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT | 0x80,
            format: 32,
            sequence: 0,
            window: id,
            type_,
            data,
        };
        self.event(Self::owner(id), e);
    }

    /// Smallest and largest size of the app's part, and in which steps it
    /// grows, starting where.
    fn limits(&mut self, id: u32) -> [(i32, i32); 4] {
        let h = self.numbers(id, "WM_NORMAL_HINTS").unwrap_or_default();
        let pair = |bit: u32, i: usize, other: (i32, i32)| {
            let get = |i: usize| h.get(i).map(|v| (*v as i32).clamp(0, MAX_SIZE as i32));
            let on = h.first().is_some_and(|f| f & bit != 0);
            on.then(|| Some((get(i)?, get(i + 1)?))).flatten().unwrap_or(other)
        };
        let most = (MAX_SIZE as i32, MAX_SIZE as i32);
        let base = pair(256, 15, pair(16, 5, (0, 0)));
        let max = pair(32, 7, most);
        let max = (if max.0 == 0 { most.0 } else { max.0 }, if max.1 == 0 { most.1 } else { max.1 });
        let step = pair(64, 9, (1, 1));
        [pair(16, 5, base), max, (step.0.max(1), step.1.max(1)), base]
    }

    /// The title bar of a window that had one in the version before this one.
    pub fn make_frame(&mut self, id: u32) {
        let title = self.title(id);
        let mut frame = TitleBar::new(&self.look, &title, &Button::ALL, None);
        if let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.as_mut()) {
            frame.set_maximized(top.state & MAXIMIZED != 0);
            top.frame = Some(frame);
        }
    }

    fn wants_frame(&mut self, id: u32) -> bool {
        let w = &self.windows[&id];
        if w.free || w.input_only {
            return false;
        }
        let motif = self.numbers(id, "_MOTIF_WM_HINTS").unwrap_or_default();
        let none = motif.len() >= 3 && motif[0] & 2 != 0 && motif[2] == 0;
        !none && self.numbers(id, "_GTK_FRAME_EXTENTS").is_none()
    }

    // Windows coming and going.

    /// Whether it wants no window manager and hides all of a monitor. That is no menu, but
    /// something that is in front of everything, such as the editor of Flameshot.
    fn is_curtain(&self, id: u32) -> bool {
        let w = &self.windows[&id];
        let hides = |m: &monitors::Monitor| {
            let (x, y, width, height) = m.place();
            w.x <= x && w.y <= y && w.x + w.w >= x + width && w.y + w.h >= y + height
        };
        w.free && self.monitors.all().iter().any(hides)
    }

    /// The top that a menu belongs to.
    fn popup_parent(&mut self, id: u32) -> Option<u32> {
        if !self.windows[&id].free || self.is_curtain(id) {
            return None;
        }
        let said = self.numbers(id, "WM_TRANSIENT_FOR").and_then(|p| p.first().copied());
        let said = said.filter(|p| self.windows.contains_key(p)).and_then(|p| self.top_of(p));
        let active = self.input.active;
        let c = Self::owner(id);
        let same = |t: &u32| Self::owner(*t) == c;
        let others: Vec<u32> = self.windows[&ROOT].children.iter().rev().copied().collect();
        // Opened last is on top.
        let popup = |t: &u32| self.windows[t].free && same(t);
        let candidates = said.into_iter().chain(others.iter().copied().filter(popup));
        let candidates = candidates.chain(active.filter(same)).chain(others.iter().copied().filter(same)).chain(active);
        candidates.into_iter().find(|t| {
            *t != id
                && self.windows[t].top.as_ref().is_some_and(|t| t.slot.is_some())
                && !self.popup_line(*t).contains(&id)
        })
    }

    /// The top that a dialog belongs to.
    fn owner_top(&mut self, id: u32) -> Option<u32> {
        if self.windows[&id].free {
            return None;
        }
        let said = self.numbers(id, "WM_TRANSIENT_FOR").and_then(|p| p.first().copied())?;
        let top = self.windows.contains_key(&said).then(|| self.top_of(said)).flatten()?;
        (top != id && self.same_app(Self::owner(id), Self::owner(top))).then_some(top)
    }

    /// A popup, what it belongs to, and so on.
    fn popup_line(&self, id: u32) -> Vec<u32> {
        let next = |t: &u32| self.windows.get(t)?.top.as_ref()?.parent;
        std::iter::successors(Some(id), next).take(bwwm::MAX_WINDOWS).collect()
    }

    /// Get everything ready before a window below the root is mapped.
    pub fn prepare_top(&mut self, id: u32) {
        let limit = |v: i32| v.clamp(1, MAX_SIZE as i32 - 300);
        let w = self.windows.get_mut(&id).unwrap();
        // Menus have one, but others get a frame from us.
        w.border = if w.free { w.border.min(100) } else { 0 };
        if w.input_only {
            return;
        }
        (w.w, w.h) = (limit(w.w), limit(w.h));
        let (size, border, depth) = ((w.w, w.h), 2 * w.border, w.depth);
        let (parent, owner) = (self.popup_parent(id), self.owner_top(id));
        let title = self.title(id);
        let frame = self.wants_frame(id).then(|| TitleBar::new(&self.look, &title, &Button::ALL, None));
        let mut state = 0;
        // No window manager touches those that don't want one. They have the size that they
        // say, even if they also ask for a state, as Flameshot does across all monitors.
        let asked = if self.windows[&id].free { None } else { self.numbers(id, "_NET_WM_STATE") };
        let asked = asked.unwrap_or_default();
        let bits = [("_NET_WM_STATE_MAXIMIZED_VERT", MAXIMIZED), ("_NET_WM_STATE_FULLSCREEN", FULLSCREEN)];
        for (name, bit) in bits {
            state |= if asked.contains(&self.atom(name)) { bit } else { 0 };
        }
        let mut top = Top {
            canvas: Rc::new(RefCell::new(Surface::new(size.0 + border, size.1 + border, depth))),
            slot: None,
            parent,
            owner,
            frame,
            extents: [0; 4],
            state: 0,
            asked: None,
            chose: false,
            begins: Some(state).filter(|s| *s != 0),
            first: size,
            wanted: None,
            place: None,
            dirty: true,
            told: Told::default(),
            drawn: false,
            new_inlay: false,
            shown: false,
            new_icon: true,
        };
        top.extents = self.read_extents(id);
        self.windows.get_mut(&id).unwrap().top = Some(top);
        if self.is_curtain(id) || self.has_own_place(id) || state & FULLSCREEN != 0 && self.has_own_monitor(id) {
            let w = &self.windows[&id];
            let (x, y) = (w.x, w.y);
            self.place_top(id, x, y);
        }
        self.open_slot(id);
        let w = &self.windows[&id];
        if !w.free {
            self.set_numbers(id, "WM_STATE", "WM_STATE", &[1, 0]);
            self.show_extents(id);
            self.raise(id);
            self.show_list();
            self.show_state(id);
        }
        if let Some(slot) = self.slot(id).filter(|_| state != 0) {
            let r = self.ask_state(id, slot, state);
            self.sent(r);
        }
    }

    fn ask_state(&mut self, id: u32, slot: u32, state: u32) -> std::io::Result<()> {
        // Drawn first, since the compositor has to know the window.
        if self.windows[&id].top.as_ref().is_some_and(|t| !t.shown) {
            self.draw_top(id);
        }
        self.display.set_state(slot, state)
    }

    pub fn slot(&self, id: u32) -> Option<u32> {
        self.windows.get(&id)?.top.as_ref()?.slot
    }

    fn open_slot(&mut self, id: u32) {
        let c = Self::owner(id);
        let shown = |w: &u32| self.windows[w].top.as_ref().is_some_and(|t| t.slot.is_some());
        let tops: Vec<u32> = self.windows[&ROOT].children.iter().copied().filter(shown).collect();
        let used: i64 = tops.iter().map(|t| self.windows[t].w as i64 * self.windows[t].h as i64).sum();
        let mine = tops.iter().filter(|t| Self::owner(**t) == c).count();
        let w = &self.windows[&id];
        let (_, _, more_w, more_h) = w.top.as_ref().unwrap().added();
        let (width, height) = ((w.outer().w() + more_w) as u32, (w.outer().h() + more_h) as u32);
        if mine >= MAX_TOPS || used + width as i64 * height as i64 > MAX_AREA {
            eprintln!("x11: too many windows, not showing one of app {c}");
            return;
        }
        let title = self.title(id);
        // It says no by itself if there are too many in all.
        let Ok(slot) = self.display.create(&title, width, height) else { return };
        self.slots.insert(slot, id);
        self.windows.get_mut(&id).unwrap().top.as_mut().unwrap().slot = Some(slot);
    }

    /// A window below the root was unmapped.
    pub fn close_top(&mut self, id: u32) {
        let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.take()) else { return };
        self.close_slot(top.slot);
        // Menus on it need something else to belong to.
        let on = |w: &&u32| self.windows[w].top.as_ref().is_some_and(|t| t.parent == Some(id));
        let popups: Vec<u32> = self.windows[&ROOT].children.iter().filter(on).copied().collect();
        for p in popups {
            let old = self.slot(p);
            self.close_slot(old);
            let parent = self.popup_parent(p);
            let top = self.windows.get_mut(&p).unwrap().top.as_mut().unwrap();
            (top.slot, top.parent, top.dirty, top.shown) = (None, parent, true, false);
            self.open_slot(p);
        }
        if self.input.active == Some(id) {
            self.selections.left = Some(Instant::now());
            self.focus_top(id, false);
        }
        if !self.windows[&id].free {
            self.set_numbers(id, "WM_STATE", "WM_STATE", &[0, 0]);
            let state = self.atom("_NET_WM_STATE");
            self.delete_property(id, state);
            self.show_list();
        }
    }

    fn close_slot(&mut self, slot: Option<u32>) {
        if let Some(slot) = slot {
            self.slots.remove(&slot);
            self.slot_gone(slot);
            let r = self.display.destroy(slot);
            self.sent(r);
        }
    }

    pub fn raise(&mut self, id: u32) {
        let root = self.windows.get_mut(&ROOT).unwrap();
        if root.children.contains(&id) {
            root.children.retain(|c| *c != id);
            root.children.push(id);
            // Its popups stay above it.
            let popups: Vec<u32> = self.windows[&ROOT]
                .children
                .iter()
                .copied()
                .filter(|c| self.popup_line(*c)[1..].contains(&id))
                .collect();
            let root = self.windows.get_mut(&ROOT).unwrap();
            root.children.retain(|c| !popups.contains(c));
            root.children.extend(popups);
        }
    }

    // Size.

    fn read_extents(&mut self, id: u32) -> [i32; 4] {
        let e = self.numbers(id, "_GTK_FRAME_EXTENTS").unwrap_or_default();
        std::array::from_fn(|i| if e.len() == 4 { (e[i] as i32).clamp(0, 500) } else { 0 })
    }

    fn show_extents(&mut self, id: u32) {
        let top = self.windows[&id].top.as_ref();
        let (left, title, ..) = top.map_or((0, 0, 0, 0), |t| t.added());
        self.set_numbers(id, "_NET_FRAME_EXTENTS", "CARDINAL", &[0, 0, (title - left) as u32, 0]);
    }

    /// Give a top a new size for the app's part.
    fn set_size(&mut self, id: u32, width: i32, height: i32) {
        let limit = |v: i32| v.clamp(1, MAX_SIZE as i32 - 300);
        let (width, height) = (limit(width), limit(height));
        let w = &self.windows[&id];
        if (w.w, w.h) != (width, height) {
            self.rearrange(id, |s| {
                s.resize_inside(id, width, height);
                let w = s.windows.get_mut(&id).unwrap();
                let Some(top) = &mut w.top else { return };
                let mut new = Surface::new(width + 2 * w.border, height + 2 * w.border, w.depth);
                let all = new.bounds().into();
                top.canvas.borrow_mut().settle();
                copy(&mut new, &all, &top.canvas.borrow(), 0, 0, Mode::COPY);
                // The old one may have a name.
                top.canvas = Rc::new(RefCell::new(new));
            });
        }
        self.mark(id);
    }

    /// Tell an app where its window is and how large, even if that is what it
    /// was. It may be waiting for an answer.
    fn answer_configure(&mut self, id: u32) {
        self.tell_configured(id);
    }

    /// An app asks for a size.
    pub fn resize_top(&mut self, id: u32, width: i32, height: i32) {
        let w = self.windows.get_mut(&id).unwrap();
        if let Some(top) = w.top.as_mut().filter(|_| (w.w, w.h) != (width, height)) {
            top.first = (width, height);
            // An app that is leaving full screen has to hear its new size at once.
            // Wine gets confused if the first answer is still the old one.
            if top.asked.unwrap_or(top.state) & (MAXIMIZED | FULLSCREEN) == 0 {
                top.chose = top.asked.is_some() && !w.free;
                top.wanted = None;
                self.set_size(id, width, height);
            }
        } else if w.top.is_none() {
            (w.w, w.h) = (width, height);
        }
        self.answer_configure(id);
    }

    pub fn move_free_top(&mut self, id: u32, x: i32, y: i32) {
        let w = self.windows.get_mut(&id).unwrap();
        if (w.x, w.y) != (x, y) {
            if w.top.as_ref().is_some_and(|t| t.parent.is_none()) {
                return self.place_top(id, x, y);
            }
            (w.x, w.y) = (x, y);
            self.mark(id);
            self.pointer_maybe_moved();
        }
    }

    /// Whether a new window says where it wants to be, in a way that isn't just
    /// what a toolkit always says.
    fn has_own_place(&mut self, id: u32) -> bool {
        const BY_USER: u32 = 1;
        const BY_PROGRAM: u32 = 4;
        let w = &self.windows[&id];
        if w.free {
            return false;
        }
        let framed = w.top.as_ref().is_some_and(|t| t.frame.is_some());
        let said = self.numbers(id, "WM_NORMAL_HINTS").and_then(|h| h.first().copied()).unwrap_or(0);
        said & BY_USER != 0 || said & BY_PROGRAM != 0 && !framed
    }

    /// Whether a window that starts full screen says on which monitor. It may still
    /// be tiny. 0, 0 is also where windows are if nobody has said anything.
    fn has_own_monitor(&self, id: u32) -> bool {
        let w = &self.windows[&id];
        !w.free && (w.x, w.y) != (0, 0)
    }

    /// An app puts one of its windows somewhere, counted as in X11.
    pub fn place_top(&mut self, id: u32, x: i32, y: i32) {
        const HAS_GRAVITY: u32 = 512;
        const STATIC: u32 = 10;
        let hints = self.numbers(id, "WM_NORMAL_HINTS").unwrap_or_default();
        let gravity = hints.get(17).filter(|_| hints[0] & HAS_GRAVITY != 0);
        let w = self.windows.get_mut(&id).unwrap();
        let Some(top) = &mut w.top else { return };
        // The title bar may be coming back at this moment.
        let state = top.state;
        top.state = top.asked.unwrap_or(state);
        let (g, (left, above, ..)) = (top.geometry(w.w, w.h), top.added());
        top.state = state;
        // This is about the app's part, or about all with our title bar.
        let corner = match gravity == Some(&STATIC) || top.frame.is_none() {
            true => (x + g.x0 - left, y + g.y0 - above),
            false => (x, y),
        };
        let count = top.place.map_or(1, |p| p.count.wrapping_add(1));
        top.place = Some(Place { x: corner.0, y: corner.1, count });
        top.dirty = true;
        if top.state & (MAXIMIZED | FULLSCREEN) == 0 {
            (w.x, w.y) = (corner.0 - g.x0 + left, corner.1 - g.y0 + above);
            self.pointer_maybe_moved();
        }
    }

    /// An app puts one of its windows in front of the others or behind them.
    pub fn order_top(&mut self, id: u32, mode: StackMode) {
        let Some(slot) = self.slot(id) else { return };
        let r = match mode {
            // Not in front of what the user is doing in another app.
            StackMode::ABOVE | StackMode::TOP_IF if self.has_keyboard(Self::owner(id)) => {
                self.display.order(slot, Order::Front)
            }
            StackMode::BELOW | StackMode::BOTTOM_IF => self.display.order(slot, Order::Back),
            _ => Ok(()),
        };
        self.sent(r);
    }

    /// The compositor wants a size or state. Zero is up to us.
    pub fn configure_top(&mut self, id: u32, width: i32, height: i32, state: u32) {
        let [min, max, step, base] = self.limits(id);
        let Some(w) = self.windows.get_mut(&id) else { return };
        let Some(top) = &mut w.top else { return };
        top.state = state;
        // It may also be about something from before.
        if state != 0 {
            top.begins = None;
        }
        if top.asked == Some(state & (MAXIMIZED | FULLSCREEN)) {
            top.asked = None;
        }
        if let Some(f) = &mut top.frame {
            f.set_maximized(state & MAXIMIZED != 0);
        }
        let free = state & (MAXIMIZED | FULLSCREEN) == 0;
        if top.chose && !free {
            // About something from before.
            return;
        }
        let chose = std::mem::take(&mut top.chose) && free;
        let (width, height) = if chose { (0, 0) } else { (width, height) };
        let (_, _, more_w, more_h) = top.added();
        let (around_w, around_h) = match top.frame {
            Some(_) => {
                let m = if more_w > 0 { 2 * MARGIN } else { 0 };
                (0, m - more_h)
            }
            None => (top.extents[0] + top.extents[1], top.extents[2] + top.extents[3]),
        };
        let side = |asked: i32, first: i32, around: i32, i: fn((i32, i32)) -> i32| {
            if asked == 0 {
                return first;
            }
            let v = asked.saturating_add(around);
            if !free {
                return v;
            }
            let v = i(base) + (v - i(base)).max(0) / i(step) * i(step);
            v.max(i(min)).min(i(max).max(i(min)))
        };
        let size = (side(width, top.first.0, around_w, |p| p.0), side(height, top.first.1, around_h, |p| p.1));
        top.wanted = (width != 0 && height != 0).then_some((width, height));
        if free {
            top.first = size;
        }
        // It waits for an answer even if nothing changed.
        top.dirty = true;
        self.set_size(id, size.0, size.1);
        self.show_state(id);
        self.show_extents(id);
        self.answer_configure(id);
    }

    pub fn minimized_top(&mut self, id: u32, minimized: bool) {
        if let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.as_mut()) {
            top.state = top.state & !MINIMIZED | if minimized { MINIMIZED } else { 0 };
            if minimized {
                // The app may need its memory to go on.
                self.settle(id);
            }
            self.show_state(id);
            self.set_numbers(id, "WM_STATE", "WM_STATE", &[if minimized { 3 } else { 1 }, 0]);
        }
    }

    /// Where the compositor has put a window.
    pub fn moved_top(&mut self, id: u32, x: i32, y: i32) {
        let w = self.windows.get_mut(&id).unwrap();
        // One that starts maximized was somewhere else before the compositor knew that.
        let Some(top) = w.top.as_ref().filter(|t| t.parent.is_none() && t.begins.is_none()) else { return };
        let geometry = top.geometry(w.w, w.h);
        let (left, title, ..) = top.added();
        let new = (x - geometry.x0 + left, y - geometry.y0 + title);
        if (w.x, w.y) != new {
            (w.x, w.y) = new;
            self.answer_configure(id);
            // Those that belong to it are placed relative to it.
            let on = |w: &&u32| self.windows[w].top.as_ref().is_some_and(|t| t.parent == Some(id));
            let popups: Vec<u32> = self.windows[&ROOT].children.iter().filter(on).copied().collect();
            popups.into_iter().for_each(|p| self.mark(p));
        }
    }

    /// A property changed that says something about the window.
    pub fn hint_changed(&mut self, id: u32, atom: u32) {
        if self.windows.get(&id).is_none_or(|w| w.top.is_none()) {
            return;
        }
        match self.atom_name(atom) {
            b"WM_TRANSIENT_FOR" => {
                let owner = self.owner_top(id);
                self.windows.get_mut(&id).unwrap().top.as_mut().unwrap().owner = owner;
            }
            b"_NET_WM_NAME" | b"WM_NAME" => {
                let title = self.title(id);
                let top = self.windows.get_mut(&id).unwrap().top.as_mut().unwrap();
                if let Some(f) = &mut top.frame {
                    f.set_title(&title);
                }
            }
            b"_GTK_FRAME_EXTENTS" | b"_MOTIF_WM_HINTS" => {
                let (wants, extents) = (self.wants_frame(id), self.read_extents(id));
                let title = self.title(id);
                let frame = wants.then(|| TitleBar::new(&self.look, &title, &Button::ALL, None));
                let w = self.windows.get_mut(&id).unwrap();
                let top = w.top.as_mut().unwrap();
                if wants != top.frame.is_some() {
                    top.frame = frame;
                }
                if top.extents == extents {
                    self.show_extents(id);
                    return self.mark(id);
                }
                top.extents = extents;
                if let Some((width, height)) = top.wanted.filter(|_| !wants) {
                    let state = top.state;
                    self.configure_top(id, width, height, state);
                }
            }
            b"_NET_WM_ICON" | b"WM_HINTS" => {
                self.windows.get_mut(&id).unwrap().top.as_mut().unwrap().new_icon = true;
                return self.send_icon(id);
            }
            b"WM_CLASS" | b"WM_NORMAL_HINTS" => {}
            _ => return,
        }
        self.mark(id);
    }

    // Showing.

    /// A window has to be shown again.
    pub fn mark(&mut self, id: u32) {
        if let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.as_mut()) {
            top.dirty = true;
        }
    }

    /// The same if there is only something new on its canvas.
    pub fn mark_drawn(&mut self, id: u32) {
        if let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.as_mut()) {
            top.drawn = true;
        }
    }

    /// The same if there is only another picture in the same place.
    pub fn mark_inlay(&mut self, id: u32, same_place: bool) {
        if let Some(top) = self.windows.get_mut(&id).and_then(|w| w.top.as_mut()) {
            top.new_inlay = true;
            top.dirty |= !same_place;
        }
    }

    pub fn is_hidden(&self, id: u32) -> bool {
        let top = self.windows.get(&id).and_then(|w| w.top.as_ref());
        top.is_none_or(|t| t.slot.is_none() || t.state & MINIMIZED != 0)
    }

    /// Send windows that changed to the compositor.
    pub fn draw_tops(&mut self) {
        self.compose();
        let due = |w: &&u32| {
            self.windows[w].top.as_ref().is_some_and(|t| (t.dirty || t.drawn || t.new_inlay) && t.slot.is_some())
        };
        let mut tops: Vec<u32> = self.windows[&ROOT].children.iter().filter(due).copied().collect();
        // Popups need what they belong to first.
        tops.sort_by_key(|t| self.popup_line(*t).len());
        tops.into_iter().for_each(|t| self.draw_top(t));
    }

    fn draw_top(&mut self, id: u32) {
        let Some(slot) = self.slot(id) else { return };
        // The compositor answers soon. Before that, a smaller picture would be in
        // the corner of the screen.
        let leaving = self.windows[&id].top.as_ref().is_some_and(|t| t.chose && t.asked.is_some());
        if leaving || !self.display.is_ready(slot) {
            return;
        }
        let w = &self.windows[&id];
        let top = w.top.as_ref().unwrap();
        // Apps with parts of their own transparency say what isn't.
        let is_solid = |i: &crate::gpu::Inlay| self.opaque_parts(id).iter().any(|r| r.within(&i.at).rects() == [i.at]);
        let (left, above, ..) = top.added();
        let inlay = top.canvas.borrow().inlay.as_ref().map(|i| {
            let (x, y) = ((i.at.x0 + left) as u32, (i.at.y0 + above) as u32);
            let alpha = i.alpha && !is_solid(i);
            (bw_native::Inlay { buffer: i.buffer, x, y, alpha }, i.used.clone() as Rc<dyn std::any::Any>)
        });
        let some = !top.dirty && top.shown;
        if some && (!top.drawn || top.canvas.borrow().touched.is_empty()) {
            if let Some(i) = inlay {
                let r = self.display.draw_inlay(slot, i);
                self.sent(r);
            }
            let top = self.windows.get_mut(&id).unwrap().top.as_mut().unwrap();
            (top.drawn, top.new_inlay) = (false, false);
            return;
        }
        let mut place = None;
        if let Some(parent) = top.parent.filter(|_| w.free) {
            let p = &self.windows[&parent];
            let above = p.top.as_ref().unwrap();
            let Some(slot) = above.slot.filter(|_| above.shown) else { return };
            // Between the parts that the user sees as the windows.
            let (g, (left, title, ..)) = (above.geometry(p.w, p.h), above.added());
            let at = (p.x - left + g.x0, p.y - title + g.y0);
            let mine = top.geometry(w.outer().w(), w.outer().h());
            place = Some(Popup { parent: slot, x: w.x + mine.x0 - at.0, y: w.y + mine.y0 - at.1 });
        }
        let owner = top.owner.and_then(|o| self.slot(o));
        let [least, most, ..] = self.limits(id);
        let carried = self.is_carried(id);
        let (title, app) = (self.title(id), self.app_name(id));
        let states = self.numbers(id, "_NET_WM_STATE").unwrap_or_default();
        let stays_above = self.is_curtain(id) || states.contains(&self.atom("_NET_WM_STATE_ABOVE"));
        // The backdrop of a game. Dialogs may say the same, but belong to something.
        let passive = states.contains(&self.atom("_NET_WM_STATE_SKIP_TASKBAR"))
            && self.numbers(id, "WM_TRANSIENT_FOR").is_none()
            && !self.focus_hints(id).0;
        let active = self.input.active == Some(id);
        let solid = self.opaque_parts(id);
        let w = self.windows.get_mut(&id).unwrap();
        let top = w.top.as_mut().unwrap();
        let told = Told {
            title: title.clone(),
            app: app.clone(),
            flags: [active, carried, stays_above, passive],
            owner,
            place,
            solid: solid.iter().flat_map(|s| s.rects()).copied().collect(),
        };
        let some = some && top.told == told;
        top.told = told;
        let (left, above, more_w, more_h) = top.added();
        let full = Rect::new(0, 0, w.w + 2 * w.border, w.h + 2 * w.border);
        let (width, height) = ((full.w() + more_w) as usize, (full.h() + more_h) as usize);
        // Which lines to draw, counted from the top of our picture and the canvas.
        let touched = std::mem::take(&mut top.canvas.borrow_mut().touched);
        let (first, lines) = match some {
            true => (touched.start + above, touched.len()),
            false => (0, height),
        };
        let lined = Rect::new(0, first - above, full.w(), lines as i32);
        let mut pixels = vec![0u32; width * lines];
        let solid = solid.iter().flat_map(|s| s.rects()).copied();
        if above > 0 && !some {
            let f = top.frame.as_mut().unwrap();
            let bar = f.draw(w.w, active);
            for (y, row) in bar.chunks_exact(w.w as usize).enumerate() {
                let start = (y + (above - f.height) as usize) * width + left as usize;
                pixels[start..][..row.len()].copy_from_slice(row);
            }
        }
        let canvas = top.canvas.borrow();
        let opaque = if w.depth == 32 { 0 } else { 0xff00_0000 };
        let shape = w.shape.as_ref().map_or(full.into(), |s| s.moved(w.border, w.border).within(&full));
        let shape = shape.within(&lined);
        for r in shape.rects() {
            for y in r.y0..r.y1 {
                let from = &canvas.row(y)[r.x0 as usize..r.x1 as usize];
                let start = (y + above - first) as usize * width + (left + r.x0) as usize;
                pixels[start..][..from.len()].iter_mut().zip(from).for_each(|(p, f)| *p = f | opaque);
            }
        }
        // What is there from before must not shine through.
        if let Some(i) = canvas.inlay.as_ref().filter(|i| i.alpha) {
            let at = i.at.meet(&lined);
            for y in at.y0..at.y1 {
                pixels[(y + above - first) as usize * width + (left + i.at.x0) as usize..][..i.at.w() as usize].fill(0);
            }
        }
        drop(canvas);
        for r in solid.flat_map(|r| shape.within(&r).rects().to_vec()) {
            for y in r.y0..r.y1 {
                let start = (y + above - first) as usize * width + (left + r.x0) as usize;
                pixels[start..][..r.w() as usize].iter_mut().for_each(|p| *p |= 0xff00_0000);
            }
        }
        let geometry = top.geometry(full.w(), full.h());
        let input = match &w.input_shape {
            _ if carried => Rect::default(),
            Some(s) if top.frame.is_none() => s.bounds().moved(w.border, w.border).meet(&full),
            _ => Rect::new(0, 0, width as i32, height as i32),
        };
        // Nowhere is also a place for the compositor.
        let input = if input.is_empty() { Rect::default() } else { input };
        let alpha = w.depth == 32 || above > 0 || w.shape.is_some();
        let wish = top.place;
        // They are about the app's part, and the compositor counts what the user sees.
        let (more_w, more_h) = (geometry.w() - w.w, geometry.h() - w.h);
        let size = |(w, h): (i32, i32)| ((w + more_w).max(0) as u32, (h + more_h).max(0) as u32);
        let is_most = most != (MAX_SIZE as i32, MAX_SIZE as i32);
        let (least, most) = (size(least), if is_most { size(most) } else { (0, 0) });
        let show = |display: &mut bw_native::Display| {
            display.resize(slot, width as u32, height as u32)?;
            let mut r = display.record_mut(slot)?;
            (r.owner, r.above, r.passive, r.place) = (owner, stays_above, passive, wish);
            (r.geometry, r.input, r.least, r.most) = (area(geometry), area(input), least, most);
            (r.title, r.app, r.popup, r.alpha) = (title, app, place, alpha);
            drop(r);
            let part = bw_native::Area { x: 0, y: first as u32, w: width as u32, h: lines as u32 };
            display.draw_part(slot, part, &pixels, inlay)
        };
        let r = show(&mut self.display);
        if self.sent(r) == Some(true) {
            let top = self.windows.get_mut(&id).unwrap().top.as_mut().unwrap();
            (top.dirty, top.drawn, top.new_inlay, top.shown) = (false, false, false, true);
            self.send_icon(id);
        }
    }

    // Icons.

    /// Tell the compositor, if it has the window and that is new.
    fn send_icon(&mut self, id: u32) {
        let w = &self.windows[&id];
        let due = |t: &&Top| t.new_icon && t.shown && t.parent.is_none() && !w.free;
        let Some(slot) = w.top.as_ref().filter(due).and_then(|t| t.slot) else { return };
        let (size, pixels) = self.icon(id).unwrap_or_default();
        let r = self.display.icon(slot, size, &pixels);
        if self.sent(r) == Some(true) {
            self.windows.get_mut(&id).unwrap().top.as_mut().unwrap().new_icon = false;
        }
    }

    /// What the app has as the window's icon, with premultiplied colors.
    fn icon(&mut self, id: u32) -> Option<((u32, u32), Vec<u32>)> {
        let atom = self.atom("_NET_WM_ICON");
        let several = self.windows[&id].properties.get(&atom).filter(|p| p.format == 32);
        if let Some((size, at)) = several.and_then(|p| best_icon(p.data.as_chunks().0)) {
            let data = &self.windows[&id].properties[&atom].data.as_chunks().0[at];
            return Some((size, data.iter().map(|b| premultiply(u32::from_le_bytes(*b))).collect()));
        }
        // Older apps have a pixmap, and another one that says which parts of it count.
        const PIXMAP: u32 = 4;
        const MASK: u32 = 32;
        let hints = self.numbers(id, "WM_HINTS")?;
        let get = |bit: u32, i: usize| match self.things.get(hints.get(i)?)? {
            Thing::Pixmap(p) if hints[0] & bit != 0 => Some(p.borrow()),
            _ => None,
        };
        let p = get(PIXMAP, 3)?;
        let mask = get(MASK, 7).filter(|m| m.depth == 1 && (m.w, m.h) == (p.w, p.h));
        let color = |x: usize, y: i32| match (p.row(y)[x], &mask) {
            (_, Some(m)) if m.row(y)[x] & 1 == 0 => 0,
            // One bit for each pixel: those that are set are black.
            (v, _) if p.depth == 1 => 0xff00_0000 | if v & 1 == 0 { 0xff_ffff } else { 0 },
            (v, _) => v | 0xff00_0000,
        };
        let pixels = (0..p.h).flat_map(|y| (0..p.w as usize).map(move |x| (x, y))).map(|(x, y)| color(x, y));
        Some(((p.w as u32, p.h as u32), pixels.collect()))
    }

    // The pointer on what we added.

    /// The pointer is at a point of one of our windows. Returns whether that is
    /// on a part that we added.
    pub fn point_at(&mut self, id: u32, x: i32, y: i32) -> bool {
        let (x, y) = self.input.asked.ahead((x, y));
        // The app goes on with what it has begun, wherever that leads.
        let busy = self.input.buttons & 0x1f00 != 0;
        let w = self.windows.get_mut(&id).unwrap();
        let outer = w.outer();
        let Some(top) = &mut w.top else { return false };
        let (left, above, more_w, more_h) = top.added();
        let (px, py) = (x - left, y - above);
        let theirs = px >= 0 && py >= 0 && px < outer.w() && py < outer.h();
        let mut ours = above > 0 && !theirs && !busy;
        if let Some(f) = &mut top.frame {
            ours |= f.holds();
            f.point(ours.then_some((x, y - above + f.height)));
            top.dirty |= f.needs_paint();
        }
        let at = (w.x + px, w.y + py);
        let bounds = (outer.w() + more_w, outer.h() + more_h);
        let on = if ours && left > 0 { edges(x, y, bounds.0, bounds.1) } else { 0 };
        self.pointer.frame = ours.then(|| (id, bwwm::Shape::for_edges(on)));
        self.pointer_moved((!ours).then_some(id), at.0, at.1);
        ours
    }

    pub fn leave_frame(&mut self, id: u32) {
        self.pointer.frame = None;
        let top = self.windows.get_mut(&id).and_then(|w| w.top.as_mut());
        if let Some((f, dirty)) = top.and_then(|t| Some((t.frame.as_mut()?, &mut t.dirty))) {
            f.point(None);
            f.set_holds(false);
            *dirty |= f.needs_paint();
        }
    }

    /// A button on our title bar or the margin.
    pub fn press_frame(&mut self, id: u32, button: u32, pressed: bool, x: i32, y: i32) {
        let Some(slot) = self.slot(id) else { return };
        let w = self.windows.get_mut(&id).unwrap();
        let top = w.top.as_mut().unwrap();
        let (left, above, more_w, more_h) = top.added();
        let state = top.state;
        let Some(f) = &mut top.frame else { return };
        f.set_holds(pressed);
        let edges = if left > 0 { edges(x, y, w.w + more_w, w.h + more_h) } else { 0 };
        if edges != 0 && pressed && button == 1 {
            f.set_holds(false);
            let r = self.display.start_resize(slot, edges);
            self.sent(r);
            return;
        }
        let actions =
            f.press(button, pressed, x - left, y - above + f.height).into_iter().filter_map(|used| match used {
                Used::Button(Button::Minimize) => Some(Some(state | MINIMIZED)),
                Used::Button(Button::Maximize) | Used::Twice => Some(Some(state ^ MAXIMIZED)),
                Used::Button(Button::Close) => {
                    self.input.dismiss = true;
                    None
                }
                Used::Move => Some(None),
            });
        let actions: Vec<Option<u32>> = actions.collect();
        top.dirty = true;
        let close = std::mem::take(&mut self.input.dismiss);
        for a in actions {
            let r = match a {
                Some(state) => self.display.set_state(slot, state),
                None => self.display.start_move(slot),
            };
            self.sent(r);
        }
        if close {
            self.ask_to_close(id);
        }
    }

    /// The user wants a window gone.
    pub fn ask_to_close(&mut self, id: u32) {
        if self.has_protocol(id, "WM_DELETE_WINDOW") {
            let time = self.time();
            self.send_protocol(id, "WM_DELETE_WINDOW", time);
        } else {
            // It can't be asked. This is what other window managers do too.
            self.leaving.push(Self::owner(id));
        }
    }

    /// An app asks the window manager for something.
    pub fn asked(&mut self, c: u32, m: ClientMessageEvent) {
        let id = m.window;
        let d = m.data.as_data32();
        let Some(top) = self.windows.get(&id).filter(|_| self.may_watch(c, id)).and_then(|w| w.top.as_ref()) else {
            if self.atom_name(m.type_) == b"_NET_REQUEST_FRAME_EXTENTS" && Self::owner(id) == c {
                self.guess_extents(id);
            }
            return;
        };
        let Some(slot) = top.slot else { return };
        // Apps ask for several things in a row, before the first is answered.
        let old = top.asked.or(top.begins).map_or(top.state, |a| a | top.state & MINIMIZED);
        let r = match self.atom_name(m.type_) {
            b"_NET_WM_STATE" if self.windows[&id].free => Ok(()),
            b"_NET_WM_STATE" => {
                let mut bits = 0;
                for a in [d[1], d[2]] {
                    bits |= match self.atom_name(a) {
                        b"_NET_WM_STATE_MAXIMIZED_VERT" | b"_NET_WM_STATE_MAXIMIZED_HORZ" => MAXIMIZED,
                        b"_NET_WM_STATE_FULLSCREEN" => FULLSCREEN,
                        b"_NET_WM_STATE_HIDDEN" => MINIMIZED,
                        _ => 0,
                    };
                }
                let new = match d[0] {
                    0 => old & !bits,
                    1 => old | bits,
                    _ => old ^ bits,
                };
                self.remember_state(id, d[0], [d[1], d[2]]);
                if new == old {
                    Ok(())
                } else {
                    if new & MINIMIZED == 0 {
                        let top = self.windows.get_mut(&id).unwrap().top.as_mut().unwrap();
                        (top.asked, top.begins) = (Some(new & (MAXIMIZED | FULLSCREEN)), None);
                    }
                    self.ask_state(id, slot, new)
                }
            }
            b"WM_CHANGE_STATE" if d[0] == 3 => self.ask_state(id, slot, old | MINIMIZED),
            b"_NET_CLOSE_WINDOW" => {
                self.ask_to_close(id);
                Ok(())
            }
            b"_NET_WM_MOVERESIZE" => {
                // It let go of the pointer already, and the button stays ours
                // until it is up.
                self.input.release_for_drag();
                match d[2] {
                    8 => self.display.start_move(slot),
                    e @ 0..=7 => {
                        let edges = [TOP | LEFT, TOP, TOP | RIGHT, RIGHT, BOTTOM | RIGHT, BOTTOM, BOTTOM | LEFT, LEFT];
                        self.display.start_resize(slot, edges[e as usize])
                    }
                    _ => Ok(()),
                }
            }
            b"_NET_REQUEST_FRAME_EXTENTS" => {
                self.show_extents(id);
                Ok(())
            }
            // From one window to another of the same app.
            b"_NET_ACTIVE_WINDOW" if self.has_keyboard(c) => self.display.activate(slot),
            // Raising is up to the user.
            _ => Ok(()),
        };
        self.sent(r);
    }

    /// Add states that aren't the compositor's to a window's property, or take
    /// them off.
    fn remember_state(&mut self, id: u32, how: u32, atoms: [u32; 2]) {
        const OURS: [&str; 3] = ["_NET_WM_STATE_ABOVE", "_NET_WM_STATE_SKIP_TASKBAR", "_NET_WM_STATE_SKIP_PAGER"];
        let known = OURS.map(|n| self.atom(n));
        let old = self.numbers(id, "_NET_WM_STATE").unwrap_or_default();
        let mut new = old.clone();
        for a in atoms.into_iter().filter(|a| known.contains(a)) {
            let there = new.contains(&a);
            new.retain(|n| *n != a);
            if how == 1 || how == 2 && !there {
                new.push(a);
            }
        }
        if new != old {
            self.set_numbers(id, "_NET_WM_STATE", "ATOM", &new);
            self.mark(id);
        }
    }

    /// For apps that want to know before they show a window.
    fn guess_extents(&mut self, id: u32) {
        let title =
            if self.wants_frame(id) { TitleBar::new(&self.look, "", &Button::ALL, None).height as u32 } else { 0 };
        self.set_numbers(id, "_NET_FRAME_EXTENTS", "CARDINAL", &[0, 0, title, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::{best_icon, premultiply};

    #[test]
    fn the_best_icon_is_found() {
        let icon = |side: u32| [vec![side, side], vec![7; (side * side) as usize]].concat();
        let best = |sides: &[u32]| {
            let all: Vec<[u8; 4]> = sides.iter().flat_map(|s| icon(*s)).map(u32::to_le_bytes).collect();
            best_icon(&all).map(|(size, at)| (size.0, at.start, at.len()))
        };
        assert_eq!(best(&[16, 256, 64, 32]), Some((64, 2 + 256 + 2 + 65536 + 2, 4096)));
        assert_eq!(best(&[16, 48, 32]), Some((48, 2 + 256 + 2, 2304)));
        assert_eq!(best(&[]), None);
        // The rest is missing, or can't be.
        for (all, there) in
            [(&[2, 2, 7, 7, 7][..], false), (&[!0, !0, 7], false), (&[0, 9], false), (&[1, 1, 7, 9, 9], true)]
        {
            let all: Vec<[u8; 4]> = all.iter().map(|v: &u32| v.to_le_bytes()).collect();
            assert_eq!(best_icon(&all).is_some(), there);
        }
    }

    #[test]
    fn colors_get_their_alpha() {
        assert_eq!([0xff12_3456, 0x80ff_0080, 0x00ff_ffff].map(premultiply), [0xff12_3456, 0x8080_0040, 0]);
    }
}
