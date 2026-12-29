// SPDX-License-Identifier: MIT
//! `libbw_dbus.so`: what D-Bus messages are like as bytes. The interface crate explains it.
mod wire;

use interface::abi::Functions;

bw_abi::export!(Functions, interface::message_functions!([bw_abi::serve_functions] wire));
