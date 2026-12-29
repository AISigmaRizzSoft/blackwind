// SPDX-License-Identifier: MIT
//! What widgets need.
pub use crate::sound::{read_volume, set_volume, toggle_mute};
use interface::symbols::Symbol;
use knight::Image;

pub fn draw_symbol(number: u32) -> Image {
    crate::symbols::draw(Symbol::ALL[number as usize % Symbol::ALL.len()])
}
