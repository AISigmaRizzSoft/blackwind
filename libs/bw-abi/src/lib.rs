// SPDX-License-Identifier: MIT
//! How our programs and libraries find each other's shared libraries, and make sure that they fit.
//!
//! A shared library is two crates. The interface crate has the types that cross over and a struct of functions, its
//! [`Library`]. The other one fills in those functions and exports them with [`export!`]. Programs only depend on
//! the interface crate, which calls [`load`].
pub mod keep;
mod wire;
pub use keep::{field, hand_over, part, take_over, In, Keep, Kept, Out, State};
pub use wire::{Borrowed, Bytes, Flat, Given, Keepsake, Lent, Pixels, Wired};

use std::ffi::c_void;
use std::io::{Error, ErrorKind};

#[doc(hidden)]
pub use stabby::abi::{report::TypeReport, IStable};

/// All functions of a shared library, in a struct marked with `#[stabby::stabby]`.
pub trait Library: IStable + Sync + 'static {
    /// `x` is for `libx.so`.
    const NAME: &'static str;
    /// Goes up whenever a function or type here changes, disappears or means something else, or stabby itself gets a
    /// new major version. Older programs then refuse the new library, and new ones the old library.
    const MAJOR: u32;
}

type Major = extern "C" fn() -> u32;
type Report = extern "C" fn() -> &'static TypeReport;
type Functions<L> = extern "C" fn() -> &'static L;

/// Make a value of a [`Library`] what this shared library offers.
#[macro_export]
macro_rules! export {
    ($library:ty, $functions:expr) => {
        // Numbers mean the same in every version, so this is what can be asked for first.
        #[no_mangle]
        extern "C" fn bw_abi_major() -> u32 {
            <$library as $crate::Library>::MAJOR
        }
        #[no_mangle]
        extern "C" fn bw_abi_report() -> &'static $crate::TypeReport {
            <$library as $crate::IStable>::REPORT
        }
        #[no_mangle]
        extern "C" fn bw_abi_functions() -> &'static $library {
            static FUNCTIONS: $library = $functions;
            &FUNCTIONS
        }
    };
}

/// An error on its way from one library to another
#[stabby::stabby]
pub struct Failure {
    /// The system's number for it, or 0
    code: i32,
    kind: u8,
    text: stabby::string::String,
}

const KINDS: [ErrorKind; 7] = [
    ErrorKind::Other,
    ErrorKind::BrokenPipe,
    ErrorKind::InvalidInput,
    ErrorKind::InvalidData,
    ErrorKind::NotFound,
    ErrorKind::WouldBlock,
    ErrorKind::TimedOut,
];

impl From<Error> for Failure {
    fn from(e: Error) -> Failure {
        let kind = KINDS.iter().position(|k| *k == e.kind()).unwrap_or(0) as u8;
        Failure { code: e.raw_os_error().unwrap_or(0), kind, text: e.to_string().as_str().into() }
    }
}

impl From<Failure> for Error {
    fn from(f: Failure) -> Error {
        match f.code {
            0 => Error::new(KINDS.get(f.kind as usize).copied().unwrap_or(ErrorKind::Other), f.text.to_string()),
            code => Error::from_raw_os_error(code),
        }
    }
}

/// A result on its way from one library to another. Stabby has one too, but the compiler gives up on that one with
/// types that aren't small.
#[stabby::stabby]
pub struct Outcome<T: IStable> {
    /// One of these has one thing in it.
    value: stabby::vec::Vec<T>,
    failure: stabby::vec::Vec<Failure>,
}

impl<T: IStable> From<std::io::Result<T>> for Outcome<T> {
    fn from(r: std::io::Result<T>) -> Outcome<T> {
        let mut o = Outcome { value: stabby::vec::Vec::new(), failure: stabby::vec::Vec::new() };
        match r {
            Ok(v) => o.value.push(v),
            Err(e) => o.failure.push(e.into()),
        }
        o
    }
}

impl<T: IStable> Outcome<T> {
    pub fn result(mut self) -> std::io::Result<T> {
        match self.failure.pop() {
            Some(f) => Err(f.into()),
            None => self.value.pop().ok_or(Error::new(ErrorKind::InvalidData, "a library returned nothing")),
        }
    }
}

/// The functions of a library, or why it can't be used.
pub fn try_load<L: Library>() -> Result<&'static L, String> {
    let file = bwos::Library::open(L::NAME)?;
    let path = file.path().display();
    let find = |symbol| file.symbol(symbol).ok_or(format!("{path} isn't a library of BlackWind: it has no {symbol}"));
    let major = find("bw_abi_major")?;
    // SAFETY: only `export!` makes symbols with these names, and this one never changes.
    let major = unsafe { std::mem::transmute::<*const c_void, Major>(major) }();
    if major != L::MAJOR {
        return Err(format!("{path} has ABI version {major}, but version {} is needed", L::MAJOR));
    }
    let (report, functions) = (find("bw_abi_report")?, find("bw_abi_functions")?);
    // SAFETY: as above, and libraries with the same major version agree on what reports are like.
    let report = unsafe { std::mem::transmute::<*const c_void, Report>(report) }();
    if !same(report, L::REPORT) {
        return Err(format!("{path} says it has ABI version {major}, but its types are different"));
    }
    // SAFETY: the types are the same, as was just checked.
    Ok(unsafe { std::mem::transmute::<*const c_void, Functions<L>>(functions) }())
}

/// Stabby has a comparison too, but that one overlooks fields that only one of them has.
fn same(a: &TypeReport, b: &TypeReport) -> bool {
    a.name == b.name
        && a.module == b.module
        && a.version == b.version
        && a.tyty == b.tyty
        && a.fields().count() == b.fields().count()
        && a.fields().zip(b.fields()).all(|(a, b)| a.name == b.name && same(a.ty, b.ty))
}

/// The functions of a library. Without them the program can't go on, so it says why and ends.
pub fn load<L: Library>() -> &'static L {
    try_load().unwrap_or_else(|e| {
        eprintln!("{}: {e}", program());
        std::process::exit(1)
    })
}

fn program() -> String {
    let path = std::env::args_os().next().unwrap_or_default();
    std::path::Path::new(&path).file_name().map_or("BlackWind".into(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    mod old {
        #[stabby::stabby]
        pub struct Item {
            pub size: u32,
        }
    }

    #[test]
    fn a_missing_library_is_explained() {
        #[stabby::stabby]
        struct Nothing {
            a: u32,
        }
        impl Library for Nothing {
            const NAME: &'static str = "bw-nothing";
            const MAJOR: u32 = 1;
        }
        let e = try_load::<Nothing>().err().unwrap();
        assert!(e.contains("libbw-nothing.so"), "{e}");
    }

    #[test]
    fn types_are_compared_strictly() {
        let item = old::Item::REPORT;
        assert!(same(item, old::Item::REPORT));
        // The same type with one field less, which stabby itself calls compatible.
        let less = TypeReport {
            name: item.name,
            module: item.module,
            fields: u32::REPORT.fields,
            version: 0,
            tyty: item.tyty,
        };
        assert!(!same(item, &less) && !same(&less, item));
        assert!(!same(u32::REPORT, i32::REPORT));
    }
}
