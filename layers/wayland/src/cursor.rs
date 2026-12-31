// SPDX-License-Identifier: MIT
//! What the pointer looks like: a surface that an app draws, or the name of a
//! shape.
use crate::earlier::{maybe, Globals};
use crate::surface::Role;
use crate::{Id, State};
use bwos::SharedMemory;
use bwwm::{Shape, MAX_CURSOR};
use wayland_protocols::wp::cursor_shape::v1::server::{
    wp_cursor_shape_device_v1::{self, Shape as Name, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1},
};
use wayland_server::protocol::{wl_pointer, wl_pointer::WlPointer, wl_surface::WlSurface};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub const GLOBALS: Globals =
    &[("wp_cursor_shape_manager_v1", |d, _| d.create_global::<State, WpCursorShapeManagerV1, ()>(1, ()))];

/// What says the shape of this pointer.
pub struct Device {
    pointer: Option<WlPointer>,
}
bw_abi::keep!(struct Device { pointer with maybe });

fn shape(name: Name) -> Shape {
    match name {
        Name::Help | Name::ContextMenu => Shape::Help,
        Name::Pointer => Shape::Hand,
        Name::Progress => Shape::Progress,
        Name::Wait => Shape::Wait,
        Name::Cell | Name::Crosshair => Shape::Cross,
        Name::Text | Name::VerticalText => Shape::Text,
        Name::Alias | Name::Copy => Shape::Copy,
        Name::Move | Name::Grab | Name::Grabbing | Name::AllScroll => Shape::Move,
        Name::NoDrop | Name::NotAllowed => Shape::Forbidden,
        Name::EResize | Name::WResize | Name::EwResize | Name::ColResize => Shape::ResizeX,
        Name::NResize | Name::SResize | Name::NsResize | Name::RowResize => Shape::ResizeY,
        Name::NwResize | Name::SeResize | Name::NwseResize => Shape::ResizeDown,
        Name::NeResize | Name::SwResize | Name::NeswResize => Shape::ResizeUp,
        _ => Shape::Arrow,
    }
}

impl State {
    /// This surface is for a cursor or for what is dragged, not for a window.
    /// False if it is something else already.
    pub fn not_a_window(&mut self, id: Id) -> bool {
        match self.surfaces.get_mut(&id).map(|s| &mut s.role) {
            Some(role @ (Role::None | Role::Cursor)) => {
                *role = Role::Cursor;
                true
            }
            _ => false,
        }
    }

    pub fn set_cursor(&mut self, pointer: &WlPointer, surface: Option<WlSurface>, hot: (i32, i32), serial: u32) {
        let entered = self.seat.entered.unwrap_or(serial);
        // It was for the time before, when the pointer had left and come back.
        if entered.wrapping_sub(serial) as i32 > 0 {
            return;
        }
        let id = surface.and_then(|s| s.data::<Id>().copied());
        if id.is_some_and(|id| !self.not_a_window(id)) {
            // The protocol wants exactly that number, but some apps give a later one, as other compositors take those.
            if serial != entered {
                return;
            }
            return pointer.post_error(wl_pointer::Error::Role, "surface already has a role");
        }
        if !self.pointer_belongs_to(pointer) {
            return;
        }
        self.cursor = id.map(|id| (id, hot));
        match id {
            Some(_) => self.draw_cursor(),
            None => {
                let r = self.compositor.pointer(Shape::Nothing);
                self.sent(r);
            }
        }
    }

    /// Show what the cursor's surface has now.
    pub fn draw_cursor(&mut self) {
        let Some((id, (x, y))) = self.cursor else { return };
        let Some(c) = self.surfaces.get(&id).and_then(|s| s.content.as_ref()) else {
            let r = self.compositor.pointer(Shape::Nothing);
            return self.sent(r);
        };
        let most = MAX_CURSOR as i32;
        let offset = self.content_offset(id);
        let right = offset.0.saturating_add(c.w).max(0);
        let bottom = offset.1.saturating_add(c.h).max(0);
        let mut left = offset.0.min(0);
        let mut top = offset.1.min(0);
        if right.saturating_sub(left) > most {
            left = if offset.0 > most { offset.0 } else { right - most };
        }
        if bottom.saturating_sub(top) > most {
            top = if offset.1 > most { offset.1 } else { bottom - most };
        }
        let (w, h) = (right.saturating_sub(left).clamp(1, most), bottom.saturating_sub(top).clamp(1, most));
        let mut pixels = vec![0; (w * h) as usize];
        let from_x = left.saturating_sub(offset.0).max(0);
        let from_y = top.saturating_sub(offset.1).max(0);
        let to_x = offset.0.saturating_sub(left).max(0);
        let to_y = offset.1.saturating_sub(top).max(0);
        let copy_w = c.w.saturating_sub(from_x).min(w.saturating_sub(to_x));
        let copy_h = c.h.saturating_sub(from_y).min(h.saturating_sub(to_y));
        for row in 0..copy_h {
            let source = c.row(from_y + row);
            let source = &source[from_x as usize..(from_x + copy_w) as usize];
            let start = ((to_y + row) * w + to_x) as usize;
            pixels[start..start + copy_w as usize].copy_from_slice(source);
        }
        let hot = (x.saturating_sub(left).clamp(0, w - 1) as u32, y.saturating_sub(top).clamp(0, h - 1) as u32);
        self.last_buffer = self.last_buffer.wrapping_add(1);
        let n = self.last_buffer;
        let r = SharedMemory::create(pixels.len() * 4).and_then(|m| {
            m.copy_in(0, &pixels);
            self.compositor.attach(n, &m)?;
            self.compositor.pointer_image(n, (w as u32, h as u32), hot)?;
            // It is copied, so nobody needs this any more.
            self.compositor.detach(n)
        });
        self.sent(r);
    }
}

impl GlobalDispatch<WpCursorShapeManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WpCursorShapeManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<WpCursorShapeManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpCursorShapeManagerV1,
        request: wp_cursor_shape_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wp_cursor_shape_manager_v1::Request::GetPointer { cursor_shape_device, pointer } => {
                init.init(cursor_shape_device, Device { pointer: Some(pointer) });
            }
            // There are no tablets, so nobody can have a tool for one.
            wp_cursor_shape_manager_v1::Request::GetTabletToolV2 { cursor_shape_device, .. } => {
                init.init(cursor_shape_device, Device { pointer: None });
            }
            _ => {}
        }
    }
}

impl Dispatch<WpCursorShapeDeviceV1, Device> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &WpCursorShapeDeviceV1,
        request: wp_cursor_shape_device_v1::Request,
        of: &Device,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let wp_cursor_shape_device_v1::Request::SetShape { shape: name, .. } = request else { return };
        let Ok(name) = name.into_result() else {
            return device.post_error(wp_cursor_shape_device_v1::Error::InvalidShape, "unknown shape");
        };
        if of.pointer.as_ref().is_some_and(|p| state.pointer_belongs_to(p)) {
            state.cursor = None;
            let r = state.compositor.pointer(shape(name));
            state.sent(r);
        }
    }
}
