// SPDX-License-Identifier: MIT
//! `libbw_native.so`: windows for BlackWind's own components. The interface crate explains it.
#![recursion_limit = "512"]
mod display;
mod streams;

use bw_abi::{Keep, Kept, Outcome, Wired};
use bwos::{number_of, Handle};
use display::Display;
use interface::abi::{DisplayFunctions, Functions, IncomingFunctions, New, OutgoingFunctions};
use stabby::vec::Vec as SVec;
use streams::{Incoming, Outgoing};

bw_abi::export!(
    Functions,
    Functions {
        new_display,
        drop_display,
        keep_display: keep::<Display>,
        resume_display,
        new_outgoing,
        drop_outgoing,
        keep_outgoing: keep::<Outgoing>,
        resume_outgoing,
        new_incoming,
        drop_incoming,
        keep_incoming: keep::<Incoming>,
        resume_incoming,
        display: interface::display_functions!([bw_abi::serve] Display),
        outgoing: interface::outgoing_functions!([bw_abi::serve] Outgoing),
        incoming: interface::incoming_functions!([bw_abi::serve] Incoming),
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

fn boxed<T>(v: T) -> *mut () {
    Box::into_raw(Box::new(v)).cast()
}

extern "C" fn keep<T: Keep>(raw: *mut ()) -> Kept {
    Kept::new(unsafe { &*raw.cast::<T>() })
}

extern "C" fn new_display(handles: SVec<i64>) -> Outcome<New> {
    let new = Display::new(handles.iter().map(|n| Handle::keep(*n)).collect());
    new.map(|d| New { source: number_of(d.source()), raw: boxed(d), given: -1 }).into()
}

extern "C" fn drop_display(raw: *mut ()) {
    drop(unsafe { Box::<Display>::from_raw(raw.cast()) })
}

extern "C" fn resume_display(kept: Kept) -> Outcome<New> {
    let new = kept.open::<Display>();
    new.map(|d| New { source: number_of(d.source()), raw: boxed(d), given: -1 }).into()
}

extern "C" fn new_outgoing() -> *mut () {
    boxed(Outgoing::default())
}

extern "C" fn drop_outgoing(raw: *mut ()) {
    drop(unsafe { Box::<Outgoing>::from_raw(raw.cast()) })
}

extern "C" fn resume_outgoing(kept: Kept) -> Outcome<New> {
    // It has no source of its own.
    kept.open::<Outgoing>().map(|o| New { source: -1, raw: boxed(o), given: -1 }).into()
}

extern "C" fn new_incoming(limit: usize) -> Outcome<New> {
    let new = Incoming::new(limit);
    new.map(|(i, to)| New { source: i.source(), raw: boxed(i), given: to.into_number() }).into()
}

extern "C" fn resume_incoming(kept: Kept) -> Outcome<New> {
    kept.open::<Incoming>().map(|i| New { source: i.source(), raw: boxed(i), given: -1 }).into()
}

extern "C" fn drop_incoming(raw: *mut ()) {
    drop(unsafe { Box::<Incoming>::from_raw(raw.cast()) })
}
