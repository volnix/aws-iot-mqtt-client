#!/bin/sh
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
#
# Builds the component crates that must work in a browser for wasm32-unknown-unknown.
# Usage: scripts/wasm.sh build
# Needs: rustup target add wasm32-unknown-unknown
set -eu
cd "$(dirname "$0")/.."

# Every crate except the desktop app (the root package) and the native MQTT transport.
CRATES="iot-core iot-certs iot-policy iot-shadow iot-kit"

case "${1:-build}" in
build)
    for crate in $CRATES; do
        echo "== $crate"
        cargo build --locked -p "$crate" --target wasm32-unknown-unknown
    done
    ;;
*)
    echo "usage: $0 build" >&2
    exit 2
    ;;
esac
