// SPDX-License-Identifier: MIT
//! xdg-activation: an app that the user works with lets another one come to the
//! front, by giving it a word that only the two know. Links that open in a
//! browser are an example.
//!
//! Whether the window really comes to the front is up to the compositor. It
//! doesn't if the user is in an app of another layer by then.
use crate::earlier::Globals;
use crate::{Id, State};
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::{self, XdgActivationV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// Programs may take a while to start, but not longer than this.
const LIFE: Duration = Duration::from_secs(60);
/// More than this at once are of no use. The oldest go first.
const MOST: usize = 64;

pub struct Token {
    word: String,
    made: Instant,
}
bw_abi::keep!(struct Token { word, made });

pub const GLOBALS: Globals = &[("xdg_activation_v1", |d, _| d.create_global::<State, XdgActivationV1, ()>(1, ()))];

fn random_word() -> std::io::Result<String> {
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl State {
    /// A word for this app, which only does something if the user is in that app.
    fn new_token(&mut self, app: &Client) -> String {
        let word = random_word().unwrap_or_default();
        let is_used = self.keyboard_client().is_some_and(|c| c.id() == app.id());
        if is_used && !word.is_empty() {
            self.tokens.retain(|t| t.made.elapsed() < LIFE);
            if self.tokens.len() >= MOST {
                self.tokens.remove(0);
            }
            self.tokens.push(Token { word: word.clone(), made: Instant::now() });
        }
        word
    }

    /// Each works once.
    fn use_token(&mut self, word: &str) -> bool {
        let at = self.tokens.iter().position(|t| t.word == word);
        at.is_some_and(|at| self.tokens.remove(at).made.elapsed() < LIFE)
    }
}

impl GlobalDispatch<XdgActivationV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<XdgActivationV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<XdgActivationV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_activation_v1::Request::GetActivationToken { id } => drop(init.init(id, Mutex::new(false))),
            xdg_activation_v1::Request::Activate { token, surface } => {
                if let Some(id) = surface.data::<Id>().filter(|_| state.use_token(&token)) {
                    state.activate(*id);
                }
            }
            _ => {}
        }
    }
}

/// Knows whether it was used.
impl Dispatch<XdgActivationTokenV1, Mutex<bool>> for State {
    fn request(
        state: &mut Self,
        app: &Client,
        resource: &XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        used: &Mutex<bool>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, xdg_activation_token_v1::Request::Destroy) {
            return;
        }
        let mut used = used.lock().unwrap();
        if *used {
            return resource.post_error(xdg_activation_token_v1::Error::AlreadyUsed, "this has its token already");
        }
        // The others tell what for. We see for ourselves whether the user is in this app.
        if matches!(request, xdg_activation_token_v1::Request::Commit) {
            *used = true;
            resource.done(state.new_token(app));
        }
    }
}
