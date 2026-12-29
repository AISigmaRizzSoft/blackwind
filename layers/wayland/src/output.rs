// SPDX-License-Identifier: MIT
//! The monitors, as apps see them.
use crate::earlier::Globals;
use crate::{keep_alive, State};
use bwwm::monitors::Monitors;
use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_server::protocol::wl_output::{self, Mode, Subpixel, Transform, WlOutput};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

#[derive(Default)]
pub struct Outputs {
    /// What apps have of them. They know the number of their monitor.
    pub known: Vec<WlOutput>,
    /// The same, of xdg-output.
    pub logical: Vec<ZxdgOutputV1>,
}

/// All that isn't one of the monitors
pub const OTHERS: Globals =
    &[("zxdg_output_manager_v1", |d, _| d.create_global::<State, ZxdgOutputManagerV1, ()>(3, ()))];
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

fn name(number: usize) -> String {
    format!("BW-{}", number + 1)
}

impl State {
    /// With a scale of 1, there is nothing that `describe` doesn't say.
    fn describe_logical(&self, output: &ZxdgOutputV1) {
        let Some(m) = self.monitors.all().get(*output.data::<usize>().unwrap()) else { return };
        let (x, y, w, h) = m.place();
        output.logical_position(x, y);
        output.logical_size(w, h);
    }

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
            output.name(name(number));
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
        keep_alive(&mut self.outputs.logical);
        for o in &self.outputs.logical {
            self.describe_logical(o);
            // Newer ones wait for the other's.
            if o.version() < 3 {
                o.done();
            }
        }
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

impl GlobalDispatch<ZxdgOutputManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<ZxdgOutputManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let zxdg_output_manager_v1::Request::GetXdgOutput { id, output } = request else { return };
        let number = output.data::<usize>().copied().unwrap_or(usize::MAX);
        let logical = init.init(id, number);
        state.describe_logical(&logical);
        if logical.version() >= 2 {
            logical.name(name(number.min(u32::MAX as usize)));
        }
        if logical.version() < 3 {
            logical.done();
        } else if output.version() >= 2 {
            output.done();
        }
        keep_alive(&mut state.outputs.logical);
        state.outputs.logical.push(logical);
    }
}

impl Dispatch<ZxdgOutputV1, usize> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZxdgOutputV1,
        _: zxdg_output_v1::Request,
        _: &usize,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
