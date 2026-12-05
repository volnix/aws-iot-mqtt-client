// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The packed iot-mqtt-js module against a fake broker: over a caller-provided transport, and
// over Node's WebSocket to a local WebSocket server. Run with scripts/wasm.sh test.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { test } from "node:test";

import { fakeBroker, webSocketBroker } from "./fake-broker.mjs";

const dir = process.env.JS_PACKAGE;
assert.ok(dir, "set JS_PACKAGE to the packed nodejs module (scripts/wasm.sh test does)");
const mqtt = createRequire(import.meta.url)(join(dir, "iot_mqtt_js.js"));

const until = async (check, what) => {
  const deadline = Date.now() + 5000;
  while (!check()) {
    assert.ok(Date.now() < deadline, `timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
};

/** A session whose transport delivers to `broker` and back asynchronously, like a socket. */
function overMemory(options, broker = fakeBroker()) {
  const events = [];
  let session;
  const transport = {
    sent: [],
    closed: false,
    send(bytes) {
      this.sent.push(bytes);
      const replies = broker.handle(bytes);
      setTimeout(() => replies.forEach((r) => session.received(r)), 0);
    },
    close() { this.closed = true; setTimeout(() => session.closed(), 0); },
  };
  session = new mqtt.MqttSession(options, (e) => events.push(e), transport);
  return { session, events, transport, broker };
}

const states = (events) => events.filter((e) => e.type === "state").map((e) => e.state);

for (const version of ["V5", "V311"]) {
  test(`connects, subscribes, publishes, and receives (${version})`, async () => {
    const { session, events, transport } = overMemory({ client_id: "console-1", version });
    session.opened();
    await until(() => session.state === "connected", "CONNACK");
    session.subscribe("sensors/#", 1);
    session.publish("sensors/1", "hello", 1, false);
    session.publish("sensors/2", new Uint8Array([1, 2, 3]), 0);
    await until(() => events.filter((e) => e.type === "message").length === 2, "the echoes");
    const [text, binary] = events.filter((e) => e.type === "message");
    assert.equal(text.topic, "sensors/1");
    assert.equal(text.text, "hello");
    assert.ok(binary.payload instanceof Uint8Array);
    assert.deepEqual([...binary.payload], [1, 2, 3]);
    const kinds = events.filter((e) => e.type === "packet").map((e) => `${e.direction} ${e.kind}`);
    for (const k of ["Sent CONNECT", "Received CONNACK", "Received SUBACK", "Received PUBACK", "Received RECEIVE"]) {
      assert.ok(kinds.includes(k), `${k} in ${kinds}`);
    }
    session.unsubscribe("sensors/#");
    session.disconnect();
    await until(() => transport.closed, "the transport to close");
    await until(() => session.state === "disconnected", "the close");
    assert.deepEqual(states(events), ["connecting", "connected", "disconnecting", "disconnected"]);
  });
}

test("a refused connection reports an authentication error and closes", async () => {
  const { session, events, transport } = overMemory({ client_id: "c" }, fakeBroker({ refuse: true }));
  session.opened();
  await until(() => session.state === "error", "the refusal");
  const failure = events.find((e) => e.type === "state" && e.error).error;
  assert.equal(failure.category, "Authentication");
  assert.match(failure.action, /IAM policy/);
  await until(() => transport.closed, "the transport to close");
});

test("bad calls throw an Error with a category", () => {
  const { session } = overMemory({ client_id: "c" });
  assert.throws(() => session.publish("a", "x", 0), (e) => e.category === "Configuration"); // not connected
  assert.throws(() => new mqtt.MqttSession({ client_id: "" }, () => {}, { send() {}, close() {} }), Error);
  assert.throws(() => new mqtt.MqttSession({ client_id: "c" }, () => {}, {}), /send/);
});

test("keep-alive pings run on the host's timers", async () => {
  const { session, broker } = overMemory({ client_id: "c", keep_alive_secs: 1 });
  session.opened();
  await until(() => session.state === "connected", "CONNACK");
  await until(() => broker.received.includes(12), "a PINGREQ"); // after about a second
  assert.equal(session.state, "connected");
  session.disconnect();
});

test("connects over a WebSocket with the mqtt subprotocol", async () => {
  assert.ok(globalThis.WebSocket, "needs Node 22 or later (global WebSocket)");
  const server = await webSocketBroker();
  try {
    const events = [];
    const session = mqtt.connectWebSocket(server.url, { client_id: "ws-1" }, (e) => events.push(e));
    await until(() => session.state === "connected", "CONNACK over the WebSocket");
    assert.deepEqual(server.protocols, ["mqtt"]);
    session.subscribe("a/#", 0);
    session.publish("a/b", "over ws", 0);
    await until(() => events.some((e) => e.type === "message" && e.text === "over ws"), "the echo");
    session.disconnect();
    await until(() => session.state === "disconnected", "the close");
  } finally {
    server.close();
  }
});

test("a WebSocket that can't connect reports a network error", async () => {
  const events = [];
  const session = mqtt.connectWebSocket("ws://127.0.0.1:1/mqtt", { client_id: "c" }, (e) => events.push(e));
  await until(() => session.state === "error", "the failure");
  const failure = events.find((e) => e.type === "state" && e.error).error;
  assert.equal(failure.category, "Network");
  // The socket's later events (error, then close) arrive after the handlers detach.
  await new Promise((r) => setTimeout(r, 100));
  session.free();
  await new Promise((r) => setTimeout(r, 50));
  assert.throws(() => mqtt.connectWebSocket("not a url", { client_id: "c" }, () => {}), (e) => e.category === "Configuration");
});

test("the TypeScript declarations describe the API", () => {
  const dts = readFileSync(join(dir, "iot_mqtt_js.d.ts"), "utf8");
  for (const declaration of [
    "export class MqttSession",
    "export function connectWebSocket(url: string, options: MqttOptions, on_event: (event: MqttSessionEvent) => void): MqttSession",
    "export type MqttSessionEvent",
    "export interface MqttOptions",
    // Optional trailing arguments, so TypeScript callers can leave them out.
    "publish(topic: string, payload: string | Uint8Array, qos: number, retain?: boolean, user_properties?: [string, string][]): void",
    "subscribe(filter: string, qos: number, user_properties?: [string, string][]): void",
  ]) {
    assert.ok(dts.includes(declaration), `missing: ${declaration}`);
  }
});
