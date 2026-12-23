// SPDX-License-Identifier: MIT
//! Throwaway experiment: see README.md. Linux x86-64 only.
pub mod extract;
pub mod push;
pub mod sys;

/// Wire message: kind, value.
pub type Msg = [u64; 2];
pub const VALUE: u64 = 1;
pub const END: u64 = 2;
