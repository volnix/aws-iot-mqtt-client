#!/bin/sh
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
#
# WebAssembly checks for the component crates.
#
#   scripts/wasm.sh build   build every browser-capable crate for wasm32-unknown-unknown
#   scripts/wasm.sh test    run the WebAssembly tests in Node, then the JavaScript tests of the
#                           packed bindings
#   scripts/wasm.sh pack [web|bundler|nodejs]
#                           build the JavaScript packages (WebAssembly, JS glue, and .d.ts) into
#                           dist/js/<crate>/<target>/ (default: web)
#
# Needs: rustup target add wasm32-unknown-unknown
# For "test", also Node and wasm-bindgen-test-runner at the wasm-bindgen version in Cargo.lock:
#   cargo install wasm-bindgen-cli --locked --version <version>
set -eu
cd "$(dirname "$0")/.."

# Every crate except the desktop app (the root package) and the native MQTT transport.
CRATES="iot-core iot-certs iot-policy iot-shadow iot-kit iot-aws iot-policy-js iot-kit-js iot-shadow-js iot-aws-js iot-mqtt-core iot-mqtt-js"
# Crates with tests that run in WebAssembly, as "crate:test-target" pairs.
WASM_TESTS="iot-aws:browser iot-policy-js:js iot-kit-js:js iot-shadow-js:js iot-aws-js:js"
# JavaScript binding crates. Each has JavaScript tests in crates/<crate>/js/*.test.mjs.
JS_CRATES="iot-policy-js iot-kit-js iot-shadow-js iot-aws-js iot-mqtt-js"

pack() {
    target=$1
    for crate in $JS_CRATES; do
        lib=$(echo "$crate" | tr - _)
        out="dist/js/$crate/$target"
        echo "== $crate -> $out"
        cargo build --locked --release -p "$crate" --target wasm32-unknown-unknown
        rm -rf "$out"
        wasm-bindgen --target "$target" --out-dir "$out" \
            "target/wasm32-unknown-unknown/release/$lib.wasm"
    done
}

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
    pack nodejs
    for crate in $JS_CRATES; do
        echo "== $crate (JavaScript)"
        JS_PACKAGE="$PWD/dist/js/$crate/nodejs" node --test crates/"$crate"/js/*.test.mjs
    done
    ;;
pack)
    pack "${2:-web}"
    ;;
*)
    echo "usage: $0 build|test|pack [web|bundler|nodejs]" >&2
    exit 2
    ;;
esac
