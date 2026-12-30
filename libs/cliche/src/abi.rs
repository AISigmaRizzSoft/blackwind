// SPDX-License-Identifier: MIT
//! What crosses between programs and `libcliche.so`. Programs use the rest of this crate instead.
use crate::{Checked, Pack, Theme, ThemeFunctions, Wallpaper};
use bw_abi::Wired;
use std::sync::OnceLock;

#[stabby::stabby]
pub struct Functions {
    pub themes: ThemeFunctions,
}

impl bw_abi::Library for Functions {
    const NAME: &'static str = "cliche";
    const MAJOR: u32 = 2;
}

pub(crate) fn functions() -> &'static Functions {
    static LOADED: OnceLock<&'static Functions> = OnceLock::new();
    LOADED.get_or_init(bw_abi::load)
}

/// Each type with its form on the way, field by field
macro_rules! wired {
    ($($t:ident $wire:ident { $($field:ident: $by:ty,)* })*) => {$(
        #[stabby::stabby]
        pub struct $wire {
            $($field: <$by as Wired>::Wire,)*
        }
        impl Wired for $t {
            type Wire = $wire;
            type Kept = $t;
            type Rust<'a> = $t;
            fn give(v: $t) -> $wire {
                $wire { $($field: <$by>::give(v.$field),)* }
            }
            fn keep(w: $wire) -> $t {
                $t { $($field: <$by>::keep(w.$field),)* }
            }
        }
    )*};
}
wired! {
    Theme Described {
        id: String,
        kind: String,
        name: String,
        author: String,
        version: String,
        license: String,
        product: String,
        thumbnail: String,
        accent: String,
        folder: String,
        problem: String,
        warnings: Vec<String>,
        disabled: bool,
    }
    Pack Packed { theme: Theme, parts: Vec<Theme>, }
    Checked Waiting { new: Pack, old: Option<Pack>, place: String, }
    Wallpaper Hung { reference: String, name: String, author: String, images: Vec<String>, }
}
