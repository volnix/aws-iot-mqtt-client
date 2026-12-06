#!/bin/sh
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
#
# Installs binaryen's wasm-opt (a pinned release, checked against the SHA-256 below) into
# $HOME/.local/binaryen and prints the directory to add to PATH. Used by CI and the release
# workflow; locally, a package manager works too (brew install binaryen).
set -eu

VERSION=version_134.a
case "$(uname -s)-$(uname -m)" in
Linux-x86_64) ASSET=x86_64-linux; SHA256=1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd ;;
Linux-aarch64) ASSET=aarch64-linux; SHA256=9dee1c7735f4aaff2a18bd62b6087147f49dff66e709de436ffa7560a208c4df ;;
Darwin-arm64) ASSET=arm64-macos; SHA256=59b85a599916ea2956cf2cd83d7daf26911b3aa695c2102bb1daf39b818d732c ;;
Darwin-x86_64) ASSET=x86_64-macos; SHA256=d79456af91d338282f04bce729445c84da569442b91fb1f0eab2c94175ed99ac ;;
*) echo "No pinned binaryen for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac

FILE="binaryen-$VERSION-$ASSET.tar.gz"
DEST="$HOME/.local/binaryen"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
curl -fsSL -o "$TMP/$FILE" "https://github.com/WebAssembly/binaryen/releases/download/$VERSION/$FILE"
if command -v sha256sum >/dev/null; then
    echo "$SHA256  $TMP/$FILE" | sha256sum -c - >&2
else
    echo "$SHA256  $TMP/$FILE" | shasum -a 256 -c - >&2
fi
rm -rf "$DEST"
mkdir -p "$DEST"
tar -xzf "$TMP/$FILE" -C "$DEST" --strip-components=1
"$DEST/bin/wasm-opt" --version >&2
echo "$DEST/bin"
