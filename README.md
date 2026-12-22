# AWS IoT MQTT Client

[![CI](https://github.com/volnix/aws-iot-mqtt-client/actions/workflows/ci.yml/badge.svg)](https://github.com/volnix/aws-iot-mqtt-client/actions/workflows/ci.yml)
[![Coverage](https://codecov.io/gh/volnix/aws-iot-mqtt-client/graph/badge.svg)](https://codecov.io/gh/volnix/aws-iot-mqtt-client)
[![Latest release](https://img.shields.io/github/v/release/volnix/aws-iot-mqtt-client?sort=semver)](https://github.com/volnix/aws-iot-mqtt-client/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/volnix/aws-iot-mqtt-client/total)](https://github.com/volnix/aws-iot-mqtt-client/releases)
[![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux%20%7C%20WebAssembly-informational)](#download-and-install)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-orange?logo=rust)](DEVELOPMENT.md#build-from-source)
[![Dependencies](https://deps.rs/repo/github/volnix/aws-iot-mqtt-client/status.svg)](https://deps.rs/repo/github/volnix/aws-iot-mqtt-client)
[![License: Apache-2.0](https://img.shields.io/github/license/volnix/aws-iot-mqtt-client)](LICENSE)
[![Buy me a coffee](https://img.shields.io/badge/Buy%20me%20a%20coffee-volnix-FFDD00?logo=buymeacoffee&logoColor=black)](https://www.buymeacoffee.com/volnix)

![AWS IoT MQTT Client connected to AWS IoT Core](docs/images/Demo.png)

A client for AWS IoT Core. Connect as a device, publish and subscribe over MQTT, work with
Device Shadows, and check whether an IoT policy allows what a device is trying to do.

It's one Rust codebase that builds for **macOS, Linux, Windows, and WebAssembly**: a native
desktop app, plus the same logic as JavaScript/TypeScript packages for the browser and Node.

## Features

- **Connect as a device** with any AWS profile (SSO included), as a Thing or any client ID.
  MQTT 5 and 3.1.1, persistent sessions, last will, and User Properties.
- **Publish and subscribe** with QoS 0 or 1 and retain, and see the broker's view of your
  connection and subscriptions.
- **Device Shadows:** classic and named shadows, with desired, reported, and delta state.
- **Create certificates** and attach or create a policy in one step.
- **Simulate IoT policies** locally and see which statement decided Accept or Reject.
- **Connection kits** for C (FreeRTOS), Python, and MicroPython, and copy-ready `mosquitto`
  commands, that reproduce your session on a device.
- **Packet and API logs** for every MQTT packet and AWS call, exportable as JSON or text.
- **Frosted-glass UI** in light or dark, with adjustable window transparency.

See the [user guide](docs/guide.md) for details, the AWS permissions it needs, and
troubleshooting.

## Download

Get the latest build from the
[Releases page](https://github.com/volnix/aws-iot-mqtt-client/releases). Compare it with
`SHA256SUMS` on the same page to verify it.

| Platform | File |
| --- | --- |
| macOS (Apple silicon and Intel) | `aws-iot-mqtt-client-<version>-macos-universal.dmg` (or `.zip`) |
| Windows | `aws-iot-mqtt-client-<version>-windows-x86_64.zip` |
| Linux (Intel/AMD) | `aws-iot-mqtt-client-<version>-linux-x86_64.tar.gz` |
| Linux (ARM) | `aws-iot-mqtt-client-<version>-linux-arm64.tar.gz` |
| WebAssembly: npm packages | `iot-*-js-<version>.tgz` (policy simulator, kits, shadows, AWS calls, MQTT) |
| WebAssembly: demo web app | `mqtt-test-client-web-<version>.zip` |

- **macOS:** open the `.dmg` and drag the app to **Applications**. Releases are signed and
  notarized. If macOS says it can't verify an older build, open **System Settings → Privacy &
  Security** and click **Open Anyway**.
- **Windows:** unzip and run `aws-iot-mqtt-client.exe`. If SmartScreen appears, choose
  **More info → Run anyway**.
- **Linux:** extract and run `./aws-iot-mqtt-client`. It needs an X11 or Wayland session with
  OpenGL.

## Quick start

1. In **Settings**, choose an AWS profile and region, then click **Load from AWS**. For SSO, run
   `aws sso login --profile <name>` first.
2. Select a Thing, or switch to **Client ID** and type one.
3. Choose the certificate and key files, or click **Create certificate**.
4. Click **Connect**, then subscribe and publish.

The app only changes your AWS account when you click **Create certificate** or **Create
policy**. It's free; you pay AWS for the IoT Core usage
([pricing](https://aws.amazon.com/iot-core/pricing/)).

## Use it in the browser or your own app

The app's logic (policy simulator, MQTT client, AWS calls, shadows, connection kits) is a set of
Rust crates that also build for WebAssembly, with JavaScript/TypeScript packages. The
[demo web app](examples/mqtt-test-client) connects to AWS IoT Core from a browser using only
those packages; its README shows how to run it. The [JavaScript API](docs/javascript-api.md)
lists what the packages do (MQTT, packet logs, subscriptions, connection info, policy
simulation) and how to call it. See [docs/architecture.md](docs/architecture.md) for the design.

## Build from source

```sh
cargo run --release
```

See [DEVELOPMENT.md](DEVELOPMENT.md) for prerequisites, hot reload, WebAssembly builds, and
releasing. To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md).

## License

Apache License 2.0; see [LICENSE](LICENSE). Third-party licenses are in [NOTICE](NOTICE).
