// SPDX-License-Identifier: MIT
//! What crosses between programs in Rust and `libbw32.so`. They use the rest of this crate instead. For those in C
//! there is `include/bw32.h`.
use crate::keyboard::{KeyFunctions, KeyInfo};
use crate::{Client, Held, Keys, Notice, Rect, Typed};
use bw_abi::{Lent, Outcome, Wired};
use bwos::Handle;
use stabby::{string::String as SString, vec::Vec as SVec};
use std::sync::OnceLock;

#[doc(hidden)]
#[macro_export]
macro_rules! client_functions {
    ([$($then:tt)*] $($real:ty)?) => {
        $($then)*! {
        $($real,)? ClientFunctions, Client, $crate::abi::functions().client;
        fn given_session[&]() -> u64;
        /// See [`Client::send_with`]. The handles are only lent.
        fn send_bytes[&](request: [u8], handles: Vec<i64>) -> std::io::Result<()>;
        /// See [`Client::next`].
        fn next_notice[&](time: Option<std::time::Duration>) -> std::io::Result<Option<$crate::abi::Told>>;
        /// See [`Client::show`].
        fn show_pixels[&](window: u32, pixels: [u32], size: (u32, u32), damage: $crate::Rect)
            -> std::io::Result<bool>;
        fn destroy[&](window: u32) -> std::io::Result<()>;
        /// Change the pointer to a picture of `size.0 * size.1` pixels.
        fn point_with[&](pixels: [u32], size: (u32, u32), hot: (u32, u32)) -> std::io::Result<()>;
        /// The icon of a window, `size.0 * size.1` pixels, or none. False if the layer is too old for that.
        fn icon[&](window: u32, pixels: [u32], size: (u32, u32)) -> std::io::Result<bool>;
        }
    };
}
client_functions!([bw_abi::table]);

#[stabby::stabby]
pub struct Functions {
    /// See [`Client::connect`]
    pub connect: extern "C" fn(SString, u64, SString) -> Outcome<*mut ()>,
    pub drop_client: extern "C" fn(*mut ()),
    pub client: ClientFunctions,
    pub keys: KeyFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "bw32";
    const MAJOR: u32 = 3;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

bw_abi::as_they_are!(Held Rect Told Translated);
bw_abi::lent_as_copies!(Held Rect);

/// A notice, and what came along
#[stabby::stabby]
pub struct Told {
    bytes: SVec<u8>,
    /// One or none
    handle: SVec<i64>,
}

impl Told {
    pub fn new(notice: &Notice, handle: Option<Handle>) -> Told {
        let handle = handle.into_iter().map(Handle::into_number).collect();
        Told { bytes: notice.pack().as_slice().into(), handle }
    }

    pub(crate) fn parts(mut self) -> Option<(Notice, Option<Handle>)> {
        let handle = std::mem::replace(&mut self.handle, SVec::new()).pop().map(Handle::keep);
        Some((Notice::unpack(&self.bytes)?, handle))
    }
}

/// What a key typed, and the accent that waits after that
#[stabby::stabby]
pub struct Translated {
    text: SString,
    accent: u32,
    kind: u8,
}

impl Translated {
    pub fn new(typed: Typed, accent: Option<char>) -> Translated {
        let (kind, text) = match typed {
            Typed::Text(t) => (0, t),
            Typed::Dead(c) => (1, c.into()),
            Typed::Nothing => (2, String::new()),
            Typed::Unknown => (3, String::new()),
        };
        Translated { text: text.as_str().into(), accent: accent.map_or(0, u32::from), kind }
    }

    pub(crate) fn accent(&self) -> Option<char> {
        char::from_u32(self.accent).filter(|c| *c != '\0')
    }

    pub(crate) fn typed(&self) -> Typed {
        match (self.kind, self.text.chars().next()) {
            (0, _) => Typed::Text(self.text.to_string()),
            (1, Some(c)) => Typed::Dead(c),
            (2, _) => Typed::Nothing,
            _ => Typed::Unknown,
        }
    }
}

#[stabby::stabby]
pub struct Table {
    keys: SVec<KeyInfo>,
    altgr: bool,
}

impl Wired for Keys {
    type Wire = Table;
    type Kept = Keys;
    type Rust<'a> = &'a Keys;
    fn give(v: &Keys) -> Table {
        Table { keys: v.keys.as_slice().into(), altgr: v.altgr }
    }
    fn keep(w: Table) -> Keys {
        Keys { keys: w.keys.to_vec(), altgr: w.altgr }
    }
}
impl Lent for Keys {
    fn lend(kept: &Keys) -> &Keys {
        kept
    }
}
