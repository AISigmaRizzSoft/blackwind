#!/bin/sh
# SPDX-License-Identifier: MIT
# Everything CI runs.
set -e
cd "$(dirname "$0")"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --quiet
cargo build --workspace --locked
target/debug/bwtest testing/scenarios/*.yaml
if command -v foot >/dev/null && command -v wl-copy >/dev/null && command -v gdbus >/dev/null; then
    target/debug/bwtest testing/apps/*.yaml
else
    echo "skipped testing/apps: needs foot, wl-clipboard and gdbus"
fi
