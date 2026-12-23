// SPDX-License-Identifier: MIT
//! Copy and paste between Wayland apps. Drag and drop isn't supported yet;
//! drags are cancelled as soon as they start.
use crate::{keep_alive, State};
use std::os::fd::AsFd;
use std::sync::Mutex;
use wayland_server::backend::ClientId;
use wayland_server::protocol::{
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{self, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

const MAX_TYPES: usize = 256;

type Types = Mutex<Vec<String>>;

#[derive(Default)]
pub struct Clipboard {
    devices: Vec<WlDataDevice>,
    copied: Option<WlDataSource>,
}

pub fn globals(display: &DisplayHandle) {
    display.create_global::<State, WlDataDeviceManager, ()>(3, ());
}

impl State {
    /// Tell the app with the keyboard focus what it could paste.
    pub fn offer_clipboard(&mut self) {
        let Some(client) = self.keyboard_client() else { return };
        keep_alive(&mut self.clipboard.devices);
        let copied = self.clipboard.copied.clone();
        for device in &self.clipboard.devices {
            if device.client().map(|c| c.id()) != Some(client.id()) {
                continue;
            }
            let offer = copied.as_ref().and_then(|source| {
                let version = device.version();
                let offer = client
                    .create_resource::<WlDataOffer, WlDataSource, State>(&self.display, version, source.clone())
                    .ok()?;
                device.data_offer(&offer);
                let types = source.data::<Types>()?.lock().unwrap();
                types.iter().for_each(|t| offer.offer(t.clone()));
                Some(offer)
            });
            device.selection(offer.as_ref());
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
            wl_data_device_manager::Request::CreateDataSource { id } => drop(init.init(id, Types::default())),
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                state.clipboard.devices.push(init.init(id, ()));
                if state.keyboard_client().is_some_and(|c| c.id() == client.id()) {
                    state.offer_clipboard();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Types> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlDataSource,
        request: wl_data_source::Request,
        types: &Types,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_data_source::Request::Offer { mime_type } = request {
            let mut types = types.lock().unwrap();
            if types.len() < MAX_TYPES {
                types.push(mime_type);
            }
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, source: &WlDataSource, _: &Types) {
        if state.clipboard.copied.as_ref() == Some(source) {
            state.clipboard.copied = None;
            state.offer_clipboard();
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::SetSelection { source, .. } => {
                // Only the app in use may change the clipboard.
                if state.keyboard_client().is_none_or(|c| c.id() != client.id()) {
                    source.iter().for_each(|s| s.cancelled());
                    return;
                }
                if state.clipboard.copied == source {
                    return;
                }
                if let Some(old) = std::mem::replace(&mut state.clipboard.copied, source) {
                    old.cancelled();
                }
                state.offer_clipboard();
            }
            wl_data_device::Request::StartDrag { source: Some(source), .. } => source.cancelled(),
            _ => {}
        }
    }
}

impl Dispatch<WlDataOffer, WlDataSource> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlDataOffer,
        request: wl_data_offer::Request,
        source: &WlDataSource,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // If the source is gone, closing the handle tells the app so.
        if let wl_data_offer::Request::Receive { mime_type, fd } = request {
            source.send(mime_type, fd.as_fd());
        }
    }
}
