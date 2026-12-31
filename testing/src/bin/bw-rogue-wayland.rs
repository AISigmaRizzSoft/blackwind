// SPDX-License-Identifier: MIT
//! A Wayland app that sends random requests, most of them senseless and many of
//! them against the rules. Used to check that the layer survives.
//!
//!     bw-rogue-wayland SEED CONNECTIONS
//!     bw-rogue-wayland windows|states
//!
//! The second form keeps to the rules, but does one thing as fast as it can:
//! open and close windows, or maximize and restore.
use bwos::gpu::{GraphicsMemory, Layout};
use bwos::unix::sealed_file;
use std::fs::File;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_callback::WlCallback,
    wl_compositor::WlCompositor,
    wl_data_device::WlDataDevice,
    wl_data_device_manager::DndAction,
    wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer::WlDataOffer,
    wl_data_source::WlDataSource,
    wl_keyboard::WlKeyboard,
    wl_output::WlOutput,
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry,
    wl_seat::WlSeat,
    wl_shm::Format,
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{delegate_noop, event_created_child, globals::*, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::ExtIdleNotificationV1, ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::WpFractionalScaleV1,
};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{Flags, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_confined_pointer_v1::ZwpConfinedPointerV1,
    zwp_locked_pointer_v1::ZwpLockedPointerV1,
    zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::WpPresentation, wp_presentation_feedback::WpPresentationFeedback,
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, zwp_relative_pointer_v1::ZwpRelativePointerV1,
};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::XdgActivationTokenV1, xdg_activation_v1::XdgActivationV1,
};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    zxdg_toplevel_decoration_v1::{Mode, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::XdgPopup, xdg_positioner::*, xdg_surface, xdg_surface::XdgSurface, xdg_toplevel::*,
    xdg_wm_base::XdgWmBase,
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::ZwpInputMethodKeyboardGrabV2,
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2, zwp_input_method_v2::ZwpInputMethodV2,
    zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

const LAYOUT: &str =
    "xkb_keymap { xkb_keycodes { minimum = 8; maximum = 255; <A> = 9; }; xkb_types { include \"complete\" };
    xkb_compatibility { include \"complete\" }; xkb_symbols { key <A> { [ a ] }; }; };\0";

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n.max(1)
    }

    fn pick<T: Clone>(&mut self, list: &[T]) -> Option<T> {
        // Mostly recent ones, which are more likely to be in use.
        let n = list.len().min(if self.below(4) == 0 { usize::MAX } else { 6 });
        (n > 0).then(|| list[list.len() - 1 - self.below(n)].clone())
    }

    fn number(&mut self) -> i32 {
        let extremes = [0, 1, -1, i32::MAX, i32::MIN, 8192, 8193, 65536];
        if self.below(12) == 0 {
            extremes[self.below(extremes.len())]
        } else {
            self.below(200) as i32
        }
    }
}

/// Of the last time the pointer came to a window. Others don't change what it looks like.
static ENTERED: AtomicU32 = AtomicU32::new(0);

impl Dispatch<WlPointer, ()> for Quiet {
    fn event(_: &mut Self, _: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Enter { serial, .. } = e {
            ENTERED.store(serial, Relaxed);
        }
    }
}

/// Acknowledges configures, so that windows get to appear.
struct Quiet;

impl Dispatch<XdgSurface, ()> for Quiet {
    fn event(_: &mut Self, x: &XdgSurface, e: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = e {
            x.ack_configure(serial);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Quiet {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataDevice, ()> for Quiet {
    fn event(
        _: &mut Self,
        _: &WlDataDevice,
        _: <WlDataDevice as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Quiet, WlDataDevice, [0 => (WlDataOffer, ())]);
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for Quiet {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        _: <ZwpPrimarySelectionDeviceV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Quiet, ZwpPrimarySelectionDeviceV1, [0 => (ZwpPrimarySelectionOfferV1, ())]);
}

impl Dispatch<ZwpLinuxBufferParamsV1, ()> for Quiet {
    fn event(
        _: &mut Self,
        _: &ZwpLinuxBufferParamsV1,
        _: <ZwpLinuxBufferParamsV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Quiet, ZwpLinuxBufferParamsV1, [0 => (WlBuffer, ())]);
}

delegate_noop!(Quiet: ignore ZwpLinuxDmabufV1);
macro_rules! ignore { ($($t:ty),*) => { $(delegate_noop!(Quiet: ignore $t);)* } }
ignore!(WlBuffer, WlCallback, WlCompositor, WlDataDeviceManager, WlDataOffer, WlDataSource, WlKeyboard);
ignore!(WlOutput, WlRegion, WlSeat, WlShm, WlShmPool, WlSubcompositor, WlSubsurface, WlSurface);
ignore!(WpCursorShapeDeviceV1, WpCursorShapeManagerV1, ZwpPrimarySelectionDeviceManagerV1);
ignore!(ZwpPrimarySelectionOfferV1, ZwpPrimarySelectionSourceV1);
ignore!(ZwpIdleInhibitManagerV1, ZwpIdleInhibitorV1);
ignore!(ExtIdleNotifierV1, ExtIdleNotificationV1);
ignore!(ZwpKeyboardShortcutsInhibitManagerV1, ZwpKeyboardShortcutsInhibitorV1);
ignore!(WpFractionalScaleManagerV1, WpFractionalScaleV1, WpPresentation, WpPresentationFeedback);
ignore!(WpSinglePixelBufferManagerV1, WpViewport, WpViewporter, XdgActivationV1, XdgActivationTokenV1);
ignore!(ZxdgDecorationManagerV1, ZxdgToplevelDecorationV1);
ignore!(ZwpRelativePointerManagerV1, ZwpRelativePointerV1, ZwpPointerConstraintsV1, ZwpLockedPointerV1);
ignore!(ZwpConfinedPointerV1);
ignore!(ZwpTextInputManagerV3, ZwpTextInputV3, ZwpInputMethodManagerV2, ZwpInputMethodV2, ZwpInputPopupSurfaceV2);
ignore!(ZwpInputMethodKeyboardGrabV2, ZwpVirtualKeyboardManagerV1, ZwpVirtualKeyboardV1);
ignore!(XdgPopup, XdgPositioner, XdgToplevel, XdgWmBase);

/// Returns how many requests it got through before it was thrown out.
fn abuse(r: &mut Random) -> Result<usize, Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Quiet>(&connection)?;
    let q = queue.handle();
    let compositor: WlCompositor = globals.bind(&q, 1..=5, ())?;
    let subs: WlSubcompositor = globals.bind(&q, 1..=1, ())?;
    let shm: WlShm = globals.bind(&q, 1..=1, ())?;
    let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
    let seat: WlSeat = globals.bind(&q, 1..=7, ())?;
    let clipboard: WlDataDeviceManager = globals.bind(&q, 1..=3, ())?;
    let _output: WlOutput = globals.bind(&q, 1..=4, ())?;
    let primary: ZwpPrimarySelectionDeviceManagerV1 = globals.bind(&q, 1..=1, ())?;
    let shapes: WpCursorShapeManagerV1 = globals.bind(&q, 1..=1, ())?;
    let viewporter: WpViewporter = globals.bind(&q, 1..=1, ())?;
    let colors: WpSinglePixelBufferManagerV1 = globals.bind(&q, 1..=1, ())?;
    let scales: WpFractionalScaleManagerV1 = globals.bind(&q, 1..=1, ())?;
    let presentation: WpPresentation = globals.bind(&q, 1..=2, ())?;
    let awake: ZwpIdleInhibitManagerV1 = globals.bind(&q, 1..=1, ())?;
    let idle: ExtIdleNotifierV1 = globals.bind(&q, 2..=2, ())?;
    let shortcuts: ZwpKeyboardShortcutsInhibitManagerV1 = globals.bind(&q, 1..=1, ())?;
    let activation: XdgActivationV1 = globals.bind(&q, 1..=1, ())?;
    let relative: ZwpRelativePointerManagerV1 = globals.bind(&q, 1..=1, ())?;
    let constraints: ZwpPointerConstraintsV1 = globals.bind(&q, 1..=1, ())?;
    let (mut locks, mut confined): (Vec<ZwpLockedPointerV1>, Vec<ZwpConfinedPointerV1>) = (vec![], vec![]);
    let inputs: ZwpTextInputManagerV3 = globals.bind(&q, 1..=1, ())?;
    let methods: ZwpInputMethodManagerV2 = globals.bind(&q, 1..=1, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&q, 1..=1, ())?;
    let (mut fields, mut typists): (Vec<ZwpTextInputV3>, Vec<ZwpInputMethodV2>) = (vec![], vec![]);
    let (mut keys, mut grabs): (Vec<ZwpVirtualKeyboardV1>, Vec<ZwpInputMethodKeyboardGrabV2>) = (vec![], vec![]);
    let (mut choices, mut choosing): (Vec<ZwpInputPopupSurfaceV2>, Vec<WlSurface>) = (vec![], vec![]);
    // Not there without fonts.
    let decorations: Option<ZxdgDecorationManagerV1> = globals.bind(&q, 1..=2, ()).ok();
    let mut decorated: Vec<ZxdgToplevelDecorationV1> = vec![];
    let mut views: Vec<(WlSurface, WpViewport)> = vec![];
    let pointer = seat.get_pointer(&q, ());
    let shape = shapes.get_pointer(&pointer, &q, ());
    let _keyboard = seat.get_keyboard(&q, ());
    let device = clipboard.get_data_device(&seat, &q, ());
    let middle = primary.get_device(&seat, &q, ());

    let (mut surfaces, mut xdgs, mut tops, mut popups) = (vec![], vec![], vec![], vec![]);
    let (mut children, mut buffers): (Vec<WlSubsurface>, Vec<WlBuffer>) = (vec![], vec![]);
    let mut windows = vec![];
    let file = sealed_file(&vec![0x90; 256 * 256 * 4])?;
    let pool = shm.create_pool(file.as_fd(), 256 * 256 * 4, &q, ());
    // Says it is larger than it is.
    let dmabuf: Option<ZwpLinuxDmabufV1> = globals.bind(&q, 4..=4, ()).ok();
    let card = GraphicsMemory::plain(Layout { width: 100, height: 100, offset: 64, stride: 1024 })?;
    let short = shm.create_pool(sealed_file(&[1; 64])?.as_fd(), 1 << 24, &q, ());
    // How careful to be. A careless one is thrown out early, a careful one gets
    // into deeper states.
    let careless = [3, 40, 400, 4000][r.below(4)];
    for n in 0..3000 {
        let slip = r.below(careless) == 0;
        match r.below(58) {
            0 | 1 => surfaces.push(compositor.create_surface(&q, ())),
            2 | 3 => {
                // The usual way to a window.
                let s = compositor.create_surface(&q, ());
                let x = shell.get_xdg_surface(&s, &q, ());
                let parent: Option<XdgSurface> = r.pick(&xdgs);
                let (mut top, mut popup) = (None, None);
                if let Some(parent) = parent.filter(|_| r.below(2) == 0) {
                    let p = shell.create_positioner(&q, ());
                    let mut n = || if slip { r.number() } else { 1 + r.below(300) as i32 };
                    p.set_size(n(), n());
                    p.set_anchor_rect(n(), n(), n(), n());
                    p.set_offset(n(), n());
                    p.set_constraint_adjustment(ConstraintAdjustment::from_bits_truncate(n() as u32));
                    popup = Some(x.get_popup(Some(&parent), &p, &q, ()));
                } else {
                    top = Some(x.get_toplevel(&q, ()));
                }
                tops.extend(top.clone());
                popups.extend(popup.clone());
                windows.push((s.clone(), x.clone(), top, popup));
                s.commit();
                queue.roundtrip(&mut Quiet)?;
                if let Some(b) = r.pick(&buffers) {
                    s.attach(Some(&b), 0, 0);
                    s.commit();
                }
                surfaces.push(s);
                xdgs.push(x);
            }
            4 | 5 => {
                let (w, h) =
                    if slip { (r.number(), r.number()) } else { (1 + r.below(256) as i32, 1 + r.below(256) as i32) };
                let from = if slip && r.below(2) == 0 { &short } else { &pool };
                let format = if r.below(2) == 0 { Format::Argb8888 } else { Format::Xrgb8888 };
                buffers.push(from.create_buffer(0, w, h, w.wrapping_mul(4), format, &q, ()));
            }
            6..=9 => {
                if let (Some(s), Some(b)) = (r.pick(&surfaces), r.pick(&buffers)) {
                    if r.below(10) == 0 {
                        // Hide it. A window has to start over after that.
                        s.attach(None, 0, 0);
                        s.commit();
                        s.commit();
                        queue.roundtrip(&mut Quiet)?;
                    }
                    s.attach(Some(&b), 0, 0);
                    s.commit();
                }
            }
            10 | 11 => {
                if let (Some(a), Some(b)) = (r.pick(&surfaces), r.pick(&surfaces)) {
                    let s = if slip { b } else { compositor.create_surface(&q, ()) };
                    children.push(subs.get_subsurface(&s, &a, &q, ()));
                    surfaces.push(s);
                }
            }
            12 => drop(r.pick(&children).map(|c| c.set_position(r.number(), r.number()))),
            13 => drop(r.pick(&children).map(|c| if r.below(2) == 0 { c.set_sync() } else { c.set_desync() })),
            14 if slip => {
                if let (Some(c), Some(s)) = (r.pick(&children), r.pick(&surfaces)) {
                    c.place_below(&s);
                }
            }
            15 => drop(r.pick(&surfaces).map(|s| s.frame(&q, ()))),
            16 => {
                if let Some(s) = r.pick(&surfaces) {
                    let region = compositor.create_region(&q, ());
                    (0..r.below(5)).for_each(|_| region.add(r.number(), r.number(), r.number(), r.number()));
                    s.set_input_region(Some(&region));
                    s.commit();
                }
            }
            17 => drop(r.pick(&surfaces).map(|s| s.set_buffer_scale(if slip { r.number() } else { 1 }))),
            18 => {
                if let Some(x) = r.pick(&xdgs) {
                    let size = |r: &mut Random| if slip { r.number() } else { 1 + r.below(500) as i32 };
                    x.set_window_geometry(r.number(), r.number(), size(r), size(r));
                }
            }
            19 | 20 => {
                if let Some(t) = r.pick(&tops) {
                    match r.below(8) {
                        0 => t.set_title("x".repeat(r.below(300))),
                        1 => t.set_maximized(),
                        2 => t.unset_maximized(),
                        3 => t.set_fullscreen(None),
                        4 => t.unset_fullscreen(),
                        5 => t.resize(&seat, 0, ResizeEdge::Left),
                        6 => t._move(&seat, 0),
                        _ => t.set_title("é".repeat(r.below(80))),
                    }
                }
            }
            21 => drop(r.pick(&popups).map(|p| p.grab(&seat, 0))),
            22 if slip => {
                // Destroying in the wrong order is allowed to cost the connection.
                match r.below(6) {
                    0 => drop(popups.pop().map(|p| p.destroy())),
                    1 => drop(tops.pop().map(|t| t.destroy())),
                    2 => drop(children.pop().map(|c| c.destroy())),
                    3 => drop(surfaces.pop().map(|s: WlSurface| s.destroy())),
                    4 => drop(xdgs.pop().map(|x| x.destroy())),
                    _ => drop(buffers.pop().map(|b| b.destroy())),
                }
            }
            22 if !windows.is_empty() => {
                let i = r.below(windows.len());
                let (s, x, top, popup) = windows.swap_remove(i);
                top.inspect(|t: &XdgToplevel| t.destroy());
                popup.inspect(|p: &XdgPopup| p.destroy());
                x.destroy();
                s.destroy();
                surfaces.retain(|o| *o != s);
                xdgs.retain(|o| *o != x);
                tops.retain(|o| o.is_alive());
                popups.retain(|o| o.is_alive());
            }
            23 => {
                let source = clipboard.create_data_source(&q, ());
                source.offer("text/plain".into());
                device.set_selection(Some(&source), 0);
                if r.below(2) == 0 {
                    source.destroy();
                }
            }
            24 if slip => drop(r.pick(&surfaces).map(|s| pointer.set_cursor(ENTERED.load(Relaxed), Some(&s), 0, 0))),
            25 if slip => drop(shm.create_pool(File::open("/dev/zero")?.as_fd(), r.number(), &q, ())),
            28 => {
                let source = clipboard.create_data_source(&q, ());
                let mime = if slip { "x".repeat(r.below(4000)) } else { "text/plain".into() };
                source.offer(mime);
                source.set_actions(DndAction::from_bits_truncate(r.below(if slip { 200 } else { 8 }) as u32));
                let icon = r.pick(&surfaces).filter(|_| slip);
                let icon = icon.unwrap_or_else(|| compositor.create_surface(&q, ()));
                if let Some(from) = r.pick(&surfaces) {
                    device.start_drag((r.below(3) > 0).then_some(&source), &from, Some(&icon), 0);
                }
                if r.below(2) == 0 {
                    source.destroy();
                }
            }
            29 => {
                let source = primary.create_source(&q, ());
                (0..r.below(4)).for_each(|i| source.offer(format!("text/{i}")));
                middle.set_selection((r.below(4) > 0).then_some(&source), 0);
                if r.below(2) == 0 {
                    source.destroy();
                }
            }
            30 => shape.set_shape(
                ENTERED.load(Relaxed),
                Shape::try_from(1 + r.below(if slip { 60 } else { 34 }) as u32).unwrap_or(Shape::Text),
            ),
            31 => {
                let s = if slip { r.pick(&surfaces) } else { Some(compositor.create_surface(&q, ())) };
                pointer.set_cursor(ENTERED.load(Relaxed), s.as_ref(), r.number(), r.number());
                if let (Some(s), Some(b)) = (s, r.pick(&buffers)) {
                    s.attach(Some(&b), r.number() * slip as i32, 0);
                    s.commit();
                }
            }
            32 | 33 => {
                let Some(dmabuf) = &dmabuf else { continue };
                let p = dmabuf.create_params(&q, ());
                let (w, h) = if slip { (r.number(), r.number()) } else { (1 + r.below(100) as i32, 100) };
                let (offset, stride) = if slip { (r.number() as u32, r.number() as u32) } else { (64, 1024) };
                let format = if slip && r.below(2) == 0 { r.number() as u32 } else { u32::from_le_bytes(*b"AR24") };
                for i in 0..if slip { r.below(3) } else { 1 } {
                    p.add(card.handle()?.as_fd(), i as u32, offset, stride, 0, 0);
                }
                if r.below(3) == 0 {
                    p.create(w, h, format, Flags::empty());
                } else {
                    buffers.push(p.create_immed(w, h, format, Flags::empty(), &q, ()));
                }
                p.destroy();
                if r.below(3) == 0 {
                    // In use, perhaps.
                    buffers.pop().inspect(|b| b.destroy());
                }
            }
            34 | 35 => {
                let s = if slip { r.pick(&surfaces) } else { Some(compositor.create_surface(&q, ())) };
                let Some(s) = s else { continue };
                views.push((s.clone(), viewporter.get_viewport(&s, &q, ())));
                scales.get_fractional_scale(&s, &q, ());
                surfaces.push(s);
            }
            36..=38 => {
                let Some((s, v)) = r.pick(&views) else { continue };
                let mut n = || if slip { r.number() } else { 1 + r.below(300) as i32 };
                v.set_destination(n(), n());
                let part = [n(), n(), n(), n()].map(|n| if slip { n as f64 } else { (n as f64 / 300.0).max(0.1) });
                v.set_source(part[0] / 2.0, part[1] / 2.0, part[2] / 2.0, part[3] / 2.0);
                presentation.feedback(&s, &q, ());
                // Some end before their surface, others after it or never.
                let inhibitor = awake.create_inhibitor(&s, &q, ());
                if r.below(2) == 0 {
                    inhibitor.destroy();
                }
                let after = if slip { r.number() as u32 } else { r.below(2000) as u32 };
                let notice = match r.below(2) {
                    0 => idle.get_idle_notification(after, &seat, &q, ()),
                    _ => idle.get_input_idle_notification(after, &seat, &q, ()),
                };
                if r.below(2) == 0 {
                    notice.destroy();
                }
                // Two at once for a surface are against the rules.
                let keys = shortcuts.inhibit_shortcuts(&s, &seat, &q, ());
                if !slip || r.below(8) > 0 {
                    keys.destroy();
                }
                match r.below(6) {
                    0 => v.set_source(-1.0, -1.0, -1.0, -1.0),
                    1 if slip => v.set_destination(-1, -1),
                    2 if slip => v.destroy(),
                    _ => {}
                }
                if let Some(b) = r.pick(&buffers).filter(|_| r.below(3) > 0) {
                    s.attach(Some(&b), 0, 0);
                }
                s.commit();
            }
            39 => {
                let mut n = || r.number() as u32;
                buffers.push(colors.create_u32_rgba_buffer(n(), n(), n(), n(), &q, ()));
            }
            40 => {
                let token = activation.get_activation_token(&q, ());
                (0..if slip { 2 } else { 1 }).for_each(|_| token.commit());
                token.destroy();
                if let Some(s) = r.pick(&surfaces) {
                    presentation.feedback(&s, &q, ());
                    activation.activate("x".repeat(r.below(300)), &s);
                }
            }
            41 => {
                let Some(top) = r.pick(&tops).filter(|_| decorations.is_some()) else { continue };
                // Before the others, if this is a careful one.
                if !slip {
                    decorated.drain(..).for_each(|d| d.destroy());
                }
                decorated.extend(decorations.as_ref().map(|d| d.get_toplevel_decoration(&top, &q, ())));
            }
            42 | 43 => {
                let Some(d) = r.pick(&decorated) else { continue };
                match r.below(4) {
                    0 => d.unset_mode(),
                    1 => d.set_mode(Mode::ClientSide),
                    2 => d.set_mode(Mode::ServerSide),
                    _ => {
                        d.destroy();
                        decorated.retain(|o| *o != d);
                    }
                }
            }
            44 => {
                let Some(s) = r.pick(&surfaces) else { continue };
                if !slip {
                    locks.drain(..).for_each(|l| l.destroy());
                    confined.drain(..).for_each(|c| c.destroy());
                }
                let region = compositor.create_region(&q, ());
                let mut n = || if slip { r.number() } else { r.below(300) as i32 };
                region.add(n(), n(), n(), n());
                let (region, lifetime) =
                    ((r.below(2) > 0).then_some(&region), [Lifetime::Oneshot, Lifetime::Persistent][r.below(2)]);
                match r.below(3) {
                    0 => locks.push(constraints.lock_pointer(&s, &pointer, region, lifetime, &q, ())),
                    1 => confined.push(constraints.confine_pointer(&s, &pointer, region, lifetime, &q, ())),
                    _ => relative.get_relative_pointer(&pointer, &q, ()).destroy(),
                }
            }
            45 => {
                let mut n = || r.number();
                let region = compositor.create_region(&q, ());
                region.add(n(), n(), n(), n());
                let hint = (n() as f64, n() as f64);
                if let Some(l) = r.pick(&locks) {
                    l.set_cursor_position_hint(hint.0, hint.1);
                    l.set_region(Some(&region));
                }
                if let Some(c) = r.pick(&confined) {
                    c.set_region((r.below(2) > 0).then_some(&region));
                }
                if let Some(s) = r.pick(&surfaces) {
                    s.commit();
                }
            }
            46..=49 => {
                let Some(f) = r.pick(&fields).filter(|_| r.below(10) > 0) else {
                    fields.push(inputs.get_text_input(&seat, &q, ()));
                    continue;
                };
                match r.below(9) {
                    0..=2 => f.enable(),
                    3 => f.disable(),
                    4 => {
                        f.set_surrounding_text("é".repeat(r.below(if slip { 1900 } else { 9 })), r.number(), r.number())
                    }
                    5 => f.set_cursor_rectangle(r.number(), r.number(), r.number(), r.number()),
                    6 => f.set_content_type(ContentHint::Latin, ContentPurpose::Password),
                    7 => f.set_text_change_cause(ChangeCause::Other),
                    _ if slip => {
                        fields.retain(|o| *o != f);
                        f.destroy();
                    }
                    _ => {}
                }
                f.commit();
            }
            50..=54 => {
                let Some(t) = r.pick(&typists).filter(|_| r.below(20) > 0) else {
                    typists.push(methods.get_input_method(&seat, &q, ()));
                    continue;
                };
                match r.below(9) {
                    0 => t.commit_string("あ".repeat(r.below(9))),
                    1 => t.set_preedit_string("あ".repeat(r.below(9)), r.number(), r.number()),
                    2 => t.delete_surrounding_text(r.number() as u32, r.number() as u32),
                    3 => grabs.push(t.grab_keyboard(&q, ())),
                    4 => drop(grabs.pop().map(|g| g.release())),
                    5 => {
                        let s = if slip { r.pick(&surfaces) } else { None };
                        let s = s.unwrap_or_else(|| compositor.create_surface(&q, ()));
                        choices.push(t.get_input_popup_surface(&s, &q, ()));
                        choosing.push(s);
                    }
                    6 => drop(choices.pop().map(|c| c.destroy())),
                    7 if slip => {
                        typists.retain(|o| *o != t);
                        t.destroy();
                    }
                    _ => {
                        if let Some(s) = r.pick(&choosing) {
                            s.attach(r.pick(&buffers).as_ref(), 0, 0);
                            s.commit();
                        }
                    }
                }
                t.commit(r.below(5) as u32);
            }
            55..=57 => {
                let Some(k) = r.pick(&keys).filter(|_| r.below(10) > 0) else {
                    let k = keyboards.create_virtual_keyboard(&seat, &q, ());
                    if !slip {
                        k.keymap(1, sealed_file(LAYOUT.as_bytes())?.as_fd(), LAYOUT.len() as u32);
                    }
                    keys.push(k);
                    continue;
                };
                match r.below(5) {
                    0 | 1 => k.key(0, r.below(if slip { 1 << 30 } else { 99 }) as u32, r.below(2) as u32),
                    2 => k.modifiers(r.number() as u32, r.number() as u32, r.number() as u32, r.number() as u32),
                    3 if slip => k.keymap(1, file.as_fd(), r.number() as u32),
                    _ if slip => {
                        keys.retain(|o| *o != k);
                        k.destroy();
                    }
                    _ => {}
                }
            }
            26 | 27 => drop(queue.roundtrip(&mut Quiet).map_err(|_| n)),
            _ => {}
        }
        if connection.protocol_error().is_some() || connection.flush().is_err() {
            return Ok(n);
        }
    }
    let _ = queue.roundtrip(&mut Quiet);
    Ok(3000)
}

fn flood(states: bool) -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Quiet>(&connection)?;
    let q = queue.handle();
    let compositor: WlCompositor = globals.bind(&q, 1..=5, ())?;
    let shm: WlShm = globals.bind(&q, 1..=1, ())?;
    let shell: XdgWmBase = globals.bind(&q, 1..=5, ())?;
    let pool = shm.create_pool(sealed_file(&[0xff; 64])?.as_fd(), 64, &q, ());
    let buffer = pool.create_buffer(0, 4, 4, 16, Format::Argb8888, &q, ());
    let open = || {
        let s = compositor.create_surface(&q, ());
        let x = shell.get_xdg_surface(&s, &q, ());
        let t = x.get_toplevel(&q, ());
        s.commit();
        x.ack_configure(0);
        s.attach(Some(&buffer), 0, 0);
        s.commit();
        (s, x, t)
    };
    let (_s, _x, t) = open();
    queue.roundtrip(&mut Quiet)?;
    for i in 0..20_000 {
        if states {
            t.set_maximized();
            t.unset_maximized();
        } else {
            let (s, x, t) = open();
            t.destroy();
            x.destroy();
            s.destroy();
        }
        if i % 100 == 0 {
            // Full is fine: requests queue up on our side.
            let _ = connection.flush();
        }
        if i % 5000 == 0 {
            queue.roundtrip(&mut Quiet)?;
        }
    }
    queue.roundtrip(&mut Quiet)?;
    Ok(())
}

fn main() {
    if let Some(kind @ ("windows" | "states")) = std::env::args().nth(1).as_deref() {
        // Being thrown out is fine. The scenario checks on everyone else.
        eprintln!("rogue: {kind}: {:?}", flood(kind == "states"));
        return;
    }
    let arg = |i| std::env::args().nth(i).and_then(|a: String| a.parse::<u64>().ok()).expect("SEED CONNECTIONS");
    let mut r = Random(arg(1).wrapping_mul(0x9e3779b97f4a7c15) | 1);
    let (mut total, mut finished) = (0, 0);
    for i in 0..arg(2) {
        match abuse(&mut r) {
            Ok(n) => {
                total += n;
                finished += (n == 3000) as u32;
            }
            // Thrown out while waiting for an answer. Fine, unless the layer is
            // gone altogether.
            Err(e) if Connection::connect_to_env().is_err() => {
                eprintln!("rogue: the layer is gone after {i} connections: {e}");
                std::process::exit(1);
            }
            Err(_) => {}
        }
    }
    eprintln!("rogue: {total} steps, {finished} connections lasted to the end");
}
