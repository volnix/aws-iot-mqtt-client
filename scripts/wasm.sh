#!/bin/sh
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
#
# WebAssembly checks for the component crates.
#
#   scripts/wasm.sh build   build every browser-capable crate for wasm32-unknown-unknown
#   scripts/wasm.sh test    run the WebAssembly tests in Node
#
# Needs: rustup target add wasm32-unknown-unknown
# For "test", also Node and wasm-bindgen-test-runner at the wasm-bindgen version in Cargo.lock:
#   cargo install wasm-bindgen-cli --locked --version <version>
set -eu
cd "$(dirname "$0")/.."

# Every crate except the desktop app (the root package) and the native MQTT transport.
CRATES="iot-core iot-certs iot-policy iot-shadow iot-kit iot-aws"
# Crates with tests that run in WebAssembly, as "crate:test-target" pairs.
WASM_TESTS="iot-aws:browser"

case "${1:-build}" in
build)
    for crate in $CRATES; do
        echo "== $crate"
        cargo build --locked -p "$crate" --target wasm32-unknown-unknown
    done
    ;;
test)
    export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner
    for pair in $WASM_TESTS; do
        crate=${pair%%:*}
        target=${pair#*:}
        echo "== $crate ($target)"
        cargo test --locked -p "$crate" --target wasm32-unknown-unknown --test "$target"
    done
    ;;
*)
    echo "usage: $0 build|test" >&2
    exit 2
    ;;
esac
