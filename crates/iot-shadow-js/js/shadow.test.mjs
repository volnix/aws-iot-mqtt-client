// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The packed iot-shadow-js module, used the way a JavaScript MQTT client would use it.
// Run with scripts/wasm.sh test, which packs the module and sets JS_PACKAGE.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { test } from "node:test";

const dir = process.env.JS_PACKAGE;
assert.ok(dir, "set JS_PACKAGE to the packed nodejs module (scripts/wasm.sh test does)");
const shadow = createRequire(import.meta.url)(join(dir, "iot_shadow_js.js"));
const encode = (value) => new TextEncoder().encode(JSON.stringify(value));

test("a get, then an update, as an MQTT client would drive it", () => {
  const thing = "sensor-1";
  const tracker = new shadow.ShadowTracker(thing);
  assert.equal(shadow.subscriptionFilter(thing), "$aws/things/sensor-1/shadow/#");

  tracker.requested();
  assert.equal(tracker.snapshot()[0].status, "loading");
  const got = tracker.apply(`$aws/things/${thing}/shadow/get/accepted`, encode({
    // AWS includes the delta whenever desired and reported differ.
    state: { desired: { led: "on" }, reported: { led: "off" }, delta: { led: "on" } },
    version: 3,
    timestamp: 1700000000,
  }));
  assert.deepEqual(got, { handled: true, refresh: undefined });
  const [classic] = tracker.snapshot();
  assert.equal(classic.status, "loaded");
  assert.equal(classic.name, undefined);
  assert.equal(classic.error, undefined);
  assert.deepEqual(classic.desired, { led: "on" });
  assert.deepEqual(classic.delta, { led: "on" });

  const payload = shadow.updatePayload("reported", JSON.stringify({ led: "on" }));
  assert.deepEqual(JSON.parse(new TextDecoder().decode(payload)), { state: { reported: { led: "on" } } });
  tracker.updateSent();
  assert.equal(tracker.snapshot()[0].updating, true);
  const updated = tracker.apply(`$aws/things/${thing}/shadow/update/accepted`, encode({ version: 4 }));
  assert.equal(updated.refresh, "");
  assert.equal(shadow.requestTopic(thing, updated.refresh || undefined, "get"), "$aws/things/sensor-1/shadow/get");
});

test("delta and form fields", () => {
  assert.deepEqual(shadow.delta({ a: 1, b: 2 }, { a: 1, b: 3 }), { b: 2 });
  assert.equal(shadow.delta({ a: 1 }, { a: 1 }), undefined);
  const form = shadow.formFields({ led: "on", level: 3 }, { led: "off" });
  assert.equal(form.length, 2);
  assert.equal(form.find((f) => f.key === "led").existing, true);
  assert.deepEqual(shadow.formValue(form), { led: "on", level: 3 });
  const broken = form.map((f) => (f.key === "level" ? { ...f, value: { Number: "x" } } : f));
  assert.throws(() => shadow.formValue(broken), /level/);
});

test("the TypeScript declarations describe the API", () => {
  const dts = readFileSync(join(dir, "iot_shadow_js.d.ts"), "utf8");
  for (const declaration of [
    "export class ShadowTracker",
    "export interface ShadowState",
    "export interface ApplyResult",
    "export interface Field",
    "export function parseTopic(thing: string, topic: string): ShadowTopic | undefined",
  ]) {
    assert.ok(dts.includes(declaration), `missing: ${declaration}`);
  }
});
