// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The packed iot-policy-js module, used the way a JavaScript caller uses it.
// Run with scripts/wasm.sh test, which packs the module and sets JS_PACKAGE.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { test } from "node:test";

const dir = process.env.JS_PACKAGE;
assert.ok(dir, "set JS_PACKAGE to the packed nodejs module (scripts/wasm.sh test does)");
const policy = createRequire(import.meta.url)(join(dir, "iot_policy_js.js"));

const env = { partition: "aws", region: "us-east-1", account: "123456789012" };

test("simulates the default inputs", () => {
  const result = policy.simulate(policy.defaultInputs(), env);
  assert.equal(result.decision, "Accept");
  assert.equal(result.checks[0].check.action, "iot:Connect");
  assert.equal(result.checks[0].trace[0].outcome, "Applies");
});

test("a caller can change one input at a time", () => {
  const inputs = { ...policy.defaultInputs(), client_id: "intruder" };
  const result = policy.simulate(inputs, env);
  assert.equal(result.decision, "Reject");
  assert.match(result.summary, /reject/);
});

test("bad input throws an Error and the module keeps working", () => {
  assert.throws(() => policy.simulate({ policy: "not json" }, env), Error);
  assert.throws(() => policy.simulate({ retain: "yes" }, env), Error);
  assert.throws(() => policy.parsePolicy("{}"), Error);
  for (let i = 0; i < 1000; i++) {
    assert.throws(() => policy.simulate({ source_ip: "nope" }, env));
  }
  assert.equal(policy.simulate(policy.defaultInputs(), env).decision, "Accept");
});

test("templates", () => {
  const doc = policy.defaultPolicyDocument({ ClientId: "app-1" }, env);
  assert.match(doc, /client\/app-1/);
  assert.equal(policy.policyDocumentProblem(doc), undefined);
  assert.equal(policy.parsePolicy(doc).statements, 3);
  assert.equal(policy.defaultPolicyName("my thing"), "my-thing-policy");
  assert.ok(policy.policyNameProblem("has space"));
});

test("the TypeScript declarations describe the inputs and results", () => {
  const dts = readFileSync(join(dir, "iot_policy_js.d.ts"), "utf8");
  for (const declaration of [
    "export interface SimInputs",
    "export interface SimEnv",
    "export interface Simulation",
    "export interface CheckResult",
    'export type Decision = "Accept" | "Reject"',
    "export function simulate(inputs: SimInputs, env: SimEnv): Simulation",
  ]) {
    assert.ok(dts.includes(declaration), `missing: ${declaration}`);
  }
});
