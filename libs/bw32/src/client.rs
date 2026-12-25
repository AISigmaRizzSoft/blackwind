// SPDX-License-Identifier: MIT
//! A program's end of the connection.
use crate::{abi, Layered, Notice, Rect, Request};
use bwos::Handle;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Pixels of a window that the program has drawn: 0xAARRGGBB, `width * height`
/// of them.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub pixels: &'a [u32],
    pub width: u32,
    pub height: u32,
}

/// Can be used from several threads, but only one may wait for notices.
pub struct Client {
    /// In the shared library
    pub(crate) raw: *mut (),
    pub session: u64,
}

// SAFETY: the library makes sure of it. It only uses the object through shared references.
unsafe impl Send for Client {}
unsafe impl Sync for Client {}

impl Drop for Client {
    fn drop(&mut self) {
        (abi::functions().drop_client)(self.raw)
    }
}

/// Where the layer listens, by the name it was given. That goes to programs as
/// `WIN32_DISPLAY`.
pub fn socket_path(name: &str) -> Result<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return Err(Error::other(format!("{name:?} is not a name for a display")));
    }
    let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| Error::other("XDG_RUNTIME_DIR is not set"))?;
    Ok(Path::new(&folder).join(name))
}

impl Client {
    /// Connect to the layer called `display`. The session is zero for a new one,
    /// and `name` that of the program.
    pub fn connect(display: &str, session: u64, name: &str) -> Result<Client> {
        let raw = (abi::functions().connect)(display.into(), session, name.into()).result()?;
        let mut client = Client { raw, session };
        client.session = client.given_session();
        Ok(client)
    }

    pub fn send(&self, request: &Request) -> Result<()> {
        self.send_with(request, &[])
    }

    pub fn send_with(&self, request: &Request, handles: &[&Handle]) -> Result<()> {
        self.send_bytes(&request.pack(), handles.iter().map(|h| h.number()).collect())
    }

    /// The next thing the layer says. None if the time is up, and an error if it
    /// is gone.
    pub fn next(&self, time: Option<Duration>) -> Result<Option<(Notice, Option<Handle>)>> {
        Ok(self.next_notice(time)?.and_then(abi::Told::parts))
    }

    /// Show what is new in a window. False if the layer is still busy with the
    /// last one: try again after [`Notice::Shown`], and include this part.
    pub fn show(&self, window: u32, frame: Frame, damage: Rect) -> Result<bool> {
        self.show_pixels(window, frame.pixels, (frame.width, frame.height), damage)
    }

    pub fn set_layered(&self, window: u32, layered: Layered) -> Result<()> {
        self.send(&Request::Layered { window, layered })
    }
}
