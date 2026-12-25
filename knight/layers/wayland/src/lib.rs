// SPDX-License-Identifier: MIT
//! Windows on Wayland for toolkits that use `libknight.so`. The engine itself knows nothing of this.
//!
//! This crate is only the interface. The client is in `libknight_wayland.so`, from the folder `shared`. Numbers mean
//! the same as in `knight.h`.
#![recursion_limit = "512"]
pub mod abi;
pub use abi::{Event, Place, Screen};

use bwos::Elsewhere;
use std::io::Result;

/// A connection to the desktop, and all windows on it
pub struct Windows {
    /// In the shared library
    raw: *mut (),
}

impl Windows {
    /// Fails without the library too, as a toolkit can say so itself.
    pub fn open(app: &str) -> Result<Windows> {
        let raw = (abi::try_functions()?.open)(app.into()).result()?;
        Ok(Windows { raw })
    }

    /// Show another picture in a window: width, height, and so many pixels.
    pub fn show(&mut self, window: i32, size: (u32, u32), pixels: &[u32]) -> Result<()> {
        let length = pixels.len() as u64;
        (abi::functions().show)(self.raw, window, size.0, size.1, pixels.as_ptr().cast(), length).result().map(|_| ())
    }

    /// What to wait for.
    pub fn watch(&self) -> Elsewhere {
        Elsewhere::new(self.source())
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        (abi::functions().close)(self.raw)
    }
}
