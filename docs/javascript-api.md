# JavaScript API

The WebAssembly packages are functionality only: no UI, windowing, or drawing code is compiled
into them (`scripts/wasm.sh build` fails if such a crate appears). Build any front end on top.
Each package ships TypeScript types.

Install them from the `<crate>-<version>.tgz` files attached to each
[release](https://github.com/volnix/aws-iot-mqtt-client/releases), or build them with
`python3 scripts/package.py --js`. See [architecture.md](architecture.md) for the design.

## What you can do

| Capability | Package | API |
| --- | --- | --- |
| Connect to AWS IoT Core over MQTT 3.1.1 or 5 | `iot-mqtt-js` | `connectWebSocket(url, options, onEvent)`, or `new MqttSession(options, onEvent, transport)` for any transport |
| Publish, subscribe, unsubscribe, disconnect | `iot-mqtt-js` | `session.publish(topic, payload, qos, retain, userProperties)`, `subscribe`, `unsubscribe`, `disconnect` |
| Receive messages | `iot-mqtt-js` | `onEvent` with `{ type: "message", topic, payload, text, qos, retain, user_properties }` |
| Log every MQTT packet | `iot-mqtt-js` | `onEvent` with `{ type: "packet", direction, kind, details }` |
| Follow connection state and errors | `iot-mqtt-js` | `onEvent` with `{ type: "state", state, error }`; `session.state` |
| Presign the WebSocket URL | `iot-aws-js` | `session.mqttWebSocketUrl(endpoint)` (SigV4, credentials from your page) |
| Get the broker's view of a connection | `iot-aws-js` | `session.getConnection(dataEndpoint, clientId, includeSocketInformation?)` |
| List the broker's subscriptions for a client | `iot-aws-js` | `session.listSubscriptions(dataEndpoint, clientId)` |
| Simulate an IoT policy | `iot-policy-js` | `simulate(inputs, env)` |
| Find endpoints, Things, policies, named shadows | `iot-aws-js` | `listDataEndpoints`, `listThings`, `describeThing`, `listPolicies`, `getPolicyDocument`, `listNamedShadows` |
| Create a policy or a certificate (changes the account; confirm with the user first) | `iot-aws-js` | `createPolicy`, `provisionCertificate` |
| Device Shadow topics, updates, and deltas | `iot-shadow-js` | see its `.d.ts` |
| Connection kits and `mosquitto` commands | `iot-kit-js` | see its `.d.ts` |

## Connect, subscribe, publish

```js
import { AwsSession } from "iot-aws-js";
import { connectWebSocket } from "iot-mqtt-js";

const aws = await AwsSession.open({ access_key_id, secret_access_key, session_token }, "us-east-1");
const { endpoints } = await aws.listDataEndpoints();
const endpoint = endpoints.find((e) => e.is_default).domain_name;

const mqtt = connectWebSocket(await aws.mqttWebSocketUrl(endpoint), { client_id: "web-1" }, (event) => {
  if (event.type === "state" && event.state === "connected") mqtt.subscribe("sensors/#", 1);
  if (event.type === "message") console.log(event.topic, event.text);
  if (event.type === "packet") console.log(event.direction, event.kind, event.details);
});
mqtt.publish("sensors/1", "hello", 1);
```

Browsers can't present X.509 client certificates, so the WebSocket connection is authorized by
the credentials' IAM policy (`iot:Connect`, `iot:Subscribe`, `iot:Receive`, `iot:Publish`).

## Connection information and subscriptions

These ask AWS IoT what the broker holds, so they work for any client ID, connected from
anywhere. They need `iot:GetConnection` and `iot:ListSubscriptions`.

```js
const info = await aws.getConnection(endpoint, "web-1", true);
// { connected, clean_session, keep_alive_secs, session_expiry_secs, connected_since,
//   disconnected_since, disconnect_reason, source, target, vpc_endpoint_id, ... }
const subscriptions = await aws.listSubscriptions(endpoint, "web-1");
// [{ topic_filter: "sensors/#", qos: 1 }]
```

## Simulate a policy

```js
import { defaultInputs, exampleEnv, simulate } from "iot-policy-js";

const inputs = {
  ...defaultInputs(),
  policy: policyJson,          // the policy document, as a string
  operation: "Publish",
  topic: "sensors/1",
  client_id: "web-1",
  thing_name: "web-1",
  source_ip: "203.0.113.5",
};
const result = simulate(inputs, { ...exampleEnv(), region: "us-east-1", account: "123456789012" });
```

`result` says Accept, Reject, or Not certain, and which statement decided it. The simulation
runs entirely in the browser. The inputs also cover the Thing's type and attributes, the domain
name, session settings, a Last Will, and other condition keys (see `SimInputs` in the `.d.ts`).
