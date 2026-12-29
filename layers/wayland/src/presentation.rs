// SPDX-License-Identifier: MIT
//! presentation-time: apps hear when their pictures were on screen.
use crate::earlier::Globals;
use crate::{Id, State};
use wayland_protocols::wp::presentation_time::server::{
    wp_presentation::{self, WpPresentation},
    wp_presentation_feedback::{self, Kind, WpPresentationFeedback},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// The system's number for the clock that [`bwos::unix::uptime`] reads.
const MONOTONIC: u32 = 1;

pub const GLOBALS: Globals = &[("wp_presentation", |d, _| d.create_global::<State, WpPresentation, ()>(2, ()))];

/// These pictures won't be seen: there are newer ones, or their window is gone.
pub fn discard(feedback: &mut Vec<WpPresentationFeedback>) {
    feedback.drain(..).for_each(|f| f.discarded());
}

impl State {
    /// They are on a monitor now.
    pub fn tell_presented(&self, feedback: Vec<WpPresentationFeedback>, monitor: usize) {
        let now = bwos::unix::uptime();
        for f in feedback {
            let theirs = self.outputs.known.iter().filter(|o| o.is_alive() && o.id().same_client_as(&f.id()));
            theirs.filter(|o| o.data::<usize>() == Some(&monitor)).for_each(|o| f.sync_output(o));
            // We don't know how often the monitor shows something new, or how the compositor got this there.
            let seconds = now.as_secs();
            f.presented((seconds >> 32) as u32, seconds as u32, now.subsec_nanos(), 0, 0, 0, Kind::empty());
        }
    }
}

impl GlobalDispatch<WpPresentation, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<WpPresentation>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ()).clock_id(MONOTONIC);
    }
}

impl Dispatch<WpPresentation, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpPresentation,
        request: wp_presentation::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wp_presentation::Request::Feedback { surface, callback } = request else { return };
        let feedback = init.init(callback, ());
        match surface.data::<Id>().and_then(|id| state.surfaces.get_mut(id)) {
            Some(s) => s.pending.feedback.push(feedback),
            None => feedback.discarded(),
        }
    }
}

impl Dispatch<WpPresentationFeedback, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpPresentationFeedback,
        _: wp_presentation_feedback::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
