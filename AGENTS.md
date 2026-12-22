# AGENTS.md

Guidance for AI coding agents working in this repository. Read [README.md](README.md) for what
the app does, and [DEVELOPMENT.md](DEVELOPMENT.md) for building, hot reload, the module map, and
releasing.

## Before you finish any change

Run what CI runs. All six must pass:

```sh
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
scripts/wasm.sh build                        # components build for the browser
scripts/wasm.sh test                         # WebAssembly tests in Node (see DEVELOPMENT.md)
python3 scripts/generate_notice.py --check   # only fails if dependencies changed
```

`cargo test` and `cargo clippy` cover every crate in the workspace (`default-members`).

- To see a UI change in a running app, use `python3 scripts/dev.py`. It rebuilds and relaunches
  on save, and `assets/theme.json` edits apply live without a rebuild.
- Agents usually can't screenshot the window. Say so instead of claiming a visual change looks
  right, and rely on the headless render test (below).

## Project rules

- **Workspace:** the app is the root package; its logic lives in component crates under
  `crates/` (see [docs/architecture.md](docs/architecture.md)).
  - Keep logic in the components and UI in the app. A component must not depend on egui,
    the app, or a specific host.
  - The JavaScript packages (`crates/*-js`) are functionality only: no UI, windowing, or
    drawing crate may be in their dependency graph. `scripts/wasm.sh build` checks this.
    New capabilities go in a component crate and its `-js` binding, listed in
    `docs/javascript-api.md`.
  - Every crate except `iot-mqtt` must build for `wasm32-unknown-unknown`: run
    `scripts/wasm.sh build`. In those crates, don't use `std::time::Instant` or
    `SystemTime::now()` (they panic in a browser); take the time as a parameter or use
    `web-time`. Don't enable `jiff/js` or `getrandom/wasm_js` in a library; binaries do that.
  - Shared dependency versions go in the root `[workspace.dependencies]`.
  - Test helpers that other crates need go behind a `test-support` feature, enabled from
    `[dev-dependencies]`.
  - Native-only dependencies and features (tokio runtimes, `aws-config`, the SDK's
    `default-https-client`) go in `[target.'cfg(not(target_family = "wasm"))'.dependencies]`.
  - JavaScript packages ship from the `wasm-release` profile plus `wasm-opt`
    (`scripts/wasm.sh pack`, `scripts/package.py --js`); watch their size. `jiff`'s bundled
    time-zone database is off except for the Windows desktop app; don't turn it back on for
    WebAssembly.
  - JavaScript bindings live in `crates/<component>-js`. Derive `tsify::Tsify` on exported
    types behind the component's `ts` feature, and take and return `tsify::Ts<T>` (never the
    deprecated `into_wasm_abi`/`from_wasm_abi`, which leak memory on bad input). Add tests in
    `tests/` (Rust, `wasm-bindgen-test`) and `js/*.test.mjs` (JavaScript), and add the crate to
    `scripts/wasm.sh`.
  - A component never reads credentials itself in a browser: the consumer passes them in
    (`iot_aws::browser::sdk_config`). Keep that path generic; don't add code for a specific
    host page.

- **Public repo:** never add internal hostnames, account IDs, credentials, personal paths, or
  internal tool names. Use `123456789012` as the example account ID.
- **New source files:** start with the copyright and SPDX header used in every existing `.rs`
  and `.py` file.
- **Dependencies:**
  - crates.io only, under a license allowed in `deny.toml`. Permissive only: an MPL crate
    (`dirs`) was removed for this reason.
  - After any dependency change, run `python3 scripts/generate_notice.py` and commit `NOTICE`.
- **MSRV** is `rust-version` in `Cargo.toml` (set by egui). Don't use newer std APIs.
- **eframe features:** default features are off, so list what's needed. `clipboard` is
  required for copy and paste; without it `ctx.copy_text` silently does nothing.
- **AWS SDK features:** keep `default-features = false` on the `aws-sdk-*` crates. Their
  default `rustls` feature brings back a legacy TLS stack with security advisories.
- **Advisories:** `cargo deny check` must pass. Only add a `deny.toml` ignore after confirming
  the vulnerable code isn't reachable, and record why in its `reason`.
- **Time:** use `jiff` (`ZonedDateTime`, `strftime`). `chrono` was removed as unmaintained.
- **AWS calls:**
  - Every call goes through `Session::call` in `crates/iot-aws/src/session.rs`, which handles the timeout,
    request/response logging, and request IDs.
  - Never put secrets, PEMs, or private keys in its request string or summary closure.
- **Shadows** are read and updated over MQTT as the device (`crates/iot-shadow`), never through
  the `UpdateThingShadow`/`DeleteThingShadow` APIs. The only shadow API call is the read-only
  `ListNamedShadowsForThing`. The app doesn't delete shadows.
- **Writes to AWS** exist only in `crates/iot-aws/src/provision.rs`, each behind the user's confirmation in
  a dialog: the Create certificate dialog, and the simulator's Create policy dialog
  (`Session::create_policy`). `iot-aws-js` exposes the same two writes and documents that the
  caller must confirm first. Don't add others. Never delete or roll back AWS resources.
- **Public IP lookup** (`src/public_ip.rs`) is the only non-AWS-API request. It runs only when
  the user clicks "Use my public IP".
- **Persisted `Settings`** (in `src/app.rs`) use `#[serde(default)]`. New fields need a
  `Default` value. Never persist certificate or key contents, only paths.
- **User-visible changes** get a line in `CHANGELOG.md`.
- **README:** keep it short: what the app is, the main features, how to download it, and where
  to read more. Long-form detail goes in `docs/guide.md`.
- **Release size:** `[profile.release]` in `Cargo.toml` (fat LTO, one codegen unit, stripped)
  and `[profile.wasm-release]` keep builds small. Don't loosen them, and check the size of
  the binary and the `.wasm` files when adding a dependency or feature. `wasm-release` must
  keep `strip = "none"`: wasm-bindgen reads a section that stripping removes.
- **`examples/mqtt-test-client`** is only a demo of the WebAssembly build, not a functional app.
  Read its `AGENTS.md` before changing it.
- **Release assets:** the release workflow publishes the macOS, Linux (x86_64, arm64), and
  Windows archives, the npm tarballs (`--js`), and the demo web app zip (`--web`). A new
  platform or asset goes in `scripts/package.py` and `.github/workflows/release.yml`.
- **Versioning:** a release tag must match the `Cargo.toml` version, and `scripts/package.py`
  enforces it.

## UI conventions (egui 0.38)

- **egui 0.38 API:** it differs from most online examples:
  - `eframe::App::ui` (not `update`).
  - `egui::Panel::left/top/bottom(..).show(ui, ..)`.
  - `egui::Id::unique` (`Id::new` is deprecated).
  - When unsure, read the source under `~/.cargo/registry/src/*/egui-0.38.*`.
- **Colors:**
  - Never hard-code colors. Use `theme::Palette::of(ui)` and `theme::metrics(ui)`.
  - New colors go in `assets/theme.json` for both `light` and `dark`.
  - `theme::tests::text_is_readable_on_glass_over_any_part_of_the_background` enforces contrast.
- **Shared widgets:** reuse the ones in `src/theme.rs` (`card`, `inset`, `banner`, `pill`,
  `disclosure`, `segmented`, buttons) instead of styling widgets ad hoc.
- **Icons:**
  - Only use glyphs from `src/icons.rs`. egui's fonts lack many symbols, which render as `[]`.
  - The direction arrows exist only in the monospace font.
  - For chevrons, use `theme::paint_chevron` rather than a glyph.
  - `icons::tests::app_strings_only_use_renderable_glyphs` scans the UI sources. Add any new
    UI source file to that test.
- **Bold text:** use `theme::title(..)`, which selects the `fonts::SEMIBOLD` family. That
  family must be installed: a bare `egui::Context::default()` panics on it.
- **Layout:** inside a `ScrollArea` the available height is unbounded. Never size widgets from
  `ui.available_height()` there.
- **Layout:** `frame()` builds the window from the navigation rail (`nav_rail`), the view
  header (`view_header`: title, status, Disconnect), the logs drawer, then the view. New views
  get a `View` variant, a rail item, and a header title.
- **Logging switches:** the MQTT and API logs only record when `settings.mqtt_logging` /
  `settings.api_logging` are on. Don't log elsewhere, and keep the Logs button and tabs tied
  to them (`logging_enabled`).
- **Transparency:** the window is transparent (`clear_color` is zero). `theme::paint_background`
  paints it at `settings.window_opacity`; keep panels transparent so it shows through.
  - On macOS the blur view must sit *behind* eframe's OpenGL view (`macos_blur` in
    `app.rs` adds it to the frame view). Added to the OpenGL view itself, it covers the
    whole app and the window looks blank.
  - Set `AWS_IOT_MQTT_NO_BLUR=1` to launch without the blur when diagnosing drawing problems.
- **Visibility:** sections show or hide by context (setup vs. connected). Keep advanced options
  behind `theme::disclosure`, and summarize any non-default hidden values next to it.

## Testing gotchas

- **Headless rendering:** `ctx.run_ui(..)` output must be dropped with
  `out.textures_delta.clear()` first, or it panics.
- **Building a test app:** use `MqttApp::with_settings(&ctx, rt, settings)`. It installs fonts
  and theme and makes no AWS calls; the initial AWS load only runs in `App::ui`.
- **New views:** when you add a view or tab, extend `app::tests::every_view_renders_without_panicking`.
- **Tests never touch real AWS or the network:**
  - AWS: build sessions with `test_support::FakeAws`, which routes by method and path to canned
    JSON. Find an operation's path in the SDK's `schema_serde/shape_<op>_input_input.rs`.
  - MQTT: use `test_support::broker::start`, a TLS broker on `127.0.0.1`.
  - App: set `test_sdk_config` and `test_tls_roots`, and keep `started = true` so the real AWS
    load never runs.
- **UI tests (`src/app/ui_tests.rs`):**
  - They use `egui_kittest` and find widgets by accessible label.
  - Custom-painted widgets need `response.widget_info(..)` to be findable. `WidgetType` is now
    `egui::Role`.
  - Use `wait_until` for background results, never fixed sleeps.
  - Keep clicked widgets inside the harness window (1400×1000). Off-screen clicks silently miss.
  - Widgets scrolled out of a `ScrollArea` still report a rect. Call `node.scroll_to_me()`
    and step before clicking them.
  - A modal needs a few `run_steps` after opening before its contents are in the tree.
- **One MQTT client:** the protocol is `crates/iot-mqtt-core` (no I/O, on `mqtt5-protocol`),
  for both MQTT 3.1.1 and 5. `crates/iot-mqtt` is the desktop's transport for it (tokio, TCP,
  mutual TLS); `crates/iot-mqtt-js` is the browser's (WebSocket or any transport).
  - Protocol changes go in `iot-mqtt-core`, with tests for both versions there; transports
    only move bytes, run timers, and classify connection errors.
  - The app reads some packet log details (for example "Success" in a SUBACK, and `pkid=`);
    `iot-mqtt-core`'s tests pin that wording.
  - AWS IoT Core supports QoS 0 and 1 only.
  - Keep `unreachable_endpoint_reports_error` (iot-mqtt) covering both versions.
- **Connection kits (`crates/iot-kit`):**
  - `kit::tests` compiles the C kit against stand-ins for coreMQTT v2 and v5, and checks the
    Python kits with `py_compile`. They skip if `cc` or Python is missing.
  - After changing the C kit, also compile it against the real coreMQTT headers (main is v5,
    tag `v2.3.1` is v2), with `-DMQTT_DO_NOT_USE_CUSTOM_CONFIG` and the `source/include` and
    `source/interface` folders on the include path. The stand-ins can drift from the real API.
- **Policy simulator (`crates/iot-policy`):**
  - Its semantics follow the AWS IoT policy docs, and many tests mirror AWS doc examples.
    Don't change evaluation rules without citing the docs.
  - A variable with no value means the statement doesn't match.
  - Anything unsupported must yield `Outcome::Unknown` (shown as "Not certain"), never a guess.

## Shell and tooling gotchas

- **zsh word-splitting:** the default macOS shell is zsh, where an unquoted `$VAR` holding a
  file list is *not* split into words. Searches like `grep pattern $FILES` then silently match
  nothing. Use Python, `git ls-files -z | xargs -0`, or zsh's `${=VAR}`.
- **Never commit** `.claude/`, `target/`, or `dist/`. All are in `.gitignore`.
- **`.cargo/config.toml`:** it sets `AWS_LC_SYS_PREBUILT_NASM=1` so Windows builds don't need
  NASM. Changing it rebuilds `aws-lc-sys`, which takes over a minute.
- **Release packaging:** `.github/workflows/release.yml` packages through `scripts/package.py`.
  Change packaging in the script, not the workflow, and test it locally with
  `python3 scripts/package.py`.
- **App icon:** `assets/icon/icon.png` is the source. After changing it, run
  `python3 scripts/make_icons.py` (macOS) and commit `assets/icon/icon.ico` too. `build.rs`
  embeds the `.ico` on Windows only, and can't be tested on macOS: watch the Windows CI job.
- **Signing secrets:** never expose them to a step that compiles. Dependency build scripts
  run during `cargo build`. The release workflow builds first, then signs in a separate step
  with `package.py --skip-build`.
