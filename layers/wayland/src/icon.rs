// SPDX-License-Identifier: MIT
//! Icons that apps have for single windows. Those that only have a name count as none: that is mostly the one of the app,
//! which the shell knows better.
use crate::earlier::Globals;
use crate::surface::BufferInfo;
use crate::{Id, State};
use bwwm::MAX_ICON;
use std::sync::{Arc, Mutex};
use wayland_protocols::xdg::toplevel_icon::v1::server::{
    xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
    xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub const GLOBALS: Globals =
    &[("xdg_toplevel_icon_manager_v1", |d, _| d.create_global::<State, XdgToplevelIconManagerV1, ()>(1, ()))];

/// Larger ones than this aren't even looked at. Apps with those have smaller ones too.
const LARGEST: i32 = 1024;

/// A square with premultiplied colors.
pub struct Picture {
    side: u32,
    pixels: Vec<u32>,
}
bw_abi::keep!(struct Picture { side, pixels });

/// What an app has put together so far.
#[derive(Default)]
pub struct Icon {
    /// The best one for the compositor.
    picture: Option<Arc<Picture>>,
    /// A window has it, so it has to stay like that.
    used: bool,
}
bw_abi::keep!(struct Icon { picture, used });

/// Large enough is best, but not larger than it has to be.
fn rank(side: u32) -> (bool, u32) {
    if side >= MAX_ICON {
        (true, u32::MAX - side)
    } else {
        (false, side)
    }
}

impl State {
    /// Tell the compositor about a window's icon if that is new. It has to know the window.
    pub fn send_icon(&mut self, id: Id) {
        let Some(w) = self.windows.get(&id).filter(|w| w.new_icon) else { return };
        let Some(slot) = w.shown_slot() else { return };
        let r = match &w.icon {
            Some(p) => self.compositor.icon(slot, (p.side, p.side), &p.pixels),
            None => self.compositor.icon(slot, (0, 0), &[]),
        };
        // An older compositor hears of it later.
        let known = matches!(r, Ok(true));
        self.sent(r.map(drop));
        if let Some(w) = self.windows.get_mut(&id) {
            w.new_icon = !known;
        }
    }
}

impl GlobalDispatch<XdgToplevelIconManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<XdgToplevelIconManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let manager = init.init(new, ());
        manager.icon_size(MAX_ICON as i32);
        manager.done();
    }
}

impl Dispatch<XdgToplevelIconManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgToplevelIconManagerV1,
        request: xdg_toplevel_icon_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel_icon_manager_v1::Request::CreateIcon { id } => drop(init.init(id, Mutex::default())),
            // It counts from the next commit on, but nobody would notice.
            xdg_toplevel_icon_manager_v1::Request::SetIcon { toplevel, icon } => {
                let picture = icon.as_ref().and_then(|i| i.data::<Mutex<Icon>>()).and_then(|i| {
                    let mut icon = i.lock().unwrap();
                    icon.used = true;
                    icon.picture.clone()
                });
                let Some(id) = toplevel.data::<Id>().copied() else { return };
                if let Some(w) = state.windows.get_mut(&id) {
                    (w.icon, w.new_icon) = (picture, true);
                    state.send_icon(id);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevelIconV1, Mutex<Icon>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &XdgToplevelIconV1,
        request: xdg_toplevel_icon_v1::Request,
        icon: &Mutex<Icon>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel_icon_v1::{Error, Request};
        let mut icon = icon.lock().unwrap();
        if icon.used && !matches!(request, Request::Destroy) {
            return resource.post_error(Error::Immutable, "a window has this icon already");
        }
        if let Request::AddBuffer { buffer, .. } = request {
            // Read at once, so nothing depends on the buffer afterwards.
            let bad = |text: &str| resource.post_error(Error::InvalidBuffer, text);
            let Some(info) = buffer.data::<BufferInfo>() else { return bad("not a buffer") };
            let Some(side) = info.square() else { return bad("not a square in shared memory") };
            let better = icon.picture.as_ref().is_none_or(|p| rank(side as u32) >= rank(p.side));
            if side > LARGEST || !better {
                return;
            }
            match info.pixels() {
                Ok(pixels) => icon.picture = Some(Arc::new(Picture { side: side as u32, pixels })),
                Err(e) => bad(&format!("can't read buffer: {e}")),
            }
        }
    }
}
