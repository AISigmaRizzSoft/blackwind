// SPDX-License-Identifier: MIT
//! An icon for apps in tests: a disc in one of some colors, with a hole that is half transparent.

/// Colors aren't premultiplied. `number` says which one.
pub fn icon(side: u32, number: u32) -> Vec<u32> {
    let color = [0xffff_8c5c, 0xff5c_ffb0, 0xff5c_9cff][number as usize % 3];
    let pixel = |i: u32| {
        // From the middle, in halves of a pixel.
        let from = |v: u32| (2 * v + 1).abs_diff(side).pow(2);
        match from(i % side) + from(i / side) {
            far if far > side * side => 0,
            far if far * 6 > side * side => color,
            _ => color & 0x80ff_ffff,
        }
    };
    (0..side * side).map(pixel).collect()
}
