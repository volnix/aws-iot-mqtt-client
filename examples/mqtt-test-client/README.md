# MQTT test client (web demo)

A small web page that connects to AWS IoT Core over MQTT, using this repository's Rust code
compiled to WebAssembly. It exists to show that the same components as the desktop app run in
a browser. **It's a demo, not a finished app**; use the [desktop app](../../README.md) for real
work.

The page has no AWS SDK and no MQTT library of its own:

- `iot-aws-js` (`AwsSession`) checks the credentials, finds the account's endpoint, and
  presigns the `wss://<endpoint>/mqtt` URL with SigV4.
- `iot-mqtt-js` (`connectWebSocket`) is the MQTT 3.1.1 and 5 client, over the browser's
  WebSocket.

It connects, subscribes and unsubscribes, publishes (QoS 0 or 1, retained or not), shows the
messages that arrive, and logs every packet and AWS call. The UI is React with
[Cloudscape](https://cloudscape.design/).

## Run it

**You need:**

- [Node](https://nodejs.org) 22 or later.
- Rust (stable) with the WebAssembly target: `rustup target add wasm32-unknown-unknown`.
- `wasm-bindgen-cli` at the version in the repository's `Cargo.lock`:

  ```sh
  VERSION=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')
  cargo install wasm-bindgen-cli --locked --version "$VERSION"
  ```

- Optional: [binaryen](https://github.com/WebAssembly/binaryen) (`wasm-opt`), which shrinks the
  WebAssembly. `scripts/install-binaryen.sh` in the repository root installs it.

**Then:**

```sh
cd examples/mqtt-test-client
npm install
npm run dev
```

`npm run dev` builds the WebAssembly packages from the Rust crates, then serves the page at
<http://127.0.0.1:5173>. Re-run it after changing any Rust code.

The server listens on this computer only. The page handles AWS credentials, so keep it that
way; to use it from another machine, forward the port over SSH.

## Connect

1. Paste **temporary** AWS credentials (for example from `aws sts get-session-token` or your
   SSO portal). They stay in the page's memory and are never stored.
2. Pick the region and click **Find endpoint**, or type the endpoint from the AWS IoT console's
   Settings page.
3. Click **Connect**, then subscribe and publish.

A WebSocket connection with AWS credentials is authorized by the credentials' IAM policy, not a
certificate's IoT policy. The credentials need `iot:Connect`, plus `iot:Subscribe`,
`iot:Receive`, and `iot:Publish` on the topics you use. **Find endpoint** calls
`iot:DescribeEndpoint` and `iot:ListDomainConfigurations` from the browser; if the browser
blocks the request, type the endpoint instead.

## Build a static site

```sh
npm run build      # builds the WebAssembly, type-checks, and writes dist/
npm run preview    # serves dist/ on http://127.0.0.1:4173
```

`dist/` is plain static files: serve it from any web server over HTTPS. Release builds attach
it as `mqtt-test-client-web-<version>.zip`. From the repository root,
`python3 scripts/package.py --web` makes the same zip.

## Test it

```sh
npm run test:browser
```

This builds the packages and runs them in headless Chrome. It opens an `AwsSession` (with a
fake `fetch`, so no AWS calls), presigns a URL, then connects, subscribes, publishes, receives,
and disconnects over the browser's WebSocket against a local fake broker. Set `CHROME` if
Chrome isn't in the usual place. CI runs this too.

## Using the packages in your own page

The WebAssembly packages are also attached to each release as `<crate>-<version>.tgz` files:

```sh
npm install ./iot-mqtt-js-<version>.tgz ./iot-aws-js-<version>.tgz
```

See [docs/architecture.md](../../docs/architecture.md) for what each package offers, and
`src/wasm.ts` here for how this page loads them.

The npm dependencies in this folder (React, Cloudscape, Vite, TypeScript) are only for this
example; the desktop app and the Rust crates don't use them.
