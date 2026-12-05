# MQTT test client (WebAssembly example)

A trimmed-down MQTT test client in React with [Cloudscape](https://cloudscape.design/),
showing how a web page uses this repository's Rust components compiled to WebAssembly. The page
has no AWS SDK and no MQTT library:

- `iot-aws-js` (`AwsSession`) checks the credentials, finds the account's endpoint, and
  presigns the `wss://<endpoint>/mqtt` URL with SigV4, all in WebAssembly.
- `iot-mqtt-js` (`connectWebSocket`) is the MQTT 3.1.1/5 client, over the browser's WebSocket.

It connects, subscribes and unsubscribes, publishes (QoS 0 or 1, retained or not), shows the
messages that arrive, and logs every packet and AWS call.

## Run it

You need Rust with the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` at the version in
`Cargo.lock` (see [DEVELOPMENT.md](../../DEVELOPMENT.md)), and Node 22 or later.

```sh
cd examples/mqtt-test-client
npm install
npm run dev        # builds the WebAssembly packages, then serves http://127.0.0.1:5173
```

The dev server listens on this computer only. The page handles AWS credentials, so keep it
that way; to use it from another machine, forward the port over SSH.

To connect:

1. Paste **temporary** AWS credentials (for example from `aws sts get-session-token` or your
   SSO portal). They stay in the page's memory and are never stored.
2. Pick the region, then **Find endpoint**, or type the endpoint from the AWS IoT console's
   Settings page.
3. **Connect**, then subscribe and publish.

A WebSocket connection with AWS credentials is authorized by the credentials' IAM policy (not
a certificate's IoT policy). It needs `iot:Connect`, and `iot:Subscribe`, `iot:Receive`, and
`iot:Publish` on the topics you use. **Find endpoint** calls `iot:DescribeEndpoint` and
`iot:ListDomainConfigurations` from the browser; if the browser blocks the request, type the
endpoint instead.

## Test it in a browser

```sh
npm run test:browser
```

This builds the packages and runs them in headless Chrome: it opens an `AwsSession` (with a
fake `fetch`, so no AWS calls), presigns a URL, and connects, subscribes, publishes, receives,
and disconnects over the browser's WebSocket against a local fake broker. Set `CHROME` if Chrome
isn't in the usual place. CI runs this too.

## Build

```sh
npm run build      # type-checks and writes dist/
npm run preview    # serves dist/ on http://127.0.0.1:4173
```

The npm dependencies (React, Cloudscape, Vite, TypeScript) are only for this example; the app
and the Rust crates don't use them.
