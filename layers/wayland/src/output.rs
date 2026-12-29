// SPDX-License-Identifier: MIT
//! The monitors, as apps see them.
use crate::earlier::Globals;
use crate::{keep_alive, State};
use bwwm::monitors::Monitors;
use wayland_server::protocol::wl_output::{self, Mode, Subpixel, Transform, WlOutput};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

#[derive(Default)]
pub struct Outputs {
    /// What apps have of them. They know the number of their monitor.
    pub known: Vec<WlOutput>,
}

const NAME: &str = "wl_output";
pub const GLOBALS: Globals = &[(NAME, |d, number| d.create_global::<State, WlOutput, usize>(4, number))];

/// What a surface has to be told if it was on these monitors, and is on others now.
/// Each is a bit.
pub fn tell(outputs: &Outputs, surface: &WlSurface, was: u32, is: u32) {
    for o in outputs.known.iter().filter(|o| o.id().same_client_as(&surface.id())) {
        let bit = 1 << o.data::<usize>().unwrap();
        match (was & bit != 0, is & bit != 0) {
            (false, true) => surface.enter(o),
            (true, false) => surface.leave(o),
            _ => {}
        }
    }
}

impl State {
    fn describe(&self, output: &WlOutput) {
        let number = *output.data::<usize>().unwrap();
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
        let had = self.count_globals(NAME);
        (count..had).for_each(|number| self.end_global(NAME, number));
        keep_alive(&mut self.outputs.known);
        self.outputs.known.iter().for_each(|o| self.describe(o));
        (had..count).for_each(|number| self.add_global(NAME, number));
        self.look_where();
    }
}

impl GlobalDispatch<WlOutput, usize> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WlOutput>,
        number: &usize,
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(new, *number);
        state.describe(&output);
        keep_alive(&mut state.outputs.known);
        state.outputs.known.push(output);
    }
}

impl Dispatch<WlOutput, usize> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlOutput,
        _: wl_output::Request,
        _: &usize,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
