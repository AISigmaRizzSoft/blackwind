// SPDX-License-Identifier: MIT
//! The X Input Extension, version 2: the same input as in the core protocol,
//! with more detail. GTK 4 doesn't start without it.
//!
//! There is one pointer and one keyboard, each with a "master" that apps listen
//! to and a "slave" that stands for the real thing. We only ever report the
//! masters, which is what everybody asks for.
use crate::gestures::{PINCHES, SWIPES};
use crate::input::Grab;
use crate::server::*;
use bw_abi::keep;
use bwwm::{Motion, FINE};
use x11rb_protocol::protocol::xinput::*;
use x11rb_protocol::protocol::xproto::{GrabStatus, KeyPressEvent as CoreEvent, NotifyMode as CoreMode};
use x11rb_protocol::protocol::xproto::{NotifyDetail as Detail, Str, GE_GENERIC_EVENT};
use x11rb_protocol::protocol::Request as R;
use x11rb_protocol::x11_utils::Serialize;

pub const POINTER: u16 = 2;
pub const KEYBOARD: u16 = 3;
pub const POINTER_SOURCE: u16 = 4;
pub const KEYBOARD_SOURCE: u16 = 5;
const DEVICES: std::ops::RangeInclusive<u16> = POINTER..=KEYBOARD_SOURCE;
/// Standing for more than one device: all, and all masters.
const ALL: u16 = 0;
const ALL_MASTERS: u16 = 1;

/// One notch of the wheel, as the compositor counts.
const NOTCH: i32 = 120;
/// For repeated keys, and buttons that stand for the wheel.
pub const EXTRA: u32 = 1 << 16;
const MAX_MASKS: usize = 64;
const BUTTONS: [&str; 7] = [
    "Button Left",
    "Button Middle",
    "Button Right",
    "Button Wheel Up",
    "Button Wheel Down",
    "Button Horiz Wheel Left",
    "Button Horiz Wheel Right",
];

pub fn fixed(v: i16) -> i32 {
    (v as i32) << 16
}

fn whole(v: i32) -> Fp3232 {
    Fp3232 { integral: v, frac: 0 }
}

/// From how the compositor counts what a mouse does.
fn fine(v: i32) -> Fp3232 {
    Fp3232 { integral: v.div_euclid(FINE), frac: (v.rem_euclid(FINE) as u32) * (u32::MAX / FINE as u32 + 1) }
}

/// The device that an event of this kind comes from. They have the same numbers
/// as in the core protocol, up to leaving a window.
fn device(kind: u8) -> (u16, u16) {
    if matches!(kind, 2 | 3 | 9 | 10) {
        (KEYBOARD, KEYBOARD_SOURCE)
    } else {
        (POINTER, POINTER_SOURCE)
    }
}

/// Bit masks come in words, of which we only need the first.
fn first(mask: &[u32]) -> u32 {
    mask.first().copied().unwrap_or(0)
}

/// Movement of the wheel, as distances from the start.
#[derive(Default)]
pub struct Wheel {
    pub total: (i32, i32),
    pub moved: (bool, bool),
}

keep!(struct Wheel { total, moved });

impl Server {
    /// Send an event that may be longer than others.
    pub fn long_event(&mut self, c: u32, event: impl Serialize) {
        let Some(client) = self.clients.get_mut(&c) else { return };
        let mut bytes = Vec::new();
        event.serialize_into(&mut bytes);
        bytes.resize(bytes.len().next_multiple_of(4).max(32), 0);
        bytes[2..4].copy_from_slice(&(client.sequence as u16).to_le_bytes());
        let more = (bytes.len() as u32 - 32) / 4;
        bytes[4..8].copy_from_slice(&more.to_le_bytes());
        client.output.extend(bytes);
    }

    /// Which events of a device an app wants from a window.
    fn wants(&self, window: u32, c: u32, device: u16) -> u32 {
        let Some(w) = self.windows.get(&window) else { return 0 };
        [ALL, ALL_MASTERS, device].iter().filter_map(|d| w.input_masks.get(&(c, *d))).fold(0, |a, m| a | m)
    }

    /// Everybody who wants this kind of event from a window.
    pub fn listeners(&self, window: u32, kind: u8) -> Vec<u32> {
        let Some(w) = self.windows.get(&window).filter(|w| !w.input_masks.is_empty()) else { return vec![] };
        let mut all: Vec<u32> = w.input_masks.keys().map(|k| k.0).collect();
        all.dedup();
        all.retain(|c| self.wants(window, *c, device(kind).0) >> kind & 1 != 0);
        all
    }

    pub fn modifiers(&self, c: u32) -> (ModifierInfo, GroupInfo) {
        let [base, latched, locked, effective] = self.input.keymap.all_modifiers();
        // Without the keyboard extension, the table of keys is that of the current
        // layout.
        let on = self.clients.get(&c).is_some_and(|c| c.keyboard.on);
        let [b, l, k, e] = if on { self.input.keymap.layouts().map(|l| l as u8) } else { [0; 4] };
        let group = GroupInfo { base: b, latched: l, locked: k, effective: e };
        (ModifierInfo { base, latched, locked, effective }, group)
    }

    /// Tell an app about a key, a button or movement.
    pub fn send_input(&mut self, c: u32, e: &CoreEvent) {
        let kind = e.response_type;
        if kind == 3 && self.input.repeating {
            // Here a held key goes down again and again without coming up.
            return;
        }
        let (mods, group) = self.modifiers(c);
        let (deviceid, sourceid) = device(kind);
        let state = u32::from(u16::from(e.state));
        let mut mask = 0;
        let mut axisvalues = vec![];
        if deviceid == POINTER {
            let wheel = &self.input.scrolled;
            let all = [
                (true, e.root_x as i32),
                (true, e.root_y as i32),
                (wheel.moved.1, wheel.total.1),
                (wheel.moved.0, wheel.total.0),
            ];
            for (i, (_, v)) in all.into_iter().enumerate().filter(|(_, (on, _))| *on) {
                mask |= 1 << i;
                axisvalues.push(whole(v));
            }
        }
        let extra = self.input.repeating || (kind == 4 || kind == 5) && self.input.emulated;
        let event = ButtonPressEvent {
            response_type: GE_GENERIC_EVENT,
            extension: XINPUT.major,
            sequence: 0,
            length: 0,
            event_type: kind as u16,
            deviceid,
            time: e.time,
            detail: e.detail as u32,
            root: ROOT,
            event: e.event,
            child: e.child,
            root_x: fixed(e.root_x),
            root_y: fixed(e.root_y),
            event_x: fixed(e.event_x),
            event_y: fixed(e.event_y),
            sourceid,
            // They have different names for each kind, but the same number.
            flags: if extra { EXTRA.into() } else { 0u32.into() },
            mods: ModifierInfo { effective: state & 0xff, ..mods },
            group,
            button_mask: vec![state >> 8 << 1],
            valuator_mask: vec![mask],
            axisvalues,
        };
        self.long_event(c, event);
    }

    /// The pointer or the focus came to a window or left it.
    pub fn send_crossing(&mut self, c: u32, e: &CoreEvent, mode: CoreMode, detail: Detail, focus: bool) {
        let (mods, group) = self.modifiers(c);
        let (deviceid, sourceid) = device(e.response_type);
        let event = EnterEvent {
            response_type: GE_GENERIC_EVENT,
            extension: XINPUT.major,
            sequence: 0,
            length: 0,
            event_type: e.response_type as u16,
            deviceid,
            time: e.time,
            sourceid,
            mode: u8::from(mode).into(),
            detail: u8::from(detail).into(),
            root: ROOT,
            event: e.event,
            child: e.child,
            root_x: fixed(e.root_x),
            root_y: fixed(e.root_y),
            event_x: fixed(e.event_x),
            event_y: fixed(e.event_y),
            same_screen: true,
            focus,
            mods,
            group,
            buttons: vec![(self.input.buttons as u32) >> 8 << 1],
        };
        self.long_event(c, event);
    }

    /// The device itself did something, wherever the pointer is. That is for the
    /// app that the user is using, like everything else.
    pub fn raw_input(&mut self, kind: u8, detail: u32, moved: Motion) {
        let mut listeners = self.listeners(ROOT, kind + 11);
        listeners.retain(|c| self.is_used(*c));
        for c in listeners {
            let (deviceid, sourceid) = device(kind);
            let (mask, values, raw) = match kind {
                6 => (vec![3], vec![fine(moved.x), fine(moved.y)], vec![fine(moved.raw_x), fine(moved.raw_y)]),
                _ => (vec![0], vec![], vec![]),
            };
            let event = RawButtonPressEvent {
                response_type: GE_GENERIC_EVENT,
                extension: XINPUT.major,
                sequence: 0,
                length: 0,
                event_type: kind as u16 + 11,
                deviceid,
                time: self.time(),
                detail,
                sourceid,
                flags: if self.input.emulated { EXTRA.into() } else { 0u32.into() },
                valuator_mask: mask,
                axisvalues: values,
                axisvalues_raw: raw,
            };
            self.long_event(c, event);
        }
    }

    /// Chromium crashes if all four, with a byte before each, have a length that
    /// can be divided by four.
    fn device_name(id: u16) -> &'static str {
        match id {
            POINTER => "Virtual core pointer",
            KEYBOARD => "Virtual core keyboard",
            POINTER_SOURCE => "BlackWind mouse",
            _ => "BlackWind keyboard",
        }
    }

    /// As much as this app knows of.
    fn device_info(&mut self, c: u32, id: u16) -> XIDeviceInfo {
        let class = |sourceid, data: DeviceClassData| {
            let mut class = DeviceClass { len: 0, sourceid, data };
            let mut bytes = Vec::new();
            class.serialize_into(&mut bytes);
            class.len = (bytes.len() / 4) as u16;
            class
        };
        let (type_, attachment) = match id {
            POINTER => (DeviceType::MASTER_POINTER, KEYBOARD),
            KEYBOARD => (DeviceType::MASTER_KEYBOARD, POINTER),
            POINTER_SOURCE => (DeviceType::SLAVE_POINTER, POINTER),
            _ => (DeviceType::SLAVE_KEYBOARD, KEYBOARD),
        };
        let classes = if id == POINTER || id == POINTER_SOURCE {
            let labels = BUTTONS.map(|n| self.atom(n)).to_vec();
            let state = vec![(self.input.buttons as u32) >> 8 << 1];
            let mut all = vec![class(POINTER_SOURCE, DeviceClassData::Button(DeviceClassDataButton { state, labels }))];
            let (at, wheel) = (self.input.pointer, self.input.scrolled.total);
            let axes = [("Rel X", at.0), ("Rel Y", at.1), ("Rel Vert Scroll", wheel.1), ("Rel Horiz Scroll", wheel.0)];
            for (i, (label, value)) in axes.into_iter().enumerate() {
                let valuator = DeviceClassDataValuator {
                    number: i as u16,
                    label: self.atom(label),
                    min: whole(-1),
                    max: whole(-1),
                    value: whole(value),
                    resolution: 1,
                    // Like any mouse. Otherwise SDL takes raw motion for places.
                    mode: ValuatorMode::RELATIVE,
                };
                all.push(class(POINTER_SOURCE, DeviceClassData::Valuator(valuator)));
            }
            for (number, scroll_type) in [(2, ScrollType::VERTICAL), (3, ScrollType::HORIZONTAL)] {
                let flags = if number == 2 { ScrollFlags::PREFERRED } else { 0u32.into() };
                let scroll = DeviceClassDataScroll { number, scroll_type, flags, increment: whole(NOTCH) };
                all.push(class(POINTER_SOURCE, DeviceClassData::Scroll(scroll)));
            }
            if self.clients.get(&c).is_some_and(|c| c.knows_gestures) {
                all.push(class(POINTER_SOURCE, DeviceClassData::Gesture(DeviceClassDataGesture { num_touches: 5 })));
            }
            all
        } else {
            vec![class(KEYBOARD_SOURCE, DeviceClassData::Key(DeviceClassDataKey { keys: (8..=255).collect() }))]
        };
        XIDeviceInfo { deviceid: id, type_, attachment, enabled: true, name: Self::device_name(id).into(), classes }
    }

    fn check_device(id: u16) -> Res {
        if DEVICES.contains(&id) {
            Ok(())
        } else {
            Err(Fail(XINPUT.error, id as u32))
        }
    }

    fn select_events(&mut self, c: u32, r: XISelectEventsRequest) -> Res {
        self.window(r.window)?;
        for m in r.masks.iter() {
            if m.deviceid > ALL_MASTERS {
                Self::check_device(m.deviceid)?;
            }
            let mask = m.mask.first().map_or(0, |m| u32::from(*m));
            let swipe_ends = m.mask.get(1).is_some_and(|m| u32::from(*m) & 1 != 0);
            if ![0, PINCHES].contains(&(mask & PINCHES)) || mask & SWIPES != if swipe_ends { SWIPES } else { 0 } {
                return Err(Fail(BAD_VALUE, 0));
            }
            // Everything about keys, buttons and gestures, and where the pointer is.
            let private = 0x3e07e | PINCHES | SWIPES;
            if mask & private != 0 && !self.may_watch(c, r.window) {
                return Err(Fail(BAD_ACCESS, r.window));
            }
            let masks = &mut self.windows.get_mut(&r.window).unwrap().input_masks;
            // Only one can get clicks, since it grabs the pointer. The same goes for gestures.
            let alone = mask & (1 << 4 | PINCHES | SWIPES);
            if masks.iter().any(|((o, _), m)| *o != c && m & alone != 0) {
                return Err(Fail(BAD_ACCESS, r.window));
            }
            if masks.len() > MAX_MASKS * MAX_MASKS {
                return Err(Fail(BAD_ALLOC, 0));
            }
            masks.insert((c, m.deviceid), mask);
            masks.retain(|_, m| *m != 0);
        }
        Ok(())
    }

    pub fn xinput(&mut self, c: u32, request: R) -> Res {
        match request {
            R::GeQueryVersion(_) => {
                let r = x11rb_protocol::protocol::ge::QueryVersionReply {
                    sequence: 0,
                    length: 0,
                    major_version: 1,
                    minor_version: 0,
                };
                self.reply(c, r);
            }
            R::XinputGetExtensionVersion(_) => {
                let r = GetExtensionVersionReply {
                    xi_reply_type: 1,
                    sequence: 0,
                    length: 0,
                    server_major: 2,
                    server_minor: 2,
                    present: true,
                };
                self.reply(c, r);
            }
            R::XinputListInputDevices(_) => {
                let uses = [
                    DeviceUse::IS_X_POINTER,
                    DeviceUse::IS_X_KEYBOARD,
                    DeviceUse::IS_X_EXTENSION_POINTER,
                    DeviceUse::IS_X_EXTENSION_KEYBOARD,
                ];
                let mut r = ListInputDevicesReply {
                    xi_reply_type: 2,
                    sequence: 0,
                    length: 0,
                    devices: vec![],
                    infos: vec![],
                    names: vec![],
                };
                for (id, device_use) in DEVICES.zip(uses) {
                    let keys = matches!(id, KEYBOARD | KEYBOARD_SOURCE);
                    let device_type = self.atom(if keys { "KEYBOARD" } else { "MOUSE" });
                    r.devices.push(DeviceInfo { device_type, device_id: id as u8, num_class_info: 1, device_use });
                    let key = InputInfoInfoKey { min_keycode: 8, max_keycode: 255, num_keys: 248 };
                    let button = InputInfoInfoButton { num_buttons: BUTTONS.len() as u16 };
                    let info = if keys { InputInfoInfo::Key(key) } else { InputInfoInfo::Button(button) };
                    r.infos.push(InputInfo { len: if keys { 8 } else { 4 }, info });
                    r.names.push(Str { name: Self::device_name(id).into() });
                }
                self.reply(c, r);
            }
            R::XinputXIQueryVersion(r) => {
                if r.major_version < 2 {
                    return Err(Fail(BAD_VALUE, r.major_version as u32));
                }
                let minor_version = if r.major_version > 2 { 4 } else { r.minor_version.min(4) };
                if let Some(client) = self.clients.get_mut(&c) {
                    client.knows_gestures = minor_version >= 4;
                }
                self.reply(c, XIQueryVersionReply { sequence: 0, length: 0, major_version: 2, minor_version });
            }
            R::XinputXIQueryDevice(r) => {
                let ids: Vec<u16> = match r.deviceid {
                    ALL => DEVICES.collect(),
                    ALL_MASTERS => vec![POINTER, KEYBOARD],
                    d => Self::check_device(d).map(|_| vec![d])?,
                };
                let infos = ids.into_iter().map(|d| self.device_info(c, d)).collect();
                self.reply(c, XIQueryDeviceReply { sequence: 0, length: 0, infos });
            }
            R::XinputXISelectEvents(r) => return self.select_events(c, r),
            R::XinputXIGetSelectedEvents(r) => {
                let all = self.window(r.window)?.input_masks.iter().filter(|((o, _), _)| *o == c);
                let words = |m: u32| [m].into_iter().chain((m & SWIPES != 0).then_some(1)).map(Into::into).collect();
                let masks = all.map(|((_, d), m)| EventMask { deviceid: *d, mask: words(*m) }).collect();
                self.reply(c, XIGetSelectedEventsReply { sequence: 0, length: 0, masks });
            }
            R::XinputXIQueryPointer(r) => {
                self.window(r.window)?;
                Self::check_device(r.deviceid)?;
                let e = self.input_event(0, 0, r.window, self.input.inside, 0, 0);
                let (mods, group) = self.modifiers(c);
                let r = XIQueryPointerReply {
                    sequence: 0,
                    length: 0,
                    root: ROOT,
                    child: e.child,
                    root_x: fixed(e.root_x),
                    root_y: fixed(e.root_y),
                    win_x: fixed(e.event_x),
                    win_y: fixed(e.event_y),
                    same_screen: true,
                    mods,
                    group,
                    buttons: vec![(self.input.buttons as u32) >> 8 << 1],
                };
                self.reply(c, r);
            }
            R::XinputXIGetClientPointer(_) => {
                self.reply(c, XIGetClientPointerReply { sequence: 0, length: 0, set: true, deviceid: POINTER });
            }
            R::XinputXIGetFocus(r) => {
                Self::check_device(r.deviceid)?;
                self.reply(c, XIGetFocusReply { sequence: 0, length: 0, focus: self.input.focus.0 });
            }
            R::XinputXISetFocus(r) => {
                use x11rb_protocol::protocol::xproto::{InputFocus, SetInputFocusRequest};
                let r = SetInputFocusRequest { revert_to: InputFocus::PARENT, focus: r.window, time: r.time };
                return self.set_input_focus(c, r);
            }
            R::XinputXIGrabDevice(r) => {
                self.window(r.window)?;
                Self::check_device(r.deviceid)?;
                let (mask, owner_events) = (first(&r.mask), r.owner_events == GrabOwner::OWNER);
                let grab = Grab {
                    client: c,
                    window: r.window,
                    owner_events,
                    mask,
                    until_up: None,
                    implicit: false,
                    xi: true,
                    cursor: r.cursor,
                    confine: 0,
                };
                let keys = matches!(r.deviceid, KEYBOARD | KEYBOARD_SOURCE);
                let status = self.start_grab(keys, grab);
                self.reply(c, XIGrabDeviceReply { sequence: 0, length: 0, status });
            }
            R::XinputXIUngrabDevice(r) => {
                Self::check_device(r.deviceid)?;
                match r.deviceid {
                    KEYBOARD | KEYBOARD_SOURCE => self.ungrab_keyboard(c),
                    _ => self.ungrab_pointer(c),
                }
            }
            R::XinputXIPassiveGrabDevice(r) => {
                self.window(r.grab_window)?;
                let (mask, owner_events) = (first(&r.mask), r.owner_events == GrabOwner::OWNER);
                let window = r.grab_window;
                let grab = Grab {
                    client: c,
                    window,
                    owner_events,
                    mask,
                    until_up: None,
                    implicit: false,
                    xi: true,
                    cursor: r.cursor,
                    confine: 0,
                };
                let mut failed = vec![];
                let keys = r.grab_type == GrabType::KEYCODE;
                // The others are for the pointer or focus coming to a window.
                if keys || r.grab_type == GrabType::BUTTON {
                    let detail = u8::try_from(r.detail).map_err(|_| Fail(BAD_VALUE, r.detail))?;
                    for m in r.modifiers.iter() {
                        if self.wait_for_grab(keys, grab, detail, any(*m)).is_err() {
                            failed.push(GrabModifierInfo { modifiers: *m, status: GrabStatus::ALREADY_GRABBED });
                        }
                    }
                }
                self.reply(c, XIPassiveGrabDeviceReply { sequence: 0, length: 0, modifiers: failed });
            }
            R::XinputXIPassiveUngrabDevice(r) => {
                self.window(r.grab_window)?;
                let keys = r.grab_type == GrabType::KEYCODE;
                if keys || r.grab_type == GrabType::BUTTON {
                    let detail = u8::try_from(r.detail).map_err(|_| Fail(BAD_VALUE, r.detail))?;
                    for m in r.modifiers.iter() {
                        self.remove_waiting(keys, c, r.grab_window, detail, any(*m))?;
                    }
                }
            }
            R::XinputXIChangeCursor(r) => return self.set_window_cursor(r.window, r.cursor),
            R::XinputXIListProperties(r) => {
                Self::check_device(r.deviceid)?;
                self.reply(c, XIListPropertiesReply { sequence: 0, length: 0, properties: vec![] });
            }
            R::XinputXIGetProperty(r) => {
                Self::check_device(r.deviceid)?;
                // There are none.
                let mut none = vec![0; 32];
                none[0] = 1;
                self.reply_bytes(c, none);
            }
            R::XinputXIWarpPointer(r) => {
                Self::check_device(r.deviceid)?;
                let from = (r.src_win, (r.src_x >> 16, r.src_y >> 16), (r.src_width.into(), r.src_height.into()));
                return self.warp(c, from, r.dst_win, (r.dst_x >> 16, r.dst_y >> 16));
            }
            // Nothing is ever frozen, and there is one pointer.
            R::XinputXIAllowEvents(_) | R::XinputXISetClientPointer(_) => {}
            // The devices aren't theirs to change.
            R::XinputXIChangeHierarchy(_) | R::XinputXIChangeProperty(_) | R::XinputXIDeleteProperty(_) => {
                return Err(Fail(BAD_ACCESS, 0));
            }
            other => return self.xinput1(c, other),
        }
        Ok(())
    }
}

/// "Any modifier" has another bit in the core protocol.
fn any(modifiers: u32) -> u16 {
    if modifiers >> 31 != 0 {
        0x8000
    } else {
        modifiers as u16 & 0xff
    }
}
