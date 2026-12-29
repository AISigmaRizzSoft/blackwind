// SPDX-License-Identifier: MIT
//! Layers and their windows: what is where, and who gets input.
//!
//! Window management policy, small on purpose: new windows cascade from the
//! center, and a click raises and focuses.
//!
//! | Shortcut | Action |
//! |---|---|
//! | Alt+Tab, Alt+Shift+Tab | Go through windows, most recent first |
//! | Super+Q | Close |
//! | Super+M | Maximize or restore |
//! | Super+H | Minimize |
//! | Super+1 to 9, Super+0 | Go to a workspace of the monitor with the pointer, or to the last one |
//! | Super+Ctrl+arrows | Next or previous workspace |
//! | The same with Shift | Take the window along |
//! | Super+arrows | Go to the window or monitor there |
//! | Super+Shift+arrows | Move the window there |
//! | Super+Y | Have the windows of this workspace as tiles, or not |
//! | Super+G | Let one of them float, or not |
//! | Super+O | Have tiles above each other instead of next to each other, or the other way |
//! | Super+L | Lock the screen |
//! | Print Screen | Take a screenshot, if a tool for that is running |
//! | Super+C | What was copied before, if a program that keeps it is running |
//! | Ctrl+Alt+Shift+Super+D | Toggle the hovered-window inspector |
//! | Super alone | Open the launcher, if a shell is running |
//! | Super+left drag | Move |
//! | Super+right drag | Resize by the nearest corner |
mod debug;
mod earlier;
mod holding;
mod keep;
mod keys;

use crate::memory::Memory;
use crate::screen::{over_any, Rect};
use crate::spaces::Spaces;
use crate::tiles::{self, Key, Tree};
use bwos::gpu::GraphicsMemory;
use bwos::{Access, Handle, SharedMemory, Source};
use bwwm::monitors::Monitors;
use bwwm::output::Picture;
use bwwm::{
    Area, Event, Record, Request, Server, Slot, MAX_BUFFERS, MAX_BUFFER_WORDS, MAX_LENT, MAX_SIZE, MAX_WINDOWS,
};
use bwwm::{Kind, Order, Shape, MAX_CURSOR, MAX_ICON};
use bwwm::{
    Level, BOTTOM, CAPS_LOCK, FULLSCREEN, LEFT, MAXIMIZED, MINIMIZED, NUM_LOCK, RESIZING, RIGHT, SCROLL_LOCK, TILED,
    TOP,
};
use earlier::Earlier;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CASCADE: i32 = 32;
/// How far around a window its edges can be taken.
const GRIP: i32 = 8;
/// And how far from a corner two of them are taken together.
const CORNER: i32 = 18;
const MIN_SIZE: i32 = 40;
/// A tile stays in place until the pointer has pulled this far.
const PULL: i32 = 16;
/// For panels that hide: how long the pointer has to be at the edge, and the same for
/// an edge to another monitor, where being this near is enough.
const SHOW_DELAY: Duration = Duration::from_millis(120);
const PASSING_DELAY: Duration = Duration::from_millis(300);
const PASSING_EDGE: i32 = 3;
/// They go again after the pointer was this far away for a while.
const LEAVE: i32 = 12;
const HIDE_DELAY: Duration = Duration::from_millis(400);
const SLIDE_TIME: Duration = Duration::from_millis(140);
const SLIDE_STEP: Duration = Duration::from_millis(8);
/// An app that hasn't changed size by now probably won't.
const RESIZE_TIME: Duration = Duration::from_millis(200);
/// An app that is still larger than its tile by now can't be smaller, whatever it says.
const GIVE_IN_TIME: Duration = Duration::from_millis(500);
/// How often an app may leave the size of its tile before that is what it needs. Many try once, with the size that they
/// had the last time.
const STRAYS: u32 = 2;
/// How long panels stay without a shell. It usually starts again by then.
const LEFT_TIME: Duration = Duration::from_secs(3);
/// Apps on workspaces that nobody sees go on this slowly.
const UNSEEN: Duration = Duration::from_secs(1);
/// Layers hear this often that the user does something.
const USE_EVERY: Duration = Duration::from_millis(900);

mod key {
    pub const ESCAPE: u32 = 1;
    pub const TAB: u32 = 15;
    pub const ENTER: u32 = 28;
    pub const CAPS_LOCK: u32 = 58;
    /// Caps, Num and Scroll Lock
    pub const LOCKS: (u32, u32, u32) = (CAPS_LOCK, 69, 70);
    pub const H: u32 = 35;
    pub const D: u32 = 32;
    pub const L: u32 = 38;
    pub const SHIFT: [u32; 2] = [42, 54];
    pub const CTRL: [u32; 2] = [29, 97];
    pub const ONE: u32 = 2;
    pub const ZERO: u32 = 11;
    pub const BACK: [u32; 2] = [103, 105];
    pub const ON: [u32; 2] = [106, 108];
    pub const UP: u32 = 103;
    pub const PRINT: u32 = 99;
    pub const C: u32 = 46;
    pub const DOWN: u32 = 108;
    pub const LEFT: u32 = 105;
    pub const RIGHT: u32 = 106;
    pub const Y: u32 = 21;
    pub const O: u32 = 24;
    pub const G: u32 = 34;
    pub const Q: u32 = 16;
    pub const M: u32 = 50;
    pub const ALT: [u32; 2] = [56, 100];
    pub const SUPER: [u32; 2] = [125, 126];
    /// Keys that change what other keys mean while held.
    pub const MODIFIERS: [u32; 8] = [29, 97, 42, 54, 56, 100, 125, 126];
}

struct Layer {
    name: String,
    /// Part of the desktop shell: may place its windows and see all others.
    shell: bool,
    /// Told when the user wants a picture of the screen.
    screenshot: bool,
    /// Keeps what was copied, and is told when the user wants to see it.
    history: bool,
    /// Unlocks the screen. Its windows show while that is locked, and no others.
    locker: bool,
    /// None once it's gone, while [`Desktop::is_left`] windows of it are still there.
    server: Option<Server>,
    gone: Option<Instant>,
    buffers: BTreeMap<u32, Rc<Memory>>,
    /// It has tools for the clipboard: see [`Request::WatchClipboard`].
    watches: bool,
    /// See [`Request::WatchMotion`].
    motion: bool,
    /// See [`Request::Hold`].
    holder: Option<holding::Holder>,
    /// See [`Request::StayAwake`].
    awake: BTreeSet<u32>,
    /// See [`Request::TakeKeys`].
    takes_keys: BTreeSet<u32>,
    /// See [`Request::WatchUse`]. The last use that it was told of.
    uses: Option<Option<Instant>>,
    /// When it was told last, and whether something kept the screen from locking then.
    told_use: Option<(Instant, bool)>,
}

impl Layer {
    /// When to tell it of the last use, or that something keeps the screen from locking now or doesn't any more.
    fn next_news(&self, active: Instant, awake: bool) -> Option<Instant> {
        let last = self.uses?;
        let (Some(last), Some((told, was_awake))) = (last, self.told_use) else { return Some(active) };
        let use_news = (active > last).then(|| last + USE_EVERY);
        use_news.into_iter().chain((awake != was_awake).then(|| told + USE_EVERY)).min()
    }
}

/// What an app has for one of its windows. A square, premultiplied.
pub struct Icon {
    /// Another one for each picture
    pub number: u32,
    pub side: u32,
    pub pixels: Vec<u32>,
}

pub struct Window {
    key: Key,
    /// Never used again for another window.
    pub id: u32,
    /// Those that were opened later have more, also if that was in an earlier session.
    pub order: u32,
    pub minimized: bool,
    /// The geometry, on screen.
    pub rect: Rect,
    pub record: Record,
    pub icon: Option<Icon>,
    /// Its workspace. Those that belong to another window are where that one is.
    space: u32,
    /// It wants to be looked at, but is on a workspace that isn't shown.
    calls: bool,
    buffer: Rc<Memory>,
    /// The memory of the record's inlay, and its size.
    inlay: Option<(Rc<Memory>, (i32, i32))>,
    presented: Option<u32>,
    pub state: u32,
    /// Its tile, if it has one. It may be maximized or full screen all the same.
    tile: Option<Rect>,
    /// Where it was before that.
    loose: Option<Rect>,
    /// Whether the user wants it to float or not. Otherwise that depends on the window.
    floats: Option<bool>,
    /// The last size that it was given as a tile.
    given: (i32, i32),
    given_at: Instant,
    /// What it turned out to need as a tile, more than it says. How often it made itself larger than its tile, and since
    /// when it is.
    needs: (i32, i32),
    strays: u32,
    over: Option<Instant>,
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
    /// A panel that hides: whether it should show, when that changes, how much of it
    /// shows, and since when that is so.
    shows: bool,
    turns: Option<Instant>,
    seen: f32,
    slid: Instant,
    /// The user doesn't want it to have all keys.
    keys_refused: bool,
    /// The user knows that it has them.
    keys_told: bool,
}

/// A window as it should be on screen now, or its inlay.
pub struct Part {
    pub rect: Rect,
    pub pixels: Rc<Memory>,
    pub alpha: bool,
    /// See [`Picture`], also for the next ones.
    pub version: u32,
    pub inlay: bool,
    pub changed: Area,
    window: (Key, u32),
    serial: u32,
}

/// Which content of which window was shown.
pub type Drawn = ((Key, u32), u32);

impl Part {
    pub fn drawn(&self) -> Drawn {
        (self.window, self.serial)
    }

    /// For drawing. The number says which memory it is.
    pub fn picture(&self, buffer: u32) -> Picture {
        Picture {
            buffer,
            version: self.version,
            x: self.rect.x,
            y: self.rect.y,
            width: self.rect.w as u32,
            height: self.rect.h as u32,
            alpha: self.alpha,
            window: self.window.1,
            inlay: self.inlay,
            changed: self.changed,
        }
    }
}

enum Drag {
    Move {
        window: Key,
        dx: i32,
        dy: i32,
    },
    /// `size` is what was asked for last.
    Resize {
        window: Key,
        edges: u32,
        from: (i32, i32),
        rect: Rect,
        size: (i32, i32),
    },
}

/// Something that an app has offered to others. See [`bwwm`].
struct Offer {
    layer: u32,
    /// The layer's own number for it.
    source: u32,
    /// Ours, never used again.
    id: u32,
    formats: String,
}

/// The user is dragging what was offered as [`Kind::Dragged`].
struct Carry {
    /// The window it is over, or was dropped on.
    over: Option<Key>,
    /// What that window would do with it.
    action: u32,
    /// The user has let go, and the window hasn't said that it is done.
    dropped: bool,
}

#[derive(Clone, PartialEq)]
pub enum Look {
    Shape(Shape),
    Image { size: (u32, u32), hot: (u32, u32), pixels: Vec<u32> },
    Large { factor: u32, look: Box<Look> },
}

impl Default for Look {
    fn default() -> Self {
        Look::Shape(Shape::Arrow)
    }
}

pub struct Workspace {
    /// Whether a window is on it.
    pub used: bool,
    /// Whether one of them wants to be looked at.
    pub calls: bool,
    /// Whether they are tiles.
    pub tiled: bool,
}

/// How the user likes to work, as the shell says.
#[derive(Default)]
pub struct Habits {
    /// Caps Lock and Escape change places.
    pub swap_escape: bool,
    /// The keys for Caps, Num and Scroll Lock, if not the usual ones. Zero for none.
    pub lock_keys: Option<(u32, u32, u32)>,
    pub hover: Option<Hover>,
    /// Lock the screen after so long without input.
    pub lock_after: Option<Duration>,
    /// And when the computer wakes up.
    pub lock_asleep: bool,
    /// Windows are tiles on workspaces that are used for the first time.
    pub tiling: bool,
}

/// The pointer selects windows without a click.
#[derive(Clone, Copy)]
pub struct Hover {
    /// It has to stay on one for this long.
    pub delay: Duration,
    /// This close to an edge nothing changes.
    pub margin: i32,
}

#[derive(Default)]
pub struct Desktop {
    /// Only [`Desktop::unlock`] ends this, whatever happens to the program that asks
    /// for the password.
    locked: bool,
    /// The last time that the user did something, or was watching something.
    active: Option<Instant>,
    /// When something was last shown that keeps the screen from locking.
    awake: Option<Instant>,
    /// Whether there was something like that the last time.
    film: bool,
    /// Programs that keep it from locking, and until when.
    kept: BTreeMap<String, Instant>,
    /// See [`Event::Direct`].
    direct: bool,
    /// See [`Event::Locks`].
    locks: u32,
    /// Go off when their keys go up.
    unlocks: u32,
    /// Whether they are as the user wants them at first.
    locks_begun: bool,
    layers: BTreeMap<u32, Layer>,
    next_layer: u32,
    /// Back to front. Popups are always above their parent.
    windows: Vec<Window>,
    placed: i32,
    last_id: u32,
    last_icon: u32,
    monitors: Monitors,
    /// To know them again: an id for each.
    ids: Vec<u32>,
    /// The part of each that isn't taken by panels.
    work: Vec<Rect>,
    /// The shell should look at the windows again, and whether it was told.
    changed: bool,
    told: bool,
    /// Super went down, and nothing else has happened since.
    tapped: bool,
    focus: Option<Key>,
    /// The layer whose window had the keyboard until it closed, and when that was.
    left: Option<(u32, Instant)>,
    /// The last window in use on each workspace.
    used: BTreeMap<u32, Key>,
    /// And on all of them.
    last_used: Option<Key>,
    spaces: Spaces,
    /// How the tiles are on each workspace that has them.
    trees: BTreeMap<u32, Tree>,
    /// While a window is dragged over tiles: on which workspace, and how that was before.
    aside: Option<(u32, Tree)>,
    /// Windows of an earlier session that may come back, and whether there can't be any
    /// others in this one.
    earlier: Option<Earlier>,
    restored: bool,
    /// When apps that nobody sees went on last.
    unseen: Option<Instant>,
    /// How the user likes to work.
    pub habits: Habits,
    /// The window that the pointer went into last, clear of its edges, and when that
    /// selects it.
    over: Option<Key>,
    selects: Option<(Key, Instant)>,
    pointer: (i32, i32),
    /// The window that holds it.
    holding: Option<Key>,
    /// How far windows moved it since the last [`Desktop::take_shifted`].
    shifted: (i32, i32),
    /// For [`Desktop::point_at`]: where the device was, and how far the pointer is from there.
    device: Option<(i32, i32)>,
    ahead: (i32, i32),
    /// Where the pointer was when the button went down.
    pressed_at: (i32, i32),
    /// The window that believes the pointer is on it.
    hover: Option<Key>,
    /// The window a button was pressed on keeps the pointer until all buttons
    /// are released.
    grab: Option<Key>,
    /// The same, even if that window is gone.
    pressed_on: Option<Key>,
    drag: Option<Drag>,
    buttons: u32,
    keys: BTreeSet<u32>,
    /// Those that are down and count as the other one.
    swapped: BTreeSet<u32>,
    /// Keys used for a shortcut; their release isn't passed on either.
    swallowed: BTreeSet<u32>,
    /// While Alt+Tab is held: the order it started with, and how far along.
    cycle: Option<(Vec<Key>, usize)>,
    dirty: bool,
    /// What can be pasted, by kind.
    offers: [Option<Offer>; 3],
    last_offer: u32,
    carry: Option<Carry>,
    /// What the pointer looks like on the window it is on.
    look: Look,
    /// Whether to show information about the hovered window.
    debug_window: bool,
    /// Until when, and how much, to enlarge the pointer after a shake.
    shake: Option<(Instant, u32)>,
    /// The last pointer movement and how many rapid reversals followed it.
    motion: Option<(Instant, i32, i32, u8)>,
}

fn workspace(monitor: usize, r: Rect) -> Event {
    Event::Workspace { monitor: monitor as u32, x: r.x, y: r.y, width: r.w as u32, height: r.h as u32 }
}

impl Window {
    /// How small it can be.
    fn least(&self) -> (i32, i32) {
        let side = |v: u32| (v.min(MAX_SIZE) as i32).max(MIN_SIZE);
        (side(self.record.least.0).max(self.needs.0), side(self.record.least.1).max(self.needs.1))
    }

    /// It has another size now. Those that don't fit into their tile get more room if they insist.
    fn weigh(&mut self, before: (i32, i32)) {
        let Some(tile) = self.tile.filter(|_| self.state == 0) else {
            self.over = None;
            return;
        };
        // It got what it needed, and does with less after all.
        let kept = |needs: i32, tile: i32, size: i32| if tile >= needs && size < needs { 0 } else { needs };
        self.needs = (kept(self.needs.0, tile.w, self.rect.w), kept(self.needs.1, tile.h, self.rect.h));
        if self.rect.w <= tile.w && self.rect.h <= tile.h {
            self.over = None;
        } else {
            self.over = self.over.or(Some(Instant::now()));
            // Shortly after a change, this may still be about the tile before.
            let settled = self.given_at.elapsed() >= RESIZE_TIME;
            self.strays += (settled && before == (tile.w, tile.h)) as u32;
        }
    }

    fn forget_needs(&mut self) {
        (self.needs, self.strays, self.over) = ((0, 0), 0, None);
    }

    fn is_fixed(&self) -> bool {
        self.record.most != (0, 0) && self.record.least == self.record.most
    }

    fn is_popup(&self) -> bool {
        self.record.popup.is_some()
    }

    /// Whether this is an app's own window, not a popup or part of the shell.
    pub fn is_ordinary(&self) -> bool {
        self.record.popup.is_none() && self.record.shell.is_none()
    }

    /// Whether the user can switch to it.
    pub fn is_listed(&self) -> bool {
        self.is_ordinary() && !self.record.passive
    }

    /// The edge that it hides behind, or 0.
    fn hides(&self) -> u32 {
        self.record.shell.filter(|s| s.level == Level::Panel).map_or(0, |s| s.hides)
    }

    /// How far it has to go to be behind its edge.
    fn outwards(&self) -> (i32, i32) {
        match self.hides() {
            TOP => (0, -self.rect.h),
            LEFT => (-self.rect.w, 0),
            RIGHT => (self.rect.w, 0),
            _ => (0, self.rect.h),
        }
    }

    /// Where all its pixels go, shadows included.
    fn pixels(&self) -> Rect {
        let (r, g) = (self.rect, self.record.geometry);
        Rect { x: r.x - g.x as i32, y: r.y - g.y as i32, w: self.record.width as i32, h: self.record.height as i32 }
    }

    fn parts(&self) -> Vec<Part> {
        let (rect, r, window) = (self.pixels(), &self.record, (self.key, self.id));
        let part = |rect, pixels: &Rc<Memory>, alpha, version, inlay| Part {
            rect,
            pixels: pixels.clone(),
            alpha,
            version,
            inlay,
            changed: r.changed,
            window,
            serial: r.serial,
        };
        let mut all = vec![part(rect, &self.buffer, r.alpha, r.content, false)];
        if let (Some(i), Some((memory, (w, h)))) = (r.inlay, &self.inlay) {
            let rect = Rect { x: rect.x + i.x as i32, y: rect.y + i.y as i32, w: *w, h: *h };
            all.push(part(rect, memory, i.alpha, r.serial, true));
        }
        all
    }

    /// The edges that a place just outside is at, for a window that can be resized
    /// there. 0 if it isn't.
    fn edges(&self, x: i32, y: i32) -> u32 {
        // Between tiles is nothing else.
        if !(self.record.grip || self.tile.is_some()) || !self.is_ordinary() || self.state != 0 {
            return 0;
        }
        let r = &self.rect;
        let near = |at: i32, from: i32, to: i32, limit: i32, less: u32, more: u32| match at {
            _ if at < from - GRIP || at >= to + GRIP => 0,
            _ if at < from + limit => less,
            _ if at >= to - limit => more,
            _ => 0,
        };
        let around = Rect { x: r.x - GRIP, y: r.y - GRIP, w: r.w + 2 * GRIP, h: r.h + 2 * GRIP };
        if r.contains(x, y) || !around.contains(x, y) {
            return 0;
        }
        // Near a corner it is both.
        let corner = |size: i32| CORNER.min(size / 2);
        near(x, r.x, r.x + r.w, corner(r.w), LEFT, RIGHT) | near(y, r.y, r.y + r.h, corner(r.h), TOP, BOTTOM)
    }

    /// Whether a place is less than this far from an edge, on either side.
    fn is_near(&self, (x, y): (i32, i32), far: i32) -> bool {
        let r = &self.rect;
        let grown = |by: i32| Rect { x: r.x - by, y: r.y - by, w: r.w + 2 * by, h: r.h + 2 * by };
        grown(far).contains(x, y) && !grown(-far).contains(x, y)
    }

    /// Whether the user has clearly left it.
    fn is_far(&self, (x, y): (i32, i32)) -> bool {
        let r = &self.rect;
        !Rect { x: r.x - LEAVE, y: r.y - LEAVE, w: r.w + 2 * LEAVE, h: r.h + 2 * LEAVE }.contains(x, y)
    }

    /// Whether something else is as near as menus are to what they are about.
    fn is_beside(&self, o: Rect) -> bool {
        let r = &self.rect;
        r.x < o.x + o.w + LEAVE && o.x < r.x + r.w + LEAVE && r.y < o.y + o.h + LEAVE && o.y < r.y + r.h + LEAVE
    }

    fn takes(&self, x: i32, y: i32) -> bool {
        let (p, i) = (self.pixels(), self.record.input);
        Rect { x: p.x + i.x as i32, y: p.y + i.y as i32, w: i.w as i32, h: i.h as i32 }.contains(x, y)
    }
}

impl Desktop {
    pub fn add_layer(&mut self, name: &str, shell: bool, locker: bool) -> std::io::Result<Vec<Handle>> {
        let (mut server, handles) = Server::new()?;
        // The ring is new, so there is room.
        for event in self.about_monitors() {
            let _ = server.push(event);
        }
        for i in 0..self.monitors.all().len() {
            let _ = server.push(workspace(i, self.work(i)));
        }
        let _ = server.push(Event::Direct { direct: self.direct });
        let _ = server.push(Event::Locks { on: self.locks });
        if locker {
            let _ = server.push(Event::Locked { locked: self.locked });
        }
        self.next_layer += 1;
        let layer = Layer {
            name: name.into(),
            shell,
            screenshot: false,
            history: false,
            locker,
            server: Some(server),
            gone: None,
            buffers: BTreeMap::new(),
            watches: false,
            motion: false,
            holder: None,
            awake: BTreeSet::new(),
            takes_keys: BTreeSet::new(),
            uses: None,
            told_use: None,
        };
        self.layers.insert(self.next_layer, layer);
        self.changed |= shell;
        self.told &= !shell;
        Ok(handles)
    }

    pub fn sources(&self) -> impl Iterator<Item = (u32, &dyn Source)> {
        self.layers.iter().filter_map(|(id, l)| Some((*id, l.server.as_ref()?.source())))
    }

    /// Back to front. All, or only those of the lock while the screen is locked.
    pub fn windows(&self, all: bool) -> impl Iterator<Item = (&Window, bool)> {
        let there = move |w: &&Window| all || !self.locked || self.is_present(w.key.0);
        self.windows.iter().filter(there).map(|w| (w, self.focus == Some(w.key)))
    }

    // The lock.

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Whether the windows of a layer can be there now: those that lock the screen while
    /// it is locked, and all others while it isn't.
    fn is_present(&self, layer: u32) -> bool {
        self.layers.get(&layer).is_some_and(|l| l.locker == self.locked)
    }

    /// Show nothing and tell nobody anything until [`Desktop::unlock`].
    pub fn lock(&mut self) -> Result<(), String> {
        if self.locked {
            return Ok(());
        }
        if !self.layers.values().any(|l| l.locker) {
            return Err("nothing in this session could unlock the screen again".into());
        }
        // What the user was in the middle of ends without having happened.
        if self.is_carrying() {
            self.withdraw(Kind::Dragged);
        }
        self.release_all();
        let popups: Vec<Key> = self.windows.iter().filter(|w| w.is_popup()).map(|w| w.key).collect();
        popups.into_iter().rev().for_each(|k| self.send(k, Event::Close { window: k.1 }));
        self.locked = true;
        eprintln!("compositor: locked the screen");
        self.change_lock(self.top());
        Ok(())
    }

    /// For the program that has checked the password.
    pub fn unlock(&mut self) {
        if !self.locked {
            return;
        }
        self.release_all();
        self.locked = false;
        eprintln!("compositor: unlocked the screen");
        self.set_focus(None);
        self.change_lock(self.used_on(self.monitors.at(self.pointer.0, self.pointer.1)));
    }

    fn change_lock(&mut self, focus: Option<Key>) {
        self.look = Look::default();
        self.awake = Some(Instant::now());
        self.set_focus(focus);
        self.restack();
        self.changed = true;
        self.update_pointer(false);
        let lockers: Vec<u32> = self.layers.iter().filter(|(_, l)| l.locker).map(|(id, _)| *id).collect();
        lockers.into_iter().for_each(|id| self.send((id, 0), Event::Locked { locked: self.locked }));
    }

    /// Lock if the user wants that, because nobody is there.
    fn lock_by_itself(&mut self) {
        // Doesn't count as use. If it fails, try again after the same time.
        self.awake = Some(Instant::now());
        if let Err(why) = self.lock() {
            eprintln!("compositor: can't lock: {why}");
        }
    }

    pub fn woke_up(&mut self) {
        if self.habits.lock_asleep {
            self.lock_by_itself();
        }
    }

    /// When the screen gets locked if nothing happens until then.
    pub fn locks_at(&self) -> Option<Instant> {
        let after = self.habits.lock_after.filter(|_| !self.locked)?;
        let last = self.active.max(self.awake).max(self.kept.values().max().copied());
        Some(last.unwrap_or_else(Instant::now) + after)
    }

    /// A program keeps the screen from locking for some seconds, or with 0 not any more.
    pub fn stay_awake(&mut self, program: &str, seconds: u64) {
        let now = Instant::now();
        self.kept.retain(|p, until| p != program && *until > now);
        match seconds {
            0 => self.awake = Some(now),
            _ => drop(self.kept.insert(program.into(), now + Duration::from_secs(seconds))),
        }
    }

    /// Whether nobody was there for long enough.
    pub fn watch_idle(&mut self) {
        let asks = |w: &Window| self.layers.get(&w.key.0).is_some_and(|l| l.awake.contains(&w.key.1));
        // Somebody is probably watching a film.
        let film = |w: &Window| (w.state & FULLSCREEN != 0 || asks(w)) && !self.is_away(w);
        let film = !self.locked && self.windows.iter().any(film);
        // Also once when it is over. It may be long ago that we were here.
        if film || std::mem::replace(&mut self.film, film) {
            self.awake = Some(Instant::now());
        }
        self.film = film;
        self.active.get_or_insert_with(Instant::now);
        if self.locks_at().is_some_and(|at| at <= Instant::now()) {
            self.lock_by_itself();
        }
    }

    /// Whether something keeps the screen from locking.
    fn is_kept_awake(&self) -> bool {
        !self.locked && (self.film || self.kept.values().any(|until| *until > Instant::now()))
    }

    /// Tell the layers that want to know when the user did something.
    pub fn tell_used(&mut self) {
        let Some(at) = self.active else { return };
        let (now, awake) = (Instant::now(), self.is_kept_awake());
        let mut due = vec![];
        for (id, l) in &mut self.layers {
            if l.next_news(at, awake).is_some_and(|t| t <= now) {
                (l.uses, l.told_use) = (Some(Some(at)), Some((now, awake)));
                due.push(*id);
            }
        }
        // Nobody needs to know exactly when somebody types a password.
        let ago = if self.locked { Duration::ZERO } else { at.elapsed() };
        let ago = ago.as_millis().try_into().unwrap_or(u32::MAX);
        due.into_iter().for_each(|id| self.send((id, 0), Event::Used { ago, awake }));
    }

    /// When there is something to tell them, if nothing happens until then.
    pub fn tells_used_at(&self) -> Option<Instant> {
        let (at, awake) = (self.active?, self.is_kept_awake());
        let news = self.layers.values().filter_map(|l| l.next_news(at, awake)).min();
        // A program that keeps the screen from locking may not say when it's over.
        let watched = awake && !self.film && self.layers.values().any(|l| l.uses.is_some());
        let over = self.kept.values().max().filter(|_| watched);
        news.into_iter().chain(over.copied()).min()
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

    /// The windows whose place a window follows: the one it is a popup of or
    /// belongs to as a dialog, and so on. It comes first itself.
    fn leads(&self, key: Key) -> Vec<Key> {
        let mut all = self.ancestors(key);
        while let Some(o) = self.find(all[all.len() - 1]).and_then(|w| w.record.owner) {
            let next = (key.0, o);
            // Layers can say anything, even that two windows own each other.
            if all.contains(&next) || self.find(next).is_none_or(|w| !w.is_ordinary()) {
                break;
            }
            all.push(next);
        }
        all
    }

    /// Handle what a layer sent, dropping the layer if it breaks the rules.
    pub fn read_layer(&mut self, id: u32) {
        // A limited number, so a busy layer can't starve the others.
        for _ in 0..64 {
            let Some(server) = self.layers.get(&id).and_then(|l| l.server.as_ref()) else { return };
            let result = match server.next_request() {
                Ok(None) => return,
                Ok(Some(request)) => self.serve(id, request),
                Err(e) => Err(e.to_string()),
            };
            if let Err(why) = result {
                return self.drop_layer(id, &why);
            }
        }
    }

    fn serve(&mut self, id: u32, request: Request) -> Result<(), String> {
        let layer = self.layers.get_mut(&id).unwrap();
        match request {
            Request::Commit { window } if window < MAX_WINDOWS as u32 => return self.update((id, window)),
            Request::Commit { .. } => return Err("window number out of range".into()),
            Request::Remove { window } => {
                self.remove(|w| w.key == (id, window));
                self.send((id, window), Event::Removed { window });
            }
            // Windows showing it keep it alive until they change.
            Request::Detach { buffer } => drop(layer.buffers.remove(&buffer).ok_or("detached an unknown buffer")?),
            Request::Attach { buffer, memory } => {
                let memory = SharedMemory::open(memory, Access::ReadOnly).map_err(|e| e.to_string())?;
                let total: usize = layer.buffers.values().map(|b| b.words()).sum();
                if layer.buffers.len() >= MAX_BUFFERS + MAX_LENT || memory.words() > MAX_BUFFER_WORDS - total {
                    return Err("too many buffers".into());
                }
                if layer.buffers.insert(buffer, Rc::new(Memory::Shared(memory))).is_some() {
                    return Err("attached a buffer twice".into());
                }
            }
            Request::Lend { buffer, memory, layout } => {
                let memory = GraphicsMemory::receive(memory, layout).map_err(|e| e.to_string())?;
                if layer.buffers.values().filter(|b| matches!(***b, Memory::Lent(..))).count() >= MAX_LENT {
                    return Err("too much graphics memory".into());
                }
                if layer.buffers.insert(buffer, Rc::new(Memory::lent(memory))).is_some() {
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
            Request::SetState { window, state } if state & MINIMIZED != 0 => self.minimize((id, window)),
            Request::SetState { window, state } => self.set_state((id, window), state),
            Request::Activate { window } => {
                let Some(w) = self.find((id, window)).filter(|w| w.is_listed()) else { return Ok(()) };
                let elsewhere = self.is_elsewhere(w);
                // Nobody takes the keyboard from another layer, or the user to another
                // workspace unless they are using that app.
                if !self.locked && self.focus.map_or(!elsewhere, |f| f.0 == id) {
                    self.activate((id, window));
                } else if elsewhere {
                    self.call_from((id, window));
                }
            }
            Request::Order { window, order } => self.order((id, window), order),
            Request::Icon { window, icon } => self.set_icon((id, window), icon)?,
            Request::Offer { kind, source, formats } => self.offer(id, kind, source, formats),
            Request::WatchClipboard => {
                if let Some(l) = self.layers.get_mut(&id) {
                    l.watches = true;
                    self.tell_offer(Kind::Copied, id);
                    self.tell_offer(Kind::Selected, id);
                }
            }
            Request::WatchMotion { on } => layer.motion = on,
            Request::Hold { window, hold } => self.set_holder(id, window, hold),
            Request::ShiftPointer { window, by } => self.shift_pointer((id, window), by),
            Request::StayAwake { window, on: true } => drop(layer.awake.insert(window)),
            Request::StayAwake { window, .. } => drop(layer.awake.remove(&window)),
            Request::TakeKeys { window, on } => self.take_keys((id, window), on),
            Request::WatchUse { on } => (layer.uses, layer.told_use) = (on.then_some(None), None),
            Request::Paste { offer, format, to } => {
                let kind = Kind::ALL.into_iter().find(|k| self.sees(id, *k, offer));
                let from = kind.and_then(|k| Some((k, self.offers[k as usize].as_ref()?)));
                if let Some((kind, o)) = from.filter(|(_, o)| o.formats.lines().any(|f| f == format)) {
                    if let Some(server) = self.layers.get(&o.layer).and_then(|l| l.server.as_ref()) {
                        server.paste(kind, o.source, &format, &to);
                    }
                }
            }
            Request::Accept { offer, action } => {
                if self.sees(id, Kind::Dragged, offer) && self.carry.as_ref().is_some_and(|c| !c.dropped) {
                    self.accept(action);
                }
            }
            Request::Finish { offer, action } => {
                if self.sees(id, Kind::Dragged, offer) && self.carry.as_ref().is_some_and(|c| c.dropped) {
                    self.carry = None;
                    let Some(o) = self.offers[Kind::Dragged as usize].take() else { return Ok(()) };
                    self.send((o.layer, 0), Event::Finished { source: o.source, action });
                }
            }
            Request::Pointer(shape) => {
                if self.hover.is_some_and(|h| h.0 == id) {
                    self.look = Look::Shape(shape);
                }
            }
            Request::PointerImage { buffer, size: (w, h), hot } => {
                let buffer = layer.buffers.get(&buffer).ok_or("pointer has an unknown buffer")?;
                if w == 0 || h == 0 || w > MAX_CURSOR || h > MAX_CURSOR || (w * h) as usize > buffer.words() {
                    return Err(format!("pointer size {w}x{h}"));
                }
                if self.hover.is_some_and(|h| h.0 == id) {
                    let mut pixels = vec![0; (w * h) as usize];
                    buffer.line(w as usize, 0, 0, &mut pixels);
                    self.look = Look::Image { size: (w, h), hot, pixels };
                }
            }
        }
        Ok(())
    }

    fn set_icon(&mut self, key: Key, icon: Option<(u32, Handle)>) -> Result<(), String> {
        let new = match icon {
            Some((side, memory)) => {
                let memory = SharedMemory::open(memory, Access::ReadOnly).map_err(|e| format!("icon: {e}"))?;
                if side == 0 || side > MAX_ICON || memory.words() < (side * side) as usize {
                    return Err(format!("icon with side {side}"));
                }
                let mut pixels = vec![0; (side * side) as usize];
                memory.copy_out(0, &mut pixels);
                Some((side, pixels))
            }
            None => None,
        };
        // Popups have no use for one, and it may be closed already.
        let Some(w) = self.windows.iter_mut().find(|w| w.key == key && w.is_ordinary()) else { return Ok(()) };
        // Some apps say the same again and again.
        if new.as_ref().map(|(s, p)| (s, p)) != w.icon.as_ref().map(|i| (&i.side, &i.pixels)) {
            w.icon = new.map(|(side, pixels)| {
                self.last_icon += 1;
                Icon { number: self.last_icon, side, pixels }
            });
            self.changed = true;
        }
        Ok(())
    }

    // Copying and dragging.

    /// Whether a layer may take this offer now.
    fn sees(&self, layer: u32, kind: Kind, offer: u32) -> bool {
        if self.locked {
            return false;
        }
        let by = match kind {
            Kind::Dragged => self.carry.as_ref().and_then(|c| c.over),
            _ => self.focus,
        };
        let may = by.is_some_and(|k| k.0 == layer) || (kind != Kind::Dragged && self.watches(layer));
        may && self.offers[kind as usize].as_ref().is_some_and(|o| o.id == offer)
    }

    fn watches(&self, layer: u32) -> bool {
        self.layers.get(&layer).is_some_and(|l| l.watches)
    }

    /// Those that hear of what is copied or selected besides whoever is in use.
    fn watchers(&self, but: &[Option<u32>]) -> Vec<u32> {
        let them = self.layers.iter().filter(|(id, l)| l.watches && !but.contains(&Some(**id)));
        them.map(|(id, _)| *id).collect()
    }

    fn offer(&mut self, layer: u32, kind: Kind, source: u32, formats: String) {
        let old = self.offers[kind as usize].as_ref();
        // Its tools for the clipboard needn't be in use. Nothing does that while the screen is locked.
        let tool = kind != Kind::Dragged && !self.locked && self.watches(layer);
        if formats.is_empty() {
            if old.is_some_and(|o| (o.layer, o.source) == (layer, source) || (tool && source == bwwm::ANY_SOURCE)) {
                self.withdraw(kind);
            }
            return;
        }
        // Only the app that the user is doing something with.
        let by = if kind == Kind::Dragged { self.grab } else { self.focus };
        // Some close their window and then copy what was in it.
        let left = self.left.filter(|l| kind != Kind::Dragged && l.1.elapsed() < bwwm::COPIES_AFTER);
        if !tool && by.is_none_or(|k| k.0 != layer) && left.is_none_or(|l| l.0 != layer) {
            return self.send((layer, 0), Event::Cancelled { kind, source });
        }
        let replaced = old.map(|o| (o.layer, o.source)).filter(|o| *o != (layer, source));
        if kind == Kind::Dragged && replaced.is_some() {
            self.withdraw(kind);
        }
        self.last_offer += 1;
        self.offers[kind as usize] = Some(Offer { layer, source, id: self.last_offer, formats });
        if kind == Kind::Dragged {
            self.carry = Some(Carry { over: None, action: 0, dropped: false });
            self.grab = None;
            self.update_pointer(true);
        } else {
            self.tell_offer(kind, layer);
            let focus = self.focus.map(|k| k.0).filter(|f| *f != layer);
            let others = self.watchers(&[Some(layer), focus]);
            focus.into_iter().chain(others).for_each(|to| self.tell_offer(kind, to));
            // Without saying in between that there is nothing: some tools would put something back then.
            if let Some((layer, source)) = replaced {
                self.send((layer, 0), Event::Cancelled { kind, source });
            }
        }
    }

    /// Forget an offer and tell the layers concerned.
    fn withdraw(&mut self, kind: Kind) {
        let Some(old) = self.offers[kind as usize].take() else { return };
        if kind == Kind::Dragged {
            if let Some(k) = self.carry.take().and_then(|c| c.over) {
                self.send(k, Event::DragLeave { window: k.1 });
            }
        } else {
            let focus = self.focus.map(|k| k.0);
            let others = self.watchers(&[focus]);
            focus.into_iter().chain(others).for_each(|to| self.tell_offer(kind, to));
        }
        self.send((old.layer, 0), Event::Cancelled { kind, source: old.source });
    }

    fn tell_offer(&mut self, kind: Kind, layer: u32) {
        let Some(l) = self.layers.get_mut(&layer) else { return };
        let Some(server) = &mut l.server else { return };
        let ok = match &self.offers[kind as usize] {
            Some(o) => server.offer(kind, o.id, if o.layer == layer { o.source } else { 0 }, &o.formats),
            None => server.offer(kind, 0, 0, ""),
        };
        if !ok {
            self.drop_layer(layer, "stopped reading events");
        }
    }

    fn accept(&mut self, action: u32) {
        let (Some(c), Some(o)) = (&mut self.carry, &self.offers[Kind::Dragged as usize]) else { return };
        if std::mem::replace(&mut c.action, action) != action {
            let (to, source) = ((o.layer, 0), o.source);
            self.send(to, Event::Accepted { source, action });
        }
    }

    /// Tell windows about something dragged over them.
    fn carry_on(&mut self, moved: bool) {
        let (target, was) = (self.target(), self.carry.as_ref().and_then(|c| c.over));
        if target != was {
            if let Some(k) = was {
                self.send(k, Event::DragLeave { window: k.1 });
            }
            self.accept(0);
            if let Some(c) = &mut self.carry {
                c.over = target;
            }
            if let Some(k) = target.filter(|k| was.is_none_or(|w| w.0 != k.0)) {
                self.tell_offer(Kind::Dragged, k.0);
            }
        }
        if !moved && target == was {
            return;
        }
        if let Some(k) = target {
            let (x, y) = self.inside(k);
            self.send(k, Event::DragMove { window: k.1, x, y });
        }
        // Last, so that the source knows what the target was told.
        if let Some((layer, source)) = self.offers[Kind::Dragged as usize].as_ref().map(|o| (o.layer, o.source)) {
            let ((x, y), own) = (self.pointer, target.is_some_and(|k| k.0 == layer));
            self.send((layer, 0), Event::Dragging { source, x, y, own });
        }
    }

    /// The user let go of what they were dragging.
    fn drop_here(&mut self) {
        let Some(Carry { over: Some(k), action: 1.., dropped }) = &mut self.carry else {
            return self.withdraw(Kind::Dragged);
        };
        *dropped = true;
        let k = *k;
        self.send(k, Event::Drop { window: k.1 });
        if let Some((to, source)) = self.offers[Kind::Dragged as usize].as_ref().map(|o| (o.layer, o.source)) {
            self.send((to, 0), Event::Dropped { source });
        }
    }

    fn is_carrying(&self) -> bool {
        self.carry.as_ref().is_some_and(|c| !c.dropped)
    }

    /// Where the pointer is, if a program with a mouse was there before.
    pub fn last_pointer(&self) -> Option<(i32, i32)> {
        self.active.map(|_| self.pointer)
    }

    /// The number of the monitor that the pointer is on.
    pub fn pointer_monitor(&self) -> usize {
        self.monitors.at(self.pointer.0, self.pointer.1)
    }

    /// Where the pointer is and what it looks like.
    pub fn pointer(&self) -> ((i32, i32), Look) {
        let look = match (&self.drag, &self.carry) {
            (Some(Drag::Move { .. }), _) => Look::Shape(Shape::Move),
            (Some(Drag::Resize { edges, .. }), _) => Look::Shape(Shape::for_edges(*edges)),
            (_, Some(c)) if !c.dropped => match c.action {
                0 => Look::Shape(Shape::Forbidden),
                bwwm::MOVE_HERE => Look::Shape(Shape::Move),
                _ => Look::Shape(Shape::Copy),
            },
            _ => match self.at_edges() {
                Some((_, edges)) => Look::Shape(Shape::for_edges(edges)),
                None => self.look.clone(),
            },
        };
        let look = self
            .shake
            .filter(|(until, _)| *until > Instant::now())
            .map_or(look.clone(), |(_, factor)| Look::Large { factor, look: Box::new(look) });
        (self.pointer, look)
    }

    /// Whether the user is holding a button on this window.
    fn holds(&self, key: Key) -> bool {
        self.grab.is_some_and(|g| self.root(g) == key)
    }

    fn update(&mut self, key: Key) -> Result<(), String> {
        let layer = &self.layers[&key.0];
        let Some(server) = &layer.server else { return Ok(()) };
        let record = match server.read(key.1 as usize) {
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
        if !inside(record.changed) {
            return Err("a change is outside the window".into());
        }
        let buffer = layer.buffers.get(&record.buffer).ok_or("window shows an unknown buffer")?.clone();
        if buffer.words() < (w * h) as usize {
            return Err("window is larger than its buffer".into());
        }
        let inlay = match record.inlay {
            Some(i) => {
                let memory = layer.buffers.get(&i.buffer).ok_or("window shows an unknown inlay")?;
                let Memory::Lent(m, _) = &**memory else { return Err("the inlay isn't graphics memory".into()) };
                let (iw, ih) = (m.layout().width, m.layout().height);
                let fits = |at: u32, size: usize, room: u32| size <= room.saturating_sub(at) as usize;
                if !fits(i.x, iw, w) || !fits(i.y, ih, h) {
                    return Err("the inlay is outside the window".into());
                }
                Some((memory.clone(), (iw as i32, ih as i32)))
            }
            None => None,
        };
        if old.is_some_and(|w| w.record.popup.map(|p| p.parent) != record.popup.map(|p| p.parent)) {
            return Err("window changed its parent".into());
        }
        // The screenshot tool and the clipboard history can only cover things.
        let covers = (layer.screenshot || layer.history) && record.shell.is_some_and(|s| s.level == Level::Overlay);
        if record.shell.is_some() && (!(layer.shell || layer.locker || covers) || record.popup.is_some()) {
            return Err("only the shell may place windows".into());
        }
        if old.is_some_and(|w| w.record.shell.is_some() != record.shell.is_some()) {
            return Err("window joined or left the shell".into());
        }
        let shell = record.shell;
        let ordinary = shell.is_none() && record.popup.is_none();
        let news = ordinary && old.is_none_or(|w| w.record.title != record.title || w.record.app != record.app);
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
        let owner = record.owner.and_then(|o| self.find((key.0, o))).filter(|w| w.is_ordinary()).map(|w| w.rect);
        let joined = old.is_some_and(|w| w.record.owner != record.owner || w.record.above != record.above);
        // Limited like the rest, so that sums stay harmless.
        let limit = |v: i32| v.clamp(-4 * MAX_SIZE as i32, 4 * MAX_SIZE as i32);
        let place = record.place.filter(|_| ordinary).map(|p| (limit(p.x), limit(p.y)));
        let said = record.place.map(|p| p.count);
        let place = place.filter(|_| old.is_none_or(|w| w.record.place.map(|p| p.count) != said));
        // Those that can't be used may hide.
        let passive = record.passive;
        let place = place.map(|(x, y)| if passive { (x, y) } else { self.reachable(Rect { x, y, w: gw, h: gh }) });
        self.changed |= news;
        self.dirty = true;
        if new {
            let rect = 'place: {
                match parent {
                    Some(_) => Rect { x: 0, y: 0, w: gw, h: gh },
                    None if shell.is_some() => Rect { x: 0, y: 0, w: gw, h: gh },
                    None => {
                        if let Some((x, y)) = place {
                            break 'place Rect { x, y, w: gw, h: gh };
                        }
                        let on = match owner {
                            Some(o) => self.monitor_of(o),
                            None => self.monitors.at(self.pointer.0, self.pointer.1),
                        };
                        let work = self.work(on);
                        if let Some(o) = owner {
                            // In the middle of the one it belongs to.
                            let at = |o: i32, size: i32, mine: i32, from: i32, room: i32| {
                                (o + (size - mine) / 2).min(from + room - mine).max(from)
                            };
                            let (x, y) = (at(o.x, o.w, gw, work.x, work.w), at(o.y, o.h, gh, work.y, work.h));
                            break 'place Rect { x, y, w: gw, h: gh };
                        }
                        let step = self.placed % 8 * CASCADE;
                        self.placed += 1;
                        let start = |room: i32, size: i32| ((room - size) / 2 + step).min(room - size).max(0);
                        Rect { x: work.x + start(work.w, gw), y: work.y + start(work.h, gh), w: gw, h: gh }
                    }
                }
            };
            self.last_id += 1;
            let space = self.spaces.shown(self.monitor_of(rect));
            self.windows.push(Window {
                space,
                calls: false,
                keys_refused: false,
                keys_told: false,
                key,
                id: self.last_id,
                order: earlier::MOST as u32 + self.last_id,
                minimized: false,
                rect,
                record,
                icon: None,
                buffer,
                inlay,
                presented: None,
                state: 0,
                tile: None,
                loose: None,
                floats: None,
                given: (0, 0),
                given_at: Instant::now(),
                needs: (0, 0),
                strays: 0,
                over: None,
                restore: None,
                place: None,
                anchor: None,
                asked: None,
                told: None,
                want: None,
                shows: false,
                turns: None,
                seen: 0.0,
                slid: Instant::now(),
            });
            let recalled = self.recall(key);
            let passive = self.find(key).is_some_and(|w| w.record.passive);
            if recalled {
                // It has its place among the others.
            } else if self.find(key).is_some_and(|w| w.is_listed() && self.is_elsewhere(w)) {
                self.call_from(key);
            } else if parent.is_none() && !passive && shell.is_none_or(|s| s.keyboard) {
                self.set_focus(Some(key));
            }
            if !recalled {
                self.raise(self.root(key));
            }
        } else {
            let unknown = self.find(key).is_some_and(|w| w.record.app.is_empty()) && !record.app.is_empty();
            let before = self.find(key).map(|w| self.is_curtain(w));
            let dragged = self.find(key).is_some_and(|w| self.is_dragged(w));
            let resizing = matches!(self.drag, Some(Drag::Resize { .. }));
            let window = self.find_mut(key).unwrap();
            let before_this = window.rect;
            (window.rect.w, window.rect.h) = (gw, gh);
            window.record = record;
            window.buffer = buffer;
            window.inlay = inlay;
            window.asked = None;
            if !resizing {
                window.weigh((before_this.w, before_this.h));
            }
            let mut to = window.place.take().unwrap_or((window.rect.x, window.rect.y));
            if window.tile.is_some() && place.is_some() {
                // It has to hear that it isn't there.
                window.told = None;
            }
            match (place.filter(|_| !dragged && window.tile.is_none()), &mut window.restore) {
                (Some(p), _) if window.state == 0 => (to, window.anchor) = (p, None),
                (Some(p), Some(r)) => (r.x, r.y) = p,
                _ => {}
            }
            if let Some((edges, r)) = window.anchor {
                if edges & LEFT != 0 {
                    to.0 = r.x + r.w - gw;
                }
                if edges & TOP != 0 {
                    to.1 = r.y + r.h - gh;
                }
            }
            if let Some(t) = window.tile.filter(|_| window.state == 0) {
                to = (t.x, t.y);
                if resizing {
                    // It is a little behind, which shows least where the user drags.
                    let is_at = |at: i32, size: i32, tile: i32, room: i32| at + size == tile + room;
                    if is_at(before_this.x, before_this.w, t.x, t.w) {
                        to.0 += t.w - gw;
                    }
                    if is_at(before_this.y, before_this.h, t.y, t.h) {
                        to.1 += t.h - gh;
                    }
                } else if (before_this.w, before_this.h) == (t.w, t.h) && (gw, gh) != (t.w, t.h) {
                    // It wanted another size. Once is enough, or this never ends.
                    window.want.get_or_insert((t.w, t.h));
                }
            }
            if parent.is_none() {
                self.move_to(key, to.0, to.1);
            }
            self.ask(key);
            if self.find(key).map(|w| self.is_curtain(w)) != before {
                self.restack();
            }
            if unknown {
                self.recall(key);
            }
        }
        if joined {
            self.restack();
        }
        if let Some(s) = shell {
            // Saturating later sums would be a nuisance, so limit it here.
            let limit = 4 * MAX_SIZE as i32;
            self.move_to(key, s.x.clamp(-limit, limit), s.y.clamp(-limit, limit));
            self.restack();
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
            let tiled = if w.tile.is_some() { TILED } else { 0 };
            let state = w.state | tiled | if resizing { RESIZING } else { 0 };
            let (width, height) = (width as u32, height as u32);
            self.send(key, Event::Configure { window: key.1, width, height, state });
        }
    }

    fn about_monitors(&self) -> Vec<Event> {
        let (all, (w, h)) = (self.monitors.all(), self.monitors.around());
        let one = |(i, m): (usize, &bwwm::monitors::Monitor)| Event::Monitor {
            number: i as u32,
            count: all.len() as u32,
            id: m.id,
            area: m.area,
        };
        let size = Event::Screen { width: w as u32, height: h as u32 };
        all.iter().enumerate().map(one).chain([size]).collect()
    }

    /// The number of the monitor that this is on.
    fn monitor_of(&self, r: Rect) -> usize {
        self.monitors.of((r.x, r.y, r.w, r.h))
    }

    /// All of a monitor.
    fn monitor(&self, number: usize) -> Rect {
        let (x, y, w, h) = self.monitors.all()[number].place();
        Rect { x, y, w, h }
    }

    /// Where ordinary windows go: a monitor without the panels. A panel keeps
    /// the edge free that its long side is on.
    fn work(&self, monitor: usize) -> Rect {
        let Rect { x: sx, y: sy, w: sw, h: sh } = self.monitor(monitor);
        let some_left = self.layers.values().any(|l| l.gone.is_some());
        let is_panel = |w: &&Window| {
            // Either the old ones or the new ones, or they would be on each other.
            self.is_left(w) == some_left
                && w.record.shell.is_some_and(|s| s.level == Level::Panel && s.hides == 0)
                && self.monitor_of(w.rect) == monitor
        };
        let mut panels: Vec<Rect> = self.windows.iter().filter(is_panel).map(|w| w.rect).collect();
        // One this thick isn't a panel.
        panels.retain(|r| if r.w >= r.h { r.h < sh / 2 } else { r.w < sw / 2 });
        let (mut left, mut top, mut right, mut bottom) = (sx, sy, sx + sw, sy + sh);
        // One can be on another one, so begin with those at the edge itself.
        loop {
            let count = panels.len();
            panels.retain(|r| {
                let (x2, y2) = (r.x + r.w, r.y + r.h);
                match r.w >= r.h {
                    true if r.y <= top && y2 >= top => top = y2,
                    true if y2 >= bottom && r.y <= bottom => bottom = r.y,
                    false if r.x <= left && x2 >= left => left = x2,
                    false if x2 >= right && r.x <= right => right = r.x,
                    _ => return true,
                }
                false
            });
            if panels.len() == count {
                break;
            }
        }
        // Panels at both ends could leave nothing.
        Rect { x: left, y: top, w: (right - left).max(MIN_SIZE), h: (bottom - top).max(MIN_SIZE) }
    }

    /// Where to put a window so that the user can get at it. Apps remember places,
    /// maybe from a larger screen.
    fn reachable(&self, r: Rect) -> (i32, i32) {
        let work = self.work(self.monitor_of(r));
        let seen = |at: i32, size: i32, from: i32, room: i32| {
            (at + size).min(from + room) - at.max(from) >= size.min(room).min(MIN_SIZE)
        };
        if seen(r.x, r.w, work.x, work.w) && seen(r.y, r.h, work.y, work.h) {
            return (r.x, r.y);
        }
        let fit = |at: i32, size: i32, from: i32, room: i32| at.min(from + room - size).max(from);
        (fit(r.x, r.w, work.x, work.w), fit(r.y, r.h, work.y, work.h))
    }

    /// Fit maximized windows again after a panel came, went or changed.
    fn check_work(&mut self) {
        let new: Vec<Rect> = (0..self.monitors.all().len()).map(|i| self.work(i)).collect();
        let old = std::mem::replace(&mut self.work, new.clone());
        if old.is_empty() || old == new {
            return;
        }
        for id in self.layers.keys().copied().collect::<Vec<_>>() {
            for (i, work) in new.iter().enumerate() {
                self.send((id, 0), workspace(i, *work));
            }
        }
        for i in 0..self.windows.len() {
            let work = new[self.monitor_of(self.windows[i].rect)];
            let w = &mut self.windows[i];
            if w.state == MAXIMIZED && ((w.rect.x, w.rect.y) != (work.x, work.y) || !old.contains(&work)) {
                w.want = Some((work.w, work.h));
                w.place = Some((work.x, work.y));
                w.asked = None;
                let key = w.key;
                self.ask(key);
            }
        }
    }

    fn minimize(&mut self, key: Key) {
        let Some(w) = self.find_mut(key).filter(|w| w.is_ordinary() && !w.minimized) else { return };
        w.minimized = true;
        self.changed = true;
        self.dirty = true;
        self.send(key, Event::Minimized { window: key.1, minimized: true });
        // To the back, so that Alt+Tab offers it last.
        let mine = |d: &Desktop, w: &Window| d.leads(w.key).contains(&key);
        let flags: Vec<bool> = self.windows.iter().map(|w| mine(self, w)).collect();
        let mut flags = flags.into_iter();
        let (mut list, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.windows).into_iter().partition(|_| flags.next().unwrap());
        list.extend(rest);
        self.windows = list;
        self.restack();
        if self.grab.is_some_and(|g| self.leads(g).contains(&key)) {
            self.grab = None;
        }
        if matches!(self.drag, Some(Drag::Move { window, .. } | Drag::Resize { window, .. }) if window == key) {
            self.end_drag();
        }
        if self.focus.is_some_and(|f| self.leads(f).contains(&key)) {
            self.set_focus(self.top());
        }
    }

    /// Show a window in front and give it the keyboard.
    fn activate(&mut self, key: Key) {
        if self.find(key).is_none_or(|w| !w.is_ordinary()) {
            return;
        }
        for k in self.leads(key) {
            if self.find_mut(k).is_some_and(|w| std::mem::take(&mut w.minimized)) {
                self.changed = true;
                self.send(k, Event::Minimized { window: k.1, minimized: false });
            }
        }
        let space = self.space_of(key);
        self.used.insert(space, key);
        self.show_this(space);
        // In this order, as one that covers the screen stays in front until then.
        self.set_focus(Some(key));
        self.raise(key);
    }

    /// The window to go on with: the last one in use, or else the one in front.
    fn top(&self) -> Option<Key> {
        if self.locked {
            let asks = |w: &&Window| self.is_present(w.key.0) && w.record.shell.is_some_and(|s| s.keyboard);
            return self.windows.iter().rfind(asks).map(|w| w.key);
        }
        let there = |w: &&Window| w.is_listed() && !self.is_hidden(w);
        let last = self.last_used.and_then(|k| self.find(k)).filter(there);
        last.or_else(|| self.windows.iter().rfind(there)).map(|w| w.key)
    }

    /// The app a window belongs to. For BlackWind's own programs, which are
    /// layers of their own, that is their name in the session.
    pub fn app<'a>(&'a self, w: &'a Window) -> &'a str {
        match self.layers.get(&w.key.0) {
            Some(l) if w.record.app.is_empty() => &l.name,
            _ => &w.record.app,
        }
    }

    /// What the shell can do to a window.
    pub fn control(&mut self, id: u32, action: &str) -> Result<(), String> {
        let w = self.windows.iter().find(|w| w.id == id && w.is_ordinary()).ok_or("no such window")?;
        let (key, state) = (w.key, w.state);
        match action {
            "activate" => {
                // Clicked in the Alt+Tab menu, for example.
                self.end_cycle(false);
                self.activate(key);
            }
            "minimize" => self.minimize(key),
            "maximize" => self.set_state(key, if state == 0 { MAXIMIZED } else { 0 }),
            "float" => self.toggle_floating(key),
            "close" => self.send(key, Event::Close { window: key.1 }),
            _ => return Err(format!("unknown action {action}")),
        }
        Ok(())
    }

    /// A smaller picture of a window, at most this large.
    pub fn thumbnail(&self, id: u32, width: u32, height: u32) -> Result<(u32, u32, Vec<u32>), String> {
        let w = self.windows.iter().find(|w| w.id == id && w.is_ordinary()).ok_or("no such window")?;
        let g = w.record.geometry;
        let scale = (width as f64 / g.w as f64).min(height as f64 / g.h as f64).min(1.0);
        let side = |v: u32| ((v as f64 * scale) as u32).max(1);
        let (tw, th) = (side(g.w), side(g.h));
        // A few samples for each pixel are enough.
        const SAMPLES: u32 = 4;
        let mut sums = vec![[0u32; 4]; (tw * th) as usize];
        let mut line = vec![0; g.w as usize];
        let mut inlay = vec![];
        if let Some((memory, (iw, ih))) = &w.inlay {
            inlay.resize((iw * ih) as usize, 0);
            let lines = inlay.chunks_exact_mut(*iw as usize).enumerate();
            lines.for_each(|(y, l)| memory.line(*iw as usize, 0, y, l));
        }
        for sy in 0..th * SAMPLES {
            let y = g.y + (sy as u64 * g.h as u64 / (th * SAMPLES) as u64) as u32;
            w.buffer.line(w.record.width as usize, g.x as usize, y as usize, &mut line);
            if let (Some(i), Some((_, (iw, ih)))) = (w.record.inlay, &w.inlay) {
                let (iw, ih) = (*iw as u32, *ih as u32);
                let (left, right) = (i.x.max(g.x), (i.x + iw).min(g.x + g.w));
                if left < right && (i.y..i.y + ih).contains(&y) {
                    let start = ((y - i.y) * iw + left - i.x) as usize;
                    let from = &inlay[start..][..(right - left) as usize];
                    for (to, p) in line[(left - g.x) as usize..].iter_mut().zip(from) {
                        *to = if i.alpha { over_any(*p, *to) } else { p | 0xff000000 };
                    }
                }
            }
            for sx in 0..tw * SAMPLES {
                let p = line[(sx as u64 * g.w as u64 / (tw * SAMPLES) as u64) as usize];
                let p = if w.record.alpha { p } else { p | 0xff000000 };
                let sum = &mut sums[(sy / SAMPLES * tw + sx / SAMPLES) as usize];
                (0..4).for_each(|i| sum[i] += p >> (i * 8) & 255);
            }
        }
        let count = SAMPLES * SAMPLES;
        let pixel = |s: &[u32; 4]| (0..4).fold(0, |p, i| p | ((s[i] + count / 2) / count) << (i * 8));
        Ok((tw, th, sums.iter().map(pixel).collect()))
    }

    fn set_state(&mut self, key: Key, state: u32) {
        let Some(on) = self.find(key).map(|w| self.monitor_of(w.rect)) else { return };
        let (work, all) = (self.work(on), self.monitor(on));
        let state = state & (MAXIMIZED | FULLSCREEN);
        self.changed = true;
        let Some(w) = self.find_mut(key).filter(|w| w.is_ordinary()) else { return };
        let was = std::mem::replace(&mut w.state, state);
        w.anchor = None;
        if state != 0 {
            if was == 0 {
                w.restore = Some(w.rect);
            }
            let full = state & FULLSCREEN != 0;
            let to = if full { all } else { work };
            (w.want, w.place) = (Some((to.w, to.h)), Some((to.x, to.y)));
        } else if let Some(t) = w.tile {
            w.restore = None;
            (w.want, w.place, w.given) = (Some((t.w, t.h)), Some((t.x, t.y)), (t.w, t.h));
        } else {
            let r = w.restore.take().unwrap_or(w.rect);
            // It was this large from the start, so let the app choose.
            let full = (r.w, r.h) == (all.w, all.h) || r == work;
            w.want = Some(if full { (0, 0) } else { (r.w, r.h) });
            w.place = Some((r.x, r.y));
        }
        // Answer even if a request is outstanding; the states changed.
        w.asked = None;
        w.told = None;
        self.ask(key);
        self.restack();
    }

    fn start_move(&mut self, key: Key) {
        // Apps ask a little after the press. Catch up with what they missed.
        let (x, y) = self.pressed_at;
        let Some(w) = self.find_mut(key).filter(|w| w.state == 0 && w.is_ordinary()) else { return };
        w.anchor = None;
        self.drag = Some(Drag::Move { window: key, dx: x - w.rect.x, dy: y - w.rect.y });
        self.grab = None;
        self.continue_drag();
    }

    fn start_resize(&mut self, key: Key, mut edges: u32) {
        let from = self.pressed_at;
        let tile = self.find(key).filter(|w| w.state == 0).and_then(|w| w.tile);
        if let Some(rect) = tile {
            let Some(tree) = self.trees.get(&self.space_of(key)) else { return };
            // Where nothing is next to it, the other side is meant.
            for (a, b) in [(LEFT, RIGHT), (RIGHT, LEFT), (TOP, BOTTOM), (BOTTOM, TOP)] {
                if edges & a != 0 && !tree.has_beside(key, a) {
                    edges = edges & !a | if tree.has_beside(key, b) { b } else { 0 };
                }
            }
            self.drag = Some(Drag::Resize { window: key, edges, from, rect, size: (rect.w, rect.h) });
            self.grab = None;
            return self.continue_drag();
        }
        let Some(w) = self.find_mut(key).filter(|w| w.state == 0 && w.is_ordinary()) else { return };
        let rect = w.rect;
        w.anchor = Some((edges, rect));
        self.drag = Some(Drag::Resize { window: key, edges, from, rect, size: (rect.w, rect.h) });
        self.grab = None;
        self.continue_drag();
    }

    fn end_drag(&mut self) {
        if let Some(Drag::Move { window, .. }) = self.drag {
            self.settle_drop(window);
        }
        let drag = self.drag.take();
        let Some(Drag::Move { window, .. } | Drag::Resize { window, .. }) = drag else { return };
        self.tell_places();
        // It may be on another monitor now, in front of what covered that.
        if matches!(drag, Some(Drag::Move { .. })) && self.find(window).is_some_and(|w| !w.minimized) {
            self.raise(window);
        }
        // This says the size once more too.
        self.arrange();
        if self.find(window).is_some_and(|w| w.tile.is_some()) {
            if matches!(drag, Some(Drag::Resize { .. })) {
                self.ask_tiles(window);
            }
        } else if let Some(Drag::Resize { size, .. }) = drag {
            // Say once more, without the resizing state.
            if let Some(w) = self.find_mut(window) {
                w.want = Some(size);
                w.asked = None;
            }
            self.ask(window);
        }
        // Last, so that it is about the final size.
        self.send(window, Event::Settled { window: window.1 });
    }

    fn remove(&mut self, gone: impl Fn(&Window) -> bool) {
        let gone: Vec<Key> = self.windows.iter().filter(|w| gone(w)).map(|w| w.key).collect();
        if gone.is_empty() {
            return;
        }
        // Popups go with their parent.
        let keep: Vec<bool> =
            self.windows.iter().map(|w| !self.ancestors(w.key).iter().any(|k| gone.contains(k))).collect();
        self.changed |= self.windows.iter().any(|w| gone.contains(&w.key) && w.is_ordinary());
        let mut keep = keep.into_iter();
        self.windows.retain(|_| keep.next().unwrap());
        self.dirty = true;
        let exists = |k: &Key| self.windows.iter().any(|w| w.key == *k);
        self.grab = self.grab.filter(exists);
        self.hover = self.hover.filter(exists);
        for (id, l) in &mut self.layers {
            // Another window may get the same number.
            l.holder.take_if(|h| !exists(&(*id, h.window)));
            l.awake.retain(|w| exists(&(*id, *w)));
            l.takes_keys.retain(|w| exists(&(*id, *w)));
        }
        if let Some(c) = &mut self.carry {
            c.over = c.over.filter(exists);
        }
        if let Some(Drag::Move { window, .. } | Drag::Resize { window, .. }) = &self.drag {
            if !exists(window) {
                self.drag = None;
            }
        }
        if !self.focus.as_ref().is_some_and(exists) {
            if let Some(k) = self.focus.take() {
                self.left = Some((k.0, Instant::now()));
            }
            self.set_focus(self.top());
        }
    }

    fn drop_layer(&mut self, id: u32, why: &str) {
        let Some(layer) = self.layers.get_mut(&id).filter(|l| l.gone.is_none()) else { return };
        eprintln!("compositor: dropped layer {}: {why}", layer.name);
        (layer.server, layer.gone) = (None, Some(Instant::now()));
        // If the shell starts again, panels shouldn't flicker, and nothing should change its size because of them.
        let stays = |w: &Window| w.record.shell.is_some_and(|s| s.level != Level::Overlay && s.hides == 0);
        let is_shell = layer.shell;
        self.remove(|w| w.key.0 == id && !(is_shell && stays(w)));
        self.forget_left();
        for kind in Kind::ALL {
            if self.offers[kind as usize].as_ref().is_some_and(|o| o.layer == id) {
                self.withdraw(kind);
            }
        }
    }

    /// Whether it only shows until a new shell has its own windows there.
    fn is_left(&self, w: &Window) -> bool {
        self.layers.get(&w.key.0).is_some_and(|l| l.gone.is_some())
    }

    /// When to stop waiting for that.
    pub fn left_until(&self) -> Option<Instant> {
        self.layers.values().filter_map(|l| Some(l.gone? + LEFT_TIME)).min()
    }

    /// The new shell is complete once it has as many of these windows as the one before it.
    fn forget_left(&mut self) {
        let of_shell = |w: &&Window| w.record.shell.is_some_and(|s| s.level != Level::Overlay && s.hides == 0);
        for (id, gone) in self.layers.iter().filter_map(|(id, l)| Some((*id, l.gone?))).collect::<Vec<_>>() {
            let old = self.windows.iter().filter(|w| w.key.0 == id).count();
            let new = self.windows.iter().filter(of_shell).filter(|w| !self.is_left(w)).count();
            if new >= old || gone.elapsed() >= LEFT_TIME {
                self.remove(|w| w.key.0 == id);
                self.layers.remove(&id);
            }
        }
    }

    /// Queue an event for a window's layer, dropping the layer if it has
    /// stopped reading.
    fn send(&mut self, key: Key, event: Event) {
        if let Some(server) = self.layers.get_mut(&key.0).and_then(|l| l.server.as_mut()) {
            if !server.push(event) {
                self.drop_layer(key.0, "stopped reading events");
            }
        }
    }

    fn set_focus(&mut self, to: Option<Key>) {
        let there = |k: Key| self.is_present(k.0);
        let to = match to {
            // Nothing that isn't there now gets the keyboard, or takes it away.
            Some(k) if !there(k) && self.focus.is_some_and(there) => return,
            to => to.filter(|k| there(*k)),
        };
        if self.focus == to {
            return;
        }
        let from = std::mem::replace(&mut self.focus, to);
        self.selects = None;
        self.changed = true;
        self.restack();
        if let Some(k) = to.filter(|k| from.is_none_or(|f| f.0 != k.0)) {
            // First, so that the app can paste as soon as it has the keyboard.
            if !self.locked {
                self.tell_offer(Kind::Copied, k.0);
                self.tell_offer(Kind::Selected, k.0);
            }
        }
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

    /// Bring a window and everything that belongs to it to the front, right above
    /// the one it belongs to itself.
    fn raise(&mut self, root: Key) {
        let first = *self.leads(root).last().unwrap();
        let level = |w: &Window| {
            let all = self.leads(w.key);
            all.contains(&first) as u8 + all.contains(&root) as u8
        };
        let levels: Vec<u8> = self.windows.iter().map(level).collect();
        let mut list: Vec<_> = levels.into_iter().zip(std::mem::take(&mut self.windows)).collect();
        list.sort_by_key(|(l, _)| *l);
        self.windows = list.into_iter().map(|(_, w)| w).collect();
        self.restack();
    }

    /// Put a window somewhere else among those of its layer.
    fn order(&mut self, key: Key, order: Order) {
        if self.find(key).is_none_or(|w| !w.is_ordinary()) {
            return;
        }
        let at = match order {
            Order::Front if self.focus.is_none_or(|f| f.0 == key.0) => return self.raise(key),
            // Not in front of what the user is doing.
            Order::Front => return,
            Order::Back => None,
            Order::Behind(w) => {
                let above = (key.0, w);
                if above == key || self.find(above).is_none_or(|w| !w.is_ordinary()) || self.is_behind(key, above) {
                    return;
                }
                Some(above)
            }
        };
        let i = self.windows.iter().position(|w| w.key == key).unwrap();
        let window = self.windows.remove(i);
        let to = at.and_then(|k| self.windows.iter().position(|w| w.key == k)).unwrap_or(0);
        self.windows.insert(to, window);
        self.restack();
    }

    /// Whether only popups are between two windows.
    fn is_behind(&self, back: Key, front: Key) -> bool {
        let mut above = self.windows.iter().skip_while(|w| w.key != back).skip(1);
        above.find(|w| w.is_ordinary()).is_some_and(|w| w.key == front)
    }

    /// Remember what the user is doing on the monitor where that is.
    fn note_used(&mut self) {
        let window =
            self.focus.and_then(|f| self.leads(f).into_iter().find(|k| self.find(*k).is_some_and(Window::is_listed)));
        let Some(w) = window.and_then(|k| self.find(k)) else { return };
        let key = w.key;
        self.used.insert(self.space_of(key), key);
        self.last_used = Some(key);
    }

    /// The window that the user is busy with on a monitor, or was before going to
    /// another one. None if it's a part of the shell, such as the launcher.
    fn used_on(&self, monitor: usize) -> Option<Key> {
        let on = |w: &&Window| self.monitor_of(w.rect) == monitor;
        let focus = self.focus.and_then(|f| self.find(self.root(f)));
        if focus.filter(on).is_some_and(|w| w.record.shell.is_some()) {
            return None;
        }
        let shown = |w: &&Window| w.is_listed() && !self.is_hidden(w) && on(w);
        let last = self.used.get(&self.spaces.shown(monitor)).and_then(|k| self.find(*k)).filter(shown);
        // Otherwise the one in front.
        last.or_else(|| self.windows.iter().rfind(shown)).map(|w| w.key)
    }

    /// Whether it hides a whole monitor, and not because that was asked of us.
    fn is_curtain(&self, w: &Window) -> bool {
        let r = w.rect;
        let hides = |m: Rect| r.x <= m.x && r.y <= m.y && r.x + r.w >= m.x + m.w && r.y + r.h >= m.y + m.h;
        w.state == 0 && (0..self.monitors.all().len()).any(|i| hides(self.monitor(i)))
    }

    /// Keep the parts of the shell where they belong, and windows above the ones
    /// they belong to. Otherwise the order stays.
    fn restack(&mut self) {
        self.note_used();
        let used: Vec<Option<Key>> = (0..self.monitors.all().len()).map(|i| self.used_on(i)).collect();
        let same_app =
            |a: &Window, b: &Window| a.key.0 == b.key.0 && a.record.app == b.record.app && !a.record.app.is_empty();
        let covers = |w: &&Window| w.state & FULLSCREEN != 0 && !self.is_hidden(w);
        let full_screens: Vec<&Window> = self.windows.iter().filter(covers).collect();
        let height = |key: Key| {
            let Some(w) = self.find(key) else { return 0 };
            match w.record.shell.map(|s| s.level) {
                Some(Level::Desktop) => 0,
                None => {
                    // A window of an app that also covers the screen is part of that.
                    // Each monitor is on its own, whichever one has the focus.
                    let full = |k: &Key| {
                        let Some(w) = self.find(*k) else { return false };
                        let on = self.monitor_of(w.rect);
                        let Some(user) = used[on].and_then(|u| self.find(u)) else { return false };
                        let chosen = self.leads(user.key).contains(k);
                        if w.state & FULLSCREEN != 0 {
                            chosen || same_app(user, w)
                        } else {
                            chosen && full_screens.iter().any(|f| self.monitor_of(f.rect) == on && same_app(w, f))
                        }
                    };
                    let above = |k: &Key| self.find(*k).is_some_and(|w| w.record.above);
                    // One that is above all others and hides a whole monitor means that.
                    let curtain = |k: &Key| above(k) && self.find(*k).is_some_and(|w| self.is_curtain(w));
                    if self.leads(key).iter().any(|k| full(k) || curtain(k)) {
                        4
                    } else if self.leads(key).iter().any(above) {
                        2
                    } else {
                        1
                    }
                }
                Some(Level::Panel) => 3,
                Some(Level::Overlay) => 5,
            }
        };
        // One that covers the screen but never takes a key is a backdrop, however
        // late it came. What belongs in front of it does so at every height.
        let is_backdrop = |k: Key| self.find(k).is_some_and(|w| w.record.passive && w.state & FULLSCREEN != 0);
        // Tiles are behind the windows that float above them.
        let is_loose = |k: Key| self.find(k).is_none_or(|w| w.tile.is_none());
        let place = |k: Key| 4 * height(k) + 2 * !is_backdrop(k) as i32 + (height(k) != 1 || is_loose(k)) as i32;
        let heights: Vec<i32> = self.windows.iter().map(|w| place(self.root(w.key))).collect();
        let mut list: Vec<_> = heights.into_iter().zip(std::mem::take(&mut self.windows)).collect();
        list.sort_by_key(|(h, _)| *h);
        self.windows = list.into_iter().map(|(_, w)| w).collect();
        self.dirty = true;
        if self.windows.iter().all(|w| w.record.owner.is_none()) {
            return;
        }
        // Take the first one whose owner is already there, until none is left.
        let mut follows: Vec<(Key, Option<Key>)> =
            self.windows.iter().map(|w| (w.key, self.leads(w.key).get(1).copied())).collect();
        let mut order = Vec::with_capacity(follows.len());
        while !follows.is_empty() {
            let i = follows.iter().position(|(_, on)| on.is_none_or(|on| order.contains(&on))).unwrap_or(0);
            order.push(follows.remove(i).0);
        }
        self.windows.sort_by_key(|w| order.iter().position(|k| *k == w.key));
    }

    fn is_minimized(&self, w: &Window) -> bool {
        self.leads(w.key).into_iter().any(|k| self.find(k).is_some_and(|w| w.minimized))
    }

    /// Whether it is on a workspace that isn't shown.
    fn is_elsewhere(&self, w: &Window) -> bool {
        let first = *self.leads(w.key).last().unwrap();
        self.find(first).is_some_and(|w| w.is_ordinary() && !self.spaces.is_shown(w.space))
    }

    fn is_hidden(&self, w: &Window) -> bool {
        self.is_minimized(w) || self.is_elsewhere(w)
    }

    /// Whether the user can't see it, wherever it is.
    fn is_away(&self, w: &Window) -> bool {
        !self.is_present(w.key.0) || w.hides() != 0 && w.seen == 0.0 || self.is_hidden(w)
    }

    // Workspaces.

    /// The workspace that a window is on, with those that it belongs to.
    fn space_of(&self, key: Key) -> u32 {
        self.leads(key).last().and_then(|k| self.find(*k)).map_or(0, |w| w.space)
    }

    /// Those that a window is on, or will be.
    fn used_spaces(&self) -> BTreeSet<u32> {
        let waiting = self.earlier.iter().flat_map(Earlier::spaces);
        self.windows.iter().filter(|w| w.is_ordinary()).map(|w| w.space).chain(waiting).collect()
    }

    pub fn is_here(&self, w: &Window) -> bool {
        !self.is_elsewhere(w)
    }

    pub fn monitor_with(&self, w: &Window) -> usize {
        self.monitor_of(w.rect)
    }

    /// For each monitor which one it shows, and all of them.
    pub fn workspaces(&mut self) -> Vec<(usize, Vec<Workspace>)> {
        self.settle_spaces();
        let one = |id: u32| {
            let on = || self.windows.iter().filter(|w| w.is_ordinary() && w.space == id);
            let calls = self.windows.iter().any(|w| w.calls && self.space_of(w.key) == id);
            Workspace { used: on().next().is_some(), calls, tiled: self.is_tiled(id) }
        };
        let place = |m: usize| self.spaces.find(self.spaces.shown(m)).map_or(0, |(_, place)| place);
        (0..self.monitors.all().len()).map(|m| (place(m), self.spaces.row(m).map(one).collect())).collect()
    }

    /// Mark a window that the user can't see, so that they can go there.
    fn call_from(&mut self, key: Key) {
        if self.find_mut(key).is_some_and(|w| !std::mem::replace(&mut w.calls, true)) {
            self.changed = true;
        }
    }

    /// Put a window on a workspace of its monitor, with all that belongs to it there.
    fn put_on(&mut self, key: Key, space: u32) {
        let first = *self.leads(key).last().unwrap();
        let Some(on) = self.find(first).map(|w| self.monitor_of(w.rect)) else { return };
        let mine = |w: &Window| self.leads(w.key).contains(&first) && self.monitor_of(w.rect) == on;
        let flags: Vec<bool> = self.windows.iter().map(mine).collect();
        self.windows.iter_mut().zip(flags).filter(|(_, mine)| *mine).for_each(|(w, _)| w.space = space);
        self.changed = true;
    }

    /// Go to a workspace of a monitor, if there is one at this place.
    pub fn show_space(&mut self, monitor: usize, place: usize) {
        self.settle_spaces();
        let space = self.spaces.row(monitor).nth(place);
        space.into_iter().for_each(|s| self.show_this(s));
    }

    fn show_this(&mut self, space: u32) {
        let Some((monitor, place)) = self.spaces.find(space) else { return };
        if !self.spaces.show(monitor, place) {
            return;
        }
        // What the user is holding comes along.
        let held = match self.drag {
            Some(Drag::Move { window, .. }) => Some(window),
            _ => None,
        };
        let held = held.filter(|k| self.find(*k).is_some_and(|w| self.monitor_of(w.rect) == monitor));
        if let Some(k) = held {
            self.put_on(k, self.spaces.shown(monitor));
        }
        self.end_cycle(false);
        let gone: Vec<bool> = self.windows.iter().map(|w| self.is_elsewhere(w)).collect();
        let menus: Vec<Key> =
            self.windows.iter().zip(&gone).filter(|(w, gone)| **gone && w.is_popup()).map(|(w, _)| w.key).collect();
        let calls = |w: &&Window| w.calls && !self.is_hidden(w) && self.monitor_of(w.rect) == monitor;
        let caller = self.windows.iter().rfind(calls).map(|w| w.key);
        self.windows.iter_mut().zip(&gone).for_each(|(w, gone)| w.calls &= *gone);
        menus.into_iter().rev().for_each(|k| self.send(k, Event::Close { window: k.1 }));
        let is_gone = |d: &Desktop, k: Key| d.find(k).is_none_or(|w| d.is_elsewhere(w));
        self.grab = self.grab.filter(|k| !is_gone(self, *k));
        if matches!(self.drag, Some(Drag::Resize { window, .. }) if is_gone(self, window)) {
            self.end_drag();
        }
        if let Some(k) = caller.filter(|_| held.is_none()) {
            self.raise(k);
        }
        self.set_focus(held.or(caller).or_else(|| self.used_on(monitor)));
        self.restack();
        self.changed = true;
    }

    /// Take a window to another workspace of its monitor, and go there too.
    pub fn take_to_space(&mut self, id: u32, place: usize) -> Result<(), String> {
        let w = self.windows.iter().find(|w| w.id == id && w.is_ordinary()).ok_or("no such window")?;
        let (key, monitor) = (w.key, self.monitor_of(w.rect));
        self.settle_spaces();
        let Some(space) = self.spaces.row(monitor).nth(place) else { return Ok(()) };
        self.put_on(key, space);
        self.activate(key);
        Ok(())
    }

    /// Windows that are on another monitor now are on the workspace that it shows. Then
    /// have as many empty ones as there should be.
    fn settle_spaces(&mut self) {
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            if !w.is_ordinary() {
                continue;
            }
            let first = self.leads(w.key).last().and_then(|k| self.find(*k)).filter(|o| o.key != w.key);
            let first = first.filter(|o| self.monitor_of(o.rect) == self.monitor_of(w.rect)).map(|o| o.space);
            if let Some(space) = first {
                self.changed |= w.space != space;
                self.windows[i].space = space;
                continue;
            }
            if self.is_elsewhere(w) {
                continue;
            }
            if w.tile.is_some() && self.spaces.find(w.space).is_some() {
                continue;
            }
            // It may be about to go somewhere, or to have another size.
            let (x, y) = w.place.unwrap_or((w.rect.x, w.rect.y));
            let size = w.want.or(w.asked.map(|a| a.1)).filter(|s| *s != (0, 0));
            let (width, height) = size.unwrap_or((w.rect.w, w.rect.h));
            let mut on = self.monitor_of(Rect { x, y, w: width, h: height });
            // With tiles there, what counts is where the user is taking it.
            let here = self.monitors.at(self.pointer.0, self.pointer.1);
            let tiled = |m: usize| self.is_tiled(self.spaces.shown(m));
            if self.is_dragged(w) && self.can_tile(w) && (tiled(on) || tiled(here)) {
                on = here;
            }
            if self.spaces.find(w.space).is_none_or(|(m, _)| m != on) {
                self.windows[i].space = self.spaces.shown(on);
                self.changed = true;
            }
        }
        let used = self.used_spaces();
        self.spaces.settle_tiled(&used, self.habits.tiling);
        self.changed |= self.spaces.tidy(&used);
        self.used.retain(|s, _| self.spaces.find(*s).is_some());
    }

    // Tiles.

    fn is_tiled(&self, space: u32) -> bool {
        self.spaces.is_tiled(space, self.habits.tiling)
    }

    pub fn has_tile(&self, key: Key) -> bool {
        self.find(key).is_some_and(|w| w.tile.is_some())
    }

    pub fn is_tile(&self, w: &Window) -> bool {
        w.tile.is_some()
    }

    /// Whether this window gets a tile on a workspace that has them. Dialogs and those
    /// that have only one size float.
    fn can_tile(&self, w: &Window) -> bool {
        let floats = w.floats.unwrap_or(w.record.above || w.is_fixed());
        // One that starts full screen gets its tile when it isn't any more.
        let covers = w.state & FULLSCREEN != 0 || self.is_curtain(w);
        w.is_listed()
            && !w.minimized
            && !floats
            && self.leads(w.key).len() == 1
            && (w.tile.is_some() || self.is_dragged(w) || !covers)
    }

    fn tiles_area(&self, monitor: usize) -> Rect {
        let r = self.work(monitor);
        let gap = tiles::GAP;
        Rect { x: r.x + gap, y: r.y + gap, w: (r.w - 2 * gap).max(1), h: (r.h - 2 * gap).max(1) }
    }

    /// Give each window its tile, and those that aren't tiles any more their old size.
    /// Whatever happens to windows, this makes up for it.
    pub fn arrange(&mut self) {
        self.arrange_tiles();
        self.forget_earlier();
    }

    fn arrange_tiles(&mut self) {
        self.settle_spaces();
        self.learn_needs();
        let mut all: BTreeMap<u32, Vec<Key>> = BTreeMap::new();
        for w in self.windows.iter().filter(|w| w.is_listed() && self.is_tiled(w.space)) {
            let keys = all.entry(w.space).or_default();
            if self.can_tile(w) {
                keys.push(w.key);
            }
        }
        if all.is_empty() && self.trees.is_empty() && self.windows.iter().all(|w| w.loose.is_none()) {
            return;
        }
        // One that the user is dragging, clear of where it was.
        let dragged = match self.drag {
            Some(Drag::Move { window, .. }) => Some(window).filter(|k| !self.has_tile(*k)),
            _ => None,
        };
        let mut aside = self.aside.take().filter(|_| dragged.is_some());
        let mut trees = std::mem::take(&mut self.trees);
        trees.retain(|s, _| all.contains_key(s));
        let (mut placed, mut next_aside) = (vec![], None);
        for (space, mut keys) in all {
            let Some((monitor, _)) = self.spaces.find(space) else { continue };
            let area = self.tiles_area(monitor);
            let least = |k: Key| self.find(k).map_or((MIN_SIZE, MIN_SIZE), Window::least);
            let now = trees.remove(&space).unwrap_or_default();
            // Always from how it was without the one that is dragged, so that the same
            // place means the same.
            let mut tree = aside.take_if(|(s, _)| *s == space).map_or(now, |(_, t)| t);
            let here = dragged.filter(|k| keys.contains(k));
            tree.keep(|k| keys.contains(&k) && Some(k) != here);
            keys.retain(|k| !tree.has(*k) && Some(*k) != here);
            if let Some(planned) = self.follow_plan(space, &tree, &keys).filter(|_| here.is_none()) {
                tree = planned;
                keys.retain(|k| !tree.has(*k));
            }
            // The oldest first.
            keys.sort_by_key(|k| self.find(*k).map(|w| w.id));
            let evenly = keys.len() > 1;
            keys.into_iter().for_each(|k| tree.add(k, area, &least, evenly));
            if let Some(k) = here {
                next_aside = Some((space, tree.clone()));
                let (beside, edge) = tree.at(self.pointer, area, &least);
                tree.insert(k, beside, edge);
            }
            tree.last = self.used.get(&space).copied().filter(|k| tree.has(*k)).or(tree.last);
            placed.extend(tree.places(area, &least).into_iter().filter(|(k, _)| Some(*k) != here));
            trees.insert(space, tree);
        }
        (self.trees, self.aside) = (trees, next_aside);
        let mut changed = false;
        for (key, r) in &placed {
            changed |= !self.has_tile(*key);
            self.put_in_tile(*key, *r);
        }
        let others = self.windows.iter().filter(|w| w.loose.is_some() && !placed.iter().any(|(k, _)| *k == w.key));
        let others: Vec<Key> = others.map(|w| w.key).collect();
        for key in others {
            let Some(w) = self.find_mut(key) else { continue };
            changed |= w.tile.take().is_some();
            w.forget_needs();
            // A minimized one gets it when it's back.
            if !w.minimized && Some(key) != dragged {
                self.let_loose(key);
            }
        }
        if changed {
            // Only now, so that they stay in the same order.
            self.restack();
        }
    }

    /// When an app that is larger than its tile has had enough time.
    pub fn gives_in_at(&self) -> Option<Instant> {
        self.windows.iter().filter_map(|w| w.over).min().map(|t| t + GIVE_IN_TIME)
    }

    /// Whoever doesn't take the size of its tile gets the one that it wants, if there is room at all.
    fn learn_needs(&mut self) {
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let Some((tile, since)) = w.tile.filter(|_| w.state == 0).zip(w.over) else {
                self.windows[i].over = None;
                continue;
            };
            // The size isn't for good yet, or the app has no reason to draw it.
            if self.drag.is_some() || self.is_elsewhere(w) {
                self.windows[i].over = Some(Instant::now());
                continue;
            }
            if w.strays < STRAYS && since.elapsed() < GIVE_IN_TIME {
                continue;
            }
            if w.strays == 0 {
                // It may have chosen a size just when it got this one, so say it again first.
                let w = &mut self.windows[i];
                (w.strays, w.over) = (1, Some(Instant::now()));
                (w.want, w.asked) = (Some((tile.w, tile.h)), None);
                let key = w.key;
                self.ask(key);
                continue;
            }
            let monitor = self.spaces.find(self.space_of(w.key)).map_or(0, |(m, _)| m);
            let area = self.tiles_area(monitor);
            let more =
                |needs: i32, size: i32, tile: i32, all: i32| if size > tile && size <= all { size } else { needs };
            let w = &mut self.windows[i];
            w.needs = (more(w.needs.0, w.rect.w, tile.w, area.w), more(w.needs.1, w.rect.h, tile.h, area.h));
            w.over = None;
        }
    }

    fn put_in_tile(&mut self, key: Key, tile: Rect) {
        let resizing = matches!(self.drag, Some(Drag::Resize { .. }));
        let Some(w) = self.find_mut(key).filter(|w| w.tile != Some(tile)) else { return };
        let new = w.tile.replace(tile).is_none();
        if new {
            w.anchor = None;
            w.loose = w.loose.or(w.restore).or(Some(w.rect));
        }
        let size = (tile.w, tile.h);
        if w.state == 0 {
            if !new && w.given == size && (w.rect.w, w.rect.h) == size && w.want.is_none() {
                w.place = None;
                self.move_to(key, tile.x, tile.y);
            } else {
                w.place = Some((tile.x, tile.y));
                if new || w.given != size {
                    (w.want, w.given, w.given_at) = (Some(size), size, Instant::now());
                    w.over = w.over.and(Some(w.given_at));
                    // While the user drags, an app gets the next one when it's done.
                    if new || !resizing {
                        w.asked = None;
                    }
                    self.ask(key);
                }
            }
        }
        self.changed |= new;
        self.dirty = true;
    }

    /// Tell those on the same workspace their sizes for good.
    fn ask_tiles(&mut self, key: Key) {
        let space = self.space_of(key);
        let on = |w: &&Window| w.space == space && w.tile.is_some() && w.state == 0;
        for k in self.windows.iter().filter(on).map(|w| w.key).collect::<Vec<_>>() {
            let Some(w) = self.find_mut(k) else { continue };
            if w.want.is_some() || w.asked.is_some() || k == key {
                (w.want, w.asked) = (Some(w.given), None);
                self.ask(k);
            }
        }
    }

    /// Give it back the size and place that it had before it was a tile.
    fn let_loose(&mut self, key: Key) {
        let Some(w) = self.find_mut(key) else { return };
        let Some(mut r) = w.loose.take() else { return };
        let monitor = self.spaces.find(self.space_of(key)).map_or(0, |(m, _)| m);
        let work = self.work(monitor);
        if self.monitor_of(r) != monitor {
            (r.w, r.h) = (r.w.min(work.w), r.h.min(work.h));
            (r.x, r.y) = (work.x + (work.w - r.w) / 2, work.y + (work.h - r.h) / 2);
        }
        let Some(w) = self.find_mut(key) else { return };
        if w.state != 0 {
            w.restore = Some(r);
        } else {
            (w.want, w.place, w.asked) = (Some((r.w, r.h)), Some((r.x, r.y)), None);
            self.ask(key);
        }
        self.changed = true;
    }

    /// The user drags a tile out of its place, and has it as large as it was before.
    fn pull_out(&mut self, key: Key) {
        let Some(w) = self.find_mut(key) else { return };
        let (Some(tile), Some(r)) = (w.tile.take(), w.loose) else { return };
        w.forget_needs();
        (w.want, w.asked, w.place) = (Some((r.w, r.h)), None, None);
        self.ask(key);
        if let Some(Drag::Move { dx, dy, .. }) = &mut self.drag {
            // At the same part of the title bar.
            *dx = *dx * r.w / tile.w.max(1);
            *dy = (*dy).min(r.h - 1);
        }
        self.changed = true;
        self.restack();
        self.continue_drag();
    }

    /// The user lets go of a window. If that isn't on tiles, it stays right there.
    fn settle_drop(&mut self, key: Key) {
        self.settle_spaces();
        let Some(w) = self.find(key).filter(|w| w.tile.is_none()) else { return };
        if self.can_tile(w) && self.is_tiled(w.space) {
            return;
        }
        // Its app may not have drawn the size yet that it has outside of its tile.
        let r = w.loose.map_or(w.rect, |l| Rect { w: l.w, h: l.h, ..w.rect });
        let here = self.monitors.at(self.pointer.0, self.pointer.1);
        if self.monitor_of(r) != here && self.can_tile(w) && self.is_tiled(self.spaces.shown(self.monitor_of(r))) {
            // Most of it is still over the tiles of another monitor.
            let work = self.work(here);
            let fit = |at: i32, size: i32, from: i32, room: i32| at.min(from + room - size).max(from);
            self.move_to(key, fit(r.x, r.w, work.x, work.w), fit(r.y, r.h, work.y, work.h));
        }
        self.find_mut(key).into_iter().for_each(|w| w.loose = None);
    }

    /// Have the windows of the workspace that a monitor shows as tiles, or not.
    pub fn set_tiled(&mut self, monitor: usize, tiled: bool) {
        self.spaces.set_tiled(self.spaces.shown(monitor), tiled);
        self.changed = true;
    }

    fn toggle_floating(&mut self, key: Key) {
        if self.find(key).is_none_or(|w| !self.is_tiled(w.space)) {
            return;
        }
        let is_tile = self.has_tile(key);
        self.find_mut(key).into_iter().for_each(|w| w.floats = Some(is_tile));
        self.arrange();
        self.raise(key);
    }

    /// The app's window that the user is busy with.
    fn in_use(&self) -> Option<Key> {
        let of_app = |k: Key| self.leads(k).into_iter().find(|k| self.find(*k).is_some_and(Window::is_listed));
        self.focus.and_then(of_app)
    }

    /// Go to the next window in a direction.
    fn look(&mut self, edge: u32) {
        let monitor = self.monitors.at(self.pointer.0, self.pointer.1);
        let Some(from) = self.in_use().or_else(|| self.used_on(monitor)) else { return };
        let Some(r) = self.find(from).map(|w| w.rect) else { return };
        // Of two that are equally near, the one used last.
        let others = self.windows.iter().rev().filter(|w| w.key != from && w.is_listed() && !self.is_hidden(w));
        // From a tile to a tile, whatever floats above them.
        let tiles = others.clone().filter(|w| w.tile.is_some() && self.has_tile(from));
        let place = |w: &Window| (w.key, w.rect);
        if let Some(k) = toward(r, edge, tiles.map(place)).or_else(|| toward(r, edge, others.map(place))) {
            self.activate(k);
        }
    }

    /// Move the window in use in a direction: among the tiles, or to the next monitor.
    fn shift(&mut self, edge: u32) {
        let Some(key) = self.in_use() else { return };
        let Some(w) = self.find(key) else { return };
        let (space, is_tile, from) = (w.space, w.tile.is_some(), self.monitor_of(w.tile.unwrap_or(w.rect)));
        if is_tile && self.trees.get_mut(&space).is_some_and(|t| t.shift(key, edge)) {
            return;
        }
        let others = (0..self.monitors.all().len()).filter(|m| *m != from).map(|m| (m, self.monitor(m)));
        if let Some(to) = toward(self.monitor(from), edge, others) {
            self.send_over(key, to);
        }
    }

    /// Take a window to another monitor, with all that belongs to it.
    fn send_over(&mut self, key: Key, to: usize) {
        let first = *self.leads(key).last().unwrap();
        let mine: Vec<Key> = self
            .windows
            .iter()
            .filter(|w| w.is_ordinary())
            .map(|w| w.key)
            .filter(|k| self.leads(*k).contains(&first))
            .collect();
        let (space, work, all) = (self.spaces.shown(to), self.work(to), self.monitor(to));
        for k in mine {
            let Some(r) = self.find(k).map(|w| w.restore.unwrap_or(w.rect)) else { continue };
            let old = self.work(self.monitor_of(r));
            let fit = |at: i32, size: i32, from: i32, room: i32| at.min(from + room - size).max(from);
            let x = fit(r.x - old.x + work.x, r.w, work.x, work.w);
            let y = fit(r.y - old.y + work.y, r.h, work.y, work.h);
            let Some(w) = self.find_mut(k) else { continue };
            w.space = space;
            if w.state != 0 {
                w.restore = Some(Rect { x, y, ..r });
                let on = if w.state & FULLSCREEN != 0 { all } else { work };
                (w.want, w.place, w.asked) = (Some((on.w, on.h)), Some((on.x, on.y)), None);
                self.ask(k);
            } else if w.tile.is_none() {
                self.move_to(k, x, y);
            }
        }
        self.changed = true;
        self.activate(key);
    }

    /// Whether it isn't shown, but the user has it open.
    fn goes_on_unseen(&self, w: &Window) -> bool {
        !self.is_minimized(w) && (self.is_elsewhere(w) || !self.is_present(w.key.0))
    }

    /// When a window that waits for its frame gets it though nobody saw that.
    fn goes_on_at(&self, w: &Window) -> Option<Instant> {
        if w.presented == Some(w.record.serial) {
            None
        } else if w.hides() != 0 && w.seen == 0.0 {
            // A panel that hides. The shell draws only what is new, and may want it to stay
            // from now on, which comes with the next frame.
            Some(Instant::now())
        } else {
            self.goes_on_unseen(w).then(|| self.unseen.map_or_else(Instant::now, |t| t + UNSEEN))
        }
    }

    /// When windows that aren't shown go on, if any of them waits.
    pub fn unseen_at(&self) -> Option<Instant> {
        self.windows.iter().filter_map(|w| self.goes_on_at(w)).min()
    }

    /// They may have more to do than drawing, such as staying connected to a server.
    pub fn go_on_unseen(&mut self) {
        let now = Instant::now();
        let due: Vec<(Key, u32)> = (self.windows.iter())
            .filter(|w| self.goes_on_at(w).is_some_and(|at| at <= Instant::now()))
            .map(|w| (w.key, w.record.serial))
            .collect();
        for (key, serial) in due {
            let Some(w) = self.windows.iter_mut().find(|w| w.key == key) else { continue };
            w.presented = Some(serial);
            if w.hides() == 0 {
                self.unseen = Some(now);
            }
            if let Some(server) = self.layers.get_mut(&key.0).and_then(|l| l.server.as_mut()) {
                // One that has stopped reading is dropped when there is something new.
                let _ = server.push(Event::Presented { window: key.1, serial });
            }
        }
    }

    /// The window under the pointer, or whose edges it is at.
    fn under_pointer(&self) -> Option<(Key, u32)> {
        let (x, y) = self.pointer;
        let at = |w: &Window| {
            let edges = if w.takes(x, y) { 0 } else { w.edges(x, y) };
            ((edges != 0 || w.takes(x, y)) && !self.is_away(w)).then_some((w.key, edges))
        };
        self.windows.iter().rev().find_map(at)
    }

    /// The window that gets to know about the pointer: the one that is holding on to
    /// it, or the one that it is on.
    fn target(&self) -> Option<Key> {
        self.grab.or(self.holding).or_else(|| self.under_pointer().filter(|(_, edges)| *edges == 0).map(|(k, _)| k))
    }

    /// The edges to resize a window by if the user presses a button now.
    fn at_edges(&self) -> Option<(Key, u32)> {
        let free = self.grab.is_none() && self.buttons == 0 && self.drag.is_none() && !self.is_carrying();
        self.under_pointer().filter(|(_, edges)| free && *edges != 0)
    }

    /// Pointer position within a window's pixels.
    fn inside(&self, key: Key) -> (i32, i32) {
        let origin = self.find(key).map_or((0, 0), |w| (w.pixels().x, w.pixels().y));
        (self.pointer.0 - origin.0, self.pointer.1 - origin.1)
    }

    /// Tell windows about the pointer entering, leaving or moving.
    fn update_pointer(&mut self, moved: bool) {
        if self.drag.is_none() {
            // Some compare where the pointer is in different windows, so they
            // have to know this first.
            self.tell_places();
        }
        let target = if self.drag.is_some() || self.is_carrying() { None } else { self.target() };
        if self.is_carrying() {
            self.carry_on(moved);
        }
        let entered = target != self.hover;
        if entered {
            self.look = Look::default();
        }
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
            Some(Drag::Move { window, dx, dy }) => {
                if self.find(window).is_none_or(|w| w.tile.is_none()) {
                    return self.move_to(window, x - dx, y - dy);
                }
                let far = (x - self.pressed_at.0).abs().max((y - self.pressed_at.1).abs());
                if far >= PULL {
                    self.pull_out(window);
                }
            }
            Some(Drag::Resize { window, edges, from, rect, .. })
                if self.find(window).is_some_and(|w| w.tile.is_some()) =>
            {
                let space = self.space_of(window);
                let Some((monitor, _)) = self.spaces.find(space) else { return };
                let (area, Some(mut tree)) = (self.tiles_area(monitor), self.trees.remove(&space)) else { return };
                let least = |k: Key| self.find(k).map_or((MIN_SIZE, MIN_SIZE), Window::least);
                let (by_x, by_y) = (x - from.0, y - from.1);
                for (edge, to) in [
                    (LEFT, rect.x + by_x),
                    (RIGHT, rect.x + rect.w + by_x),
                    (TOP, rect.y + by_y),
                    (BOTTOM, rect.y + rect.h + by_y),
                ] {
                    if edges & edge != 0 {
                        tree.resize(window, edge, to, area, &least);
                    }
                }
                self.trees.insert(space, tree);
            }
            Some(Drag::Resize { window, edges, from, rect, .. }) => {
                let size = |less: u32, more: u32, start: i32, by: i32| {
                    let change = if edges & more != 0 { by } else { 0 } - if edges & less != 0 { by } else { 0 };
                    (start + change).clamp(MIN_SIZE, MAX_SIZE as i32)
                };
                let want = (size(LEFT, RIGHT, rect.w, x - from.0), size(TOP, BOTTOM, rect.h, y - from.1));
                if let Some(Drag::Resize { size, .. }) = &mut self.drag {
                    *size = want;
                }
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

    pub fn move_pointer(&mut self, x: i32, y: i32) {
        self.active = Some(Instant::now());
        let from = self.pointer;
        let (x, y) = self.reach((x, y));
        self.pointer = self.monitors.nearest(x, y);
        // Drawing goes back and forth, and a large pointer would be in the way of that.
        let draws = self.grab.is_some_and(|(layer, _)| self.layers.get(&layer).is_some_and(|l| l.screenshot));
        if !draws {
            self.watch_shake((self.pointer.0 - from.0, self.pointer.1 - from.1));
        }
        self.continue_drag();
        self.update_pointer(true);
        self.watch_hover();
        if self.debug_window {
            self.dirty = true;
        }
    }

    fn watch_shake(&mut self, delta: (i32, i32)) {
        let (dx, dy) = delta;
        if dx == 0 && dy == 0 {
            return;
        }
        let now = Instant::now();
        let (previous, reversals, rapid) = self.motion.map_or(((0, 0), 0, false), |(at, x, y, reversals)| {
            ((x, y), reversals, now.duration_since(at) <= Duration::from_millis(350))
        });
        let distance = |(x, y): (i32, i32)| f64::from(x).hypot(f64::from(y));
        let (before, current) = (distance(previous), distance(delta));
        let dot = i64::from(previous.0) * i64::from(dx) + i64::from(previous.1) * i64::from(dy);
        let reversal = rapid && before + current >= 18.0 && (dot as f64) < -(before * current) / 4.0;
        let reversals = if rapid { reversals + u8::from(reversal) } else { 0 };
        if reversals >= 1 {
            let span = before + current;
            let range = (span - 18.0).max(0.0);
            let growth = 8850.0 * (1.0_f64 + range / 350.0).ln() / (1.0_f64 + (800.0 - 18.0) / 350.0).ln();
            let factor = (1000.0 + (150.0 + growth.clamp(0.0, 8850.0)) * 2.0).min(10_000.0).round() as u32;
            let factor = self.shake.filter(|(until, _)| *until > now).map_or(factor, |(_, old)| old.max(factor));
            self.shake = Some((now + Duration::from_millis(1200), factor));
            self.motion = Some((now, dx, dy, 0));
        } else {
            self.motion = Some((now, dx, dy, reversals));
        }
    }

    /// When the pointer gets its usual size again.
    pub fn shrinks_at(&self) -> Option<Instant> {
        self.shake.map(|(until, _)| until)
    }

    pub fn end_shake(&mut self) {
        self.shake.take_if(|(until, _)| *until <= Instant::now());
    }

    /// Whether the pointer went into another window, which selects that one after a
    /// while if the user likes that.
    fn watch_hover(&mut self) {
        let Some(hover) = self.habits.hover else { return (self.over, self.selects) = (None, None) };
        let under = self.under_pointer().and_then(|(k, _)| self.find(self.root(k)));
        let Some(w) = under.filter(|w| w.is_listed()) else { return (self.over, self.selects) = (None, None) };
        let key = w.key;
        // Not so wide that a small window has nothing else.
        let near = |w: &Window| w.is_near(self.pointer, hover.margin.min(w.rect.w / 4).min(w.rect.h / 4));
        let in_use = self.focus.and_then(|f| self.find(self.root(f)));
        let is_new = in_use.is_none_or(|w| w.key != key);
        if near(w) || in_use.is_some_and(|w| w.is_ordinary() && !self.is_minimized(w) && near(w)) {
            if self.selects.take().is_some() {
                self.over = None;
            }
        } else if self.over != Some(key) {
            self.over = Some(key);
            self.selects = is_new.then(|| (key, Instant::now() + hover.delay));
        }
    }

    /// When the window under the pointer gets selected. Not in the middle of
    /// something else.
    pub fn selects_at(&self) -> Option<Instant> {
        let busy = self.habits.hover.is_none()
            || self.buttons != 0
            || self.drag.is_some()
            || self.is_carrying()
            || self.cycle.is_some()
            || self.windows.iter().any(Window::is_popup)
            || self.focus.and_then(|f| self.find(f)).is_some_and(|w| !w.is_ordinary());
        self.selects.filter(|_| !busy).map(|(_, at)| at)
    }

    /// Select it if it's time. It stays behind those in front of it.
    pub fn select_hovered(&mut self) {
        if self.selects_at().is_some_and(|at| at <= Instant::now()) {
            let to = self.selects.take().map(|(k, _)| k);
            if to.is_some_and(|k| self.find(k).is_some_and(|w| !self.is_minimized(w))) {
                self.set_focus(to);
            }
        }
    }

    /// Whether nothing is behind the edge of a panel, so that the pointer stops there
    /// and the panel can slide out of sight.
    fn is_outside(&self, w: &Window) -> bool {
        let ((dx, dy), r, on) = (w.outwards(), w.rect, self.monitor(self.monitor_of(w.rect)));
        let at_edge = match w.hides() {
            TOP => r.y <= on.y,
            LEFT => r.x <= on.x,
            RIGHT => r.x + r.w >= on.x + on.w,
            _ => r.y + r.h >= on.y + on.h,
        };
        let (x, y) = (r.x + dx, r.y + dy);
        let meets = |i: usize| {
            let m = self.monitor(i);
            x < m.x + m.w && x + r.w > m.x && y < m.y + m.h && y + r.h > m.y
        };
        at_edge && !(0..self.monitors.all().len()).any(meets)
    }

    /// Show and hide the panels that do so by themselves.
    pub fn watch_panels(&mut self) {
        let now = Instant::now();
        let idle = self.buttons == 0 && self.drag.is_none() && !self.is_carrying();
        let on = self.monitors.at(self.pointer.0, self.pointer.1);
        // Whether it should show, and how soon. Those at the same edge go together.
        let mut wishes: BTreeMap<(usize, u32), Duration> = BTreeMap::new();
        for w in self.windows.iter().filter(|w| w.hides() != 0) {
            let (r, monitor) = (w.rect, self.monitor_of(w.rect));
            let (x, y) = self.pointer;
            let away = match w.hides() {
                TOP => y - r.y,
                LEFT => x - r.x,
                RIGHT => r.x + r.w - 1 - x,
                _ => r.y + r.h - 1 - y,
            };
            // The pointer doesn't stop at an edge to another monitor. It has to stay near
            // it, so that just going there doesn't bring the panel.
            let (room, delay) = if self.is_outside(w) { (0, SHOW_DELAY) } else { (PASSING_EDGE, PASSING_DELAY) };
            // A menu keeps those that show, and brings the one that it is next to.
            let is_menu = |o: &Window| {
                let menu = o.record.shell.is_some_and(|s| s.level == Level::Overlay && s.keyboard);
                menu && self.monitor_of(o.rect) == monitor && (w.shows || w.is_beside(o.rect))
            };
            let held = w.record.shell.is_some_and(|s| s.held) || self.grab == Some(w.key);
            let here = on == monitor;
            let stays = here && w.shows && !w.is_far(self.pointer);
            let wish = if held || stays || self.windows.iter().any(is_menu) {
                Duration::ZERO
            } else if here && idle && (0..=room).contains(&away) {
                delay
            } else {
                continue;
            };
            let old = wishes.entry((monitor, w.hides())).or_insert(wish);
            *old = wish.min(*old);
        }
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            if w.hides() == 0 {
                let w = &mut self.windows[i];
                (w.shows, w.turns, w.seen) = (true, None, 1.0);
                continue;
            }
            let wish = wishes.get(&(self.monitor_of(w.rect), w.hides())).copied();
            let slides = self.is_outside(w);
            let w = &mut self.windows[i];
            if wish.is_some() == w.shows {
                w.turns = None;
            } else {
                let at = now + wish.unwrap_or(HIDE_DELAY);
                let at = w.turns.map_or(at, |t| t.min(at));
                w.turns = Some(at).filter(|at| *at > now);
                if w.turns.is_none() {
                    (w.shows, w.slid) = (!w.shows, now);
                }
            }
            let goal = if w.shows { 1.0 } else { 0.0 };
            if w.seen != goal {
                let step = if slides { (now - w.slid).as_secs_f32() / SLIDE_TIME.as_secs_f32() } else { 1.0 };
                w.seen += (goal - w.seen).clamp(-step, step);
                w.slid = now;
                self.dirty = true;
            }
        }
    }

    /// When to look at the panels again if nothing else happens.
    pub fn panels_at(&self) -> Option<Instant> {
        let hiding = self.windows.iter().filter(|w| w.hides() != 0);
        let next = |w: &Window| match w.seen == if w.shows { 1.0 } else { 0.0 } {
            true => w.turns,
            false => Some(w.slid + SLIDE_STEP),
        };
        hiding.filter_map(next).min()
    }

    pub fn press_button(&mut self, button: u32, pressed: bool) {
        self.active = Some(Instant::now());
        self.update_pointer(false);
        let edges = self.at_edges();
        let bit = 1 << (button & 31);
        if !pressed {
            self.buttons &= !bit;
            let target = self.hover;
            if self.buttons == 0 {
                self.grab = None;
                self.end_drag();
                if self.is_carrying() {
                    self.drop_here();
                }
            }
            // An app may close its menu when the button goes down. It still has to
            // know that the button is up again, and others don't.
            let gone = self.pressed_on.filter(|p| self.find(*p).is_none());
            let to = gone.filter(|p| target.is_none_or(|t| t.0 != p.0)).or(target);
            if let Some(k) = to {
                let (x, y) = self.inside(k);
                self.send(k, Event::Button { window: k.1, button, pressed, x, y });
            }
            return self.update_pointer(false);
        }
        self.buttons |= bit;
        self.tapped = false;
        if self.drag.is_some() || self.is_carrying() {
            return;
        }
        // Clicking anywhere else closes menus.
        let spared = self.hover.map(|k| self.ancestors(k)).unwrap_or_default();
        let popups: Vec<Key> = self.windows.iter().filter(|w| w.is_popup()).map(|w| w.key).collect();
        for k in popups.into_iter().rev().filter(|k| !spared.contains(k)) {
            self.send(k, Event::Close { window: k.1 });
        }
        if let Some((k, edges)) = edges.filter(|_| button == 1) {
            self.pressed_at = self.pointer;
            if !self.find(k).is_some_and(|w| w.record.passive) {
                self.set_focus(Some(k));
            }
            self.raise(k);
            return self.start_resize(k, edges);
        }
        let Some(k) = self.hover else { return };
        if self.grab.is_none() {
            let root = self.root(k);
            self.grab = Some(k);
            self.pressed_on = self.grab;
            self.pressed_at = self.pointer;
            // Using a panel doesn't take the keyboard away from the app.
            let shell = self.find(root).and_then(|w| w.record.shell);
            let passive = self.find(root).is_some_and(|w| w.record.passive);
            if !passive && shell.is_none_or(|s| s.keyboard) {
                self.set_focus(Some(root));
                self.raise(root);
            }
            if shell.is_none() && key::SUPER.iter().any(|s| self.keys.contains(s)) && (button == 1 || button == 3) {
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
        self.active = Some(Instant::now());
        self.update_pointer(false);
        if let Some(k) = self.hover {
            self.send(k, Event::Scroll { window: k.1, x, y });
        }
    }

    /// A key as it is on the keyboard. The user may want another one there.
    pub fn press_real_key(&mut self, code: u32, pressed: bool) {
        let swapped = match code {
            key::ESCAPE => key::CAPS_LOCK,
            key::CAPS_LOCK => key::ESCAPE,
            _ => return self.press_key(code, pressed),
        };
        // It goes up as what it went down as, even if the setting has changed.
        let code = match self.swapped.remove(&code) {
            true if !pressed => swapped,
            _ if pressed && self.habits.swap_escape => {
                self.swapped.insert(code);
                swapped
            }
            _ => code,
        };
        self.press_key(code, pressed);
    }

    fn press_key(&mut self, code: u32, pressed: bool) {
        self.active = Some(Instant::now());
        let held = |set: &BTreeSet<u32>, keys: [u32; 2]| keys.iter().any(|k| set.contains(k));
        if pressed {
            let free = self.keys.is_empty() && self.buttons == 0 && !self.locked && !self.gives_all_keys();
            self.tapped = key::SUPER.contains(&code) && free;
            self.keys.insert(code);
            if self.shortcut(code, held(&self.keys, key::SUPER), held(&self.keys, key::ALT)) {
                self.swallowed.insert(code);
                return;
            }
        } else {
            let was_down = self.keys.remove(&code);
            if !held(&self.keys, key::ALT) {
                self.end_cycle(true);
            }
            if std::mem::take(&mut self.tapped) {
                self.tell_shell(Event::Launcher);
            }
            // Or it went down before the screen was locked or unlocked, which nobody needs
            // to know.
            if self.swallowed.remove(&code) || !was_down {
                return;
            }
        }
        if let Some(k) = self.focus {
            self.send(k, Event::Key { window: k.1, code, pressed });
        }
        self.turn_lock(code, pressed);
    }

    /// Which locks are on, see [`Event::Locks`].
    pub fn locks(&self) -> u32 {
        self.locks
    }

    fn set_locks(&mut self, on: u32) {
        if std::mem::replace(&mut self.locks, on) != on {
            self.layers.keys().copied().collect::<Vec<_>>().into_iter().for_each(|l| {
                self.send((l, 0), Event::Locks { on });
            });
        }
    }

    /// How the user wants them after logging in. Only the first time counts.
    pub fn begin_locks(&mut self, on: u32) {
        if !std::mem::replace(&mut self.locks_begun, true) {
            self.set_locks(on);
        }
    }

    /// They go on when the key goes down, and off when it goes up again, as with xkbcommon.
    fn turn_lock(&mut self, code: u32, pressed: bool) {
        let (caps, num, scroll) = self.habits.lock_keys.unwrap_or(key::LOCKS);
        let all = [(caps, CAPS_LOCK), (num, NUM_LOCK), (scroll, SCROLL_LOCK)];
        let Some((_, lock)) = all.into_iter().find(|(c, _)| *c == code) else { return };
        if pressed {
            self.unlocks = self.unlocks & !lock | self.locks & lock;
            self.set_locks(self.locks | lock);
        } else {
            let off = self.unlocks & lock;
            self.unlocks &= !lock;
            self.set_locks(self.locks & !off);
        }
    }

    /// If Super is held, it was for something else than the launcher. A desktop
    /// around this one may have used it to move or resize our window.
    pub fn cancel_tap(&mut self) {
        self.tapped = false;
    }

    /// The keyboard is used elsewhere now, which isn't the same as letting go: no
    /// launcher opens and no window is chosen.
    pub fn release_keys(&mut self) {
        self.cancel_tap();
        self.end_cycle(false);
        for code in self.keys.clone() {
            self.press_key(code, false);
        }
    }

    /// The same for buttons too.
    pub fn release_all(&mut self) {
        self.release_keys();
        for button in (1..32).filter(|b| self.buttons & 1 << b != 0).collect::<Vec<_>>() {
            self.press_button(button, false);
        }
    }

    pub fn monitors(&self) -> &Monitors {
        &self.monitors
    }

    /// There are other monitors, or they are elsewhere. Each has an id, by which the
    /// same one is known again.
    pub fn set_monitors(&mut self, monitors: Monitors, ids: Vec<u32>) {
        if monitors == self.monitors {
            self.ids = ids;
            if self.spaces.row(0).next().is_none() {
                self.spaces.arrange(&[], &self.ids, &BTreeSet::new());
            }
            return;
        }
        let used = self.used_spaces();
        self.spaces.arrange(&self.ids, &ids, &used);
        self.changed = true;
        let old = std::mem::replace(&mut self.monitors, monitors);
        self.ids = ids;
        self.dirty = true;
        self.cancel_tap();
        self.pointer = self.monitors.nearest(self.pointer.0, self.pointer.1);
        for id in self.layers.keys().copied().collect::<Vec<_>>() {
            for event in self.about_monitors() {
                self.send((id, 0), event);
            }
        }
        for key in self.windows.iter().filter(|w| w.is_ordinary()).map(|w| w.key).collect::<Vec<_>>() {
            let Some(r) = self.find(key).map(|w| w.rect) else { continue };
            // Windows stay on their monitor, wherever that is now, or go with their workspace.
            let from = old.of((r.x, r.y, r.w, r.h));
            let to = self.find(key).and_then(|w| self.spaces.find(w.space)).map(|(m, _)| m);
            let (was, is) = (old.all()[from].place(), self.monitor(to.unwrap_or(0)));
            let by = (is.x - was.0, is.y - was.1);
            let moved = Rect { x: r.x + by.0, y: r.y + by.1, ..r };
            // Keep a part in reach.
            let on = self.monitor(self.monitor_of(moved));
            let mut at = (moved.x.min(on.x + on.w - MIN_SIZE), moved.y.min(on.y + on.h - MIN_SIZE));
            if self.monitors.showing((at.0, at.1, r.w, r.h)).is_none() {
                at = self.reachable(moved);
            }
            let Some(w) = self.find_mut(key) else { continue };
            for r in w.restore.iter_mut().chain(&mut w.loose) {
                (r.x, r.y) = (r.x + by.0, r.y + by.1);
            }
            if let Some(p) = &mut w.place {
                *p = (p.0 + by.0, p.1 + by.1);
            }
            if w.state & FULLSCREEN != 0 {
                (w.want, w.place, w.asked) = (Some((is.w, is.h)), Some((is.x, is.y)), None);
                self.ask(key);
            } else if at != (r.x, r.y) {
                self.move_to(key, at.0, at.1);
            }
        }
        // Maximized ones follow when the free part is known.
        if self.focus.and_then(|f| self.find(f)).is_some_and(|w| self.is_elsewhere(w)) {
            self.set_focus(self.top());
        }
        self.restack();
    }

    /// Alt was let go, or Escape pressed.
    fn end_cycle(&mut self, accept: bool) {
        let Some((order, at)) = self.cycle.take() else { return };
        if self.has_shell() {
            let chosen = order.get(at).filter(|_| accept).copied();
            self.tell_shell(Event::Switch { id: 0, done: true });
            if let Some(k) = chosen {
                self.activate(k);
            }
        }
    }

    pub fn takes_screenshots(&mut self, name: &str) {
        self.layers.values_mut().filter(|l| l.name == name).for_each(|l| l.screenshot = true);
    }

    pub fn keeps_history(&mut self, name: &str) {
        self.layers.values_mut().filter(|l| l.name == name).for_each(|l| l.history = true);
    }

    fn has_shell(&self) -> bool {
        self.layers.values().any(|l| l.shell && l.gone.is_none())
    }

    fn tell_shell(&mut self, event: Event) {
        let ids: Vec<u32> = self.layers.iter().filter(|(_, l)| l.shell).map(|(id, _)| *id).collect();
        ids.into_iter().for_each(|id| self.send((id, 0), event));
    }

    /// The shell has looked at the windows.
    pub fn list_seen(&mut self) {
        self.told = false;
    }

    fn shortcut(&mut self, code: u32, sup: bool, alt: bool) -> bool {
        if self.locked || self.shortcut_of_keys(code, sup) {
            return !self.locked;
        }
        if self.gives_all_keys() {
            return false;
        }
        match code {
            key::D if sup && alt && self.holds_any(key::CTRL) && self.holds_any(key::SHIFT) => {
                self.debug_window = !self.debug_window;
                self.dirty = true;
            }
            key::L if sup => {
                if let Err(why) = self.lock() {
                    eprintln!("compositor: can't lock: {why}");
                }
            }
            // Without a shell nobody could start it.
            key::ENTER if sup && self.has_shell() => {
                self.tell_shell(Event::Terminal);
            }
            // Without the tool, apps get the key.
            key::PRINT if self.layers.values().any(|l| l.screenshot && l.gone.is_none()) => {
                let ids: Vec<u32> = self.layers.iter().filter(|(_, l)| l.screenshot).map(|(id, _)| *id).collect();
                ids.into_iter().for_each(|id| self.send((id, 0), Event::Screenshot));
            }
            // The same for this one.
            key::C if sup && self.layers.values().any(|l| l.history && l.gone.is_none()) => {
                let ids: Vec<u32> = self.layers.iter().filter(|(_, l)| l.history).map(|(id, _)| *id).collect();
                let (x, y) = self.pointer;
                ids.into_iter().for_each(|id| self.send((id, 0), Event::History { x, y }));
            }
            key::TAB if alt => {
                let back = key::SHIFT.iter().any(|k| self.keys.contains(k));
                if self.cycle.is_none() {
                    let here = self.windows.iter().rev().filter(|w| w.is_listed() && !self.is_elsewhere(w));
                    let mut all: Vec<Key> = here.map(|w| w.key).collect();
                    // The one in use comes first, even if it isn't in front.
                    all.sort_by_key(|k| Some(*k) != self.focus);
                    self.cycle = Some((all, 0));
                }
                let Some((order, at)) = &mut self.cycle else { return true };
                // Some may have closed since.
                let exists = |k: &Key| self.windows.iter().any(|w| w.key == *k);
                *at = order.iter().take(*at).filter(|k| exists(k)).count();
                order.retain(exists);
                if !order.is_empty() {
                    *at = (*at + if back { order.len() - 1 } else { 1 }) % order.len();
                    let next = order[*at];
                    let id = self.find(next).map_or(0, |w| w.id);
                    if self.has_shell() {
                        // It shows a menu, and the switch happens at the end.
                        self.tell_shell(Event::Switch { id, done: false });
                    } else {
                        self.activate(next);
                    }
                }
            }
            key::ESCAPE if self.cycle.is_some() => self.end_cycle(false),
            key::ESCAPE if self.is_carrying() => self.withdraw(Kind::Dragged),
            key::Q if sup => {
                if let Some(k) = self.focus {
                    self.send(k, Event::Close { window: k.1 });
                }
            }
            key::M if sup => {
                if let Some(w) = self.focus.and_then(|k| self.find(k)) {
                    self.set_state(w.key, if w.state == 0 { MAXIMIZED } else { 0 });
                }
            }
            key::H if sup => {
                if let Some(k) = self.focus {
                    self.minimize(k);
                }
            }
            key::ONE..=key::ZERO if sup => self.go(Some((code - key::ONE) as usize), true),
            _ if sup && self.holds_any(key::CTRL) && key::BACK.contains(&code) => self.go(None, false),
            _ if sup && self.holds_any(key::CTRL) && key::ON.contains(&code) => self.go(None, true),
            key::Y if sup => {
                let monitor = self.monitors.at(self.pointer.0, self.pointer.1);
                self.set_tiled(monitor, !self.is_tiled(self.spaces.shown(monitor)));
            }
            key::G if sup => self.in_use().into_iter().for_each(|k| self.toggle_floating(k)),
            key::O if sup => {
                let Some(k) = self.in_use().filter(|k| self.has_tile(*k)) else { return true };
                let space = self.space_of(k);
                self.trees.get_mut(&space).into_iter().for_each(|t| t.turn(k));
            }
            key::UP | key::DOWN | key::LEFT | key::RIGHT if sup => {
                let edge = match code {
                    key::UP => TOP,
                    key::DOWN => BOTTOM,
                    key::LEFT => LEFT,
                    _ => RIGHT,
                };
                if self.holds_any(key::SHIFT) {
                    self.shift(edge);
                } else {
                    self.look(edge);
                }
            }
            _ => return false,
        }
        true
    }

    fn holds_any(&self, keys: [u32; 2]) -> bool {
        keys.iter().any(|k| self.keys.contains(k))
    }

    /// A shortcut for workspaces: the place of one, where the tenth means the last, or
    /// else the next or previous one. With Shift the window comes along.
    fn go(&mut self, to: Option<usize>, on: bool) {
        let ordinary = |k: &Key| self.find(*k).filter(|w| w.is_ordinary());
        let takes = self.holds_any(key::SHIFT);
        let window = self.focus.map(|f| self.root(f)).as_ref().and_then(ordinary).map(|w| (w.id, w.rect));
        let monitor = match window.filter(|_| takes) {
            Some((_, r)) => self.monitor_of(r),
            None if takes => return,
            None => self.monitors.at(self.pointer.0, self.pointer.1),
        };
        self.settle_spaces();
        let count = self.spaces.row(monitor).count();
        let now = self.spaces.find(self.spaces.shown(monitor)).map_or(0, |(_, place)| place);
        let place = match to {
            Some(9) => count - 1,
            Some(place) => place,
            None if on => now + 1,
            None if now == 0 => return,
            None => now - 1,
        };
        match window.filter(|_| takes) {
            Some((id, _)) if place != now => drop(self.take_to_space(id, place)),
            Some(_) => {}
            None => self.show_space(monitor, place),
        }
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

    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    /// What to show now, from back to front.
    pub fn scene(&mut self) -> Vec<Part> {
        self.dirty = false;
        // Windows may have moved under the pointer.
        self.update_pointer(false);
        self.parts()
    }

    /// The same, just to look at it.
    pub fn parts(&self) -> Vec<Part> {
        let shown = self.windows.iter().filter(|w| !self.is_away(w));
        let moved = |w: &Window| {
            let mut parts = w.parts();
            if w.hides() != 0 && w.seen < 1.0 {
                let (dx, dy) = w.outwards();
                let far = |by: i32| (by as f32 * (1.0 - w.seen)).round() as i32;
                parts.iter_mut().for_each(|p| (p.rect.x, p.rect.y) = (p.rect.x + far(dx), p.rect.y + far(dy)));
            }
            parts
        };
        let mut parts: Vec<_> = shown.flat_map(moved).collect();
        if self.debug_window {
            if let Some(debug) = self.debug_part() {
                parts.push(debug);
            }
        }
        parts
    }

    /// The same for one window, even if it is hidden.
    pub fn parts_of(&self, id: u32) -> Vec<Part> {
        self.windows.iter().filter(|w| w.id == id).flat_map(Window::parts).collect()
    }

    /// Whether graphics memory goes to the screen as it is.
    pub fn set_direct(&mut self, direct: bool) {
        if std::mem::replace(&mut self.direct, direct) != direct {
            self.layers.keys().copied().collect::<Vec<_>>().into_iter().for_each(|l| {
                self.send((l, 0), Event::Direct { direct });
            });
        }
    }

    /// Tell layers what is now on screen. Hidden apps wait with drawing until
    /// they are back.
    pub fn shown(&mut self, parts: &[Drawn]) {
        for ((key, id), serial) in parts {
            let Some(w) = self.find_mut(*key).filter(|w| w.id == *id) else { continue };
            if w.presented.replace(*serial) != Some(*serial) {
                self.send(*key, Event::Presented { window: key.1, serial: *serial });
            }
        }
        self.tell_places();
    }

    /// Tell layers where their windows are.
    fn tell_places(&mut self) {
        let mut news = Vec::new();
        let shown: Vec<bool> = self.windows.iter().map(|w| !self.is_minimized(w)).collect();
        for (w, _) in self.windows.iter_mut().zip(shown).filter(|(_, s)| *s) {
            let at = (w.rect.x, w.rect.y);
            // One that is about to be somewhere else says so then. Wine takes a wrong place
            // to mean that a window isn't maximized any more.
            if !w.is_popup() && w.place.is_none() && w.told.replace(at) != Some(at) {
                news.push((w.key, Event::Moved { window: w.key.1, x: at.0, y: at.1 }));
            }
        }
        for (k, event) in news {
            self.send(k, event);
        }
    }

    /// Wake layers that have news.
    pub fn flush(&mut self) {
        self.forget_left();
        self.check_work();
        self.arrange();
        // Once per look at the list, so a busy app can't flood the shell.
        if self.changed && !self.told && self.has_shell() {
            (self.changed, self.told) = (false, true);
            self.tell_shell(Event::WindowsChanged);
        }
        self.layers.values_mut().filter_map(|l| l.server.as_mut()).for_each(Server::flush);
    }
}

/// The nearest one in a direction, not counting those that are off to the side.
fn toward<T>(from: Rect, edge: u32, all: impl Iterator<Item = (T, Rect)>) -> Option<T> {
    // Turned so that it's always to the right.
    let turn = |r: Rect| match edge {
        RIGHT => r,
        LEFT => Rect { x: -r.x - r.w, ..r },
        BOTTOM => Rect { x: r.y, y: r.x, w: r.h, h: r.w },
        _ => Rect { x: -r.y - r.h, y: r.x, w: r.h, h: r.w },
    };
    let from = turn(from);
    let is_there = |r: &Rect| 2 * r.x + r.w > 2 * from.x + from.w && r.y < from.y + from.h && from.y < r.y + r.h;
    // Those that only touch it at a corner come last. Otherwise the order decides.
    let overlap = |r: &Rect| (r.y + r.h).min(from.y + from.h) - r.y.max(from.y);
    let near = |r: &Rect| ((r.x - from.x - from.w).max(0), 2 * overlap(r) < r.h.min(from.h));
    all.map(|(t, r)| (t, turn(r))).filter(|(_, r)| is_there(r)).min_by_key(|(_, r)| near(r)).map(|(t, _)| t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Screen;
    use bwos::SharedMemory;

    #[test]
    fn directions() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let all = [r(0, 0, 100, 200), r(110, 0, 100, 95), r(110, 105, 100, 95), r(300, 0, 50, 50)];
        let go = |i: usize, edge| toward(all[i], edge, all.iter().copied().enumerate().filter(|(j, _)| *j != i));
        assert_eq!([go(0, RIGHT), go(0, LEFT), go(0, TOP), go(0, BOTTOM)], [Some(1), None, None, None]);
        assert_eq!([go(1, RIGHT), go(1, LEFT), go(1, TOP), go(1, BOTTOM)], [Some(3), Some(0), None, Some(2)]);
        assert_eq!([go(2, RIGHT), go(2, LEFT), go(2, TOP)], [None, Some(0), Some(1)]);
        assert_eq!(go(3, LEFT), Some(1));
    }

    #[test]
    fn parts_are_as_good_as_everything() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: i32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 16) as u32 % n as u32) as i32
        };
        let (mut often, mut once) = (Screen::new(50, 40), Screen::new(50, 40));
        let mut parts: Vec<Part> = vec![];
        for round in 0..5000u32 {
            let n = parts.len() as i32;
            match next(10) {
                0 | 1 if n < 7 => {
                    let rect = Rect { x: next(60) - 15, y: next(60) - 15, w: 1 + next(30), h: 1 + next(30) };
                    let pixels = SharedMemory::create((rect.w * rect.h * 4) as usize).unwrap();
                    parts.push(Part {
                        rect,
                        pixels: Rc::new(Memory::Shared(pixels)),
                        alpha: next(2) == 0,
                        version: 0,
                        inlay: false,
                        changed: Area::default(),
                        window: ((0, 0), round + 1),
                        serial: 0,
                    });
                }
                2 if n > 0 => drop(parts.remove(next(n) as usize)),
                3 if n > 0 => {
                    let p = parts.remove(next(n) as usize);
                    parts.push(p);
                }
                4 if n > 0 => {
                    let p = &mut parts[next(n) as usize];
                    (p.rect.x, p.rect.y) = (next(60) - 15, next(60) - 15);
                }
                5.. if n > 0 => {
                    let p = &mut parts[next(n) as usize];
                    let (x, y) = (next(p.rect.w), next(p.rect.h));
                    let (w, h) = (1 + next(p.rect.w - x), 1 + next(p.rect.h - y));
                    let color = [0xff00_0000 | next(1 << 24) as u32, 0x8040_2010, 0][next(3) as usize];
                    let Memory::Shared(m) = &*p.pixels else { unreachable!() };
                    (y..y + h).for_each(|y| m.copy_in((y * p.rect.w + x) as usize, &vec![color; w as usize]));
                    let [x, y, w, h] = [x, y, w, h].map(|v| v as u32);
                    (p.version, p.changed) = (p.version + 1, Area { x, y, w, h });
                }
                _ => {}
            }
            often.update(&parts);
            once.draw(&parts);
            assert!(often.pixels == once.pixels, "round {round}");
        }
    }
}
