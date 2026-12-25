// SPDX-License-Identifier: MIT
//! Objects that live in a shared library. An interface crate lists their functions once. [`table!`](crate::table)
//! makes the table and the methods for programs from the list, and [`serve!`](crate::serve) what the library fills
//! the table with.
use crate::{IStable, Outcome};
use bwos::Handle;
use stabby::{string::String as SString, vec::Vec as SVec};

/// How something gets from one library to another.
pub trait Wired {
    type Wire: IStable;
    /// What the other side has
    type Kept;
    /// What it is for whoever gives it
    type Rust<'a>;
    fn give(v: Self::Rust<'_>) -> Self::Wire;
    fn keep(w: Self::Wire) -> Self::Kept;
}

/// The same for arguments: what a function that is called with them gets.
pub trait Lent: Wired {
    fn lend(kept: &Self::Kept) -> Self::Rust<'_>;
}

/// For types that others own and can be copied: they are lent as copies.
#[macro_export]
macro_rules! lent_as_copies {
    ($($t:ty)*) => {$(
        impl $crate::Lent for $t {
            fn lend(kept: &$t) -> $t {
                <$t as Clone>::clone(kept)
            }
        }
    )*};
}

/// For types that are the same on the way.
#[macro_export]
macro_rules! as_they_are {
    ($($t:ty)*) => {$(
        impl $crate::Wired for $t {
            type Wire = $t;
            type Kept = $t;
            type Rust<'a> = $t;
            fn give(v: $t) -> $t {
                v
            }
            fn keep(w: $t) -> $t {
                w
            }
        }
    )*};
}
as_they_are!(() bool i32 u32 i64 u64 f32 f64);
lent_as_copies!(() bool i32 u32 i64 u64 f32 f64 String);

impl Wired for str {
    type Wire = SString;
    type Kept = String;
    type Rust<'a> = &'a str;
    fn give(v: &str) -> SString {
        v.into()
    }
    fn keep(w: SString) -> String {
        w.to_string()
    }
}
impl Lent for str {
    fn lend(kept: &String) -> &str {
        kept
    }
}

impl Wired for String {
    type Wire = SString;
    type Kept = String;
    type Rust<'a> = String;
    fn give(v: String) -> SString {
        v.as_str().into()
    }
    fn keep(w: SString) -> String {
        w.to_string()
    }
}

impl<T: Wired> Wired for Option<T> {
    type Wire = SVec<T::Wire>;
    type Kept = Option<T::Kept>;
    type Rust<'a> = Option<T::Rust<'a>>;
    fn give(v: Option<T::Rust<'_>>) -> SVec<T::Wire> {
        v.into_iter().map(T::give).collect()
    }
    fn keep(w: SVec<T::Wire>) -> Option<T::Kept> {
        all(w).next().map(T::keep)
    }
}
impl<T: Lent> Lent for Option<T> {
    fn lend(kept: &Option<T::Kept>) -> Option<T::Rust<'_>> {
        kept.as_ref().map(T::lend)
    }
}

impl<T: Wired> Wired for Vec<T> {
    type Wire = SVec<T::Wire>;
    type Kept = Vec<T::Kept>;
    type Rust<'a> = Vec<T::Rust<'a>>;
    fn give(v: Vec<T::Rust<'_>>) -> SVec<T::Wire> {
        v.into_iter().map(T::give).collect()
    }
    fn keep(w: SVec<T::Wire>) -> Vec<T::Kept> {
        all(w).map(T::keep).collect()
    }
}
impl<T: Lent> Lent for Vec<T> {
    fn lend(kept: &Vec<T::Kept>) -> Vec<T::Rust<'_>> {
        kept.iter().map(T::lend).collect()
    }
}

fn all<T: IStable>(mut from: SVec<T>) -> impl Iterator<Item = T> {
    let mut out: Vec<T> = std::iter::from_fn(|| from.pop()).collect();
    out.reverse();
    out.into_iter()
}

impl<T: Wired> Wired for std::io::Result<T> {
    type Wire = Outcome<T::Wire>;
    type Kept = std::io::Result<T::Kept>;
    type Rust<'a> = std::io::Result<T::Rust<'a>>;
    fn give(v: std::io::Result<T::Rust<'_>>) -> Outcome<T::Wire> {
        v.map(T::give).into()
    }
    fn keep(w: Outcome<T::Wire>) -> std::io::Result<T::Kept> {
        w.result().map(T::keep)
    }
}

impl<T: Wired> Wired for (T, T) {
    type Wire = SVec<T::Wire>;
    type Kept = (T::Kept, T::Kept);
    type Rust<'a> = (T::Rust<'a>, T::Rust<'a>);
    fn give(v: (T::Rust<'_>, T::Rust<'_>)) -> SVec<T::Wire> {
        [T::give(v.0), T::give(v.1)].into_iter().collect()
    }
    fn keep(w: SVec<T::Wire>) -> (T::Kept, T::Kept) {
        let mut w = all(w).map(T::keep);
        w.next().zip(w.next()).expect("a pair from a library has two things")
    }
}
impl<T: Lent> Lent for (T, T) {
    fn lend(kept: &(T::Kept, T::Kept)) -> (T::Rust<'_>, T::Rust<'_>) {
        (T::lend(&kept.0), T::lend(&kept.1))
    }
}

impl Wired for usize {
    type Wire = u64;
    type Kept = usize;
    type Rust<'a> = usize;
    fn give(v: usize) -> u64 {
        v as u64
    }
    fn keep(w: u64) -> usize {
        w as usize
    }
}
impl Lent for usize {
    fn lend(kept: &usize) -> usize {
        *kept
    }
}

/// It belongs to the other side afterwards.
impl Wired for Handle {
    type Wire = i64;
    type Kept = Handle;
    type Rust<'a> = Handle;
    fn give(v: Handle) -> i64 {
        v.into_number()
    }
    fn keep(w: i64) -> Handle {
        // SAFETY: `give` made it, and wires are only kept once.
        unsafe { Handle::from_number(w) }
    }
}

/// In an interface crate: the table of an object's functions, and methods for `$object`, which has the object in a
/// field `raw`. `$at` is where the library's table is.
#[macro_export]
macro_rules! table {
    ($table:ident, $object:ident, $at:expr;
     $($(#[$doc:meta])* fn $name:ident[$($by:tt)*]($($arg:ident: $t:ty),*) -> $r:ty;)*) => {
        #[stabby::stabby]
        pub struct $table {
            $(pub $name: extern "C" fn(*mut () $(, <$t as $crate::Wired>::Wire)*) -> <$r as $crate::Wired>::Wire,)*
        }
        impl $crate::Wired for $object {
            type Wire = *mut ();
            type Kept = $object;
            type Rust<'a> = $object;
            fn give(v: $object) -> *mut () {
                std::mem::ManuallyDrop::new(v).raw
            }
            fn keep(raw: *mut ()) -> $object {
                $object { raw }
            }
        }
        #[allow(clippy::too_many_arguments)]
        impl $object {
            $($(#[$doc])* pub fn $name($($by)* self $(, $arg: <$t as $crate::Wired>::Rust<'_>)*)
                -> <$r as $crate::Wired>::Kept {
                <$r as $crate::Wired>::keep(($at.$name)(self.raw $(, <$t as $crate::Wired>::give($arg))*))
            })*
        }
    };
}

/// In the library: the table for a type that has these methods.
#[macro_export]
macro_rules! serve {
    ($real:ty, $table:ident, $object:ident, $at:expr;
     $($(#[$doc:meta])* fn $name:ident[$($by:tt)*]($($arg:ident: $t:ty),*) -> $r:ty;)*) => {{
        $(extern "C" fn $name(raw: *mut () $(, $arg: <$t as $crate::Wired>::Wire)*) -> <$r as $crate::Wired>::Wire {
            // SAFETY: the interface crate only passes on what it got from here, borrowed as the method says.
            let real = unsafe { $($by)* *raw.cast::<$real>() };
            $(let $arg = <$t as $crate::Wired>::keep($arg);)*
            <$r as $crate::Wired>::give(real.$name($(<$t as $crate::Lent>::lend(&$arg)),*))
        })*
        $table { $($name),* }
    }};
}
