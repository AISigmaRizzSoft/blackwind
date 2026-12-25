// SPDX-License-Identifier: MIT
//! Objects that live in a shared library. An interface crate lists their functions once. [`table!`](crate::table)
//! makes the table and the methods for programs from the list, and [`serve!`](crate::serve) what the library fills
//! the table with.
use crate::{IStable, Outcome};
use bwos::gpu::Layout;
use bwos::paint::Place;
use bwos::{Handle, SharedMemory};
use stabby::{slice::Slice, string::String as SString, vec::Vec as SVec};
use std::any::Any;
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};
use std::time::Duration;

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
macro_rules! many {
    ($(#[$doc:meta] $name:ident: $t:ty;)*) => {$(
        #[$doc]
        pub struct $name;

        impl Wired for $name {
            type Wire = SVec<$t>;
            type Kept = Vec<$t>;
            type Rust<'a> = Vec<$t>;
            fn give(v: Vec<$t>) -> SVec<$t> {
                v.as_slice().into()
            }
            fn keep(w: SVec<$t>) -> Vec<$t> {
                w.to_vec()
            }
        }
    )*};
}
many! {
    /// Many bytes, copied in one go.
    Bytes: u8;
    /// The same for pixels.
    Pixels: u32;
}

as_they_are!(bool u8 i32 u32 i64 u64 f32 f64 [u32; 4]);
lent_as_copies!(() bool u8 i32 u32 i64 u64 f32 f64 [u32; 4] String Duration Layout Place);

/// Stabby has no lists of nothing.
impl Wired for () {
    type Wire = u8;
    type Kept = ();
    type Rust<'a> = ();
    fn give(_: ()) -> u8 {
        0
    }
    fn keep(_: u8) {}
}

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

/// The same, but only for as long as a call takes.
pub struct Borrowed;

impl Wired for Borrowed {
    type Wire = i64;
    type Kept = ManuallyDrop<Handle>;
    type Rust<'a> = &'a Handle;
    fn give(v: &Handle) -> i64 {
        v.number()
    }
    fn keep(w: i64) -> ManuallyDrop<Handle> {
        // SAFETY: the caller has it until the call returns.
        unsafe { Handle::borrowed(w) }
    }
}
impl Lent for Borrowed {
    fn lend(kept: &ManuallyDrop<Handle>) -> &Handle {
        kept
    }
}

/// The same, but for good.
pub struct Given;

impl Wired for Given {
    type Wire = i64;
    type Kept = Cell<Option<Handle>>;
    type Rust<'a> = Handle;
    fn give(v: Handle) -> i64 {
        v.into_number()
    }
    fn keep(w: i64) -> Cell<Option<Handle>> {
        Cell::new(Some(Handle::keep(w)))
    }
}
impl Lent for Given {
    fn lend(kept: &Cell<Option<Handle>>) -> Handle {
        kept.take().expect("arguments are only lent once")
    }
}

/// Types without anything to clean up, of which a slice can be lent as it is.
pub trait Flat: IStable + Copy + 'static {}
impl Flat for u8 {}
impl Flat for u32 {}

/// Not copied, so both sides see the same memory during the call.
impl<T: Flat> Wired for [T] {
    type Wire = Slice<'static, T>;
    type Kept = Slice<'static, T>;
    type Rust<'a> = &'a [T];
    fn give(v: &[T]) -> Slice<'static, T> {
        // SAFETY: arguments are only used until the call returns, and nothing else is given this way.
        Slice::from(unsafe { std::mem::transmute::<&[T], &'static [T]>(v) })
    }
    fn keep(w: Slice<'static, T>) -> Slice<'static, T> {
        w
    }
}
impl<T: Flat> Lent for [T] {
    fn lend<'a>(kept: &'a Slice<'static, T>) -> &'a [T] {
        kept
    }
}

impl Wired for [String] {
    type Wire = SVec<SString>;
    type Kept = Vec<String>;
    type Rust<'a> = &'a [String];
    fn give(v: &[String]) -> SVec<SString> {
        v.iter().map(|s| str::give(s)).collect()
    }
    fn keep(w: SVec<SString>) -> Vec<String> {
        all(w).map(str::keep).collect()
    }
}
impl Lent for [String] {
    fn lend(kept: &Vec<String>) -> &[String] {
        kept
    }
}

#[stabby::stabby]
pub struct Mapped {
    at: *const (),
    words: u64,
    file: i64,
    writable: bool,
}

/// Lent as well, without opening it again.
impl Wired for SharedMemory {
    type Wire = Mapped;
    type Kept = ManuallyDrop<SharedMemory>;
    type Rust<'a> = &'a SharedMemory;
    fn give(v: &SharedMemory) -> Mapped {
        let (at, words, file, writable) = v.parts();
        Mapped { at, words: words as u64, file, writable }
    }
    fn keep(w: Mapped) -> ManuallyDrop<SharedMemory> {
        // SAFETY: the caller has it until the call returns.
        unsafe { SharedMemory::borrowed((w.at, w.words as usize, w.file, w.writable)) }
    }
}
impl Lent for SharedMemory {
    fn lend(kept: &ManuallyDrop<SharedMemory>) -> &SharedMemory {
        kept
    }
}

impl Wired for Layout {
    type Wire = [u64; 4];
    type Kept = Layout;
    type Rust<'a> = Layout;
    fn give(l: Layout) -> [u64; 4] {
        [l.width, l.height, l.offset, l.stride].map(|v| v as u64)
    }
    fn keep(w: [u64; 4]) -> Layout {
        let [width, height, offset, stride] = w.map(|v| v as usize);
        Layout { width, height, offset, stride }
    }
}

impl Wired for Place {
    type Wire = [u32; 4];
    type Kept = Place;
    type Rust<'a> = Place;
    fn give(p: Place) -> [u32; 4] {
        [p.x as u32, p.y as u32, p.width, p.height]
    }
    fn keep([x, y, width, height]: [u32; 4]) -> Place {
        Place { x: x as i32, y: y as i32, width, height }
    }
}

/// In nanoseconds, which is enough for 584 years.
impl Wired for Duration {
    type Wire = u64;
    type Kept = Duration;
    type Rust<'a> = Duration;
    fn give(v: Duration) -> u64 {
        v.as_nanos().min(u64::MAX as u128) as u64
    }
    fn keep(w: u64) -> Duration {
        Duration::from_nanos(w)
    }
}

/// Something of one side that the other one keeps for a while, without knowing what it is.
#[stabby::stabby]
pub struct Keepsake {
    at: *mut (),
    is_there: extern "C" fn(*mut ()) -> bool,
    drop_it: extern "C" fn(*mut ()),
}

impl Keepsake {
    /// Keeps it alive.
    pub fn strong(thing: Rc<dyn Any>) -> Keepsake {
        extern "C" fn yes(_: *mut ()) -> bool {
            true
        }
        extern "C" fn drop_it(at: *mut ()) {
            // SAFETY: made below, and dropped once.
            drop(unsafe { Box::from_raw(at.cast::<Rc<dyn Any>>()) })
        }
        Keepsake { at: Box::into_raw(Box::new(thing)).cast(), is_there: yes, drop_it }
    }

    /// Only tells whether it is still alive.
    pub fn weak<T: 'static>(thing: &Rc<T>) -> Keepsake {
        extern "C" fn is_there<T>(at: *mut ()) -> bool {
            // SAFETY: made below, and not dropped yet.
            unsafe { &*at.cast::<Weak<T>>() }.strong_count() > 0
        }
        extern "C" fn drop_it<T>(at: *mut ()) {
            // SAFETY: as above.
            drop(unsafe { Box::from_raw(at.cast::<Weak<T>>()) })
        }
        Keepsake {
            at: Box::into_raw(Box::new(Rc::downgrade(thing))).cast(),
            is_there: is_there::<T>,
            drop_it: drop_it::<T>,
        }
    }

    pub fn is_there(&self) -> bool {
        (self.is_there)(self.at)
    }
}

impl Drop for Keepsake {
    fn drop(&mut self) {
        (self.drop_it)(self.at)
    }
}

/// It belongs to the other side afterwards.
impl Wired for Keepsake {
    type Wire = Keepsake;
    type Kept = Cell<Option<Keepsake>>;
    type Rust<'a> = Keepsake;
    fn give(v: Keepsake) -> Keepsake {
        v
    }
    fn keep(w: Keepsake) -> Self::Kept {
        Cell::new(Some(w))
    }
}
impl Lent for Keepsake {
    fn lend(kept: &Self::Kept) -> Keepsake {
        kept.take().expect("arguments are only lent once")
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

/// Like [`table!`](crate::table) for functions that belong to no object. They end up where this is.
#[macro_export]
macro_rules! functions {
    ($table:ident, $at:expr; $($(#[$doc:meta])* fn $name:ident($($arg:ident: $t:ty),*) -> $r:ty;)*) => {
        #[stabby::stabby]
        pub struct $table {
            $(pub $name: extern "C" fn($(<$t as $crate::Wired>::Wire),*) -> <$r as $crate::Wired>::Wire,)*
        }
        $($(#[$doc])* pub fn $name($($arg: <$t as $crate::Wired>::Rust<'_>),*) -> <$r as $crate::Wired>::Kept {
            <$r as $crate::Wired>::keep(($at.$name)($(<$t as $crate::Wired>::give($arg)),*))
        })*
    };
}

/// In the library: the table for functions of a module.
#[macro_export]
macro_rules! serve_functions {
    ($from:ident, $table:ident, $at:expr; $($(#[$doc:meta])* fn $name:ident($($arg:ident: $t:ty),*) -> $r:ty;)*) => {{
        $(extern "C" fn $name($($arg: <$t as $crate::Wired>::Wire),*) -> <$r as $crate::Wired>::Wire {
            $(let $arg = <$t as $crate::Wired>::keep($arg);)*
            <$r as $crate::Wired>::give($from::$name($(<$t as $crate::Lent>::lend(&$arg)),*))
        })*
        $table { $($name),* }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there_and_back<T: Wired + ?Sized>(v: T::Rust<'_>) -> T::Kept {
        T::keep(T::give(v))
    }

    #[test]
    fn things_arrive_as_they_were() {
        assert_eq!(there_and_back::<Option<Vec<String>>>(Some(vec!["a".into(), "é".into()])).unwrap(), ["a", "é"]);
        assert_eq!(there_and_back::<Vec<(i32, i32)>>(vec![(1, -2), (3, 4)]), [(1, -2), (3, 4)]);
        assert_eq!(there_and_back::<[u32]>(&[1, 2, 3])[..], [1, 2, 3]);
        assert_eq!(there_and_back::<Duration>(Duration::from_millis(5)), Duration::from_millis(5));
        let p = Place { x: -1, y: 2, width: 3, height: 4 };
        assert_eq!(there_and_back::<Place>(p), p);
        let e = there_and_back::<std::io::Result<u32>>(Err(std::io::ErrorKind::BrokenPipe.into())).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe);
        there_and_back::<std::io::Result<()>>(Ok(())).unwrap();
    }

    #[test]
    fn lent_memory_stays_with_its_owner() {
        let m = SharedMemory::create(12).unwrap();
        {
            let lent = there_and_back::<SharedMemory>(&m);
            lent.store(2, 7);
            assert_eq!(lent.words(), 3);
        }
        assert_eq!(m.load(2), 7);
        assert!(m.handle().is_ok());
    }

    #[test]
    fn keepsakes_let_go() {
        let thing = Rc::new(5);
        let (strong, weak) = (Keepsake::strong(thing.clone()), Keepsake::weak(&thing));
        drop(thing);
        assert!(weak.is_there());
        drop(strong);
        assert!(!weak.is_there());
    }
}
