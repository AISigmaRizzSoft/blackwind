// SPDX-License-Identifier: MIT
//! The state of the server, and which code answers which request.
use crate::client::Client;
use crate::font::{self, Glyphs};
use crate::input::Input;
use crate::region::Region;
use crate::render::{GlyphSet, Picture};
use crate::surface::{Shared, Surface};
use crate::window::Window;
use crate::{color, draw::Gc, manage::Look};
use bw_native::Display;
use bwos::unix::SystemVMemory;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::rc::Rc;
use std::time::Instant;
use x11rb_protocol::protocol::{bigreq, xc_misc, xproto::*, Request};
use x11rb_protocol::x11_utils::{ExtInfoProvider, ExtensionInformation, RequestHeader, Serialize};

pub const ROOT: u32 = 0x100;
/// Ours, for the things that window managers announce with a window.
pub const MANAGER: u32 = 0x101;
pub const COLORMAP: u32 = 0x20;
pub const VISUAL: u32 = 0x21;
pub const VISUAL_ALPHA: u32 = 0x22;
/// Each app gets this many numbers for its windows and other things.
pub const ID_BITS: u32 = 21;
/// In units of four bytes. The largest image of a window has to fit.
pub const MAX_REQUEST: u32 = 64 << 20 >> 2;
/// Memory for the pixmaps of one app, in pixels.
const MAX_PIXELS: usize = 256 << 20;

/// An error that goes back to the app: its number, and what was wrong.
#[derive(Debug)]
pub struct Fail(pub u8, pub u32);
pub type Res<T = ()> = Result<T, Fail>;

pub const BAD_REQUEST: u8 = 1;
pub const BAD_VALUE: u8 = 2;
pub const BAD_WINDOW: u8 = 3;
pub const BAD_PIXMAP: u8 = 4;
pub const BAD_ATOM: u8 = 5;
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
const EXTENSIONS: [Extension; 7] = [
    extension(bigreq::X11_EXTENSION_NAME, 128, 0, 0),
    extension(xc_misc::X11_EXTENSION_NAME, 129, 0, 0),
    SHM,
    RENDER,
    XFIXES,
    SHAPE,
    RANDR,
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
    Font,
    Cursor,
    Colormap,
    Picture(Box<Picture>),
    GlyphSet(Rc<RefCell<GlyphSet>>),
    Region(Region),
    Memory(Rc<SystemVMemory>),
}

pub struct Selection {
    pub client: u32,
    pub window: u32,
    pub since: u32,
}

pub struct Server {
    pub clients: BTreeMap<u32, Client>,
    pub things: HashMap<u32, Thing>,
    pub windows: HashMap<u32, Window>,
    atoms: HashMap<Vec<u8>, u32>,
    atom_names: Vec<Vec<u8>>,
    pub selections: HashMap<u32, Selection>,
    /// Who wants to know about new owners: app, window, selection, which events.
    pub selection_watchers: Vec<(u32, u32, u32, u32)>,
    /// Who wants to know when the screen changes.
    pub screen_watchers: Vec<(u32, u32)>,
    pub glyphs: Glyphs,
    pub display: Display,
    pub input: Input,
    pub look: Look,
    pub screen: (u32, u32),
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
}

/// The parser makes room for as many things as a request says it has, before it
/// looks whether they are there. Few requests can say more than 65535.
fn honest(header: &RequestHeader, body: &[u8]) -> bool {
    let (at, size) = match (header.major_opcode, header.minor_opcode) {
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

impl Server {
    pub fn new(display: Display, screen: (u32, u32), input: Input, look: Look) -> Server {
        let mut s = Server {
            clients: BTreeMap::new(),
            things: HashMap::from([(COLORMAP, Thing::Colormap)]),
            windows: HashMap::new(),
            atoms: HashMap::new(),
            atom_names: vec![],
            selections: HashMap::new(),
            selection_watchers: vec![],
            screen_watchers: vec![],
            glyphs: Glyphs::load(),
            display,
            input,
            look,
            screen,
            started: Instant::now(),
            visible: Default::default(),
            slots: HashMap::new(),
            lost: None,
            leaving: vec![],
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
            Some(Thing::Pixmap(p)) => Ok(p.clone()),
            _ => Err(Fail(BAD_PIXMAP, id)),
        }
    }

    fn create_pixmap(&mut self, c: u32, r: CreatePixmapRequest) -> Res {
        self.drawable_depth(r.drawable)?;
        if r.width == 0 || r.height == 0 || ![1, 4, 8, 16, 24, 32].contains(&r.depth) {
            return Err(Fail(BAD_VALUE, r.depth as u32));
        }
        let size = r.width as usize * r.height as usize;
        let mine = self.things.iter().filter(|(id, _)| Self::owner(**id) == c);
        let used: usize = mine.map(|(_, t)| if let Thing::Pixmap(p) = t { p.borrow().pixels.len() } else { 0 }).sum();
        if used + size > MAX_PIXELS {
            return Err(Fail(BAD_ALLOC, 0));
        }
        let surface = Surface::new(r.width as i32, r.height as i32, r.depth);
        self.insert(c, r.pid, Thing::Pixmap(Rc::new(RefCell::new(surface))))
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
        if self.clients.remove(&c).is_none() {
            return;
        }
        self.drop_grabs(c);
        self.selection_watchers.retain(|w| w.0 != c);
        self.screen_watchers.retain(|w| w.0 != c);
        let gone: Vec<u32> = self.selections.iter().filter(|(_, s)| s.client == c).map(|(a, _)| *a).collect();
        gone.iter().for_each(|a| self.drop_selection(*a, 2));
        for w in self.windows.values_mut() {
            w.masks.remove(&c);
            w.shape_watchers.retain(|x| *x != c);
        }
        // Parents take their children along, so look again each time.
        let tops: Vec<u32> = self.windows.keys().copied().filter(|w| Self::owner(*w) == c).collect();
        for w in tops {
            if self.windows.contains_key(&w) {
                self.destroy(w);
            }
        }
        self.things.retain(|id, _| Self::owner(*id) != c);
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
        let Some(client) = self.clients.get_mut(&c) else { return };
        let mut bytes = event.into();
        // The one kind of event that has other things there.
        if bytes[0] & 0x7f != KEYMAP_NOTIFY_EVENT {
            bytes[2..4].copy_from_slice(&(client.sequence as u16).to_le_bytes());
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
        let id = |c| self.clients.get(&c).map(|c| (c.process, c.session));
        a == b || matches!((id(a), id(b)), (Some(x), Some(y)) if x.0 == y.0 || x.1 == y.1)
    }

    pub fn may_watch(&self, client: u32, window: u32) -> bool {
        let owner = Self::owner(window);
        owner == 0 || !self.clients.contains_key(&owner) || self.same_app(client, owner)
    }

    /// Whether an app may move a window, draw on it and so on: its own ones and
    /// what others have put into them.
    fn may_change(&self, client: u32, window: u32) -> bool {
        let may = |w: u32| Self::owner(w) != 0 && self.may_watch(client, w);
        window == ROOT || may(window) || self.up(window).into_iter().any(may)
    }

    /// The window that a request would change.
    fn touches(&self, request: &Request) -> Option<u32> {
        use Request as R;
        let id = match request {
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
            R::RenderCreatePicture(r) => r.drawable,
            R::ShapeRectangles(r) => r.destination_window,
            R::ShapeMask(r) => r.destination_window,
            R::ShapeCombine(r) => r.destination_window,
            R::ShapeOffset(r) => r.destination_window,
            R::XfixesSetWindowShapeRegion(r) => r.dest,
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
        let parsed =
            if honest(&header, body) { Request::parse(header, body, &mut vec![], &Extensions).ok() } else { None };
        let result = match parsed {
            Some(Request::Unknown(..)) => Err(Fail(BAD_REQUEST, 0)),
            Some(r) => match self.touches(&r).filter(|w| !self.may_change(c, *w)) {
                Some(w) => Err(Fail(BAD_ACCESS, w)),
                None => self.handle(c, r),
            },
            None => Err(Fail(BAD_LENGTH, 0)),
        };
        if let Err(Fail(code, value)) = result {
            // Core requests have other things where the minor number would be.
            let minor = if header.major_opcode >= 128 { header.minor_opcode as u16 } else { 0 };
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
            R::ChangeProperty(r) => self.change_property(r),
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
                let owner = self.selections.get(&r.selection).map_or(0, |s| s.window);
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
            R::ChangeActivePointerGrab(r) => {
                self.change_pointer_grab(c, r.event_mask.into());
                Ok(())
            }
            R::GrabKeyboard(r) => self.grab_keyboard(c, r),
            R::UngrabKeyboard(_) => {
                self.ungrab_keyboard(c);
                Ok(())
            }
            R::GrabKey(r) => self.grab_key(c, r),
            R::UngrabKey(r) => self.ungrab_key(c, r),
            R::QueryPointer(r) => self.query_pointer(c, r.window),
            R::GetMotionEvents(_) => {
                self.reply(c, GetMotionEventsReply { sequence: 0, length: 0, events: vec![] });
                Ok(())
            }
            R::TranslateCoordinates(r) => self.translate(c, r),
            R::SetInputFocus(r) => self.set_input_focus(c, r),
            R::GetInputFocus(_) => {
                let (focus, revert_to) = self.input.focus;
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
            R::GetScreenSaver(_) => {
                let (prefer_blanking, allow_exposures) = (Blanking::NOT_PREFERRED, Exposures::NOT_ALLOWED);
                let r = GetScreenSaverReply {
                    sequence: 0,
                    length: 0,
                    timeout: 0,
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
                self.insert(c, r.fid, Thing::Font)
            }
            R::CloseFont(r) => self.free(r.font, BAD_FONT, |t| matches!(t, Thing::Font)),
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
                if ![VISUAL, VISUAL_ALPHA].contains(&r.visual) {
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

            R::CreateCursor(r) => {
                self.pixmap(r.source)?;
                self.insert(c, r.cid, Thing::Cursor)
            }
            R::CreateGlyphCursor(r) => {
                self.check_font(r.source_font)?;
                self.insert(c, r.cid, Thing::Cursor)
            }
            R::FreeCursor(r) => self.free(r.cursor, 6, |t| matches!(t, Thing::Cursor)),
            R::QueryBestSize(r) => {
                self.reply(c, QueryBestSizeReply { sequence: 0, length: 0, width: r.width, height: r.height });
                Ok(())
            }

            R::QueryExtension(r) => {
                let found = EXTENSIONS.iter().find(|e| e.name.as_bytes() == &*r.name);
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
                let names = EXTENSIONS.iter().map(|e| Str { name: e.name.into() }).collect();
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
            | R::WarpPointer(_)
            | R::SetFontPath(_)
            | R::InstallColormap(_)
            | R::UninstallColormap(_)
            | R::FreeColors(_)
            | R::RecolorCursor(_)
            | R::ChangeKeyboardMapping(_)
            | R::ChangeKeyboardControl(_)
            | R::Bell(_)
            | R::ChangePointerControl(_)
            | R::SetScreenSaver(_)
            | R::ForceScreenSaver(_)
            | R::ChangeHosts(_)
            | R::SetAccessControl(_)
            | R::SetCloseDownMode(_)
            | R::NoOperation(_) => Ok(()),
            other => self.extension(c, other),
        }
    }

    fn check_font(&self, id: u32) -> Res {
        // A graphics context will do as well.
        let good = matches!(self.things.get(&id), Some(Thing::Font | Thing::Gc(_)));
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

    // Selections, which is how copy and paste works.

    /// `kind` is 0 for a new owner, 1 if the window is gone, 2 if the app is.
    fn announce_selection(&mut self, selection: u32, kind: u8) {
        let (owner, since) = self.selections.get(&selection).map_or((0, self.time()), |s| (s.window, s.since));
        let time = self.time();
        for (c, window, atom, mask) in self.selection_watchers.clone() {
            if atom == selection && mask & 1 << kind != 0 {
                let mut e = [0; 32];
                (e[0], e[1]) = (XFIXES.event, kind);
                for (i, v) in [window, owner, selection, time, since].into_iter().enumerate() {
                    e[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
                }
                self.event(c, e);
            }
        }
    }

    pub fn drop_selection(&mut self, selection: u32, kind: u8) {
        if self.selections.remove(&selection).is_some() {
            self.announce_selection(selection, kind);
        }
    }

    fn set_selection(&mut self, c: u32, r: SetSelectionOwnerRequest) -> Res {
        self.check_atom(r.selection)?;
        if r.owner != 0 {
            self.window(r.owner)?;
        }
        let (now, old) = (self.time(), self.selections.get(&r.selection));
        let since = if r.time == 0 { now } else { r.time };
        // Too late, or from the future. Time wraps around.
        let after = |a: u32, b: u32| a.wrapping_sub(b) as i32 > 0;
        if after(since, now) || old.is_some_and(|o| after(o.since, since)) || old.is_some_and(|o| o.client == 0) {
            return Ok(());
        }
        if let Some((client, owner)) = old.map(|o| (o.client, o.window)).filter(|o| o.0 != c || r.owner == 0) {
            let e = SelectionClearEvent {
                response_type: SELECTION_CLEAR_EVENT,
                sequence: 0,
                time: since,
                owner,
                selection: r.selection,
            };
            self.event(client, e);
        }
        if r.owner == 0 {
            self.selections.remove(&r.selection);
        } else {
            self.selections.insert(r.selection, Selection { client: c, window: r.owner, since });
        }
        self.announce_selection(r.selection, 0);
        Ok(())
    }

    fn convert_selection(&mut self, c: u32, r: ConvertSelectionRequest) -> Res {
        self.window(r.requestor)?;
        self.check_atom(r.selection)?;
        self.check_atom(r.target)?;
        match self.selections.get(&r.selection).filter(|s| s.client != 0) {
            Some(s) => {
                let e = SelectionRequestEvent {
                    response_type: SELECTION_REQUEST_EVENT,
                    sequence: 0,
                    time: r.time,
                    owner: s.window,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: r.property,
                };
                self.event(s.client, e);
            }
            None => {
                let e = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: r.time,
                    requestor: r.requestor,
                    selection: r.selection,
                    target: r.target,
                    property: 0,
                };
                self.event(c, e);
            }
        }
        Ok(())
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
