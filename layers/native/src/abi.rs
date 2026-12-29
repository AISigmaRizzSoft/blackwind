// SPDX-License-Identifier: MIT
//! What crosses between programs and `libbw_native.so`. Programs use the rest of this crate instead.
use crate::{Display, Incoming, Outgoing};
use bw_abi::{Kept, Outcome};
use stabby::vec::Vec as SVec;
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! display_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? DisplayFunctions, Display, $crate::abi::functions().display;
        /// Create a window. It appears after the first [`Display::draw`].
        fn create[&mut](title: str, width: u32, height: u32) -> std::io::Result<u32>;
        /// Make this a part of the desktop shell, or move it. Shows with the next
        /// [`Display::draw`]. Needs the `shell` grant.
        fn place[&mut](window: u32, place: bwwm::Shell) -> std::io::Result<()>;
        /// See [`Display::record_mut`].
        fn record[&](window: u32) -> std::io::Result<bwwm::Record>;
        fn set_record[&mut](window: u32, record: bwwm::Record) -> std::io::Result<()>;
        /// Pixels have transparency from now on: 0xAARRGGBB, premultiplied.
        fn set_transparent[&mut](window: u32) -> std::io::Result<()>;
        /// Change the size. The next [`Display::draw`] must have the new one, and
        /// until then the old content stays.
        fn resize[&mut](window: u32, width: u32, height: u32) -> std::io::Result<()>;
        /// Let the user drag the window. Only works while a button is down on it.
        fn start_move[&mut](window: u32) -> std::io::Result<()>;
        /// The same for the size, by these edges.
        fn start_resize[&mut](window: u32, edges: u32) -> std::io::Result<()>;
        /// Ask to be in these states. See [`bwwm::MAXIMIZED`] and the others.
        fn set_state[&mut](window: u32, state: u32) -> std::io::Result<()>;
        /// Bring to the front with the keyboard, if this program has it already.
        fn activate[&mut](window: u32) -> std::io::Result<()>;
        fn order[&mut](window: u32, order: bwwm::Order) -> std::io::Result<()>;
        /// Whether [`Display::draw`] would show something now.
        fn is_ready[&](window: u32) -> bool;
        /// See [`Display::draw_part`] and [`Display::draw`].
        fn draw_with[&mut](
            window: u32, part: Option<bwwm::Area>, pixels: [u32],
            inlay: Option<bwwm::Inlay>, used: Option<bw_abi::Keepsake>
        ) -> std::io::Result<bool>;
        /// See [`Display::draw_inlay`].
        fn show_inlay[&mut](window: u32, inlay: bwwm::Inlay, used: bw_abi::Keepsake) -> std::io::Result<bool>;
        /// See [`Display::lend`].
        fn lent[&](at: usize) -> Option<u32>;
        fn lend_new[&mut](at: usize, memory: bw_abi::Borrowed, layout: bwos::gpu::Layout, there: bw_abi::Keepsake)
            -> std::io::Result<Option<u32>>;
        fn destroy[&mut](window: u32) -> std::io::Result<()>;
        /// The next event. Call until None, then [`Display::wait`].
        fn next_event[&mut]() -> std::io::Result<Option<bwwm::Event>>;
        /// What can be copied, pasted and dragged. See [`bwwm::Client`], also for the next ones.
        fn offer[&](kind: bwwm::Kind, source: u32, formats: [String]) -> std::io::Result<()>;
        fn formats[&](kind: bwwm::Kind, offer: u32) -> Option<Vec<String>>;
        fn paste[&](offer: u32, format: str, to: bw_abi::Borrowed) -> std::io::Result<()>;
        /// Look after [`Display::next_event`] has returned None.
        fn next_paste[&mut]() -> Option<bwwm::Paste>;
        /// See [`bwwm::Client::watch_clipboard`].
        fn watch_clipboard[&]() -> std::io::Result<bool>;
        fn accept[&](offer: u32, action: u32) -> std::io::Result<()>;
        fn finish[&](offer: u32, action: u32) -> std::io::Result<()>;
        fn pointer[&](shape: bwwm::Shape) -> std::io::Result<()>;
        /// A picture for the pointer, `size.0 * size.1` pixels.
        fn pointer_image[&mut](pixels: [u32], size: (u32, u32), hot: (u32, u32)) -> std::io::Result<()>;
        /// An icon for a window that was shown. See [`bwwm::Client::icon`].
        fn icon[&](window: u32, size: (u32, u32), pixels: [u32]) -> std::io::Result<bool>;
        /// For games. See [`bwwm::Client`].
        fn watch_motion[&](on: bool) -> std::io::Result<bool>;
        fn hold[&](window: u32, hold: Option<bwwm::Hold>, area: bwwm::Area) -> std::io::Result<bool>;
        fn shift_pointer[&](window: u32, x: i32, y: i32) -> std::io::Result<bool>;
        /// For films, and for apps that say when nobody is there. See [`bwwm::Client`].
        fn stay_awake[&](window: u32, on: bool) -> std::io::Result<bool>;
        /// Whether this window wants all keys while it has the keyboard, also those of our shortcuts. False if the
        /// compositor doesn't know this.
        fn take_keys[&](window: u32, on: bool) -> std::io::Result<bool>;
        fn watch_use[&](on: bool) -> std::io::Result<bool>;
        }
    };
}
display_functions!([bw_abi::table]);

#[doc(hidden)]
#[macro_export]
macro_rules! outgoing_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? OutgoingFunctions, Outgoing, $crate::abi::functions().outgoing;
        /// See [`Outgoing::send`]. The data has to stay for as long as the last one.
        fn send_kept[&mut](to: bw_abi::Given, data: [u8], keep: bw_abi::Keepsake) -> ();
        /// See [`Outgoing::go_on`].
        fn send_more[&mut]() -> ();
        /// The pipes that are full.
        fn sources[&]() -> Vec<i64>;
        }
    };
}
outgoing_functions!([bw_abi::table]);

#[doc(hidden)]
#[macro_export]
macro_rules! incoming_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? IncomingFunctions, Incoming, $crate::abi::functions().incoming;
        /// Read what is there. True once that was all.
        fn go_on[&mut]() -> bool;
        /// What has come since the last time.
        fn take[&mut]() -> bw_abi::Bytes;
        }
    };
}
incoming_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    /// The handles belong to the library afterwards.
    pub new_display: extern "C" fn(SVec<i64>) -> Outcome<New>,
    pub drop_display: extern "C" fn(*mut ()),
    /// These are for the next version of the program. The others are the same again there.
    pub keep_display: extern "C" fn(*mut ()) -> Kept,
    pub resume_display: extern "C" fn(Kept) -> Outcome<New>,
    pub new_outgoing: extern "C" fn() -> *mut (),
    pub drop_outgoing: extern "C" fn(*mut ()),
    pub keep_outgoing: extern "C" fn(*mut ()) -> Kept,
    pub resume_outgoing: extern "C" fn(Kept) -> Outcome<New>,
    /// With the most bytes it takes
    pub new_incoming: extern "C" fn(usize) -> Outcome<New>,
    pub drop_incoming: extern "C" fn(*mut ()),
    pub keep_incoming: extern "C" fn(*mut ()) -> Kept,
    pub resume_incoming: extern "C" fn(Kept) -> Outcome<New>,
    pub display: DisplayFunctions,
    pub outgoing: OutgoingFunctions,
    pub incoming: IncomingFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bw_native";
    const MAJOR: u32 = 8;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

/// An object, what to wait for, and a handle for someone else or -1
#[stabby::stabby]
pub struct New {
    pub raw: *mut (),
    pub source: i64,
    pub given: i64,
}
