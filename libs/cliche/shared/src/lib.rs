// SPDX-License-Identifier: MIT
//! `libcliche.so`: reads, checks and installs themes. The interface crate explains it.
mod manifest;
mod store;
mod unpack;
mod wallpapers;

use interface::abi::Functions;
use interface::ThemeFunctions;

bw_abi::export!(Functions, Functions { themes: interface::theme_functions!([bw_abi::serve_functions] store) });

fn bad(why: impl Into<String>) -> std::io::Error {
    std::io::Error::other(why.into())
}
