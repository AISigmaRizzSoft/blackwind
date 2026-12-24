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

# Real apps, as far as they are installed.
apps=
need() {
    scenario=$1
    shift
    for tool; do
        command -v "$tool" >/dev/null || { echo "skipped testing/apps/$scenario.yaml: needs $tool"; return 0; }
    done
    apps="$apps testing/apps/$scenario.yaml"
}
need foot foot wl-copy
need linux-apps foot gdbus
need xterm xterm xclip
need x11-compare Xvfb
need gtk3-x11 gtk3-widget-factory
need qt6-x11 /usr/lib/x86_64-linux-gnu/qt6/examples/widgets/widgets/calculator/calculator
[ -z "$apps" ] || target/debug/bwtest $apps
