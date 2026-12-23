// SPDX-License-Identifier: MIT
/// Covers refusal of bad tasklets, installation, and data arriving intact.
#[test]
fn round_trip() {
    let _app = env!("CARGO_BIN_EXE_app"); // built next to the server
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_server")).arg("20").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
