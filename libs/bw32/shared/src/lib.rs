// SPDX-License-Identifier: MIT
//! `libbw32.so`: the connection of win32 programs to `bw-win32`. The interface crate explains it. Programs in Rust go
//! through that one, and others through the functions in `c`.
#![recursion_limit = "512"]
mod c;
mod client;
mod keyboard;

use bw_abi::Outcome;
use client::Client;
use interface::abi::{ClientFunctions, Functions};
use interface::keyboard::KeyFunctions;
use stabby::string::String as SString;

bw_abi::export!(
    Functions,
    Functions {
        connect,
        drop_client,
        client: interface::client_functions!([bw_abi::serve] Client),
        keys: interface::key_functions!([bw_abi::serve_functions] keyboard),
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

extern "C" fn connect(display: SString, session: u64, name: SString) -> Outcome<*mut ()> {
    Client::connect(&display, session, &name).map(|c| Box::into_raw(Box::new(c)).cast()).into()
}

/// Programs may use it from several threads.
const _: fn(Client) -> &'static dyn Send = |_| &();

extern "C" fn drop_client(raw: *mut ()) {
    drop(unsafe { Box::<Client>::from_raw(raw.cast()) })
}
