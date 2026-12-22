# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.1.0] - 2026-12-22

Security and dependency updates, and broker connection details in the JavaScript packages.

### Added

- **`getConnection` and `listSubscriptions` in `iot-aws-js`:** the broker's view of a client's
  connection and its subscriptions, so a web app can do everything the desktop app's
  connection panel does. `docs/javascript-api.md` lists every capability the JavaScript
  packages expose and how to call it.
- `scripts/wasm.sh build` fails if a UI, windowing, or native-only crate gets into a
  JavaScript package's dependencies.

### Changed

- Updated to egui, eframe, and egui_kittest 0.38, and all other dependencies to their latest
  compatible versions.

### Security

- Updated `serde_json` to 1.0.157, which fixes RUSTSEC-2026-0649 and two related advisories
  (`RawValue` validation, stack overflow on untrusted input, and a non-UTF-8 error message).

## [2.0.0] - 2026-12-05

The app's logic is now reusable Rust crates that also build for WebAssembly, with a new look and
smaller builds.

### Added

- **Reusable components.** The app's logic is now a set of Rust crates under `crates/`, so
  other front ends can use it. Every component except the native MQTT transport also builds
  for WebAssembly (`wasm32-unknown-unknown`). See `docs/architecture.md`.
- **JavaScript and TypeScript packages** (`scripts/wasm.sh pack`) for the policy simulator,
  connection kits, Device Shadows, AWS IoT calls with credentials the host supplies, and an
  MQTT client over WebSockets (SigV4-presigned) or any transport.
- **JavaScript packages in each release:** npm-installable `<crate>-<version>.tgz` files
  (web, bundler, and Node builds) attached to the GitHub release. Size-optimized: about half
  the size of a plain release build (the AWS package is about 640 KB gzipped).
- **Example web app** (`examples/mqtt-test-client`): a trimmed-down MQTT test client in React
  and Cloudscape, built only on the WebAssembly packages, with a headless Chrome smoke test.
  It's a demo of the WebAssembly build, not a finished app. It has its own README and
  `AGENTS.md`.
- **Demo web app in each release:** `mqtt-test-client-web-<version>.zip`, the built static
  site (`scripts/package.py --web`), tested in headless Chrome before it's published.
- A shorter README, with the long-form details moved to `docs/guide.md`.

### Changed

- **Glassier look.** Rounder cards, clearer frosted glass with a bright top edge, deeper
  shadows, and cooler blue and violet light behind the glass.
- The desktop app's MQTT connection runs on the same MQTT client the browser packages use
  (`iot-mqtt-core`), over TCP and mutual TLS. `rumqttc` is no longer used, which removes an
  old TLS certificate library with known advisories.
- Connecting with a certificate on port 443 sends the `x-amzn-mqtt-ca` ALPN that AWS IoT Core
  requires there.
- NOTICE lists only the crates release builds link, not test-only ones.
- **Smaller desktop builds.** Release builds use fat link-time optimization, one codegen unit,
  and stripped symbols (macOS binary: 29 MB to 16 MB).
- The example web app's built site uses relative paths, so it works from any folder.

## [1.5.0] - 2026-12-03

A policy simulator that fills in the connection context from your account and creates the
policy when it's ready.

### Added

- **Policy simulator: Create policy.** Name the policy in the editor and create it in your
  account (`CreatePolicy`), after confirming in a dialog. It isn't attached to anything.
- **Policy simulator: connection context from your account.**
  - **Thing:** pick from your Things when there are 10 or fewer; otherwise type a name and
    check it against the registry. Picking a Thing fills in its type and attributes; the
    client ID stays as you set it.
  - **Domain name** (`iot:DomainName`): pick one of the account's endpoints or type one.
  - **Source IP** (`aws:SourceIp`): type it, or fill in this computer's public IP.
  - **CONNECT session settings:** persistent session and Last Will set
    `iot:ConnectAttributes` and `iot:LastWillTopic`.
  - **Exclusive attachment:** the client ID isn't checked, because the client can use any
    ID. The simulator uses the Thing name, or another ID the policy allows, and says which.
    A policy that requires the client ID to be the Thing name still needs it to match.
- The simulator evaluates `ForAnyValue:` and `ForAllValues:` condition operators, so
  `iot:ConnectAttributes` policies from the AWS docs give a definite result.

### Changed

- The simulator's region and account come from the AWS profile in use instead of being
  typed.
- The simulator's Accept and Reject badge uses the normal text size.
- The top bar no longer shows the development-only "Live theme" badge. A broken
  `theme.json` still shows a "Theme error" badge.

## [1.4.0] - 2026-11-29

Connection kits for C (FreeRTOS), Python, and MicroPython, drag-and-drop certificates, and a
new logo.

### Added

- **Connection kit** (the `</>` item in the rail, shown while connected). It saves code and
  credentials that connect a device the way the current session does, with the same endpoint,
  client ID, session settings, last will, User Properties, and subscriptions (each with its
  QoS and properties).
  - **C for FreeRTOS:** `aws_iot_kit.h`/`.c` for coreMQTT. coreMQTT v5 sends the MQTT 5
    settings; v2 (MQTT 3.1.1) skips them. The FreeRTOS demo config names are defined too.
  - **Python:** a paho-mqtt script.
  - **MicroPython:** a umqtt.simple script, with DER credentials.
  - Each kit includes a README with install steps. Files holding the private key are saved
    readable only by you.
- Drag and drop the certificate and private key onto the window, for example the files from
  the AWS IoT console's download. They're recognized by their contents, and the root CA and
  public key in the download are skipped.

### Changed

- The app icon is graphite with a yellow mark, to match the color scheme.
- New rail icons: a person and their shadow for Shadows, and a padlock under a magnifying
  glass for the Policy simulator.

## [1.3.0] - 2026-11-25

A new minimal frosted-glass design in yellow and grey, and a Settings view with privacy
controls for logging.

### Added

- A **Settings** view (the cog at the bottom of the rail) for the AWS profile and region, the
  folder for created certificates (the app's cache folder by default), the theme, window
  transparency, and logging.
- Logging switches for MQTT packets and AWS API calls. Turning one off clears it and records
  nothing while it's off. With both off, the Logs button and drawer are hidden.
- Window transparency. On macOS and Windows 11, the desktop shows through blurred.

### Changed

- A minimal frosted-glass design:
  - A full-height navigation rail replaces the top tabs. The views are centered, with Logs and
    Settings at the bottom. Its icons are drawn: a terminal (Client), a shape and its shadow
    (Shadows), a bug (Policy simulator), a list (Logs), and a cog (Settings).
  - Each view has a large title, with the connection status and **Disconnect** at the top
    right. The separate "Connected" card is gone.
  - Cards are lighter, with gently rounded corners and consistent spacing between them.
    Cards side by side end level at the bottom.
- A yellow and grey color scheme replaces the green and blue.
- The account card shows the profile and region, with a link to change them in Settings.
- The copy button uses a drawn copy symbol.

### Fixed

- Thing names and shadow field names were centered instead of left-aligned.
- The Messages list could be squeezed to a sliver when the logs were open.
- The **Fields | JSON** switch and the mosquitto dialog's shell switch were listed in reverse.

## [1.2.0] - 2026-11-24

MQTT 5 User Properties, a form editor for shadows, command-line export, shareable traces, an
app icon, and fixes for copying and for shadow updates that never finished.

### Added

- MQTT 5 User Properties.
  - **Sent:** add them to CONNECT and the last will (under **Advanced**), to PUBLISH (under
    the composer), and to SUBSCRIBE and UNSUBSCRIBE (under the subscribe field).
  - **Shown:** on received messages, and in the MQTT log for every broker packet that carries
    them (CONNACK, RECEIVE, PUBACK, PUBREC, PUBREL, PUBCOMP, SUBACK, UNSUBACK, DISCONNECT,
    AUTH).
  - **Copied:** they're included in copied `mosquitto_pub`/`mosquitto_sub` commands as `-D`
    options.
  - **Not supported:** DISCONNECT and the acknowledgements the client sends, because the MQTT
    library doesn't allow setting their properties.
- Sent PUBLISH and SUBSCRIBE rows in the MQTT log have a copy button that shows the
  equivalent `mosquitto_pub` or `mosquitto_sub` command, with the full topic, QoS, retain flag,
  and payload, for macOS/Linux or PowerShell.
- **Export…** in the MQTT log saves the log as a trace, to share with someone. It's saved as
  JSON (full topics, payloads, and User Properties) or as text that reads like the log, and
  includes only what hasn't been cleared.
- On received messages, click the topic badge to copy it. The payload has a copy button.
- Copying anything shows a short "copied to the clipboard" confirmation.
- An app icon, shown in the Dock, taskbar, and window, on the Windows `.exe`, and on the
  macOS disk image.

### Changed

- The shadow editor has a **Fields** mode, now the default. Each field has a type (text,
  number, true/false, group, list, or null) and a matching input, and groups nest. Removing
  a field deletes it from the shadow when you send, with undo. Problems such as a bad number
  or a duplicate name are shown inline. **JSON** mode is still one click away, and edits
  carry over in both directions. True/false fields use **True** and **False** radio buttons.
- When you're not connected, the **Shadows** tab offers a short connect form (account, Thing,
  and certificate), and you can reconnect from the shadow list after disconnecting.
- Received messages show the topic as a badge, then the payload, then a **User properties**
  toggle (only when the message has any).
- Messages the broker delivers are logged as **RECEIVE**, so they're easy to tell apart from
  the PUBLISH packets the app sends.
- Copy buttons in the MQTT log are outlined clipboard buttons, so they read as buttons.
- Counts appear under the title as "2 active" (Subscriptions, Shadows) instead of beside it,
  and the Shadows tab no longer shows a count.
- Shorter error messages. A profile that doesn't exist, missing credentials, and other
  credential failures each get a one-line message with a specific next step. Long technical
  details are behind a **Details** toggle.

### Fixed

- Copying didn't reach the system clipboard (including ⌘C/Ctrl+C in text fields), because
  clipboard support wasn't built in.
- A shadow update could spin forever when no response came back. Updates now time out after
  10 seconds, and the app re-subscribes to the shadow topics and reloads the shadows once.
- The shadow-topic subscription is marked **Used by Shadows** in the Subscriptions list and
  can't be unsubscribed there, since that silently broke the Shadows tab.

## [1.1.0] - 2026-11-22

### Fixed

- Clicking the text of a collapsible section (such as **Advanced** or **More**) now opens it,
  not just clicking its arrow.

### Changed

- Icon-only buttons (refresh, unsubscribe, theme, close) now have names for screen readers.
- Updated the file dialog library (`rfd`) to 0.18.
- Updated `url` to 2.5.9 for a denial-of-service fix ([RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592)).
- The project is maintained by Nick Volgas. Copyright notices, the Code of Conduct, and
  security reporting were updated to match.

### Added

- Device Shadow support. Connecting as a Thing loads its classic and named shadows, and a new
  **Shadows** tab shows their desired, reported, and delta state. You can update either state,
  or create a named shadow, over MQTT as the device. Listing named shadows needs
  `iot:ListNamedShadowsForThing`.
- A macOS disk image (`.dmg`) to drag the app into Applications.
- macOS releases are signed with a Developer ID and notarized by Apple, so the app opens
  without Gatekeeper warnings.
- Offline end-to-end tests: a fake of the AWS endpoints, a local TLS MQTT test broker, and UI
  tests that drive the real window. Line coverage went from about 60% to 92%.

## [1.0.0] - 2026-11-20

The initial release of AWS IoT MQTT Client: a desktop MQTT client for AWS IoT Core with a
built-in IoT policy simulator, for macOS, Windows, and Linux.

### Added

- Native desktop MQTT 3.1.1 and MQTT 5 client for AWS IoT Core (macOS, Windows, Linux), built with egui.
- Connection options: clean session / clean start, session expiry (MQTT 5), and last will.
- AWS credential discovery through the standard credential chain, with a profile and region picker.
- Connect as an AWS IoT Thing (client ID equals the Thing name) or as a custom client ID.
- Things list loads only the first page; other Things are looked up by exact name.
- After connecting: broker-side connectivity details (`GetConnection`) and active subscriptions
  (`ListSubscriptions`) with unsubscribe.
- Endpoint selection: the default `iot:Data-ATS` endpoint plus custom domain configurations.
- Certificate creation with a new (best-practice, editable) or existing IoT policy, attached
  automatically, with credentials saved to the local cache folder and loaded automatically.
- Publish, subscribe, received-message view, and an MQTT packet log.
- AWS API call log with parameters, timing, and request IDs (secrets are never logged).
- Glass interface with light and dark themes and an Auto/Light/Dark switch. Sections show and
  hide by context (setup vs. connected), with advanced options and logs one click away.
- System UI font (San Francisco, Segoe UI, or the fontconfig default), loaded at runtime.
- Design tokens in `assets/theme.json`, reloaded live in debug builds, with automated contrast
  checks against the glass surfaces.
- `scripts/dev.py`: rebuild and relaunch on every source change.
- Security: the AWS SDK now uses its current rustls 0.23 HTTPS client instead of the legacy
  rustls 0.21 stack, which removes several RustSec advisories. `chrono` (unmaintained) was
  replaced with `jiff`, and the app now uses rustls' own PEM parser.
- CI measures test coverage (`cargo-llvm-cov`, uploaded to Codecov).
- Release automation: pushing a `v*` tag publishes macOS (universal `.app`), Linux (x86_64,
  arm64), and Windows (x86_64) builds with SHA-256 checksums. `scripts/package.py` builds the
  same archive locally.
- Policy simulator tab: checks whether a policy accepts or rejects CONNECT, PUBLISH (including
  retained), SUBSCRIBE, or message delivery, with a statement-by-statement explanation.
  Evaluation is local; existing policies can be loaded from the account.
