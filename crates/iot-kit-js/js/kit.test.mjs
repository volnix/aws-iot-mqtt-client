// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The packed iot-kit-js module, used the way a JavaScript caller uses it.
// Run with scripts/wasm.sh test, which packs the module and sets JS_PACKAGE.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { test } from "node:test";

const dir = process.env.JS_PACKAGE;
assert.ok(dir, "set JS_PACKAGE to the packed nodejs module (scripts/wasm.sh test does)");
const kit = createRequire(import.meta.url)(join(dir, "iot_kit_js.js"));

// Placeholder PEM blocks: kits only decode the base64.
const certificate_pem = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQ==\n-----END CERTIFICATE-----\n";
const private_key_pem = "-----BEGIN PRIVATE KEY-----\nCgsMDQ4PEBESEw==\n-----END PRIVATE KEY-----\n";
const input = {
  endpoint: "abc-ats.iot.us-east-1.amazonaws.com",
  client_id: "sensor-1",
  certificate_pem,
  private_key_pem,
  last_will: { topic: "status/sensor-1", payload: new TextEncoder().encode("offline"), qos: 1 },
};

test("builds a Python kit with the session's settings", () => {
  const built = kit.buildKit(input, "Python");
  assert.match(built.folder, /sensor-1/);
  const script = built.files.find((f) => f.name === "connect.py");
  assert.ok(script.contents instanceof Uint8Array);
  assert.match(script.text, /sensor-1/);
  assert.match(script.text, /status\/sensor-1/);
  const key = built.files.find((f) => f.name === "private.pem.key");
  assert.equal(key.secret, true);
  assert.equal(key.text, private_key_pem);
});

test("every language builds", () => {
  for (const language of ["C", "Python", "MicroPython"]) {
    assert.ok(kit.buildKit(input, language).files.length >= 3, language);
    assert.ok(kit.languageLabel(language).length > 0);
  }
});

test("bad input throws an Error", () => {
  assert.throws(() => kit.buildKit(input, "Rust"), Error);
  assert.throws(() => kit.buildKit({ ...input, certificate_pem: "nope" }, "MicroPython"), Error);
});

test("mosquitto commands", () => {
  const connection = { endpoint: input.endpoint, client_id: "sensor-1", cert_path: "c.pem", key_path: "k.pem" };
  const pub = kit.mosquittoPub(connection, { topic: "a/b", payload: "{}", qos: 1 });
  assert.match(pub, /mosquitto_pub/);
  assert.match(pub, /-t a\/b/);
  const sub = kit.mosquittoSub(connection, { filter: "a/#", shell: "PowerShell" });
  assert.match(sub, /mosquitto_sub/);
});

test("the TypeScript declarations describe the inputs and results", () => {
  const dts = readFileSync(join(dir, "iot_kit_js.d.ts"), "utf8");
  for (const declaration of [
    "export interface KitInput",
    "export interface Kit ",
    "contents: Uint8Array",
    'export type Language = "C" | "Python" | "MicroPython"',
    "export function buildKit(input: KitInput, language: Language): Kit",
  ]) {
    assert.ok(dts.includes(declaration), `missing: ${declaration}`);
  }
});
