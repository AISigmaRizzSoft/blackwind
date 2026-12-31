// SPDX-License-Identifier: MIT
//! Copy and paste, the primary selection, and drag and drop.
//!
//! The compositor keeps track of what is offered, by apps of all layers. Even
//! what one app here takes from another goes through it, so there is only one
//! way that things work.
use crate::earlier::{object, objects, Globals};
use crate::{keep_alive, Id, State};
use bw_abi::keep;
use bwwm::{Kind, Paste, COPY, MOVE_HERE};
use std::collections::BTreeMap;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Mutex;
use wayland_protocols::ext::data_control::v1::server::{
    ext_data_control_device_v1::{self as control_device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::{self as control_manager, ExtDataControlManagerV1},
    ext_data_control_offer_v1::{self as control_offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as control_source, ExtDataControlSourceV1},
};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{self as primary_manager, ZwpPrimarySelectionDeviceManagerV1},
    zwp_primary_selection_device_v1::{self as primary_device, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self as primary_offer, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self as primary_source, ZwpPrimarySelectionSourceV1},
};
use wayland_server::backend::ClientId;
use wayland_server::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{self, DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

const MAX_TYPES: usize = 256;

#[derive(Default)]
pub struct Types {
    names: Vec<String>,
    actions: u32,
    /// Used up; the protocol allows no second time.
    number: u32,
    used_for: Option<Kind>,
}
keep!(struct Types { names, actions, number, used_for });

/// What an app offers.
#[derive(Clone)]
enum Source {
    Data(WlDataSource),
    Primary(ZwpPrimarySelectionSourceV1),
    Control(ExtDataControlSourceV1),
}
keep!(enum Source { Data(source with object), Primary(source with object), Control(source with object) });

/// What an app made of a drag over it.
#[derive(Default)]
pub struct Answer {
    /// The offer, by the compositor's number.
    offer: u32,
    drag: bool,
    /// What the source allows, if it is one of ours.
    allowed: u32,
    accepted: bool,
    action: u32,
    dropped: bool,
    finished: bool,
}
keep!(struct Answer { offer, drag, allowed, accepted, action, dropped, finished });

#[derive(Default)]
pub struct Clipboard {
    devices: Vec<WlDataDevice>,
    primary_devices: Vec<ZwpPrimarySelectionDeviceV1>,
    /// Those of tools for the clipboard, which hear of everything.
    control_devices: Vec<ExtDataControlDeviceV1>,
    /// By the numbers that the compositor knows them by.
    sources: BTreeMap<u32, Source>,
    last_source: u32,
    /// What is offered now, by kind: the compositor's number, ours, formats.
    offered: [Option<(u32, u32, Vec<String>)>; 3],
    /// The surface that something is being dragged over.
    over: Option<Id>,
}
keep!(
    struct Clipboard {
        devices with objects, primary_devices with objects, control_devices with objects = Vec::new(), sources,
        last_source, offered, over
    }
);

/// The two protocols number the actions as BlackWind does.
const _: () = assert!(DndAction::Copy.bits() == COPY && DndAction::Move.bits() == MOVE_HERE);
const ACTIONS: u32 = COPY | MOVE_HERE;

pub const GLOBALS: Globals = &[
    ("wl_data_device_manager", |d, _| d.create_global::<State, WlDataDeviceManager, ()>(3, ())),
    ("zwp_primary_selection_device_manager_v1", |d, _| {
        d.create_global::<State, ZwpPrimarySelectionDeviceManagerV1, ()>(1, ())
    }),
    // Every app sees what kinds of things there are, but has to be allowed to read them.
    ("ext_data_control_manager_v1", |d, _| d.create_global::<State, ExtDataControlManagerV1, ()>(1, ())),
];

fn is_of(r: &impl Resource, client: &Client) -> bool {
    r.client().is_some_and(|c| c.id() == client.id())
}

impl State {
    /// The compositor says what is offered now.
    pub fn offered(&mut self, kind: Kind, offer: u32, source: u32) {
        let formats = self.compositor.formats(kind, offer);
        self.clipboard.offered[kind as usize] = formats.map(|f| (offer, source, f));
        if kind != Kind::Dragged {
            self.offer(kind);
            keep_alive(&mut self.clipboard.control_devices);
            self.clipboard.control_devices.iter().for_each(|d| self.offer_control(d, kind));
        }
    }

    /// Tell the app with the keyboard focus what it could paste.
    pub fn offer_clipboard(&mut self) {
        self.offer(Kind::Copied);
        self.offer(Kind::Selected);
    }

    fn new_offer(&self, device: &WlDataDevice, client: &Client, kind: Kind) -> Option<WlDataOffer> {
        let (offer, source, formats) = self.clipboard.offered[kind as usize].as_ref()?;
        let allowed = match self.clipboard.sources.get(source) {
            Some(Source::Data(s)) if s.version() >= 3 => {
                s.data::<Mutex<Types>>().map_or(COPY, |t| t.lock().unwrap().actions)
            }
            Some(_) => COPY,
            None => ACTIONS,
        };
        let drag = kind == Kind::Dragged;
        let answer = Mutex::new(Answer { offer: *offer, drag, allowed, ..Default::default() });
        let new = client.create_resource::<WlDataOffer, _, State>(&self.display, device.version(), answer).ok()?;
        device.data_offer(&new);
        formats.iter().for_each(|t| new.offer(t.clone()));
        if drag && new.version() >= 3 {
            new.source_actions(DndAction::from_bits_truncate(allowed));
        }
        Some(new)
    }

    /// Tell a tool for the clipboard what is there now.
    fn offer_control(&self, device: &ExtDataControlDeviceV1, kind: Kind) {
        let new = self.clipboard.offered[kind as usize].as_ref().and_then(|(offer, _, formats)| {
            let client = device.client()?;
            let new = client
                .create_resource::<ExtDataControlOfferV1, u32, State>(&self.display, device.version(), *offer)
                .ok()?;
            device.data_offer(&new);
            formats.iter().for_each(|t| new.offer(t.clone()));
            Some(new)
        });
        if kind == Kind::Copied {
            device.selection(new.as_ref());
        } else {
            device.primary_selection(new.as_ref());
        }
    }

    fn offer(&mut self, kind: Kind) {
        let Some(client) = self.keyboard_client() else { return };
        keep_alive(&mut self.clipboard.devices);
        keep_alive(&mut self.clipboard.primary_devices);
        if kind == Kind::Copied {
            for device in self.clipboard.devices.iter().filter(|d| is_of(*d, &client)) {
                device.selection(self.new_offer(device, &client, kind).as_ref());
            }
            return;
        }
        for device in self.clipboard.primary_devices.iter().filter(|d| is_of(*d, &client)) {
            let new = self.clipboard.offered[kind as usize].as_ref().and_then(|(offer, _, formats)| {
                let new = client
                    .create_resource::<ZwpPrimarySelectionOfferV1, u32, State>(&self.display, device.version(), *offer)
                    .ok()?;
                device.data_offer(&new);
                formats.iter().for_each(|t| new.offer(t.clone()));
                Some(new)
            });
            device.selection(new.as_ref());
        }
    }

    /// Offer something of an app to everybody.
    fn publish(&mut self, kind: Kind, source: Source, formats: &[String]) {
        self.clipboard.last_source = self.clipboard.last_source.wrapping_add(1).max(1);
        let number = self.clipboard.last_source;
        let types = match &source {
            Source::Data(s) => s.data::<Mutex<Types>>(),
            Source::Control(s) => s.data::<Mutex<Types>>(),
            Source::Primary(_) => None,
        };
        if let Some(t) = types {
            let mut t = t.lock().unwrap();
            t.number = number;
            t.used_for = Some(kind);
        }
        self.clipboard.sources.insert(number, source);
        // Nothing at all would mean to take the offer back.
        let nothing = [String::from("application/x-nothing")];
        let r = self.compositor.offer(kind, number, if formats.is_empty() { &nothing } else { formats });
        self.sent(r);
    }

    /// Nobody is interested in it any more.
    pub fn offer_cancelled(&mut self, source: u32) {
        match self.clipboard.sources.remove(&source) {
            Some(Source::Data(s)) => s.cancelled(),
            Some(Source::Primary(s)) => s.cancelled(),
            Some(Source::Control(s)) => s.cancelled(),
            None => {}
        }
    }

    /// Clear what this app has copied or selected.
    fn take_back(&mut self, kind: Kind, client: &Client) {
        let Some((_, source, _)) = &self.clipboard.offered[kind as usize] else { return };
        let ours = match self.clipboard.sources.get(source) {
            Some(Source::Data(s)) => is_of(s, client),
            Some(Source::Primary(s)) => is_of(s, client),
            Some(Source::Control(s)) => is_of(s, client),
            None => false,
        };
        if ours {
            let r = self.compositor.offer(kind, *source, &[]);
            self.sent(r);
        }
    }

    fn source_gone(&mut self, number: u32) {
        if self.clipboard.sources.remove(&number).is_some() {
            for kind in Kind::ALL {
                let r = self.compositor.offer(kind, number, &[]);
                self.sent(r);
            }
        }
    }

    /// Somebody wants what an app here has offered.
    pub fn paste(&mut self, p: Paste) {
        // If the source is gone, closing the pipe says so.
        let to = OwnedFd::from(p.to);
        match self.clipboard.sources.get(&p.source) {
            Some(Source::Data(s)) => s.send(p.format, to.as_fd()),
            Some(Source::Primary(s)) => s.send(p.format, to.as_fd()),
            Some(Source::Control(s)) => s.send(p.format, to.as_fd()),
            None => {}
        }
    }

    pub fn receive(&mut self, offer: u32, format: &str, to: OwnedFd) {
        let r = self.compositor.paste(offer, format, &to.into());
        self.sent(r);
    }

    // Something dragged over our windows.

    fn devices_on(&self, id: Id) -> Vec<WlDataDevice> {
        let Some(client) = self.surfaces.get(&id).and_then(|s| s.resource.client()) else { return vec![] };
        self.clipboard.devices.iter().filter(|d| d.is_alive() && is_of(*d, &client)).cloned().collect()
    }

    pub fn drag_moved(&mut self, window: Id, x: i32, y: i32) {
        let Some(area) = self.windows.get(&window).map(|w| w.area) else { return };
        let (x, y) = (x + area.x, y + area.y);
        let at = |(id, dx, dy): &(Id, i32, i32)| {
            let offset = self.content_offset(*id);
            (*id, x.saturating_sub(*dx).saturating_add(offset.0), y.saturating_sub(*dy).saturating_add(offset.1))
        };
        let target = self.parts(window).iter().rev().map(at).find(|(id, x, y)| self.takes(*id, *x, *y));
        let new = target.map(|t| t.0) != self.clipboard.over;
        if new {
            self.drag_left();
        }
        let Some((id, x, y)) = target else { return };
        let (x, y) = (x as f64, y as f64);
        let (serial, time) = (self.serial(), self.time());
        self.clipboard.over = Some(id);
        for device in self.devices_on(id) {
            if !new {
                device.motion(time, x, y);
            } else if let Some((client, s)) = device.client().zip(self.surfaces.get(&id)) {
                let offer = self.new_offer(&device, &client, Kind::Dragged);
                device.enter(serial, &s.resource, x, y, offer.as_ref());
            }
        }
    }

    pub fn drag_left(&mut self) {
        if let Some(id) = self.clipboard.over.take() {
            self.devices_on(id).iter().for_each(|d| d.leave());
            if let Some((offer, ..)) = self.clipboard.offered[Kind::Dragged as usize] {
                let r = self.compositor.accept(offer, 0);
                self.sent(r);
            }
        }
    }

    pub fn dropped_here(&mut self) {
        if let Some(id) = self.clipboard.over.take() {
            self.devices_on(id).iter().for_each(|d| d.drop());
        }
    }

    // What the source of a drag hears.

    fn dragged(&self, source: u32) -> Option<&WlDataSource> {
        match self.clipboard.sources.get(&source) {
            Some(Source::Data(s)) => Some(s),
            _ => None,
        }
    }

    pub fn drag_accepted(&mut self, source: u32, action: u32) {
        let Some(s) = self.dragged(source) else { return };
        let first = s.data::<Mutex<Types>>().and_then(|t| t.lock().unwrap().names.first().cloned());
        s.target(first.filter(|_| action != 0));
        if s.version() >= 3 {
            s.action(DndAction::from_bits_truncate(action));
        }
    }

    pub fn drag_dropped(&mut self, source: u32) {
        if let Some(s) = self.dragged(source).filter(|s| s.version() >= 3) {
            s.dnd_drop_performed();
        }
    }

    pub fn drag_finished(&mut self, source: u32, action: u32) {
        if let Some(Source::Data(s)) = self.clipboard.sources.remove(&source) {
            if s.version() >= 3 {
                if action == 0 {
                    return s.cancelled();
                }
                s.action(DndAction::from_bits_truncate(action));
                s.dnd_finished();
            }
        }
    }

    fn answer_drag(&mut self, a: &Answer) {
        let r = self.compositor.accept(a.offer, if a.accepted { a.action } else { 0 });
        self.sent(r);
    }

    fn finish_drag(&mut self, a: &mut Answer) {
        if a.drag && !std::mem::replace(&mut a.finished, true) {
            // Ignored if it was never dropped.
            let r = self.compositor.finish(a.offer, if a.accepted { a.action } else { 0 });
            self.sent(r);
        }
    }
}

impl GlobalDispatch<WlDataDeviceManager, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlDataDeviceManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => drop(init.init(id, Mutex::<Types>::default())),
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                state.clipboard.devices.push(init.init(id, ()));
                if state.keyboard_client().is_some_and(|c| c.id() == client.id()) {
                    state.offer(Kind::Copied);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Mutex<Types>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlDataSource,
        request: wl_data_source::Request,
        types: &Mutex<Types>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut types = types.lock().unwrap();
        match request {
            wl_data_source::Request::Offer { mime_type } if types.names.len() < MAX_TYPES => {
                types.names.push(mime_type);
            }
            wl_data_source::Request::SetActions { dnd_actions } => {
                types.actions = dnd_actions.into_result().map_or(0, |a| a.bits() & ACTIONS);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WlDataSource, types: &Mutex<Types>) {
        let number = types.lock().unwrap().number;
        state.source_gone(number);
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        device: &WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let (kind, source, allowed) = match request {
            // Only the app in use may change the clipboard, and only one that
            // the user presses a button on may start a drag. The compositor
            // knows no more than which layer it was.
            wl_data_device::Request::SetSelection { source, .. } => {
                (Kind::Copied, source, state.keyboard_client().is_some_and(|c| c.id() == client.id()))
            }
            wl_data_device::Request::StartDrag { source, origin, icon, .. } => {
                if let Some(icon) = icon.and_then(|i| i.data::<Id>().copied()) {
                    if !state.not_a_window(icon) {
                        return device.post_error(wl_data_device::Error::Role, "the icon has another role already");
                    }
                }
                // Without a source it stays within the app, which can do that
                // without us.
                if source.is_none() {
                    return;
                }
                (Kind::Dragged, source, origin.data::<Id>().is_some_and(|id| state.is_pressed_by(*id, client)))
            }
            _ => return,
        };
        let Some(source) = source else {
            // An app may always clear what it has put there, also while it isn't in use: password managers do.
            state.take_back(kind, client);
            return;
        };
        let Some(types) = source.data::<Mutex<Types>>() else { return };
        let (names, number, used_for) = {
            let t = types.lock().unwrap();
            (t.names.clone(), t.number, t.used_for)
        };
        if number != 0 {
            let same_selection = used_for == Some(kind)
                && matches!(state.clipboard.sources.get(&number), Some(Source::Data(current)) if current.id() == source.id());
            if same_selection && allowed {
                return;
            }
            return device.post_error(wl_data_device::Error::UsedSource, "source was used before");
        }
        if !allowed {
            return source.cancelled();
        }
        state.publish(kind, Source::Data(source), &names);
    }
}

impl Dispatch<WlDataOffer, Mutex<Answer>> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WlDataOffer,
        request: wl_data_offer::Request,
        answer: &Mutex<Answer>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut a = answer.lock().unwrap();
        match request {
            wl_data_offer::Request::Receive { mime_type, fd } => {
                a.dropped = true;
                state.receive(a.offer, &mime_type, fd);
            }
            wl_data_offer::Request::Accept { mime_type, .. } if a.drag => {
                a.accepted = mime_type.is_some();
                if resource.version() < 3 {
                    a.action = COPY;
                }
                state.answer_drag(&a);
            }
            wl_data_offer::Request::SetActions { dnd_actions, preferred_action } if a.drag => {
                let bits = |v: wayland_server::WEnum<DndAction>| v.into_result().map_or(0, |a| a.bits());
                let both = bits(dnd_actions) & a.allowed;
                let preferred = bits(preferred_action) & both;
                let old = a.action;
                a.action = [preferred, both & COPY, both & MOVE_HERE].into_iter().find(|a| *a != 0).unwrap_or(0);
                // GTK takes this as movement and asks again.
                if a.action != old {
                    resource.action(DndAction::from_bits_truncate(a.action));
                }
                state.answer_drag(&a);
            }
            wl_data_offer::Request::Finish => state.finish_drag(&mut a),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &WlDataOffer, answer: &Mutex<Answer>) {
        let mut a = answer.lock().unwrap();
        // Newer apps say when they are done. If they didn't, it went wrong.
        a.accepted &= resource.version() < 3 && a.dropped;
        state.finish_drag(&mut a);
    }
}

// The primary selection works the same way, under other names.

impl GlobalDispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZwpPrimarySelectionDeviceManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ZwpPrimarySelectionDeviceManagerV1,
        request: primary_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            primary_manager::Request::CreateSource { id } => drop(init.init(id, Mutex::<Types>::default())),
            primary_manager::Request::GetDevice { id, .. } => {
                state.clipboard.primary_devices.push(init.init(id, ()));
                if state.keyboard_client().is_some_and(|c| c.id() == client.id()) {
                    state.offer(Kind::Selected);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Mutex<Types>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionSourceV1,
        request: primary_source::Request,
        types: &Mutex<Types>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let primary_source::Request::Offer { mime_type } = request {
            let mut types = types.lock().unwrap();
            if types.names.len() < MAX_TYPES {
                types.names.push(mime_type);
            }
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, source: &ZwpPrimarySelectionSourceV1, _: &Mutex<Types>) {
        let is = |s: &Source| matches!(s, Source::Primary(p) if p == source);
        let gone: Vec<u32> = state.clipboard.sources.iter().filter(|(_, s)| is(s)).map(|(n, _)| *n).collect();
        gone.into_iter().for_each(|n| state.source_gone(n));
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ZwpPrimarySelectionDeviceV1,
        request: primary_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let primary_device::Request::SetSelection { source, .. } = request else { return };
        let allowed = state.keyboard_client().is_some_and(|c| c.id() == client.id());
        match source {
            Some(s) if !allowed => s.cancelled(),
            Some(s) => {
                let names = s.data::<Mutex<Types>>().map(|t| t.lock().unwrap().names.clone()).unwrap_or_default();
                state.publish(Kind::Selected, Source::Primary(s), &names);
            }
            None => state.take_back(Kind::Selected, client),
        }
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, u32> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionOfferV1,
        request: primary_offer::Request,
        offer: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let primary_offer::Request::Receive { mime_type, fd } = request {
            state.receive(*offer, &mime_type, fd);
        }
    }
}

// And for tools that have no window: what they set and get, whoever is in use.

impl GlobalDispatch<ExtDataControlManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ExtDataControlManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtDataControlManagerV1,
        request: control_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            control_manager::Request::CreateDataSource { id } => drop(init.init(id, Mutex::<Types>::default())),
            control_manager::Request::GetDataDevice { id, .. } => {
                let device = init.init(id, ());
                state.offer_control(&device, Kind::Copied);
                state.offer_control(&device, Kind::Selected);
                state.clipboard.control_devices.push(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Mutex<Types>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        source: &ExtDataControlSourceV1,
        request: control_source::Request,
        types: &Mutex<Types>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let control_source::Request::Offer { mime_type } = request {
            let mut types = types.lock().unwrap();
            if types.used_for.is_some() {
                source.post_error(control_source::Error::InvalidOffer, "the source is in use already");
            } else if types.names.len() < MAX_TYPES {
                types.names.push(mime_type);
            }
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &ExtDataControlSourceV1, types: &Mutex<Types>) {
        let number = types.lock().unwrap().number;
        state.source_gone(number);
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &ExtDataControlDeviceV1,
        request: control_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let (kind, source) = match request {
            control_device::Request::SetSelection { source } => (Kind::Copied, source),
            control_device::Request::SetPrimarySelection { source } => (Kind::Selected, source),
            _ => return,
        };
        // Nothing means to clear it, whoever's it is.
        let Some(source) = source else {
            let r = state.compositor.offer(kind, bwwm::ANY_SOURCE, &[]);
            return state.sent(r);
        };
        let Some(types) = source.data::<Mutex<Types>>() else { return };
        let (names, used) = {
            let t = types.lock().unwrap();
            (t.names.clone(), t.used_for.is_some())
        };
        if used {
            return device.post_error(control_device::Error::UsedSource, "source was used before");
        }
        {
            let mut types = types.lock().unwrap();
            types.used_for = Some(kind);
        }
        state.publish(kind, Source::Control(source), &names);
    }
}

impl Dispatch<ExtDataControlOfferV1, u32> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ExtDataControlOfferV1,
        request: control_offer::Request,
        offer: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let control_offer::Request::Receive { mime_type, fd } = request {
            state.receive_unseen(client, *offer, mime_type, fd);
        }
    }
}
