// SPDX-License-Identifier: MIT
//! The state of the server, and which code answers which request.
use crate::client::Client;
use crate::cursor::{Cursor, Pointer};
use crate::damage::Damage;
use crate::drag::Drag;
use crate::fake::Pressed;
use crate::font::{self, Glyphs};
use crate::glx::Glx;
use crate::gpu::Presenting;
use crate::hotkeys::Hotkeys;
use crate::input::Input;
use crate::keys::Keys;
use crate::region::Region;
use crate::render::{GlyphSet, Picture};
use crate::saver::Use;
use crate::selection::Selections;
use crate::surface::{Shared, Surface};
use crate::sync::{Alarm, Fence};
use crate::window::Window;
use crate::{color, draw::Gc, manage::Look};
use bw_abi::keep;
use bw_native::Display;
use bwos::gpu::RenderDevice;
use bwos::unix::{AppMemory, SystemVMemory};
use bwwm::monitors::Monitors;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::Instant;
use x11rb_protocol::protocol::{
    bigreq, composite, damage, dbe, dpms, ge, res, screensaver, sync, xc_misc, xinput, xkb, xproto::*, xtest, Request,
};
use x11rb_protocol::x11_utils::{ExtInfoProvider, ExtensionInformation, RequestHeader, Serialize, TryParse};

pub const ROOT: u32 = 0x100;
/// Ours, for the things that window managers announce with a window.
pub const MANAGER: u32 = 0x101;
/// Ours too: it asks apps for what other layers want, and drags things of other
/// layers.
pub const BRIDGE: u32 = 0x102;
pub const COLORMAP: u32 = 0x20;
pub const VISUAL: u32 = 0x21;
pub const VISUAL_ALPHA: u32 = 0x22;
/// The same as the first one, for OpenGL without a second buffer.
pub const VISUAL_SINGLE: u32 = 0x23;
/// All of them, with their depths.
pub const VISUALS: [(u8, u32); 3] = [(24, VISUAL), (32, VISUAL_ALPHA), (24, VISUAL_SINGLE)];
/// Each app gets this many numbers for its windows and other things.
pub const ID_BITS: u32 = 21;
/// In units of four bytes. The largest image of a window has to fit.
pub const MAX_REQUEST: u32 = 64 << 20 >> 2;
/// Memory for the pixmaps of one app, in pixels.
pub const MAX_PIXELS: usize = 256 << 20;

/// An error that goes back to the app: its number, and what was wrong.
#[derive(Debug)]
pub struct Fail(pub u8, pub u32);
pub type Res<T = ()> = Result<T, Fail>;

pub const BAD_REQUEST: u8 = 1;
pub const BAD_VALUE: u8 = 2;
pub const BAD_WINDOW: u8 = 3;
pub const BAD_PIXMAP: u8 = 4;
pub const BAD_ATOM: u8 = 5;
pub const BAD_CURSOR: u8 = 6;
pub const BAD_FONT: u8 = 7;
pub const BAD_MATCH: u8 = 8;
pub const BAD_DRAWABLE: u8 = 9;
pub const BAD_ACCESS: u8 = 10;
pub const BAD_ALLOC: u8 = 11;
pub const BAD_COLORMAP: u8 = 12;
pub const BAD_GC: u8 = 13;
pub const BAD_ID: u8 = 14;
pub const BAD_NAME: u8 = 15;
pub const BAD_LENGTH: u8 = 16;
pub const BAD_IMPLEMENTATION: u8 = 17;

pub struct Extension {
    pub name: &'static str,
    pub major: u8,
    pub event: u8,
    pub error: u8,
}

const fn extension(name: &'static str, major: u8, event: u8, error: u8) -> Extension {
    Extension { name, major, event, error }
}

pub const SHM: Extension = extension("MIT-SHM", 130, 65, 128);
pub const RENDER: Extension = extension("RENDER", 131, 0, 129);
pub const XFIXES: Extension = extension("XFIXES", 132, 66, 134);
pub const SHAPE: Extension = extension("SHAPE", 133, 64, 0);
pub const RANDR: Extension = extension("RANDR", 134, 68, 136);
pub const XINPUT: Extension = extension(xinput::X11_EXTENSION_NAME, 135, 70, 140);
pub const XKB: Extension = extension(xkb::X11_EXTENSION_NAME, 137, 90, 150);
pub const GLX: Extension = extension("GLX", 138, 95, 158);
const RES: Extension = extension(res::X11_EXTENSION_NAME, 139, 0, 0);
pub const SYNC: Extension = extension("SYNC", 140, 112, 172);
pub const DRI3: Extension = extension("DRI3", 141, 0, 0);
pub const PRESENT: Extension = extension("Present", 142, 0, 0);
pub const DAMAGE: Extension = extension(damage::X11_EXTENSION_NAME, 146, 114, 184);
pub const VIDMODE: Extension = extension("XFree86-VidModeExtension", 143, 0, 176);
pub const DOUBLE_BUFFER: Extension = extension(dbe::X11_EXTENSION_NAME, 150, 0, 185);
const XINERAMA: Extension = extension("XINERAMA", 144, 0, 0);
const GET_GEOMETRY: u8 = 19;
const EXTENSIONS: [Extension; 23] = [
    extension(bigreq::X11_EXTENSION_NAME, 128, 0, 0),
    extension(xc_misc::X11_EXTENSION_NAME, 129, 0, 0),
    SHM,
    RENDER,
    XFIXES,
    SHAPE,
    RANDR,
    extension(ge::X11_EXTENSION_NAME, 136, 0, 0),
    XINPUT,
    XKB,
    GLX,
    RES,
    SYNC,
    DRI3,
    PRESENT,
    VIDMODE,
    XINERAMA,
    extension(composite::X11_EXTENSION_NAME, 145, 0, 0),
    DAMAGE,
    extension(xtest::X11_EXTENSION_NAME, 147, 0, 0),
    extension(screensaver::X11_EXTENSION_NAME, 148, 115, 0),
    extension(dpms::X11_EXTENSION_NAME, 149, 0, 0),
    DOUBLE_BUFFER,
];

struct Extensions;

impl ExtInfoProvider for Extensions {
    fn get_from_major_opcode(&self, major: u8) -> Option<(&str, ExtensionInformation)> {
        let e = EXTENSIONS.iter().find(|e| e.major == major)?;
        Some((e.name, ExtensionInformation { major_opcode: e.major, first_event: e.event, first_error: e.error }))
    }
    // Only for reading answers.
    fn get_from_event_code(&self, _: u8) -> Option<(&str, ExtensionInformation)> {
        None
    }
    fn get_from_error_code(&self, _: u8) -> Option<(&str, ExtensionInformation)> {
        None
    }
}

/// Things that apps make, other than windows.
pub enum Thing {
    Pixmap(Shared),
    Gc(Box<Gc>),
    Font {
        cursors: bool,
    },
    Cursor(Cursor),
    Colormap,
    Picture(Box<Picture>),
    GlyphSet(Rc<RefCell<GlyphSet>>),
    Region(Region),
    Memory(Rc<SystemVMemory>),
    Glx(Glx),
    Fence(Fence),
    Counter(i64),
    Alarm(Box<Alarm>),
    Damage(Box<Damage>),
    /// Memory in a file, and whether we may write there.
    File(Rc<AppMemory>, bool),
    /// The second pixels of a window, and which one that is.
    Back(Shared, u32),
}

keep!(enum Thing { Pixmap(p), Gc(gc), Font { cursors }, Cursor(c), Colormap, Picture(p), GlyphSet(s), Region(r), Memory(m), Glx(g),
    Fence(f), Counter(n), Alarm(a), Damage(d), File(m, w), Back(p, w) });

pub struct Server {
    pub clients: BTreeMap<u32, Client>,
    pub things: HashMap<u32, Thing>,
    pub windows: HashMap<u32, Window>,
    atoms: HashMap<Vec<u8>, u32>,
    atom_names: Vec<Vec<u8>>,
    pub selections: Selections,
    pub drag: Drag,
    pub pointer: Pointer,
    /// Who wants to know when the screen changes.
    pub screen_watchers: Vec<(u32, u32)>,
    /// The same for single monitors, and which news about them.
    pub monitor_watchers: Vec<(u32, u32, u16)>,
    pub glyphs: Glyphs,
    pub display: Display,
    /// What the log says about apps. Once is enough.
    said: BTreeSet<String>,
    pub input: Input,
    pub look: Look,
    /// The size of everything, and what of it can be seen.
    pub screen: (u32, u32),
    pub monitors: Monitors,
    /// The same, while some of them are still being told.
    pub coming: Monitors,
    started: Instant,
    /// Visible parts of windows, until something changes. The flag is whether
    /// their children count as part of them.
    pub visible: RefCell<HashMap<(u32, bool), Rc<Region>>>,
    /// Which window a record of the compositor belongs to.
    pub slots: HashMap<u32, u32>,
    /// Set when the compositor can't be reached any more.
    pub lost: Option<io::Error>,
    /// Apps to disconnect.
    pub leaving: Vec<u32>,
    /// The graphics card for apps.
    pub device: Option<RenderDevice>,
    pub presenting: Presenting,
    /// All things of that kind.
    pub damages: Vec<u32>,
    /// Windows with second pixels.
    pub backs: Vec<(u32, Shared)>,
    /// Windows with pixels of their own that we put into others.
    pub composed: Vec<u32>,
    pub pressed: Pressed,
    pub used: Use,
    pub keys: Keys,
    pub hotkeys: Hotkeys,
}

keep!(
    struct Server {
        clients, things, windows, atoms, atom_names, selections, drag, pointer, screen_watchers, display, said,
        input, screen, monitors, coming, started, slots, leaving, device, presenting, damages = vec![],
        composed = vec![], pressed = vec![], used = Use::default(), keys = Keys::default(),
        hotkeys = Hotkeys::earlier(), monitor_watchers = vec![], backs = vec![]
    } new { glyphs: Glyphs::load(), look: Look::new(knight::Fonts::installed()), visible: Default::default(), lost: None }
);

/// The parser makes room for as many things as a request says it has, before it
/// looks whether they are there. Few requests can say more than 65535.
fn honest(header: &RequestHeader, body: &[u8]) -> bool {
    let (at, size) = match (header.major_opcode, header.minor_opcode) {
        // Nobody may do these anyway.
        (major, minor) if major == XINPUT.major => {
            return ![
                xinput::CHANGE_DEVICE_PROPERTY_REQUEST,
                xinput::XI_CHANGE_PROPERTY_REQUEST,
                xinput::XI_BARRIER_RELEASE_POINTER_REQUEST,
            ]
            .contains(&minor);
        }
        (major, res::QUERY_CLIENT_IDS_REQUEST) if major == RES.major => (0, 8),
        (major, res::QUERY_RESOURCE_BYTES_REQUEST) if major == RES.major => (4, 8),
        (major, dbe::SWAP_BUFFERS_REQUEST) if major == DOUBLE_BUFFER.major => (0, 8),
        (major, dbe::GET_VISUAL_INFO_REQUEST) if major == DOUBLE_BUFFER.major => (0, 4),
        (major, _) if major != RENDER.major => return true,
        (_, x11rb_protocol::protocol::render::ADD_GLYPHS_REQUEST) => (4, 16),
        (_, x11rb_protocol::protocol::render::CREATE_LINEAR_GRADIENT_REQUEST) => (20, 12),
        (_, x11rb_protocol::protocol::render::CREATE_RADIAL_GRADIENT_REQUEST) => (28, 12),
        (_, x11rb_protocol::protocol::render::CREATE_CONICAL_GRADIENT_REQUEST) => (16, 12),
        _ => return true,
    };
    let count = body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    count.is_some_and(|n| n as usize <= body.len() / size)
}

fn parse<'a>(header: RequestHeader, body: &'a [u8], handles: &mut Vec<OwnedFd>) -> Option<Request<'a>> {
    // The library never gets to the end of these two if they have two entries.
    match (header.major_opcode, header.minor_opcode) {
        (major, sync::AWAIT_REQUEST) if major == SYNC.major => {
            let wait_list = entries(body, 28)?.into();
            Some(Request::SyncAwait(sync::AwaitRequest { wait_list }))
        }
        (major, sync::AWAIT_FENCE_REQUEST) if major == SYNC.major => {
            let fence_list = entries(body, 4)?.into();
            Some(Request::SyncAwaitFence(sync::AwaitFenceRequest { fence_list }))
        }
        _ => Request::parse(header, body, handles, &Extensions).ok(),
    }
}

/// A list that has the whole request, whose entries have this many bytes.
fn entries<T: TryParse>(body: &[u8], size: usize) -> Option<Vec<T>> {
    let parts = body.chunks_exact(size);
    if !parts.remainder().is_empty() {
        return None;
    }
    parts.map(|p| T::try_parse(p).ok().map(|v| v.0)).collect()
}

impl Server {
    pub fn new(display: Display, monitors: Monitors, input: Input, look: Look, device: Option<RenderDevice>) -> Server {
        let (w, h) = monitors.around();
        let mut s = Server {
            clients: BTreeMap::new(),
            things: HashMap::from([(COLORMAP, Thing::Colormap)]),
            windows: HashMap::new(),
            atoms: HashMap::new(),
            atom_names: vec![],
            selections: Selections::default(),
            drag: Drag::default(),
            pointer: Pointer::default(),
            screen_watchers: vec![],
            monitor_watchers: vec![],
            glyphs: Glyphs::load(),
            display,
            said: BTreeSet::new(),
            input,
            look,
            screen: (w as u32, h as u32),
            coming: monitors.clone(),
            monitors,
            started: Instant::now(),
            visible: Default::default(),
            slots: HashMap::new(),
            lost: None,
            leaving: vec![],
            device,
            presenting: Presenting::default(),
            damages: vec![],
            backs: vec![],
            composed: vec![],
            pressed: vec![],
            used: Use::default(),
            keys: Keys::default(),
            hotkeys: Hotkeys::default(),
        };
        // The first ones have fixed numbers, counting from one.
        for name in PREDEFINED.split(' ') {
            s.atom(name);
        }
        s.set_up_root();
        s
    }

    /// Time in milliseconds, as events have it. Never zero, which means "now".
    pub fn time(&self) -> u32 {
        (self.started.elapsed().as_millis() as u32).wrapping_add(1).max(1)
    }

    /// Remember if talking to the compositor failed; the main loop stops then.
    pub fn sent<T>(&mut self, result: io::Result<T>) -> Option<T> {
        result.map_err(|e| self.lost.get_or_insert(e)).ok()
    }

    // Atoms.

    pub fn atom(&mut self, name: &str) -> u32 {
        self.intern(name.as_bytes(), false)
    }

    fn intern(&mut self, name: &[u8], only_if_there: bool) -> u32 {
        if let Some(a) = self.atoms.get(name) {
            return *a;
        }
        if only_if_there {
            return 0;
        }
        self.atom_names.push(name.into());
        let atom = self.atom_names.len() as u32;
        self.atoms.insert(name.into(), atom);
        atom
    }

    pub fn atom_name(&self, atom: u32) -> &[u8] {
        atom.checked_sub(1).and_then(|i| self.atom_names.get(i as usize)).map_or(b"", |n| n)
    }

    pub fn check_atom(&self, atom: u32) -> Res {
        if (1..=self.atom_names.len() as u32).contains(&atom) {
            Ok(())
        } else {
            Err(Fail(BAD_ATOM, atom))
        }
    }

    // Things.

    pub fn owner(id: u32) -> u32 {
        id >> ID_BITS
    }

    /// Check that an app may use this number for something new.
    pub fn check_new(&self, client: u32, id: u32) -> Res {
        let free = !self.things.contains_key(&id) && !self.windows.contains_key(&id);
        if Self::owner(id) == client && free {
            Ok(())
        } else {
            Err(Fail(BAD_ID, id))
        }
    }

    pub fn insert(&mut self, client: u32, id: u32, thing: Thing) -> Res {
        self.check_new(client, id)?;
        self.things.insert(id, thing);
        Ok(())
    }

    pub fn pixmap(&self, id: u32) -> Res<Shared> {
        match self.things.get(&id) {
            Some(Thing::Pixmap(p) | Thing::Back(p, _)) => Ok(p.clone()),
            _ => Err(Fail(BAD_PIXMAP, id)),
        }
    }

    fn create_pixmap(&mut self, c: u32, r: CreatePixmapRequest) -> Res {
        self.drawable_depth(r.drawable)?;
        self.new_pixmap(c, r.pid, r.width, r.height, r.depth)
    }

    /// How many an app has, besides those of its windows on the desktop.
    pub fn used_pixels(&self, c: u32) -> usize {
        let mine = self.things.iter().filter(|(id, _)| Self::owner(**id) == c);
        let pixels = |t: &Thing| if let Thing::Pixmap(p) | Thing::Back(p, _) = t { p.borrow().pixels.len() } else { 0 };
        let used: usize = mine.map(|(_, t)| pixels(t)).sum();
        let windows = self.windows.iter().filter(|(id, _)| Self::owner(**id) == c);
        used + windows.filter_map(|(_, w)| Some(w.offscreen.as_ref()?.borrow().pixels.len())).sum::<usize>()
    }

    pub fn new_pixmap(&mut self, c: u32, id: u32, width: u16, height: u16, depth: u8) -> Res {
        if width == 0 || height == 0 || ![1, 4, 8, 16, 24, 32].contains(&depth) {
            return Err(Fail(BAD_VALUE, depth as u32));
        }
        let size = width as usize * height as usize;
        if self.used_pixels(c) + size > MAX_PIXELS {
            return Err(Fail(BAD_ALLOC, 0));
        }
        let surface = Surface::new(width as i32, height as i32, depth);
        self.insert(c, id, Thing::Pixmap(Rc::new(RefCell::new(surface))))
    }

    /// Free something, if it is what the request is for.
    pub fn free(&mut self, id: u32, error: u8, right: impl Fn(&Thing) -> bool) -> Res {
        // Ours stay.
        if Self::owner(id) == 0 || !self.things.get(&id).is_some_and(right) {
            return Err(Fail(error, id));
        }
        self.things.remove(&id);
        Ok(())
    }

    /// An app is gone, and all that it made.
    pub fn remove_client(&mut self, c: u32) {
        if !self.clients.contains_key(&c) {
            return;
        }
        self.release_fakes(c);
        self.clients.remove(&c);
        self.forget_holder(c);
        // Its number will be for another one.
        self.used.permits.forget(c);
        self.drop_grabs(c);
        self.forget_transfers(c);
        self.forget_drag(c);
        self.forget_pointer(c);
        self.screen_watchers.retain(|w| w.0 != c);
        self.monitor_watchers.retain(|w| w.0 != c);
        self.presenting.forget(c);
        self.drop_selections(|s| s.client == c, 2);
        for w in self.windows.values_mut() {
            w.masks.remove(&c);
            w.input_masks.retain(|k, _| k.0 != c);
            w.shape_watchers.retain(|x| *x != c);
        }
        // Parents take their children along, so look again each time.
        let tops: Vec<u32> = self.windows.keys().copied().filter(|w| Self::owner(*w) == c).collect();
        for w in tops {
            if self.windows.contains_key(&w) {
                self.destroy(w);
            }
        }
        self.forget_redirects(c);
        self.things.retain(|id, _| Self::owner(*id) != c);
        self.drop_buffers();
        self.damages.retain(|id| Self::owner(*id) != c);
    }

    // Sending.

    /// Send an answer. This fills in the parts that all have.
    pub fn reply(&mut self, c: u32, answer: impl Serialize) {
        let mut bytes = Vec::new();
        answer.serialize_into(&mut bytes);
        self.reply_bytes(c, bytes);
    }

    pub fn reply_bytes(&mut self, c: u32, mut bytes: Vec<u8>) {
        let Some(client) = self.clients.get_mut(&c) else { return };
        bytes.resize(bytes.len().next_multiple_of(4).max(32), 0);
        bytes[2..4].copy_from_slice(&(client.sequence as u16).to_le_bytes());
        let more = (bytes.len() as u32 - 32) / 4;
        bytes[4..8].copy_from_slice(&more.to_le_bytes());
        client.output.extend(bytes);
    }

    pub fn event(&mut self, c: u32, event: impl Into<[u8; 32]>) {
        let group = self.group(c);
        let Some(client) = self.clients.get_mut(&c) else { return };
        let mut bytes = event.into();
        // The one kind of event that has other things there.
        if bytes[0] & 0x7f != KEYMAP_NOTIFY_EVENT {
            bytes[2..4].copy_from_slice(&(client.sequence as u16).to_le_bytes());
        }
        match bytes[0] {
            KEY_RELEASE_EVENT if self.input.repeating && client.keyboard.detectable => return,
            // The layout is next to the modifiers.
            KEY_PRESS_EVENT..=LEAVE_NOTIFY_EVENT => bytes[29] |= group << 5,
            _ => {}
        }
        client.output.extend(bytes);
    }

    /// Send an event to everybody who selected it on a window.
    pub fn tell(&mut self, window: u32, mask: EventMask, event: impl Into<[u8; 32]>) {
        let bytes = event.into();
        let Some(w) = self.windows.get(&window) else { return };
        let to: Vec<u32> = w.masks.iter().filter(|(_, m)| **m & u32::from(mask) != 0).map(|(c, _)| *c).collect();
        to.into_iter().for_each(|c| self.event(c, bytes));
    }

    /// Whether two connections belong to the same app. Others can't read each
    /// other's input or pixels.
    pub fn same_app(&self, a: u32, b: u32) -> bool {
        let both = (self.clients.get(&a), self.clients.get(&b));
        a == b || matches!(both, (Some(a), Some(b)) if a.is_same_app(b))
    }

    pub fn may_watch(&self, client: u32, window: u32) -> bool {
        let owner = Self::owner(window);
        owner == 0 || !self.clients.contains_key(&owner) || self.same_app(client, owner)
    }

    /// Whether an app may move a window, draw on it and so on: its own ones and
    /// what others have put into them.
    pub fn may_change(&self, client: u32, window: u32) -> bool {
        let may = |w: u32| Self::owner(w) != 0 && self.may_watch(client, w);
        window == ROOT || may(window) || self.up(window).into_iter().any(may)
    }

    /// The window that a request would change.
    fn touches(&self, request: &Request) -> Option<u32> {
        use Request as R;
        let id = match request {
            R::XinputXIChangeCursor(r) => r.window,
            R::DestroyWindow(r) => r.window,
            R::DestroySubwindows(r) => r.window,
            R::ReparentWindow(r) => r.window,
            R::MapWindow(r) => r.window,
            R::MapSubwindows(r) => r.window,
            R::UnmapWindow(r) => r.window,
            R::UnmapSubwindows(r) => r.window,
            R::ConfigureWindow(r) => r.window,
            // Watching is another matter.
            R::ChangeWindowAttributes(r) => {
                let a = &r.value_list;
                let look =
                    [a.background_pixmap, a.background_pixel, a.border_pixmap, a.border_pixel, a.colormap, a.cursor];
                let other = a.override_redirect.is_some() || a.do_not_propogate_mask.is_some();
                let gravity = a.bit_gravity.is_some() || a.win_gravity.is_some();
                if !other && !gravity && look.iter().all(|v| v.is_none()) {
                    return None;
                }
                r.window
            }
            // Others leave copied things in properties, but not titles.
            R::ChangeProperty(r) if self.is_hint(r.property) => r.window,
            R::DeleteProperty(r) if self.is_hint(r.property) => r.window,
            R::ClearArea(r) => r.window,
            R::CopyArea(r) => r.dst_drawable,
            R::CopyPlane(r) => r.dst_drawable,
            R::PolyPoint(r) => r.drawable,
            R::PolyLine(r) => r.drawable,
            R::PolySegment(r) => r.drawable,
            R::PolyRectangle(r) => r.drawable,
            R::PolyArc(r) => r.drawable,
            R::FillPoly(r) => r.drawable,
            R::PolyFillRectangle(r) => r.drawable,
            R::PolyFillArc(r) => r.drawable,
            R::PutImage(r) => r.drawable,
            R::PolyText8(r) => r.drawable,
            R::PolyText16(r) => r.drawable,
            R::ImageText8(r) => r.drawable,
            R::ImageText16(r) => r.drawable,
            R::ShmPutImage(r) => r.drawable,
            R::PresentPixmap(r) => r.window,
            R::RenderCreatePicture(r) => r.drawable,
            R::ShapeRectangles(r) => r.destination_window,
            R::ShapeMask(r) => r.destination_window,
            R::ShapeCombine(r) => r.destination_window,
            R::ShapeOffset(r) => r.destination_window,
            R::XfixesSetWindowShapeRegion(r) => r.dest,
            R::CompositeRedirectWindow(r) => r.window,
            R::CompositeRedirectSubwindows(r) => r.window,
            _ => return None,
        };
        self.windows.contains_key(&id).then_some(id)
    }

    /// Whether a property says something about the window to us.
    fn is_hint(&self, atom: u32) -> bool {
        let name = self.atom_name(atom);
        [&b"WM_"[..], b"_NET_WM_", b"_MOTIF_WM_", b"_GTK_FRAME_"].iter().any(|p| name.starts_with(p))
    }

    // Requests.

    /// Handle one request of an app. Errors are sent to it.
    pub fn request(&mut self, c: u32, header: RequestHeader, body: &[u8]) {
        self.fit_buffers();
        if header.major_opcode == GLX.major {
            let result = self.glx(c, header.minor_opcode, body);
            return self.finish(c, &header, result);
        }
        let mut handles = self.clients.get_mut(&c).map(|c| std::mem::take(&mut c.handles)).unwrap_or_default();
        let parsed = if honest(&header, body) { parse(header, body, &mut handles) } else { None };
        if let Some(client) = self.clients.get_mut(&c) {
            client.handles = handles;
        }
        let result = match parsed {
            // The parser doesn't know this one. We don't know what the keyboard
            // looks like, which is an answer of zeros.
            Some(Request::Unknown(..)) if (header.major_opcode, header.minor_opcode) == (XKB.major, GET_GEOMETRY) => {
                self.reply_bytes(c, vec![1, crate::xinput::KEYBOARD as u8]);
                Ok(())
            }
            Some(Request::Unknown(..)) => Err(Fail(BAD_REQUEST, 0)),
            Some(r) => match self.touches(&r).filter(|w| !self.may_change(c, *w)) {
                Some(w) => Err(Fail(BAD_ACCESS, w)),
                None => self.handle(c, r),
            },
            None => Err(Fail(BAD_LENGTH, 0)),
        };
        // Whatever comes next may look at it.
        self.compose();
        self.finish(c, &header, result);
    }

    /// Without a graphics card, there is nothing to share its memory with.
    fn extensions(&self) -> impl Iterator<Item = &'static Extension> {
        let card = self.device.is_some();
        EXTENSIONS.iter().filter(move |e| card || e.major != DRI3.major)
    }

    /// Note something that may be why an app doesn't work.
    pub fn say(&mut self, c: u32, what: String) {
        let Some(client) = self.clients.get(&c) else { return };
        let line = format!("{:?} {what}", client.name);
        // Some apps never stop making the same mistake, or new ones.
        if self.said.len() < 500 && self.said.insert(line.clone()) {
            eprintln!("x11: {line}");
        }
    }

    /// Tell an app what was wrong with a request.
    fn finish(&mut self, c: u32, header: &RequestHeader, result: Res) {
        if let Err(Fail(code, value)) = result {
            // Core requests have other things where the minor number would be.
            let minor = if header.major_opcode >= 128 { header.minor_opcode as u16 } else { 0 };
            self.say(c, format!("was refused {}.{minor} with error {code}", header.major_opcode));
            let mut e = [0; 32];
            e[1] = code;
            e[4..8].copy_from_slice(&value.to_le_bytes());
            e[8..10].copy_from_slice(&minor.to_le_bytes());
            e[10] = header.major_opcode;
            self.event(c, e);
        }
    }

    fn handle(&mut self, c: u32, request: Request) -> Res {
        use Request as R;
        match request {
            R::CreateWindow(r) => self.create_window(c, r),
            R::ChangeWindowAttributes(r) => self.change_attributes(c, r.window, &r.value_list),
            R::GetWindowAttributes(r) => self.get_attributes(c, r.window),
            R::DestroyWindow(r) => {
                self.window(r.window)?;
                if r.window != ROOT {
                    self.destroy(r.window);
                }
                Ok(())
            }
            R::DestroySubwindows(r) => {
                let children = self.window(r.window)?.children.clone();
                // Not everybody's.
                let mine = children.into_iter().filter(|w| r.window != ROOT || Self::owner(*w) == c);
                mine.for_each(|w| self.destroy(w));
                Ok(())
            }
            R::ReparentWindow(r) => self.reparent(r),
            R::MapWindow(r) => {
                self.window(r.window)?;
                self.map(r.window);
                Ok(())
            }
            R::MapSubwindows(r) => {
                let children = self.window(r.window)?.children.clone();
                let mine = children.into_iter().rev().filter(|w| self.may_change(c, *w)).collect::<Vec<_>>();
                mine.into_iter().for_each(|w| self.map(w));
                Ok(())
            }
            R::UnmapWindow(r) => {
                self.window(r.window)?;
                self.unmap(r.window);
                Ok(())
            }
            R::UnmapSubwindows(r) => {
                let children = self.window(r.window)?.children.clone();
                let mine = children.into_iter().filter(|w| self.may_change(c, *w)).collect::<Vec<_>>();
                mine.into_iter().for_each(|w| self.unmap(w));
                Ok(())
            }
            R::ConfigureWindow(r) => self.configure_window(r.window, &r.value_list),
            R::CirculateWindow(r) => self.window(r.window).map(drop),
            R::GetGeometry(r) => self.get_geometry(c, r.drawable),
            R::QueryTree(r) => {
                let w = self.window(r.window)?;
                let (parent, children) = (w.parent, w.children.clone());
                self.reply(c, QueryTreeReply { sequence: 0, length: 0, root: ROOT, parent, children });
                Ok(())
            }
            R::InternAtom(r) => {
                let atom = self.intern(&r.name, r.only_if_exists);
                self.reply(c, InternAtomReply { sequence: 0, length: 0, atom });
                Ok(())
            }
            R::GetAtomName(r) => {
                self.check_atom(r.atom)?;
                let name = self.atom_name(r.atom).to_vec();
                self.reply(c, GetAtomNameReply { sequence: 0, length: 0, name });
                Ok(())
            }
            R::ChangeProperty(r) => self.change_property(c, r),
            R::DeleteProperty(r) => {
                self.window(r.window)?;
                self.check_atom(r.property)?;
                self.delete_property(r.window, r.property);
                Ok(())
            }
            R::GetProperty(r) => self.get_property(c, r),
            R::ListProperties(r) => {
                let atoms = self.window(r.window)?.properties.keys().copied().collect();
                self.reply(c, ListPropertiesReply { sequence: 0, length: 0, atoms });
                Ok(())
            }
            R::RotateProperties(r) => self.rotate_properties(r),
            R::SetSelectionOwner(r) => self.set_selection(c, r),
            R::GetSelectionOwner(r) => {
                self.check_atom(r.selection)?;
                let owner = self.selections.owner(r.selection);
                self.reply(c, GetSelectionOwnerReply { sequence: 0, length: 0, owner });
                Ok(())
            }
            R::ConvertSelection(r) => self.convert_selection(c, r),
            R::SendEvent(r) => self.send_event(c, r),

            R::GrabPointer(r) => self.grab_pointer(c, r),
            R::UngrabPointer(_) => {
                self.ungrab_pointer(c);
                Ok(())
            }
            R::GrabButton(r) => self.grab_button(c, r),
            R::UngrabButton(r) => self.ungrab_button(c, r),
            R::ChangeActivePointerGrab(r) => self.change_pointer_grab(c, r.event_mask.into(), r.cursor),
            R::GrabKeyboard(r) => self.grab_keyboard(c, r),
            R::UngrabKeyboard(_) => {
                self.ungrab_keyboard(c);
                Ok(())
            }
            R::GrabKey(r) => self.grab_key(c, r),
            R::UngrabKey(r) => self.ungrab_key(c, r),
            R::WarpPointer(r) => self.warp_pointer(c, r),
            R::QueryPointer(r) => self.query_pointer(c, r.window),
            R::GetMotionEvents(_) => {
                self.reply(c, GetMotionEventsReply { sequence: 0, length: 0, events: vec![] });
                Ok(())
            }
            R::TranslateCoordinates(r) => self.translate(c, r),
            R::SetInputFocus(r) => self.set_input_focus(c, r),
            R::GetInputFocus(_) => {
                let crate::input::Focus(focus, revert_to) = self.input.focus;
                self.reply(c, GetInputFocusReply { revert_to, sequence: 0, length: 0, focus });
                Ok(())
            }
            R::QueryKeymap(_) => {
                let keys = self.keys_for(c);
                self.reply(c, QueryKeymapReply { sequence: 0, length: 0, keys });
                Ok(())
            }
            R::GetKeyboardMapping(r) => self.keyboard_mapping(c, r),
            R::GetModifierMapping(_) => {
                let keycodes = self.input.keymap.modifiers.concat();
                self.reply(c, GetModifierMappingReply { sequence: 0, length: 0, keycodes });
                Ok(())
            }
            R::GetPointerMapping(_) => {
                self.reply(c, GetPointerMappingReply { sequence: 0, length: 0, map: (1..=9).collect() });
                Ok(())
            }
            // The user decides about these, not an app. It is told that somebody
            // holds a key down, which is a possible answer.
            R::SetPointerMapping(_) => {
                self.reply(c, SetPointerMappingReply { status: MappingStatus::BUSY, sequence: 0, length: 0 });
                Ok(())
            }
            R::SetModifierMapping(_) => {
                self.reply(c, SetModifierMappingReply { status: MappingStatus::BUSY, sequence: 0, length: 0 });
                Ok(())
            }
            R::GetKeyboardControl(_) => {
                let auto_repeats = [0xff; 32];
                let global_auto_repeat = AutoRepeatMode::ON;
                self.reply(c, GetKeyboardControlReply { global_auto_repeat, auto_repeats, ..Default::default() });
                Ok(())
            }
            R::GetPointerControl(_) => {
                let (acceleration_numerator, acceleration_denominator) = (1, 1);
                let r =
                    GetPointerControlReply { acceleration_numerator, acceleration_denominator, ..Default::default() };
                self.reply(c, r);
                Ok(())
            }
            R::SetScreenSaver(r) => {
                self.set_saver(c, r.timeout);
                Ok(())
            }
            R::ForceScreenSaver(r) => {
                if r.mode == ScreenSaver::RESET {
                    self.reset_saver(c);
                }
                Ok(())
            }
            R::GetScreenSaver(_) => {
                let (prefer_blanking, allow_exposures) = (Blanking::NOT_PREFERRED, Exposures::NOT_ALLOWED);
                let r = GetScreenSaverReply {
                    sequence: 0,
                    length: 0,
                    timeout: self.saver_timeout(c),
                    interval: 0,
                    prefer_blanking,
                    allow_exposures,
                };
                self.reply(c, r);
                Ok(())
            }

            R::OpenFont(r) => {
                if !font::exists(&r.name) {
                    return Err(Fail(BAD_NAME, 0));
                }
                self.insert(c, r.fid, Thing::Font { cursors: r.name.eq_ignore_ascii_case(b"cursor") })
            }
            R::CloseFont(r) => self.free(r.font, BAD_FONT, |t| matches!(t, Thing::Font { .. })),
            R::QueryFont(r) => {
                self.check_font(r.font)?;
                self.reply(c, self.font_info());
                Ok(())
            }
            R::QueryTextExtents(r) => {
                self.check_font(r.font)?;
                // One more than there is, if the length is odd.
                let length = r.string.len() as i32;
                let (font_ascent, font_descent) = (font::ASCENT as i16, font::DESCENT as i16);
                let overall_width = length * font::WIDTH;
                let r = QueryTextExtentsReply {
                    font_ascent,
                    font_descent,
                    overall_ascent: font_ascent,
                    overall_descent: font_descent,
                    overall_width,
                    overall_right: overall_width,
                    ..Default::default()
                };
                self.reply(c, r);
                Ok(())
            }
            R::ListFonts(r) => {
                let names = font::list(&r.pattern).into_iter().take(r.max_names as usize);
                let names = names.map(|n| Str { name: n.into_bytes() }).collect();
                self.reply(c, ListFontsReply { sequence: 0, length: 0, names });
                Ok(())
            }
            R::ListFontsWithInfo(r) => {
                let f = self.font_info();
                for name in font::list(&r.pattern).into_iter().take(r.max_names as usize) {
                    let r = ListFontsWithInfoReply {
                        sequence: 0,
                        length: 0,
                        min_bounds: f.min_bounds,
                        max_bounds: f.max_bounds,
                        min_char_or_byte2: f.min_char_or_byte2,
                        max_char_or_byte2: f.max_char_or_byte2,
                        default_char: f.default_char,
                        draw_direction: f.draw_direction,
                        min_byte1: f.min_byte1,
                        max_byte1: f.max_byte1,
                        all_chars_exist: f.all_chars_exist,
                        font_ascent: f.font_ascent,
                        font_descent: f.font_descent,
                        replies_hint: 0,
                        properties: vec![],
                        name: name.into_bytes(),
                    };
                    self.reply(c, r);
                }
                // The end of the list is an answer without a name.
                let mut end = vec![0; 60];
                end[0] = 1;
                self.reply_bytes(c, end);
                Ok(())
            }
            R::GetFontPath(_) => {
                self.reply(c, GetFontPathReply { sequence: 0, length: 0, path: vec![] });
                Ok(())
            }

            R::CreatePixmap(r) => self.create_pixmap(c, r),
            R::FreePixmap(r) => self.free(r.pixmap, BAD_PIXMAP, |t| matches!(t, Thing::Pixmap(_))),
            R::CreateGC(r) => self.create_gc(c, r),
            R::ChangeGC(r) => self.change_gc(r),
            R::CopyGC(r) => self.copy_gc(r),
            R::SetDashes(r) => self.set_dashes(r),
            R::SetClipRectangles(r) => self.set_clip(r),
            R::FreeGC(r) => self.free(r.gc, BAD_GC, |t| matches!(t, Thing::Gc(_))),
            R::ClearArea(r) => self.clear_area(r),
            R::CopyArea(r) => self.copy_area(c, r),
            R::CopyPlane(r) => self.copy_plane(c, r),
            R::PolyPoint(r) => self.poly_point(r),
            R::PolyLine(r) => self.poly_line(r),
            R::PolySegment(r) => self.poly_segment(r),
            R::PolyRectangle(r) => self.poly_rectangle(r),
            R::PolyArc(r) => self.poly_arc(r),
            R::FillPoly(r) => self.fill_poly(r),
            R::PolyFillRectangle(r) => self.fill_rectangles(r),
            R::PolyFillArc(r) => self.fill_arcs(r),
            R::PutImage(r) => self.put_image(r),
            R::GetImage(r) => self.get_image(c, r),
            R::PolyText8(r) => self.poly_text(r.drawable, r.gc, r.x, r.y, &r.items, 1),
            R::PolyText16(r) => self.poly_text(r.drawable, r.gc, r.x, r.y, &r.items, 2),
            R::ImageText8(r) => {
                let text: Vec<u16> = r.string.iter().map(|b| *b as u16).collect();
                self.image_text(r.drawable, r.gc, r.x, r.y, &text)
            }
            R::ImageText16(r) => {
                let text: Vec<u16> = r.string.iter().map(|c| u16::from_be_bytes([c.byte1, c.byte2])).collect();
                self.image_text(r.drawable, r.gc, r.x, r.y, &text)
            }

            R::CreateColormap(r) => {
                self.window(r.window)?;
                if !VISUALS.iter().any(|v| v.1 == r.visual) {
                    return Err(Fail(BAD_MATCH, r.visual));
                }
                self.insert(c, r.mid, Thing::Colormap)
            }
            R::FreeColormap(r) if r.cmap == COLORMAP => Ok(()),
            R::FreeColormap(r) => self.free(r.cmap, BAD_COLORMAP, |t| matches!(t, Thing::Colormap)),
            R::CopyColormapAndFree(r) => {
                self.check_colormap(r.src_cmap)?;
                self.insert(c, r.mid, Thing::Colormap)
            }
            R::ListInstalledColormaps(r) => {
                self.window(r.window)?;
                self.reply(c, ListInstalledColormapsReply { sequence: 0, length: 0, cmaps: vec![COLORMAP] });
                Ok(())
            }
            R::AllocColor(r) => {
                self.check_colormap(r.cmap)?;
                let wide = |v: u16| (v >> 8) * 0x101;
                let (red, green, blue) = (wide(r.red), wide(r.green), wide(r.blue));
                let pixel = color::pixel([red, green, blue]);
                self.reply(c, AllocColorReply { sequence: 0, length: 0, red, green, blue, pixel });
                Ok(())
            }
            R::AllocNamedColor(r) => {
                self.check_colormap(r.cmap)?;
                let [red, green, blue] = color::named(&r.name).ok_or(Fail(BAD_NAME, 0))?;
                let r = AllocNamedColorReply {
                    pixel: color::pixel([red, green, blue]),
                    exact_red: red,
                    exact_green: green,
                    exact_blue: blue,
                    visual_red: red,
                    visual_green: green,
                    visual_blue: blue,
                    ..Default::default()
                };
                self.reply(c, r);
                Ok(())
            }
            R::LookupColor(r) => {
                self.check_colormap(r.cmap)?;
                let [red, green, blue] = color::named(&r.name).ok_or(Fail(BAD_NAME, 0))?;
                let r = LookupColorReply {
                    exact_red: red,
                    exact_green: green,
                    exact_blue: blue,
                    visual_red: red,
                    visual_green: green,
                    visual_blue: blue,
                    ..Default::default()
                };
                self.reply(c, r);
                Ok(())
            }
            R::QueryColors(r) => {
                self.check_colormap(r.cmap)?;
                let wide = |p: u32, shift: u32| (p >> shift & 255) as u16 * 0x101;
                let rgb = |p: &u32| Rgb { red: wide(*p, 16), green: wide(*p, 8), blue: wide(*p, 0) };
                let colors = r.pixels.iter().map(rgb).collect();
                self.reply(c, QueryColorsReply { sequence: 0, length: 0, colors });
                Ok(())
            }
            // Colors can't be changed with the visuals we have.
            R::AllocColorCells(_) | R::AllocColorPlanes(_) => Err(Fail(BAD_ALLOC, 0)),
            R::StoreColors(_) | R::StoreNamedColor(_) => Err(Fail(BAD_ACCESS, 0)),

            R::CreateCursor(r) => self.create_cursor(c, r),
            R::CreateGlyphCursor(r) => self.create_glyph_cursor(c, r),
            R::FreeCursor(r) => self.free(r.cursor, BAD_CURSOR, |t| matches!(t, Thing::Cursor(_))),
            R::QueryBestSize(r) => {
                self.reply(c, QueryBestSizeReply { sequence: 0, length: 0, width: r.width, height: r.height });
                Ok(())
            }

            R::QueryExtension(r) => {
                let found = self.extensions().find(|e| e.name.as_bytes() == &*r.name);
                if found.is_none() {
                    let name = String::from_utf8_lossy(&r.name[..r.name.len().min(40)]).into_owned();
                    self.say(c, format!("looked for {name:?}, which we don't have"));
                }
                let reply = found.map_or(Default::default(), |e| QueryExtensionReply {
                    present: true,
                    major_opcode: e.major,
                    first_event: e.event,
                    first_error: e.error,
                    ..Default::default()
                });
                self.reply(c, reply);
                Ok(())
            }
            R::ListExtensions(_) => {
                let names = self.extensions().map(|e| Str { name: e.name.into() }).collect();
                self.reply(c, ListExtensionsReply { sequence: 0, length: 0, names });
                Ok(())
            }
            R::ListHosts(_) => {
                self.reply(c, ListHostsReply { mode: AccessControl::ENABLE, sequence: 0, length: 0, hosts: vec![] });
                Ok(())
            }
            R::KillClient(r) => {
                let owner = Self::owner(r.resource);
                if owner != 0 && self.clients.contains_key(&owner) && self.same_app(c, owner) {
                    self.leaving.push(owner);
                }
                Ok(())
            }
            // Nothing to do for these here: we don't keep things of apps that
            // are gone, and settings of devices belong to the user.
            R::ChangeSaveSet(_)
            | R::AllowEvents(_)
            | R::GrabServer(_)
            | R::UngrabServer(_)
            | R::SetFontPath(_)
            | R::InstallColormap(_)
            | R::UninstallColormap(_)
            | R::FreeColors(_)
            | R::RecolorCursor(_)
            | R::ChangeKeyboardMapping(_)
            | R::ChangeKeyboardControl(_)
            | R::Bell(_)
            | R::ChangePointerControl(_)
            | R::ChangeHosts(_)
            | R::SetAccessControl(_)
            | R::SetCloseDownMode(_)
            | R::NoOperation(_) => Ok(()),
            other => self.sync_request(c, other),
        }
    }

    pub fn check_font(&self, id: u32) -> Res {
        // A graphics context will do as well.
        let good = matches!(self.things.get(&id), Some(Thing::Font { .. } | Thing::Gc(_)));
        if good {
            Ok(())
        } else {
            Err(Fail(BAD_FONT, id))
        }
    }

    fn check_colormap(&self, id: u32) -> Res {
        let good = matches!(self.things.get(&id), Some(Thing::Colormap));
        if good {
            Ok(())
        } else {
            Err(Fail(BAD_COLORMAP, id))
        }
    }

    fn font_info(&self) -> QueryFontReply {
        let all = Charinfo {
            left_side_bearing: 0,
            right_side_bearing: font::WIDTH as i16,
            character_width: font::WIDTH as i16,
            ascent: font::ASCENT as i16,
            descent: font::DESCENT as i16,
            attributes: 0,
        };
        QueryFontReply {
            sequence: 0,
            length: 0,
            min_bounds: all,
            max_bounds: all,
            min_char_or_byte2: 0,
            max_char_or_byte2: 255,
            default_char: 0,
            draw_direction: FontDraw::LEFT_TO_RIGHT,
            min_byte1: 0,
            max_byte1: 255,
            all_chars_exist: true,
            font_ascent: all.ascent,
            font_descent: all.descent,
            properties: vec![],
            // None means that all are like the bounds.
            char_infos: vec![],
        }
    }
}

const PREDEFINED: &str =
    "PRIMARY SECONDARY ARC ATOM BITMAP CARDINAL COLORMAP CURSOR CUT_BUFFER0 CUT_BUFFER1 CUT_BUFFER2 \
CUT_BUFFER3 CUT_BUFFER4 CUT_BUFFER5 CUT_BUFFER6 CUT_BUFFER7 DRAWABLE FONT INTEGER PIXMAP POINT RECTANGLE \
RESOURCE_MANAGER RGB_COLOR_MAP RGB_BEST_MAP RGB_BLUE_MAP RGB_DEFAULT_MAP RGB_GRAY_MAP RGB_GREEN_MAP RGB_RED_MAP \
STRING VISUALID WINDOW WM_COMMAND WM_HINTS WM_CLIENT_MACHINE WM_ICON_NAME WM_ICON_SIZE WM_NAME WM_NORMAL_HINTS \
WM_SIZE_HINTS WM_ZOOM_HINTS MIN_SPACE NORM_SPACE MAX_SPACE END_SPACE SUPERSCRIPT_X SUPERSCRIPT_Y SUBSCRIPT_X \
SUBSCRIPT_Y UNDERLINE_POSITION UNDERLINE_THICKNESS STRIKEOUT_ASCENT STRIKEOUT_DESCENT ITALIC_ANGLE X_HEIGHT QUAD_WIDTH \
WEIGHT POINT_SIZE RESOLUTION COPYRIGHT NOTICE FONT_NAME FAMILY_NAME FULL_NAME CAP_HEIGHT WM_CLASS WM_TRANSIENT_FOR";
