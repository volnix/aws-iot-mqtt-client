#!/usr/bin/env python3
# Copyright 2026 Nick Volgas
# SPDX-License-Identifier: Apache-2.0
"""Builds a release archive of the app for one platform, ready to upload or share.

    python3 scripts/package.py                    # this machine's platform
    python3 scripts/package.py --macos-universal  # macOS: one app for Apple silicon and Intel
    python3 scripts/package.py --target x86_64-unknown-linux-gnu

Output goes to dist/:
  macOS    aws-iot-mqtt-client-<version>-macos-<arch>.dmg   (drag-to-Applications disk image)
           aws-iot-mqtt-client-<version>-macos-<arch>.zip   (the same .app, zipped)
  Linux    aws-iot-mqtt-client-<version>-linux-<arch>.tar.gz
  Windows  aws-iot-mqtt-client-<version>-windows-<arch>.zip
Each archive includes LICENSE, NOTICE, and README.md, and gets a matching .sha256 file.

    python3 scripts/package.py --js               # the JavaScript (WebAssembly) packages

  JavaScript  <crate>-<version>.tgz for each crates/*-js package: an npm package (install with
              `npm install ./<file>.tgz`) with web/, bundler/, and nodejs/ builds and their .d.ts.
              Needs the wasm32-unknown-unknown target, wasm-bindgen-cli, and binaryen's wasm-opt.

macOS signing (optional; without it the app gets an ad-hoc signature):
  MACOS_SIGNING_IDENTITY  e.g. "Developer ID Application: Your Name (TEAMID)", in a keychain
  NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID
                          App Store Connect API key for notarization (only with an identity)

    python3 scripts/package.py --web              # the demo web app, as a static site

  Web app     mqtt-test-client-web-<version>.zip: the built examples/mqtt-test-client site
              (plain static files; serve over HTTPS). Needs Node 22+, plus what --js needs.

Standard library only. The release workflow (.github/workflows/release.yml) runs this script,
so local packages match the published ones.
"""
import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BINARY = "aws-iot-mqtt-client"
APP_NAME = "AWS IoT MQTT Client"
BUNDLE_ID = "io.github.volnix.aws-iot-mqtt-client"
MACOS_MIN = "11.0"
DOCS = ["LICENSE", "NOTICE", "README.md"]
ICON = ROOT / "assets" / "icon" / "icon.png"


def log(message: str) -> None:
    print(f"[package] {message}", flush=True)


def run(cmd, env=None, cwd=None) -> None:
    log(" ".join(str(c) for c in cmd))
    subprocess.run(cmd, cwd=cwd or ROOT, check=True, env=env)


def crate_version() -> str:
    # The app and its component crates share [workspace.package]'s version.
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    package = text.split("[workspace.package]", 1)[1].split("\n[", 1)[0]
    match = re.search(r'^version\s*=\s*"([^"]+)"', package, re.M)
    if not match:
        sys.exit("Couldn't find the package version in Cargo.toml")
    return match.group(1)


def normalize(version: str) -> str:
    """Pads a short version to three parts, so a `v1.0` tag matches version 1.0.0."""
    core, sep, rest = version.partition("-")
    parts = core.split(".")
    while len(parts) < 3:
        parts.append("0")
    return ".".join(parts) + sep + rest


def host_target() -> str:
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    sys.exit("Couldn't determine the host target from `rustc -vV`")


def platform_of(target: str):
    """Maps a Rust target triple to (os, arch) labels used in file names."""
    arch = {"x86_64": "x86_64", "aarch64": "arm64", "i686": "x86", "armv7": "armv7"}.get(
        target.split("-", 1)[0], target.split("-", 1)[0]
    )
    if "apple-darwin" in target:
        return "macos", arch
    if "windows" in target:
        return "windows", arch
    if "linux" in target:
        return "linux", arch
    # Other Rust platforms (FreeBSD, ...) are packaged like Linux.
    return target.split("-")[2] if target.count("-") >= 2 else "unknown", arch


def build(target: str, skip_build: bool = False) -> Path:
    if not skip_build:
        env = dict(os.environ)
        if "apple-darwin" in target:
            env.setdefault("MACOSX_DEPLOYMENT_TARGET", MACOS_MIN)
        run(["cargo", "build", "--release", "--locked", "--bin", BINARY, "--target", target],
            env=env)
    exe = BINARY + (".exe" if "windows" in target else "")
    path = ROOT / "target" / target / "release" / exe
    if not path.is_file():
        sys.exit(f"Build finished but {path} is missing")
    return path


def sha256_file(path: Path) -> Path:
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    out = path.with_name(path.name + ".sha256")
    # Same format as `shasum -a 256` / `sha256sum`, so users can verify with either.
    out.write_text(f"{digest}  {path.name}\n", encoding="utf-8")
    return out


def info_plist(version: str) -> str:
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>{APP_NAME}</string>
  <key>CFBundleDisplayName</key><string>{APP_NAME}</string>
  <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>
  <key>CFBundleExecutable</key><string>{BINARY}</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>CFBundleVersion</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>{MACOS_MIN}</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
</dict>
</plist>
"""


class Signing:
    """Developer ID signing and notarization settings, from the environment."""

    def __init__(self) -> None:
        self.identity = os.environ.get("MACOS_SIGNING_IDENTITY", "").strip()
        self.notary = [
            os.environ.get(k, "").strip()
            for k in ("NOTARY_KEY_PATH", "NOTARY_KEY_ID", "NOTARY_ISSUER_ID")
        ]
        if any(self.notary) and not all(self.notary):
            sys.exit("Set all of NOTARY_KEY_PATH, NOTARY_KEY_ID, and NOTARY_ISSUER_ID, or none")
        if all(self.notary) and not self.identity:
            sys.exit("Notarization needs MACOS_SIGNING_IDENTITY too")

    @property
    def notarize(self) -> bool:
        return bool(self.identity) and all(self.notary)

    def sign(self, path: Path) -> None:
        if self.identity:
            # Hardened runtime and a secure timestamp are both required for notarization.
            run(["codesign", "--force", "--options", "runtime", "--timestamp",
                 "--sign", self.identity, str(path)])
            run(["codesign", "--verify", "--strict", "--verbose=2", str(path)])
        elif shutil.which("codesign"):
            # Ad-hoc signature: required for arm64 executables and keeps the bundle consistent.
            # It is not a Developer ID signature, so Gatekeeper still asks on first launch.
            run(["codesign", "--force", "--sign", "-", str(path)])

    def notarize_and_staple(self, upload: Path, staple: Path) -> None:
        """Submits `upload` (a zip or dmg) to Apple's notary service, waits for the result,
        and attaches the ticket to `staple` so it opens offline too."""
        key_path, key_id, issuer = self.notary
        run(["xcrun", "notarytool", "submit", str(upload), "--key", key_path,
             "--key-id", key_id, "--issuer", issuer, "--wait"])
        run(["xcrun", "stapler", "staple", str(staple)])


def package_macos(binary: Path, version: str, arch: str, dist: Path) -> list:
    stage = dist / "stage"
    app = stage / f"{APP_NAME}.app"
    (app / "Contents" / "MacOS").mkdir(parents=True)
    (app / "Contents" / "Resources").mkdir()
    shutil.copy2(binary, app / "Contents" / "MacOS" / BINARY)
    (app / "Contents" / "Info.plist").write_text(info_plist(version), encoding="utf-8")
    for doc in DOCS:
        shutil.copy2(ROOT / doc, app / "Contents" / "Resources" / doc)
    icns = app / "Contents" / "Resources" / "AppIcon.icns"
    if shutil.which("iconutil"):
        sys.path.insert(0, str(ROOT / "scripts"))
        from make_icons import macos_icns  # noqa: E402

        macos_icns(ICON, icns)
    else:
        log("iconutil not found; the app bundle won't have an icon")

    signing = Signing()
    signing.sign(app)
    if signing.notarize:
        upload = dist / "notarize-upload.zip"
        run(["ditto", "-c", "-k", "--keepParent", str(app), str(upload)])
        signing.notarize_and_staple(upload, app)
        upload.unlink()

    name = f"{BINARY}-{version}-macos-{arch}"
    archive = dist / f"{name}.zip"
    if shutil.which("ditto"):
        # ditto keeps the bundle's permissions, extended attributes, and stapled ticket intact.
        run(["ditto", "-c", "-k", "--keepParent", str(app), str(archive)])
    else:
        zip_dir(stage, archive)
    archives = [archive]

    if shutil.which("hdiutil"):
        # A disk image showing the app next to an Applications shortcut, to drag it across.
        dmg_root = dist / "dmg"
        if dmg_root.exists():
            shutil.rmtree(dmg_root)
        dmg_root.mkdir()
        run(["ditto", str(app), str(dmg_root / app.name)])
        (dmg_root / "Applications").symlink_to("/Applications")
        dmg = dist / f"{name}.dmg"
        if dmg.exists():
            dmg.unlink()
        volume_icon = icns.exists() and shutil.which("SetFile")
        if volume_icon:
            shutil.copy2(icns, dmg_root / ".VolumeIcon.icns")
        # Build it writable, mark the mounted volume as having a custom icon (the flag only
        # sticks on a mounted volume), then compress.
        rw = dist / "rw.dmg"
        if rw.exists():
            rw.unlink()
        run(["hdiutil", "create", "-volname", APP_NAME, "-srcfolder", str(dmg_root),
             "-fs", "HFS+", "-format", "UDRW", "-ov", str(rw)])
        if volume_icon:
            mount = dist / "mnt"
            mount.mkdir(exist_ok=True)
            run(["hdiutil", "attach", "-nobrowse", "-noautoopen", "-mountpoint", str(mount),
                 str(rw)])
            try:
                run(["SetFile", "-a", "C", str(mount)])
            finally:
                run(["hdiutil", "detach", "-force", str(mount)])
            mount.rmdir()
        run(["hdiutil", "convert", str(rw), "-format", "UDZO", "-imagekey", "zlib-level=9",
             "-o", str(dmg)])
        rw.unlink()
        shutil.rmtree(dmg_root)
        if signing.identity:
            signing.sign(dmg)
        if signing.notarize:
            signing.notarize_and_staple(dmg, dmg)
        archives.append(dmg)
    return archives


def package_tar(binary: Path, name: str, archive: Path) -> Path:
    with tarfile.open(archive, "w:gz") as tar:
        info = tar.gettarinfo(str(binary), arcname=f"{name}/{binary.name}")
        info.mode = 0o755
        with open(binary, "rb") as f:
            tar.addfile(info, f)
        for doc in DOCS:
            tar.add(ROOT / doc, arcname=f"{name}/{doc}")
    return archive


def package_zip(binary: Path, name: str, archive: Path) -> Path:
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(binary, f"{name}/{binary.name}")
        for doc in DOCS:
            z.write(ROOT / doc, f"{name}/{doc}")
    return archive


def zip_dir(directory: Path, archive: Path) -> None:
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for path in sorted(directory.rglob("*")):
            z.write(path, path.relative_to(directory))


def js_crates() -> list:
    """The JavaScript binding crates, from scripts/wasm.sh (one list for both scripts)."""
    text = (ROOT / "scripts" / "wasm.sh").read_text(encoding="utf-8")
    match = re.search(r'^JS_CRATES="([^"]+)"', text, re.M)
    if not match:
        sys.exit("Couldn't find JS_CRATES in scripts/wasm.sh")
    return match.group(1).split()


def crate_description(crate: str) -> str:
    text = (ROOT / "crates" / crate / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^description\s*=\s*"([^"]+)"', text, re.M)
    return match.group(1) if match else crate


JS_TARGETS = ["web", "bundler", "nodejs"]


def package_js(crate: str, version: str, dist: Path) -> Path:
    """An npm package tarball (`package/` at the root, as `npm pack` writes)."""
    lib = crate.replace("-", "_")
    manifest = {
        "name": crate,
        "version": version,
        "description": crate_description(crate),
        "license": "Apache-2.0",
        "repository": "https://github.com/volnix/aws-iot-mqtt-client",
        # Bundlers (Vite, webpack) and Node pick the right build; browsers without a bundler
        # import web/ and call its default export (init) first.
        "main": f"nodejs/{lib}.js",
        "module": f"bundler/{lib}.js",
        "types": f"bundler/{lib}.d.ts",
        "exports": {
            ".": {
                "types": f"./bundler/{lib}.d.ts",
                "node": f"./nodejs/{lib}.js",
                "default": f"./bundler/{lib}.js",
            },
            "./web": {"types": f"./web/{lib}.d.ts", "default": f"./web/{lib}.js"},
        },
        "sideEffects": [f"./bundler/{lib}.js", f"./bundler/{lib}_bg.js"],
        "files": JS_TARGETS + ["LICENSE", "NOTICE", "README.md"],
    }
    readme = (
        f"# {crate}\n\n{crate_description(crate)}\n\n"
        "Built from the Rust crates in https://github.com/volnix/aws-iot-mqtt-client "
        "(see docs/architecture.md there).\n\n"
        "- `import ... from \"" + crate + "\"`: bundlers and Node.\n"
        "- `import init, { ... } from \"" + crate + "/web\"`: browsers without a bundler; "
        "`await init()` first.\n"
    )
    archive = dist / f"{crate}-{version}.tgz"
    with tarfile.open(archive, "w:gz") as tar:
        def add_bytes(name: str, data: bytes) -> None:
            info = tarfile.TarInfo(f"package/{name}")
            info.size = len(data)
            info.mode = 0o644
            tar.addfile(info, io.BytesIO(data))

        add_bytes("package.json", (json.dumps(manifest, indent=2) + "\n").encode())
        add_bytes("README.md", readme.encode())
        for doc in ["LICENSE", "NOTICE"]:
            tar.add(ROOT / doc, arcname=f"package/{doc}")
        for target in JS_TARGETS:
            built = ROOT / "dist" / "js" / crate / target
            for path in sorted(built.iterdir()):
                tar.add(path, arcname=f"package/{target}/{path.name}")
    return archive


def build_js(version: str, dist: Path) -> list:
    env = dict(os.environ, WASM_OPT="require")
    for target in JS_TARGETS:
        run([str(ROOT / "scripts" / "wasm.sh"), "pack", target], env=env)
    return [package_js(crate, version, dist) for crate in js_crates()]


def package_web(version: str, dist: Path) -> list:
    """The demo web app (examples/mqtt-test-client) built into a zip of static files."""
    example = ROOT / "examples" / "mqtt-test-client"
    env = dict(os.environ, WASM_OPT="require")
    npm = "npm.cmd" if sys.platform == "win32" else "npm"
    run([npm, "ci", "--no-audit", "--no-fund"], env=env, cwd=example)
    run([npm, "run", "build"], env=env, cwd=example)
    site = example / "dist"
    if not (site / "index.html").is_file():
        sys.exit(f"Build finished but {site / 'index.html'} is missing")
    name = f"mqtt-test-client-web-{version}"
    archive = dist / f"{name}.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for path in sorted(site.rglob("*")):
            if path.is_file():
                z.write(path, f"{name}/{path.relative_to(site).as_posix()}")
        for doc in ["LICENSE", "NOTICE"]:
            z.write(ROOT / doc, f"{name}/{doc}")
    return [archive]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--target", help="Rust target triple (default: this machine)")
    parser.add_argument(
        "--macos-universal",
        action="store_true",
        help="build Apple silicon and Intel slices and combine them (macOS only)",
    )
    parser.add_argument("--out", default="dist", help="output directory (default: dist)")
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="package binaries already built by a previous run (used to sign without compiling)",
    )
    parser.add_argument(
        "--js",
        action="store_true",
        help="build the JavaScript (WebAssembly) packages instead of the desktop app",
    )
    parser.add_argument(
        "--web",
        action="store_true",
        help="build the demo web app (examples/mqtt-test-client) as a zip of static files",
    )
    parser.add_argument(
        "--expect-version",
        help="fail unless Cargo.toml has this version (used by the release workflow)",
    )
    args = parser.parse_args()

    version = crate_version()
    if args.expect_version and normalize(args.expect_version) != normalize(version):
        sys.exit(
            f"Tag version {args.expect_version!r} doesn't match Cargo.toml version {version!r}. "
            "Update Cargo.toml (and CHANGELOG.md), commit, and tag again."
        )

    dist = (ROOT / args.out).resolve()
    stage = dist / "stage"
    if stage.exists():
        shutil.rmtree(stage)
    dist.mkdir(parents=True, exist_ok=True)

    if args.js:
        archives = build_js(version, dist)
    elif args.web:
        archives = package_web(version, dist)
    elif args.macos_universal:
        if sys.platform != "darwin":
            sys.exit("--macos-universal needs macOS (it uses lipo)")
        slices = [
            build(t, args.skip_build) for t in ("aarch64-apple-darwin", "x86_64-apple-darwin")
        ]
        stage.mkdir(parents=True)
        binary = stage / BINARY
        run(["lipo", "-create", "-output", str(binary), *map(str, slices)])
        archives = package_macos(binary, version, "universal", dist)
    else:
        target = args.target or host_target()
        system, arch = platform_of(target)
        binary = build(target, args.skip_build)
        name = f"{BINARY}-{version}-{system}-{arch}"
        if system == "macos":
            archives = package_macos(binary, version, arch, dist)
        elif system == "windows":
            archives = [package_zip(binary, name, dist / f"{name}.zip")]
        else:
            archives = [package_tar(binary, name, dist / f"{name}.tar.gz")]

    if stage.exists():
        shutil.rmtree(stage)
    for archive in archives:
        checksum = sha256_file(archive)
        log(f"created {archive.relative_to(ROOT)}")
        log(f"checksum {checksum.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
