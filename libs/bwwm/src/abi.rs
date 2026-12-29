// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbwwm.so`. Programs use the rest of this crate instead.
use crate::changes::{ChangeFunctions, Changes};
use crate::output::{Pack, Picture, Show, Words};
use crate::scene::CardFunctions;
use crate::wire::RECORD;
use crate::{Area, Client, Event, Hold, Inlay, Kind, Order, Paste, Record, Server, Shape, Shell, Slot};
use bw_abi::{Kept, Outcome, Wired};
use bwos::paint::Place;
use bwos::Handle;
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! server_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? ServerFunctions, Server, $crate::abi::functions().server;
        /// See [`Server::next_request`].
        fn receive[&]() -> std::io::Result<Option<$crate::abi::Asked>>;
        /// Copy one record out. The contents are consistent but not checked.
        fn read[&](window: usize) -> $crate::Slot;
        /// Queue an event. False means the layer has stopped reading.
        ///
        /// Pointer movement is dropped for layers that are behind, so that they catch
        /// up sooner and have room for events that matter.
        #[must_use]
        fn push[&mut](event: $crate::Event) -> bool;
        /// Say what is offered now. Returns the same as [`Server::push`].
        #[must_use]
        fn offer[&mut](kind: $crate::Kind, offer: u32, source: u32, formats: str) -> bool;
        /// Ask the layer for something it has offered. It gets nothing if it is too
        /// busy, and whoever wants the data sees the pipe close.
        fn paste[&](kind: $crate::Kind, source: u32, format: str, to: bw_abi::Borrowed) -> ();
        /// Wake the layer if events were queued since the last call.
        fn flush[&mut]() -> ();
        }
    };
}
server_functions!([bw_abi::table]);

#[doc(hidden)]
#[macro_export]
macro_rules! client_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? ClientFunctions, Client, $crate::abi::functions().client;
        fn attach[&](buffer: u32, memory: bwos::SharedMemory) -> std::io::Result<()>;
        fn detach[&](buffer: u32) -> std::io::Result<()>;
        /// The number of graphics memory at this address, if it was lent. See [`Client::lend`].
        fn lent[&](at: usize) -> Option<u32>;
        fn lend_new[&mut](at: usize, memory: bw_abi::Borrowed, layout: bwos::gpu::Layout, there: bw_abi::Keepsake)
            -> std::io::Result<Option<u32>>;
        /// See [`Client::keep`].
        fn keep_it[&mut](window: usize, serial: u32, thing: Option<bw_abi::Keepsake>) -> ();
        /// Change a window's record. The compositor looks at it after
        /// [`Client::commit`].
        fn write[&](window: usize, record: $crate::Record) -> ();
        /// Close a window. Leave its record alone until [`Event::Removed`].
        fn remove[&](window: usize) -> std::io::Result<()>;
        fn commit[&](window: usize) -> std::io::Result<()>;
        fn start_move[&](window: usize) -> std::io::Result<()>;
        fn start_resize[&](window: usize, edges: u32) -> std::io::Result<()>;
        fn set_state[&](window: usize, state: u32) -> std::io::Result<()>;
        /// See [`Request::Activate`](crate::Request::Activate).
        fn activate[&](window: usize) -> std::io::Result<()>;
        fn order[&](window: usize, order: $crate::Order) -> std::io::Result<()>;
        /// Offer something in these formats, or stop if there are none. The source
        /// is any number but zero.
        fn offer[&](kind: $crate::Kind, source: u32, formats: [String]) -> std::io::Result<()>;
        /// The formats of an offer. None if there is a newer one, and another event
        /// says so.
        fn formats[&](kind: $crate::Kind, offer: u32) -> Option<Vec<String>>;
        /// Have what is offered sent to a pipe. If that isn't possible, it closes.
        fn paste[&](offer: u32, format: str, to: bw_abi::Borrowed) -> std::io::Result<()>;
        fn accept[&](offer: u32, action: u32) -> std::io::Result<()>;
        fn finish[&](offer: u32, action: u32) -> std::io::Result<()>;
        /// Change what the pointer looks like while it is on this layer's windows.
        /// It is an arrow again whenever it comes to another window.
        fn pointer[&](shape: $crate::Shape) -> std::io::Result<()>;
        /// Use the first pixels of a buffer, with transparency. They are copied. No
        /// side may be more than [`MAX_CURSOR`](crate::MAX_CURSOR).
        fn pointer_image[&](buffer: u32, size: (u32, u32), hot: (u32, u32)) -> std::io::Result<()>;
        /// The app's own icon for a window that was committed, `size.0 * size.1` pixels: 0xAARRGGBB, premultiplied. No
        /// pixels take it away. False if the compositor is an older one that doesn't know them.
        fn icon[&](window: usize, size: (u32, u32), pixels: [u32]) -> std::io::Result<bool>;
        /// See [`Request::WatchClipboard`](crate::Request::WatchClipboard). False if the compositor is an older one that
        /// doesn't know it.
        fn watch_clipboard[&]() -> std::io::Result<bool>;
        /// See [`Request::WatchMotion`](crate::Request::WatchMotion). False as before, and here also for the next two.
        fn watch_motion[&](on: bool) -> std::io::Result<bool>;
        /// See [`Request::Hold`](crate::Request::Hold).
        fn hold[&](window: usize, hold: Option<$crate::Hold>, area: $crate::Area) -> std::io::Result<bool>;
        /// See [`Request::ShiftPointer`](crate::Request::ShiftPointer).
        fn shift_pointer[&](window: usize, x: i32, y: i32) -> std::io::Result<bool>;
        /// See [`Request::StayAwake`](crate::Request::StayAwake). False as before, and also for the next.
        fn stay_awake[&](window: usize, on: bool) -> std::io::Result<bool>;
        /// See [`Request::WatchUse`](crate::Request::WatchUse).
        fn watch_use[&](on: bool) -> std::io::Result<bool>;
        /// See [`Request::TakeKeys`](crate::Request::TakeKeys). False as before.
        fn take_keys[&](window: usize, on: bool) -> std::io::Result<bool>;
        /// Somebody who wants what this layer has offered. Look after each round of
        /// events.
        fn next_paste[&mut]() -> Option<$crate::Paste>;
        /// The next event. Call until None before waiting on [`Client::source`].
        fn next_event[&mut]() -> std::io::Result<Option<$crate::Event>>;
        }
    };
}
client_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    pub new_server: extern "C" fn() -> Outcome<New>,
    pub drop_server: extern "C" fn(*mut ()),
    /// The numbers of its handles, [`SERVER_HANDLES`] of them, and others that it needs to go on.
    pub keep_server: extern "C" fn(*mut ()) -> SVec<i64>,
    /// The same again in another process. The handles belong to the library afterwards.
    pub resume_server: extern "C" fn(SVec<i64>) -> Outcome<New>,
    /// The handles belong to the library afterwards.
    pub new_client: extern "C" fn(SVec<i64>) -> Outcome<New>,
    pub drop_client: extern "C" fn(*mut ()),
    pub keep_client: extern "C" fn(*mut ()) -> Kept,
    /// The same again in another process
    pub resume_client: extern "C" fn(Kept) -> Outcome<New>,
    /// The device's path in the system's own form, or none to draw with the processor. Then whether it is for a monitor
    pub new_card: extern "C" fn(SVec<u8>, bool) -> Outcome<*mut ()>,
    pub drop_card: extern "C" fn(*mut ()),
    pub server: ServerFunctions,
    pub client: ClientFunctions,
    pub card: CardFunctions,
    pub changes: ChangeFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bwwm";
    const MAJOR: u32 = 13;
}

pub const SERVER_HANDLES: usize = 3;

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

/// One of the two ends, what to wait for, and handles for the other end
#[stabby::stabby]
pub struct New {
    pub raw: *mut (),
    pub source: i64,
    pub given: SVec<i64>,
}

impl New {
    pub(crate) fn handles(&self) -> Vec<Handle> {
        // SAFETY: they are ours, and this is called once.
        self.given.iter().map(|n| unsafe { Handle::from_number(*n) }).collect()
    }
}

/// A message to the compositor that nobody has looked at yet
#[stabby::stabby]
pub struct Asked {
    text: SVec<u8>,
    /// One or none
    handle: SVec<i64>,
    head: [u32; 3],
}

impl Asked {
    pub fn new(head: [u32; 3], text: &[u8], handle: Option<Handle>) -> Asked {
        Asked { text: text.into(), handle: handle.into_iter().map(Handle::into_number).collect(), head }
    }

    pub(crate) fn parts(mut self) -> ([u32; 3], Vec<u8>, Option<Handle>) {
        let handle = std::mem::replace(&mut self.handle, SVec::new()).pop();
        (self.head, self.text.to_vec(), handle.map(Handle::keep))
    }
}

bw_abi::as_they_are!(Area Asked Hold Inlay Kind Shape Shell);
bw_abi::lent_as_copies!(Area Changes Event Hold Inlay Kind Order Shape Shell Show);
impl bw_abi::Flat for Area {}
impl bw_abi::Flat for Picture {}

impl Wired for Event {
    type Wire = [u32; 6];
    type Kept = Event;
    type Rust<'a> = Event;
    fn give(v: Event) -> [u32; 6] {
        v.pack()
    }
    fn keep(w: [u32; 6]) -> Event {
        Event::unpack(w).expect("a library with this version knows the same events")
    }
}

impl Wired for Order {
    type Wire = u32;
    type Kept = Order;
    type Rust<'a> = Order;
    fn give(v: Order) -> u32 {
        v.pack()
    }
    fn keep(w: u32) -> Order {
        Order::unpack(w)
    }
}

impl Wired for Record {
    type Wire = [u32; RECORD];
    type Kept = Record;
    type Rust<'a> = &'a Record;
    fn give(v: &Record) -> [u32; RECORD] {
        v.pack()
    }
    fn keep(w: [u32; RECORD]) -> Record {
        Record::unpack(&w).expect("a record from a library is used")
    }
}
impl bw_abi::Lent for Record {
    fn lend(kept: &Record) -> &Record {
        kept
    }
}

/// The first number says whether it is busy.
impl Wired for Slot {
    type Wire = [u32; RECORD];
    type Kept = Slot;
    type Rust<'a> = Slot;
    fn give(v: Slot) -> [u32; RECORD] {
        let mut none = [0; RECORD];
        match v {
            Slot::Unused => none,
            Slot::Busy => {
                none[0] = 1;
                none
            }
            Slot::Used(r) => r.pack(),
        }
    }
    fn keep(w: [u32; RECORD]) -> Slot {
        match Record::unpack(&w) {
            Some(r) => Slot::Used(r),
            None if w[0] == 1 => Slot::Busy,
            None => Slot::Unused,
        }
    }
}

#[stabby::stabby]
pub struct Wanted {
    format: SString,
    to: i64,
    source: u32,
    kind: Kind,
}

impl Wired for Paste {
    type Wire = Wanted;
    type Kept = Paste;
    type Rust<'a> = Paste;
    fn give(v: Paste) -> Wanted {
        Wanted { format: str::give(&v.format), to: Handle::give(v.to), source: v.source, kind: v.kind }
    }
    fn keep(w: Wanted) -> Paste {
        Paste { kind: w.kind, source: w.source, format: str::keep(w.format), to: Handle::keep(w.to) }
    }
}

impl Wired for Show {
    type Wire = Words;
    type Kept = Show;
    type Rust<'a> = Show;
    fn give(v: Show) -> Words {
        v.pack()
    }
    fn keep(w: Words) -> Show {
        Show::unpack(w).expect("a library with this version knows the same messages")
    }
}

#[stabby::stabby]
pub struct Places {
    places: SVec<[u32; 4]>,
    everywhere: bool,
}

impl Wired for Changes {
    type Wire = Places;
    type Kept = Changes;
    type Rust<'a> = Changes;
    fn give(v: Changes) -> Places {
        Places { places: v.places.iter().map(|p| Place::give(*p)).collect(), everywhere: v.everywhere }
    }
    fn keep(w: Places) -> Changes {
        Changes { everywhere: w.everywhere, places: w.places.iter().map(|p| Place::keep(*p)).collect() }
    }
}
