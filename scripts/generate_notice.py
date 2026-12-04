#!/usr/bin/env python3
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
"""Regenerates NOTICE from `cargo metadata`.

Lists every crate that can end up in the shipped binary on any platform (normal and build
dependencies; dev-dependencies are excluded), plus bundled non-crate assets.

Usage:
    python3 scripts/generate_notice.py          # rewrite NOTICE
    python3 scripts/generate_notice.py --check  # exit 1 if NOTICE is out of date (CI)
"""
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
NOTICE = ROOT / "NOTICE"

HEADER = """AWS IoT MQTT Client
Copyright 2026 Nick Volgas

**********************
THIRD PARTY COMPONENTS
**********************

This software includes third party software subject to the following copyrights and licenses.
License texts are available in each component's source distribution on https://crates.io.

Bundled assets:

- Amazon Root CA 1-4 certificates (assets/), from https://www.amazontrust.com/repository/
- Mozilla root certificates, via webpki-roots, under the CDLA-Permissive-2.0 license
- Fonts bundled by egui (epaint_default_fonts):
  - Ubuntu Light, under the Ubuntu Font Licence 1.0
  - Hack, under the MIT License (includes Bitstream Vera, under the Bitstream Vera License)
  - Noto Emoji, under the SIL Open Font License 1.1
  - emoji-icon-font, under the MIT License

Rust crates:

"""


def runtime_packages():
    """Third-party crates linked into the app on any platform.

    `cargo tree` gives the set, because it resolves features the way a release build does:
    test-only features (enabled through dev-dependencies) don't pull in their crates.
    `cargo metadata` gives the license and repository of each.
    """
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT
        )
    )
    root = next(p for p in meta["packages"] if p["id"] == meta["resolve"]["root"])
    tree = subprocess.check_output(
        [
            # "all" rather than each release target: with an explicit target, cargo tree
            # leaves out build dependencies and proc macros, which ship too.
            "cargo", "tree", "--locked", "-p", root["name"], "--target", "all",
            "-e", "normal,build", "--prefix", "none", "--format", "{p}",
        ],
        cwd=ROOT,
        text=True,
    )
    shipped = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1].startswith("v"):
            shipped.add((parts[0], parts[1][1:]))
    # Our own crates (the app and crates/*) aren't third-party dependencies.
    ours = set(meta["workspace_members"])
    return sorted(
        (
            p
            for p in meta["packages"]
            if (p["name"], p["version"]) in shipped and p["id"] not in ours
        ),
        key=lambda p: (p["name"].lower(), p["version"]),
    )


def render():
    lines = []
    for p in runtime_packages():
        license_ = p.get("license") or "see license file"
        url = p.get("repository") or f"https://crates.io/crates/{p['name']}"
        lines.append(f"{p['name']} {p['version']} under {license_} ({url})")
    return HEADER + "\n".join(lines) + "\n"


def main():
    content = render()
    if "--check" in sys.argv:
        if not NOTICE.exists() or NOTICE.read_text() != content:
            print("NOTICE is out of date. Run: python3 scripts/generate_notice.py", file=sys.stderr)
            return 1
        return 0
    NOTICE.write_text(content)
    print(f"Wrote {NOTICE} ({content.count(chr(10))} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
