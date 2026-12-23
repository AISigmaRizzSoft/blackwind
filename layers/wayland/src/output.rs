// SPDX-License-Identifier: MIT
//! The screen, as apps see it.
use crate::{keep_alive, State};
use wayland_server::protocol::wl_output::{self, Mode, Subpixel, Transform, WlOutput};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub fn globals(display: &DisplayHandle) {
    display.create_global::<State, WlOutput, ()>(4, ());
}

impl State {
    fn describe_screen(&self, output: &WlOutput) {
        let (w, h) = (self.screen.0 as i32, self.screen.1 as i32);
        output.geometry(0, 0, 0, 0, Subpixel::Unknown, "BlackWind".into(), "Screen".into(), Transform::Normal);
        output.mode(Mode::Current | Mode::Preferred, w, h, 60_000);
        if output.version() >= 2 {
            output.scale(1);
        }
        if output.version() >= 4 {
            output.name("BW-1".into());
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    pub fn resize_screen(&mut self, width: u32, height: u32) {
        self.screen = (width, height);
        keep_alive(&mut self.outputs);
        self.outputs.iter().for_each(|o| self.describe_screen(o));
    }
}

impl GlobalDispatch<WlOutput, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlOutput>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(new, ());
        state.describe_screen(&output);
        keep_alive(&mut state.outputs);
        state.outputs.push(output);
    }
}

impl Dispatch<WlOutput, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
