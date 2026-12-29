// SPDX-License-Identifier: MIT
//! `libbwwm.so`: both ends of the protocol between the compositor and interface layers, and drawing with the graphics
//! card for whoever shows the screen.
#![recursion_limit = "512"]
mod changes;
mod ends;
mod scene;

use bw_abi::{Kept, Outcome, Wired};
use bwos::gpu::RenderDevice;
use bwos::{number_of, Handle};
use ends::{Client, Server};
use interface::abi::{ClientFunctions, Functions, New, ServerFunctions};
use interface::changes::ChangeFunctions;
use interface::scene::CardFunctions;
use scene::Card;
use stabby::vec::Vec as SVec;
use std::ffi::OsStr;

bw_abi::export!(
    Functions,
    Functions {
        new_server,
        drop_server,
        keep_server,
        resume_server,
        new_client,
        drop_client,
        keep_client,
        resume_client,
        new_card,
        drop_card,
        server: interface::server_functions!([bw_abi::serve] Server),
        client: interface::client_functions!([bw_abi::serve] Client),
        card: interface::card_functions!([bw_abi::serve] Card),
        changes: interface::change_functions!([bw_abi::serve_functions] changes),
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

fn boxed<T>(v: T) -> *mut () {
    Box::into_raw(Box::new(v)).cast()
}

extern "C" fn new_server() -> Outcome<New> {
    let new = Server::new().map(|(s, handles)| New {
        source: number_of(s.source()),
        raw: boxed(s),
        given: handles.into_iter().map(Handle::into_number).collect(),
    });
    new.into()
}

extern "C" fn keep_server(raw: *mut ()) -> SVec<i64> {
    unsafe { &*raw.cast::<Server>() }.numbers().as_slice().into()
}

extern "C" fn resume_server(numbers: SVec<i64>) -> Outcome<New> {
    let new = Server::resume(&numbers);
    new.map(|s| New { source: number_of(s.source()), raw: boxed(s), given: SVec::new() }).into()
}

extern "C" fn drop_server(raw: *mut ()) {
    drop(unsafe { Box::<Server>::from_raw(raw.cast()) })
}

extern "C" fn new_client(handles: SVec<i64>) -> Outcome<New> {
    let new = Client::new(handles.iter().map(|n| Handle::keep(*n)).collect());
    new.map(|c| New { source: number_of(c.source()), raw: boxed(c), given: SVec::new() }).into()
}

extern "C" fn drop_client(raw: *mut ()) {
    drop(unsafe { Box::<Client>::from_raw(raw.cast()) })
}

extern "C" fn keep_client(raw: *mut ()) -> Kept {
    Kept::new(unsafe { &*raw.cast::<Client>() })
}

extern "C" fn resume_client(kept: Kept) -> Outcome<New> {
    let new = Client::resume(kept);
    new.map(|c| New { source: number_of(c.source()), raw: boxed(c), given: SVec::new() }).into()
}

extern "C" fn new_card(path: SVec<u8>, for_monitor: bool) -> Outcome<*mut ()> {
    // SAFETY: the path comes from such a text in a program of the same version.
    let path = unsafe { OsStr::from_encoded_bytes_unchecked(&path) };
    let device = (!path.is_empty()).then(|| RenderDevice::at(path.as_ref())).transpose();
    device.and_then(|d| Card::new(d, for_monitor)).map(boxed).into()
}

extern "C" fn drop_card(raw: *mut ()) {
    drop(unsafe { Box::<Card>::from_raw(raw.cast()) })
}
