# Architecture

The app is built from reusable components. Each component is a Rust crate that holds logic
only: no UI, and no assumptions about who is using it. The desktop app is one consumer; a web
page using the components compiled to WebAssembly is another. Each consumer builds its own UI
and supplies what the components can't know, such as credentials.

## Goals

- **Logic lives in components.** Policy evaluation, MQTT session handling, shadows, connection
  kits, and AWS calls are crates that a consumer can use without the desktop app.
- **Components run natively and in a browser.** Every component except the native MQTT
  transport builds for `wasm32-unknown-unknown`, and CI checks this (`scripts/wasm.sh`).
- **Consumers supply the environment.** Credentials, the HTTP client, the clock, file storage,
  and the MQTT transport come from the consumer. The desktop app's Settings page is one way to
  provide credentials (an AWS profile); a web page can pass in credentials it already has.
- **UI belongs to the consumer.** The desktop app's egui UI is not a component.

## Workspace

```
Cargo.toml          workspace + the desktop app package
src/                the desktop app (egui UI, settings, native integrations)
crates/
  iot-core          errors, validation, MQTT model, packet log, traces, root CAs
  iot-certs         certificate and key parsing, certificate IDs
  iot-policy        policy simulator and policy templates
  iot-shadow        Device Shadow protocol and form fields
  iot-kit           connection kits and CLI commands
  iot-aws           AWS IoT control-plane calls and certificate provisioning
  iot-mqtt          MQTT over mutual TLS (native only)
  iot-policy-js     JavaScript bindings for iot-policy
  iot-kit-js        JavaScript bindings for iot-kit
  iot-shadow-js     JavaScript bindings for iot-shadow
  iot-aws-js        JavaScript bindings for iot-aws
```

A JavaScript consumer uses a binding crate's package:

```js
import init, { defaultInputs, simulate } from "./iot_policy_js.js";
await init();
const env = { partition: "aws", region: "us-east-1", account: "123456789012" };
const result = simulate({ ...defaultInputs(), client_id: "sensor-7" }, env);
```

Dependencies point one way: `iot-core` depends on nothing of ours, the other components
depend on `iot-core` (and `iot-aws` on `iot-policy` for policy templates), and the app depends
on all of them.

## Running in a browser

What a browser can and can't do decides how each component is split.

- **No clock in `std`.** On `wasm32-unknown-unknown`, `std::time::Instant::now()` and
  `SystemTime::now()` panic. Components take the time as a parameter, or use `web-time`
  (`Instant`) and `jiff` (whose `js` feature the final binary enables).
- **No sockets.** A browser can make HTTPS requests (`fetch`) and open WebSockets, but not TCP
  connections, so `rumqttc` doesn't build there.
- **No client certificates.** Browsers don't let a page present an X.509 client certificate,
  and AWS IoT Core doesn't accept certificate authentication over WebSockets. From a browser,
  MQTT connects over WebSockets signed with SigV4 (IAM or Cognito credentials), or through a
  custom authorizer. Those connections are authorized by IAM policies rather than the IoT
  policies attached to certificates, so the policy simulator stays an offline evaluator there.
- **The AWS SDK works with consumer-supplied pieces.** `aws-sdk-iot` builds for the browser
  with its default features off. The consumer supplies an HTTP client (for example over
  `fetch`), a time source, a sleep implementation, and credentials.
  `iot_aws::browser::sdk_config` builds that config, and `iot_aws::session_from_config` opens a
  session from it. The final WebAssembly binary must enable `jiff`'s `js` feature.

## Plan

1. **Components (done).** Split the app into the crates above with no behavior change.
2. **Platform-neutral AWS access (done).** `iot-aws` builds for the browser. Timeouts use the
   SDK config's sleep implementation, credential loading from profiles is native-only, and
   `iot_aws::browser` supplies a `fetch` HTTP client, clock, and timers around credentials the
   consumer passes in. Provisioning keeps new keys in a `CredentialStore`: files natively
   (`FolderStore`) or returned to the caller (`MemoryStore`). A WebAssembly test runs the
   browser path in Node against a fake `fetch`.
3. **Simulator inputs as a component (done).** `iot_policy::inputs` holds what a user edits
   (`SimInputs`: policy, operation, Thing, domain, source IP, CONNECT session settings), turns
   it into a connection context, and evaluates it, including the exclusive-attachment rule.
   The app's simulator tab is only UI over it. Inputs and results serialize to JSON.
4. **JavaScript bindings (done for every component except MQTT).** A `wasm-bindgen` crate per component exposes it
   to JavaScript with TypeScript types generated from the Rust types (`tsify`, enabled by each
   component's `ts` feature). `iot-policy-js` covers the simulator and policy templates, and
   `iot-kit-js` connection kits and mosquitto commands, `iot-shadow-js` Device Shadows over
   the caller's own MQTT connection, and `iot-aws-js` AWS IoT calls with credentials the host
   passes to `AwsSession.open`. Account changes (`createPolicy`, `provisionCertificate`) are
   for the caller to confirm with the user first. Values
   cross as plain objects and convert inside each function (`tsify::Ts`), so bad input throws an
   ordinary `Error` and leaks nothing. Tests run in Node twice: from Rust with
   `wasm-bindgen-test`, and from JavaScript against the packed module (`scripts/wasm.sh pack`).
5. **MQTT transports.** Separate the MQTT session logic from the transport, then add a
   WebSocket + SigV4 transport alongside the native mutual-TLS one.
