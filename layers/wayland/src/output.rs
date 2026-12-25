// SPDX-License-Identifier: MIT
//! The monitors, as apps see them.
use crate::{keep_alive, State};
use bwwm::monitors::Monitors;
use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_output::{self, Mode, Subpixel, Transform, WlOutput};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// Which monitor it is.
#[derive(Clone, Copy)]
pub struct Number(usize);

#[derive(Default)]
pub struct Outputs {
    /// One for each monitor.
    globals: Vec<GlobalId>,
    /// What apps have of them.
    known: Vec<WlOutput>,
}

/// What a surface has to be told if it was on these monitors, and is on others now.
/// Each is a bit.
pub fn tell(outputs: &Outputs, surface: &WlSurface, was: u32, is: u32) {
    for o in outputs.known.iter().filter(|o| o.id().same_client_as(&surface.id())) {
        let bit = 1 << o.data::<Number>().unwrap().0;
        match (was & bit != 0, is & bit != 0) {
            (false, true) => surface.enter(o),
            (true, false) => surface.leave(o),
            _ => {}
        }
    }
}

impl State {
    fn describe(&self, output: &WlOutput) {
        let number = output.data::<Number>().unwrap().0;
        // An app may still have one of a monitor that is gone.
        let Some(m) = self.monitors.all().get(number) else { return };
        let (x, y, w, h) = m.place();
        output.geometry(x, y, 0, 0, Subpixel::Unknown, "BlackWind".into(), "Screen".into(), Transform::Normal);
        output.mode(Mode::Current | Mode::Preferred, w, h, 60_000);
        if output.version() >= 2 {
            output.scale(1);
        }
        if output.version() >= 4 {
            output.name(format!("BW-{}", number + 1));
        }
        if output.version() >= 2 {
            output.done();
        }
    }

    /// There are other monitors now, or they are elsewhere.
    pub fn use_monitors(&mut self, monitors: Monitors) {
        self.monitors = monitors;
        let count = self.monitors.all().len();
        while self.outputs.globals.len() > count {
            // It may be on its way to an app, for which it must not be an error to use it.
            self.display.disable_global::<State>(self.outputs.globals.pop().unwrap());
        }
        keep_alive(&mut self.outputs.known);
        self.outputs.known.iter().for_each(|o| self.describe(o));
        for number in self.outputs.globals.len()..count {
            self.outputs.globals.push(self.display.create_global::<State, WlOutput, Number>(4, Number(number)));
        }
        self.look_where();
    }
}

impl GlobalDispatch<WlOutput, Number> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlOutput>,
        number: &Number,
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(new, *number);
        state.describe(&output);
        keep_alive(&mut state.outputs.known);
        state.outputs.known.push(output);
    }
}

impl Dispatch<WlOutput, Number> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &Number,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
