// SPDX-License-Identifier: MIT
fn main() {
    // Keep relocations in the linked executable; the extractor needs them.
    println!("cargo:rustc-link-arg=-Wl,--emit-relocs");
}
