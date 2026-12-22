#!/bin/sh
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
#
# WebAssembly checks for the component crates.
#
#   scripts/wasm.sh build   build every browser-capable crate for wasm32-unknown-unknown, after
#                           checking the JavaScript packages have no UI or native-only crates
#   scripts/wasm.sh test    run the WebAssembly tests in Node, then the JavaScript tests of the
#                           packed bindings
#   scripts/wasm.sh pack [web|bundler|nodejs]
#                           build the JavaScript packages (WebAssembly, JS glue, and .d.ts) into
#                           dist/js/<crate>/<target>/ (default: web), size-optimized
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

# The JavaScript packages carry functionality only: no UI, windowing, or native-only crates.
# Fails if any of them is in a package's dependency graph for the browser.
check_functionality_only() {
    banned='^(egui|eframe|egui[-_].*|epaint.*|emath|ecolor|winit|glow|glutin.*|wgpu.*|rfd|accesskit.*|window-vibrancy|raw-window-handle|objc2.*|mio|aws-lc-sys|iot-mqtt)$'
    for crate in $JS_CRATES; do
        found=$(cargo tree --locked -p "$crate" --target wasm32-unknown-unknown -e normal,build \
            --prefix none | awk '{print $1}' | sort -u | grep -E "$banned" || true)
        if [ -n "$found" ]; then
            echo "$crate depends on UI or native-only crates:" >&2
            echo "$found" >&2
            exit 1
        fi
    done
    echo "ok: no UI or native-only crates in the JavaScript packages"
}

# Shrinks a .wasm file in place with binaryen's wasm-opt. Set WASM_OPT=require (CI and
# releases do) to fail when wasm-opt is missing instead of skipping.
optimize() {
    if command -v wasm-opt >/dev/null; then
        wasm-opt -Oz --strip-debug --strip-producers "$1" -o "$1.opt"
        mv "$1.opt" "$1"
    elif [ "${WASM_OPT:-}" = require ]; then
        echo "wasm-opt not found: install binaryen (scripts/install-binaryen.sh)" >&2
        exit 1
    else
        echo "note: wasm-opt not found, so $1 isn't size-optimized (install binaryen)" >&2
    fi
}

# Builds each JavaScript package as it ships: the wasm-release profile (size-optimized), then
# wasm-bindgen for the target, then wasm-opt.
pack() {
    target=$1
    for crate in $JS_CRATES; do
        lib=$(echo "$crate" | tr - _)
        out="dist/js/$crate/$target"
        echo "== $crate -> $out"
        cargo build --locked --profile wasm-release -p "$crate" --target wasm32-unknown-unknown
        rm -rf "$out"
        wasm-bindgen --target "$target" --out-dir "$out" \
            "target/wasm32-unknown-unknown/wasm-release/$lib.wasm"
        optimize "$out/${lib}_bg.wasm"
        echo "   $(wc -c < "$out/${lib}_bg.wasm" | tr -d ' ') bytes"
    done
}

case "${1:-build}" in
build)
    check_functionality_only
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
