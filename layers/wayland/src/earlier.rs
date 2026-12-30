// SPDX-License-Identifier: MIT
//! Going on as the next version, with all apps.
//!
//! What we know about windows and the like is handed over as in other programs. But the connections belong to a library
//! that doesn't let us see into them or make one that isn't new. So the next version gives it a new connection for each
//! app, and plays an app that asks for all the objects that the real one has, with the same numbers. Only then is the
//! socket of the real app put in that place:
//!
//! - The library gets the socket of the app, and waits for it from then on.
//! - Another socket goes in its place, by the same number. The library reads only when we say so.
//! - The other end of that asks for the objects. A global for each kind of object makes any of them, in any version.
//! - The real socket goes back in its place, with all that the app has sent meanwhile.
//!
//! What the library has read or not sent yet would be lost. It always reads whole requests, since apps send
//! them that way. If it has something to send that an app doesn't take, there is no update.
use crate::{
    activation, awake, clipboard, cursor, decoration, gestures, gpu, icon, idle, keys, output, pointer, positioner,
    presentation, seat, shell, surface, typing, view,
};
use crate::{App, Id, State};
use bw_abi::{field, In, Keep, Out, State as Written};
use bwos::unix::replace;
use bwwm::monitors::Monitors;
use bwwm::Client;
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::ExtDataControlDeviceV1, ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1, ext_data_control_source_v1::ExtDataControlSourceV1,
};
use wayland_protocols::ext::idle_notify::v1::server::{
    ext_idle_notification_v1::ExtIdleNotificationV1, ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::WpFractionalScaleV1,
};
use wayland_protocols::wp::idle_inhibit::zv1::server::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::server::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::pointer_constraints::zv1::server::{
    zwp_confined_pointer_v1::ZwpConfinedPointerV1, zwp_locked_pointer_v1::ZwpLockedPointerV1,
    zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
};
use wayland_protocols::wp::pointer_gestures::zv1::server::{
    zwp_pointer_gesture_hold_v1::ZwpPointerGestureHoldV1, zwp_pointer_gesture_pinch_v1::ZwpPointerGesturePinchV1,
    zwp_pointer_gesture_swipe_v1::ZwpPointerGestureSwipeV1, zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};
use wayland_protocols::wp::presentation_time::server::{
    wp_presentation::WpPresentation, wp_presentation_feedback::WpPresentationFeedback,
};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};
use wayland_protocols::wp::relative_pointer::zv1::server::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, zwp_relative_pointer_v1::ZwpRelativePointerV1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::server::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::text_input::zv3::server::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3, zwp_text_input_v3::ZwpTextInputV3,
};
use wayland_protocols::wp::viewporter::server::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::XdgActivationTokenV1, xdg_activation_v1::XdgActivationV1,
};
use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
};
use wayland_protocols::xdg::shell::server::{
    xdg_popup::XdgPopup, xdg_positioner::XdgPositioner, xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel,
    xdg_wm_base::XdgWmBase,
};
use wayland_protocols::xdg::toplevel_icon::v1::server::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1,
};
use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1, zxdg_output_v1::ZxdgOutputV1,
};
use wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2, zwp_input_method_v2::ZwpInputMethodV2,
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_server::backend::{ClientId, GlobalId, ObjectId};
use wayland_server::protocol::{
    wl_buffer::WlBuffer, wl_callback::WlCallback, wl_compositor::WlCompositor, wl_data_device::WlDataDevice,
    wl_data_device_manager::WlDataDeviceManager, wl_data_offer::WlDataOffer, wl_data_source::WlDataSource,
    wl_keyboard::WlKeyboard, wl_output::WlOutput, wl_pointer::WlPointer, wl_region::WlRegion, wl_seat::WlSeat,
    wl_shm::WlShm, wl_shm_pool::WlShmPool, wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_server::{Client as Connection, DataInit, Display, DisplayHandle, GlobalDispatch, New, Resource};

type Res<T> = std::result::Result<T, String>;

// Globals: what apps can ask for from the start. They know them by the order in which they were made.

/// What one is called, and how to make it. The number says which one, if there are several.
pub type Globals = &'static [(&'static str, fn(&DisplayHandle, usize) -> GlobalId)];

/// Without monitors, which come and go.
const FIXED: [Globals; 18] = [
    surface::GLOBALS,
    shell::GLOBALS,
    seat::GLOBALS,
    clipboard::GLOBALS,
    cursor::GLOBALS,
    gpu::GLOBALS,
    icon::GLOBALS,
    view::GLOBALS,
    output::OTHERS,
    activation::GLOBALS,
    presentation::GLOBALS,
    decoration::GLOBALS,
    pointer::GLOBALS,
    gestures::GLOBALS,
    awake::GLOBALS,
    idle::GLOBALS,
    keys::GLOBALS,
    typing::GLOBALS,
];

pub struct Global {
    name: String,
    number: usize,
    /// No new app sees it otherwise. But it may be on its way to one, for which it must not be an error to use it.
    on: bool,
    id: GlobalId,
}

impl State {
    pub fn count_globals(&self, name: &str) -> usize {
        self.globals.iter().filter(|g| g.name == name && g.on).count()
    }

    /// Does nothing for a name that isn't in one of the lists.
    pub fn add_global(&mut self, name: &str, number: usize) {
        let make = FIXED.iter().chain([&output::GLOBALS]).flat_map(|l| l.iter()).find(|g| g.0 == name);
        if let Some((_, make)) = make {
            let id = make(&self.display, number);
            self.globals.push(Global { name: name.into(), number, on: true, id });
        }
    }

    pub fn end_global(&mut self, name: &str, number: usize) {
        if let Some(g) = self.globals.iter_mut().find(|g| g.name == name && g.number == number && g.on) {
            g.on = false;
            self.display.disable_global::<State>(g.id.clone());
        }
    }

    /// At the start, and what is new after an update.
    pub fn add_missing_globals(&mut self) {
        for (name, _) in FIXED.iter().flat_map(|l| l.iter()) {
            let can = match *name {
                gpu::NAME => self.card.is_some(),
                _ => true,
            };
            if can && self.count_globals(name) == 0 {
                self.add_global(name, 0);
            }
        }
    }
}

// References to objects of apps.

thread_local! {
    /// The apps while an earlier version's state is read.
    static APPS: RefCell<Option<(DisplayHandle, BTreeMap<u32, Connection>)>> = const { RefCell::new(None) };
}

/// For something that an app has. It may be gone already.
pub mod object {
    use super::*;

    pub fn write<I: Resource>(object: &I, out: &mut Out) -> Written {
        // They are kept by the library as long as the app has them.
        let app = App::of(object).filter(|_| object.is_alive());
        app.map(|app| (app, object.id().protocol_id())).write(out)
    }

    pub fn read<I: Resource + 'static>(state: &Written, from: &mut In) -> Res<I> {
        let place: Option<(u32, u32)> = Keep::read(state, from)?;
        APPS.with_borrow(|apps| {
            let (display, apps) = apps.as_ref().ok_or("there are no apps yet")?;
            let Some((app, id)) = place else {
                return I::from_id(display, ObjectId::null()).map_err(|e| e.to_string());
            };
            let app = apps.get(&app).ok_or(format!("app {app} is missing"))?;
            app.object_from_protocol_id(display, id).map_err(|_| format!("{} {id} is missing", I::interface().name))
        })
    }
}

pub mod maybe {
    use super::*;

    pub fn write<I: Resource>(object: &Option<I>, out: &mut Out) -> Written {
        Written::List(object.iter().map(|o| super::object::write(o, out)).collect())
    }

    pub fn read<I: Resource + 'static>(state: &Written, from: &mut In) -> Res<Option<I>> {
        state.list()?.first().map(|o| super::object::read(o, from)).transpose()
    }
}

/// For what a surface shows next: that may be nothing, too.
pub mod attached {
    use super::*;

    pub fn write<I: Resource>(object: &Option<Option<I>>, out: &mut Out) -> Written {
        Written::List(object.iter().map(|o| maybe::write(o, out)).collect())
    }

    pub fn read<I: Resource + 'static>(state: &Written, from: &mut In) -> Res<Option<Option<I>>> {
        state.list()?.first().map(|o| maybe::read(o, from)).transpose()
    }
}

/// Those that are gone are left out.
pub mod objects {
    use super::*;

    pub fn write<I: Resource>(objects: &[I], out: &mut Out) -> Written {
        Written::List(objects.iter().filter(|o| o.is_alive()).map(|o| super::object::write(o, out)).collect())
    }

    pub fn read<I: Resource + 'static>(state: &Written, from: &mut In) -> Res<Vec<I>> {
        state.list()?.iter().map(|o| super::object::read(o, from)).collect()
    }
}

// The objects themselves.

/// Marks the globals that make the objects of an earlier version again.
struct Again;

/// The kinds of objects that apps have, and what we know about each.
macro_rules! kinds {
    ($($kind:ident: $about:ty,)*) => {
        /// What we know about an object. None if we don't know any of that kind.
        fn about(display: &DisplayHandle, app: &Connection, kind: &str, id: u32, out: &mut Out) -> Option<Written> {
            $(if kind == $kind::interface().name {
                let object: $kind = app.object_from_protocol_id(display, id).ok()?;
                return Some(object.data::<$about>()?.write(out));
            })*
            None
        }

        fn read_about(kind: &str, state: &Written, from: &mut In) -> Res<Box<dyn Any + Send>> {
            $(if kind == $kind::interface().name {
                return Ok(Box::new(<$about>::read(state, from)?));
            })*
            Err(format!("{kind} is unknown"))
        }

        fn makers(display: &DisplayHandle) -> Vec<(&'static str, u32, GlobalId)> {
            vec![$((
                $kind::interface().name,
                $kind::interface().version,
                display.create_global::<State, $kind, Again>($kind::interface().version, Again),
            )),*]
        }

        $(impl GlobalDispatch<$kind, Again> for State {
            fn bind(
                state: &mut Self,
                _: &DisplayHandle,
                _: &Connection,
                new: New<$kind>,
                _: &Again,
                init: &mut DataInit<'_, Self>,
            ) {
                let about = state.again.take().and_then(|a| a.downcast::<$about>().ok());
                init.init(new, *about.expect("`Stand` has set this for the same kind"));
            }
        })*
    };
}
kinds! {
    WlCompositor: (),
    WlSubcompositor: (),
    WlShm: (),
    WlSurface: Id,
    WlRegion: Mutex<surface::Region>,
    WlSubsurface: Id,
    WlCallback: (),
    WlShmPool: Arc<surface::Pool>,
    WlBuffer: surface::BufferInfo,
    WlSeat: (),
    WlPointer: (),
    WlKeyboard: (),
    WlOutput: usize,
    WlDataDeviceManager: (),
    WlDataDevice: (),
    WlDataSource: Mutex<clipboard::Types>,
    WlDataOffer: Mutex<clipboard::Answer>,
    ZwpPrimarySelectionDeviceManagerV1: (),
    ZwpPrimarySelectionDeviceV1: (),
    ZwpPrimarySelectionSourceV1: Mutex<clipboard::Types>,
    ZwpPrimarySelectionOfferV1: u32,
    ExtDataControlManagerV1: (),
    ExtDataControlDeviceV1: (),
    ExtDataControlSourceV1: Mutex<clipboard::Types>,
    ExtDataControlOfferV1: u32,
    XdgWmBase: (),
    XdgPositioner: Mutex<positioner::Placement>,
    XdgSurface: Id,
    XdgToplevel: Id,
    XdgPopup: Id,
    ZwpLinuxDmabufV1: (),
    ZwpLinuxDmabufFeedbackV1: (),
    ZwpLinuxBufferParamsV1: Mutex<gpu::Parts>,
    WpCursorShapeManagerV1: (),
    WpCursorShapeDeviceV1: cursor::Device,
    XdgToplevelIconManagerV1: (),
    XdgToplevelIconV1: Mutex<icon::Icon>,
    WpViewporter: (),
    WpViewport: Id,
    WpFractionalScaleManagerV1: (),
    WpFractionalScaleV1: (),
    WpSinglePixelBufferManagerV1: (),
    ZxdgOutputManagerV1: (),
    ZxdgOutputV1: usize,
    XdgActivationV1: (),
    XdgActivationTokenV1: Mutex<bool>,
    ZxdgDecorationManagerV1: (),
    ZxdgToplevelDecorationV1: Id,
    ZwpRelativePointerManagerV1: (),
    ZwpRelativePointerV1: (),
    ZwpPointerConstraintsV1: (),
    ZwpLockedPointerV1: (),
    ZwpConfinedPointerV1: (),
    ZwpPointerGesturesV1: (),
    ZwpPointerGestureSwipeV1: (),
    ZwpPointerGesturePinchV1: (),
    ZwpPointerGestureHoldV1: (),
    WpPresentation: (),
    WpPresentationFeedback: (),
    ZwpIdleInhibitManagerV1: (),
    ZwpIdleInhibitorV1: Id,
    ExtIdleNotifierV1: (),
    ExtIdleNotificationV1: (),
    ZwpKeyboardShortcutsInhibitManagerV1: (),
    ZwpKeyboardShortcutsInhibitorV1: (),
    ZwpTextInputManagerV3: (),
    ZwpTextInputV3: (),
    ZwpInputMethodManagerV2: (),
    ZwpInputMethodV2: (),
    ZwpInputMethodKeyboardGrabV2: (),
    ZwpInputPopupSurfaceV2: Id,
    ZwpVirtualKeyboardManagerV1: (),
    ZwpVirtualKeyboardV1: u32,
}

/// The first object of each app, which is always there.
const DISPLAY: u32 = 1;
const REGISTRY: &str = "wl_registry";
/// Numbers from here on are for what we make.
const OURS: u32 = 0xff00_0000;
/// Apps use numbers again, and the library only takes those up to the highest one so far. It doesn't tell which one that
/// was, so there are at least this many.
const NUMBERS: u32 = 1 << 14;

/// An object of an app: kind, number, version, and what we know about it.
type Object = (String, u32, u32, Written);

fn write_app(display: &DisplayHandle, app: &Connection, out: &mut Out) -> Res<Written> {
    let mut ids = vec![];
    let backend = display.backend_handle();
    backend.with_all_objects_for(app.id(), |id| ids.push(id)).map_err(|e| e.to_string())?;
    ids.retain(|id| id.protocol_id() != DISPLAY);
    // This has a reference to another one, which has to be there first.
    ids.sort_by_key(|id| id.interface().name == WpCursorShapeDeviceV1::interface().name);
    let mut objects = vec![];
    for id in ids {
        let (kind, number) = (id.interface().name, id.protocol_id());
        let version = backend.object_info(id).map_err(|e| e.to_string())?.version;
        let about = match kind {
            REGISTRY => Written::Number(0),
            _ => about(display, app, kind, number, out).ok_or(format!("{kind} {number} is unknown"))?,
        };
        let head = (kind.to_string(), number, version).write(out);
        objects.push(Written::List(vec![head, about]));
    }
    let known = App::on(app);
    Ok(Written::List(vec![known.number.write(out), out.handle(known.socket.into()), Written::List(objects)]))
}

/// Something that asks in place of an app.
struct Stand<'a> {
    display: &'a mut Display<State>,
    state: &'a mut State,
    app: ClientId,
    /// The other end of what the library reads.
    end: UnixStream,
}

impl Stand<'_> {
    /// Have some requests handled, and ignore the answers.
    fn ask(&mut self, requests: &[u8]) -> Result<()> {
        self.end.write_all(requests)?;
        self.display.backend().dispatch_single_client(self.state, self.app.clone())?;
        self.listen()
    }

    fn listen(&mut self) -> Result<()> {
        self.display.backend().flush(Some(self.app.clone()))?;
        let mut answers = [0; 4096];
        loop {
            match self.end.read(&mut answers) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }

    /// Make the numbers up to this one known, and free.
    fn count_to(&mut self, first: u32, last: u32) -> Result<()> {
        for some in (first..=last).collect::<Vec<_>>().chunks(100) {
            // wl_display.sync makes an object that is gone after the answer.
            self.ask(&some.iter().flat_map(|id| request(DISPLAY, 0, &[*id])).collect::<Vec<_>>())?;
        }
        Ok(())
    }

    /// Ask for an object. The global that makes them is the one with this name.
    fn make(&mut self, registry: u32, name: u32, (kind, id, version): (&str, u32, u32)) -> Result<()> {
        let mut text = [kind.as_bytes(), &[0]].concat();
        let length = text.len() as u32;
        text.resize(text.len().next_multiple_of(4), 0);
        let mut words = vec![name, length];
        words.extend(text.as_chunks().0.iter().map(|w| u32::from_ne_bytes(*w)));
        words.extend([version, id]);
        self.ask(&request(registry, 0, &words))
    }
}

fn request(object: u32, opcode: u32, words: &[u32]) -> Vec<u8> {
    let size = 8 + 4 * words.len() as u32;
    [&[object, size << 16 | opcode], words].concat().iter().flat_map(|w| w.to_ne_bytes()).collect()
}

/// The socket of an app that something else stands for.
struct Waiting {
    app: Connection,
    socket: UnixStream,
    end: UnixStream,
}

fn read_app(
    display: &mut Display<State>,
    state: &mut State,
    written: &Written,
    from: &mut In,
    first_maker: u32,
    makers: &[(&str, u32, GlobalId)],
) -> Res<Waiting> {
    let [number, socket, objects] = written.list()? else { return Err("not an app".into()) };
    let number = u32::read(number, from)?;
    let mut list: Vec<Object> = vec![];
    for o in objects.list()? {
        let [head, about] = o.list()? else { return Err("not an object".into()) };
        let (kind, id, version) = Keep::read(head, from)?;
        list.push((kind, id, version, about.clone()));
    }

    let text = |e: Error| e.to_string();
    let stream = <UnixStream as Keep>::read(socket, from)?;
    let socket = stream.try_clone().map_err(text)?;
    let place = stream.as_raw_fd();
    let app = display.handle().insert_client(stream, Arc::new(App { number, socket: place })).map_err(text)?;
    APPS.with_borrow_mut(|apps| apps.as_mut().map(|apps| apps.1.insert(number, app.clone())));
    let (ours, end) = UnixStream::pair().map_err(text)?;
    end.set_nonblocking(true).map_err(text)?;
    // SAFETY: the library has just got it, and only uses it as a socket.
    unsafe { replace(place, &ours) }.map_err(text)?;
    drop(ours);

    let mut stand = Stand { display, state, app: app.id(), end };
    let highest = |of: fn(&u32) -> bool| list.iter().map(|o| o.1).filter(of).max();
    let theirs = highest(|id| *id < OURS).unwrap_or(DISPLAY);
    let last = theirs.saturating_mul(2).clamp(NUMBERS, OURS - 1);
    stand.count_to(DISPLAY + 1, last).map_err(text)?;
    if let Some(ours) = highest(|id| *id >= OURS) {
        stand.count_to(OURS, ours).map_err(text)?;
    }
    let (registries, others): (Vec<Object>, Vec<Object>) = list.into_iter().partition(|o| o.0 == REGISTRY);
    for (_, id, ..) in &registries {
        stand.ask(&request(DISPLAY, 1, &[*id])).map_err(text)?;
    }
    // An app without one has nothing else either.
    let registry = registries.first().map(|o| o.1);
    for (kind, id, version, about) in &others {
        let fail = |e: String| format!("{kind} {id} of app {number}: {e}");
        let registry = registry.ok_or("an app has no registry")?;
        let i = makers.iter().position(|m| m.0 == kind).ok_or_else(|| fail("unknown".into()))?;
        // It may refer to others of this app.
        stand.state.again = Some(read_about(kind, about, from).map_err(fail)?);
        // Some get a higher one from what they were made with than their kind has. It means the same.
        let version = (*version).min(makers[i].1);
        stand.make(registry, first_maker + i as u32, (kind, *id, version)).map_err(|e| fail(e.to_string()))?;
    }
    let end = stand.end;
    Ok(Waiting { app, socket, end })
}

/// The connections to all apps, and what we know about them.
pub struct Session {
    pub display: Display<State>,
    pub state: State,
    /// Apps that aren't connected again yet.
    waiting: Vec<Waiting>,
}

impl Session {
    pub fn new(compositor: Client, monitors: Monitors) -> Result<Session> {
        let display = Display::new().map_err(Error::other)?;
        let state = State::new(display.handle(), compositor, monitors)?;
        Ok(Session { display, state, waiting: vec![] })
    }

    fn apps(&self) -> Vec<Connection> {
        let backend = self.state.display.backend_handle();
        let mut ids = vec![];
        backend.with_all_clients(|id| ids.push(id));
        let connection = |id: ClientId| {
            let mut one = None;
            backend.with_all_objects_for(id, |o| one = Some(o)).ok()?;
            self.state.display.get_client(one?).ok()
        };
        ids.into_iter().filter_map(connection).collect()
    }

    /// Nothing may be left inside of the library. Says why, if there is something.
    pub fn prepare(&mut self) -> Res<()> {
        let apps = self.apps();
        for app in &apps {
            // This also tidies up after others that are gone.
            let _ = self.display.backend().dispatch_single_client(&mut self.state, app.id());
        }
        for app in &apps {
            match self.display.backend().flush(Some(app.id())) {
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    return Err(format!("app {} doesn't listen", App::on(app).number));
                }
                // One that has just ended is no problem.
                _ => {}
            }
        }
        Ok(())
    }

    /// The other side of [`Session::prepare`], after reading all of this. From now on, apps are really connected.
    pub fn resume(&mut self) -> Result<()> {
        for w in self.waiting.drain(..) {
            // SAFETY: `read_app` has put something else in its place.
            unsafe { replace(App::on(&w.app).socket, &w.socket) }?;
        }
        if let Some(card) = &self.state.card {
            card.resume();
        }
        self.state.show_inlays_again();
        self.state.add_missing_globals();
        Ok(())
    }
}

macro_rules! fields {
    ($($field:ident $(= $else:expr)?),* $(,)?) => {
        /// What doesn't need special care.
        fn write_fields(s: &State, out: &mut Out) -> Written {
            Written::Map([$((stringify!($field).to_string(), s.$field.write(out))),*].into())
        }

        fn read_fields(s: &mut State, state: &Written, from: &mut In) -> Res<()> {
            $(s.$field = match state.get(stringify!($field)) {
                $(None => $else,)?
                state => field(state, stringify!($field), from)?,
            };)*
            Ok(())
        }
    };
}
fields!(
    surfaces,
    last_id,
    windows,
    slots,
    last_buffer,
    buffer_words,
    seat,
    clipboard,
    cursor,
    card,
    direct,
    coming,
    started,
    last_app,
    tokens = vec![],
    holding = Default::default(),
    gestures = Default::default(),
    awake = Default::default(),
    idle = Default::default(),
    keys = Default::default(),
    typing = Default::default(),
    permissions = Default::default(),
);

impl Keep for Session {
    fn write(&self, out: &mut Out) -> Written {
        let s = &self.state;
        let globals: Vec<_> = s.globals.iter().map(|g| (g.name.clone(), g.number, g.on)).collect();
        // If this can't be kept, the trial of the next version says why.
        let app = |a: &Connection| write_app(&s.display, a, out).unwrap_or_else(|e| Written::Bytes(e.into()));
        let apps = Written::List(self.apps().iter().map(app).collect());
        Written::Map(
            [
                ("compositor", Keep::write(&s.compositor, out)),
                ("monitors", s.monitors.write(out)),
                ("globals", globals.write(out)),
                ("apps", apps),
                ("known", objects::write(&s.outputs.known, out)),
                ("logical", objects::write(&s.outputs.logical, out)),
                ("later", objects::write(&s.later, out)),
                ("fields", write_fields(s, out)),
            ]
            .map(|(name, state)| (name.to_string(), state))
            .into(),
        )
    }

    fn read(state: &Written, from: &mut In) -> Res<Self> {
        let part = |name: &str| state.get(name).ok_or(format!("{name} is missing"));
        let (compositor, monitors) = (Keep::read(part("compositor")?, from)?, Keep::read(part("monitors")?, from)?);
        let mut session = Session::new(compositor, monitors).map_err(|e| e.to_string())?;
        let Session { display, state: s, waiting } = &mut session;

        let globals: Vec<(String, usize, bool)> = Keep::read(part("globals")?, from)?;
        for (i, (name, number, on)) in globals.into_iter().enumerate() {
            s.add_global(&name, number);
            if s.globals.len() != i + 1 {
                return Err(format!("{name} doesn't exist any more"));
            }
            if !on {
                s.end_global(&name, number);
            }
        }

        // Their names count on from the others, starting at 1.
        let (first_maker, makers) = (s.globals.len() as u32 + 1, makers(&display.handle()));
        APPS.set(Some((display.handle(), BTreeMap::new())));
        for app in part("apps")?.list()? {
            if let Written::Bytes(why) = app {
                return Err(String::from_utf8_lossy(why).into());
            }
            waiting.push(read_app(display, s, app, from, first_maker, &makers)?);
        }
        // Apps must not hear of this, so it's still the other ends that do.
        makers.into_iter().for_each(|(.., id)| display.handle().remove_global::<State>(id));
        for w in waiting.iter() {
            let (app, end) = (w.app.id(), w.end.try_clone().map_err(|e| e.to_string())?);
            Stand { display, state: s, app, end }.listen().map_err(|e| e.to_string())?;
        }

        s.outputs.known = objects::read(part("known")?, from)?;
        // Earlier versions had none.
        s.outputs.logical = state.get("logical").map_or(Ok(vec![]), |o| objects::read(o, from))?;
        s.later = objects::read(part("later")?, from)?;
        read_fields(s, part("fields")?, from)?;
        APPS.set(None);
        Ok(session)
    }
}
