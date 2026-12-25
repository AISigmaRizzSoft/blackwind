// SPDX-License-Identifier: MIT
//! Making sure of everything that comes from C, and telling it what was wrong.
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::fmt::Display;
use std::ops::RangeInclusive;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

// The numbers in the header.
pub const CLOSED: c_int = -101;
pub const OTHER_VERSION: c_int = -102;
pub const THREAD: c_int = -103;
pub const BUSY: c_int = -104;
pub const NULL: c_int = -105;
pub const SIZE: c_int = -106;
pub const TEXT: c_int = -107;
pub const VALUE: c_int = -108;
pub const NODE: c_int = -109;
pub const WINDOW: c_int = -110;
pub const KIND: c_int = -111;
pub const SYSTEM: c_int = -112;
pub const BROKEN: c_int = -113;

/// One of the numbers, and what was wrong
pub struct Refused(pub c_int, pub String);
pub type Checked<T> = Result<T, Refused>;

pub fn refuse<T>(code: c_int, why: impl Into<String>) -> Checked<T> {
    Err(Refused(code, why.into()))
}

thread_local! {
    static LAST: RefCell<(c_int, CString)> = RefCell::default();
}

/// The last error of this thread. The text is there until the next call that fails.
pub fn last() -> (c_int, *const c_char) {
    LAST.try_with(|l| (l.borrow().0, l.borrow().1.as_ptr())).unwrap_or((CLOSED, c"".as_ptr()))
}

/// Run a function for C. Each kind of failure is also printed once for each function, as toolkits may not ask.
pub fn run<T>(name: &'static str, fail: impl FnOnce(c_int) -> T, f: impl FnOnce() -> Checked<T>) -> T {
    static SAID: Mutex<BTreeSet<(&str, c_int)>> = Mutex::new(BTreeSet::new());
    let result = catch_unwind(AssertUnwindSafe(f));
    match result.unwrap_or_else(|_| refuse(BROKEN, "something is wrong in the library itself")) {
        Ok(v) => {
            // The text stays, or it would be gone before anyone can read it.
            let _ = LAST.try_with(|l| l.borrow_mut().0 = 0);
            v
        }
        Err(Refused(code, why)) => {
            if SAID.lock().is_ok_and(|mut s| s.insert((name, code))) {
                eprintln!("libknight: {name}: {why}");
            }
            let _ = LAST.try_with(|l| *l.borrow_mut() = (code, c_text(&why)));
            fail(code)
        }
    }
}

/// Functions for C that return 0, or the number of an error.
macro_rules! does {
    ($($(#[$m:meta])* fn $name:ident($($arg:ident: $t:ty),* $(,)?) $body:block)*) => {$(
        $(#[$m])*
        /// # Safety
        /// Pointers have to be null or point to what the header says.
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $t),*) -> c_int {
            run(stringify!($name), |code| code, || {
                let done = || -> Checked<()> { $body };
                done().map(|_| 0)
            })
        }
    )*};
}

/// Functions for C that return something, and something else if they fail.
macro_rules! gives {
    ($($(#[$m:meta])* fn $name:ident($($arg:ident: $t:ty),* $(,)?) -> $r:ty, or $fail:expr => $body:block)*) => {$(
        $(#[$m])*
        /// # Safety
        /// Pointers have to be null or point to what the header says.
        #[no_mangle]
        pub unsafe extern "C" fn $name($($arg: $t),*) -> $r {
            run(stringify!($name), |_| $fail, || $body)
        }
    )*};
}

/// Something in memory of C that says how large it is.
///
/// # Safety
/// It starts with a `u32` for its size, and is fine if all else is 0.
pub unsafe trait Sized32 {
    const NAME: &'static str;
}

macro_rules! sized {
    ($name:literal struct $t:ident { $($field:ident: $f:ty,)* }) => {
        #[repr(C)]
        pub struct $t {
            size: u32,
            $($field: $f,)*
        }
        // SAFETY: the size is there, and there are only numbers and pointers.
        unsafe impl Sized32 for $t {
            const NAME: &'static str = $name;
        }
    };
}
pub(crate) use {does, gives, sized};

fn pointer<T>(p: *const T) -> Checked<()> {
    if p.is_null() {
        return refuse(NULL, "a pointer is NULL");
    }
    if !p.is_aligned() {
        return refuse(VALUE, "a pointer doesn't point to the start of something");
    }
    Ok(())
}

unsafe fn size<T: Sized32>(p: *const T) -> Checked<()> {
    pointer(p)?;
    let (said, real) = (unsafe { *p.cast::<u32>() } as usize, size_of::<T>());
    match said == real {
        true => Ok(()),
        false => refuse(SIZE, format!("the size in a {} is {said}, and not {real}", T::NAME)),
    }
}

/// # Safety
/// Null, or one of them, for as long as it's used. The same goes for the others.
pub unsafe fn given<'a, T: Sized32>(p: *const T) -> Checked<&'a T> {
    unsafe {
        size(p)?;
        Ok(&*p)
    }
}

/// Somewhere to put one, all zeros so far except for its size
///
/// # Safety
/// See [`given`].
pub unsafe fn room<'a, T: Sized32>(p: *mut T) -> Checked<&'a mut T> {
    unsafe {
        size(p)?;
        p.write_bytes(0, 1);
        p.cast::<u32>().write(size_of::<T>() as u32);
        Ok(&mut *p)
    }
}

/// # Safety
/// See [`given`].
pub unsafe fn place<'a, T>(p: *mut T) -> Checked<&'a mut T> {
    pointer(p)?;
    Ok(unsafe { &mut *p })
}

/// # Safety
/// Null, or a text with an end
pub unsafe fn text(from: *const c_char) -> Checked<String> {
    pointer(from)?;
    match unsafe { CStr::from_ptr(from) }.to_str() {
        Ok(t) => Ok(t.into()),
        Err(e) => refuse(TEXT, format!("a text isn't UTF-8 after {} bytes", e.valid_up_to())),
    }
}

/// # Safety
/// Null, or so many of them
pub unsafe fn list<'a, T>(from: *const T, count: c_int) -> Checked<&'a [T]> {
    range("the number of things in a list", count, 0..=c_int::MAX)?;
    if count == 0 {
        return Ok(&[]);
    }
    pointer(from)?;
    Ok(unsafe { std::slice::from_raw_parts(from, count as usize) })
}

/// # Safety
/// See [`list`].
pub unsafe fn sized_list<'a, T: Sized32>(from: *const T, count: c_int) -> Checked<&'a [T]> {
    let all = unsafe { list(from, count) }?;
    // The first says how far it is to the next.
    all.iter().try_for_each(|t| unsafe { size(t) })?;
    Ok(all)
}

/// # Safety
/// See [`list`] and [`text`].
pub unsafe fn texts(from: *const *const c_char, count: c_int) -> Checked<Vec<String>> {
    unsafe { list(from, count) }?.iter().map(|t| unsafe { text(*t) }).collect()
}

pub fn put<T>(to: Option<&mut T>, value: T) {
    if let Some(to) = to {
        *to = value;
    }
}

pub fn range(what: &str, v: c_int, good: RangeInclusive<c_int>) -> Checked<()> {
    match good.contains(&v) {
        true => Ok(()),
        false => refuse(VALUE, format!("{what} can't be {v}")),
    }
}

pub fn bits(what: &str, v: c_uint, known: c_uint) -> Checked<()> {
    match v & !known {
        0 => Ok(()),
        more => refuse(VALUE, format!("{what} can't have {more:#x}")),
    }
}

/// Real numbers, as the engine has them
pub fn numbers<const N: usize>(v: [f64; N]) -> Checked<[f32; N]> {
    finite(v.map(|v| v as f32))
}

pub fn finite<T: Into<f64> + Copy + Display, const N: usize>(v: [T; N]) -> Checked<[T; N]> {
    match v.iter().find(|v| !(**v).into().is_finite()) {
        Some(bad) => refuse(VALUE, format!("{bad} is no place or size")),
        None => Ok(v),
    }
}

pub fn c_text(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// As much as fits, with an end
pub fn copy_text(to: &mut [c_char], text: &str) {
    let mut n = text.len().min(to.len() - 1);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    to.fill(0);
    to.iter_mut().zip(&text.as_bytes()[..n]).for_each(|(t, b)| *t = *b as c_char);
}
