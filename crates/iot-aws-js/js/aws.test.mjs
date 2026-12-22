// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The packed iot-aws-js module against a fake AWS (a fake global fetch).
// Run with scripts/wasm.sh test, which packs the module and sets JS_PACKAGE.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { test } from "node:test";

import { installFakeAws } from "./fake-aws.mjs";

const dir = process.env.JS_PACKAGE;
assert.ok(dir, "set JS_PACKAGE to the packed nodejs module (scripts/wasm.sh test does)");
const { AwsSession } = createRequire(import.meta.url)(join(dir, "iot_aws_js.js"));

const credentials = {
  access_key_id: "AKIDEXAMPLE",
  secret_access_key: "not-a-real-secret",
  session_token: "token-from-the-host",
};

test("opens a session with the host's credentials and logs without secrets", async () => {
  const requests = installFakeAws();
  const log = [];
  const session = await AwsSession.open(credentials, "us-east-1", (entry) => log.push(entry));
  assert.equal(session.account, "123456789012");
  assert.equal(session.region, "us-east-1");
  assert.equal(session.partition, "aws");

  const sts = requests.find((r) => r.url.includes("sts."));
  assert.match(sts.authorization, /^AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE\/\d{8}\/us-east-1\/sts\/aws4_request/);
  assert.equal(sts.token, "token-from-the-host");

  const kinds = log.map((e) => `${e.direction} ${e.kind}`);
  assert.ok(kinds.includes("Sent GetCallerIdentity"), kinds.join(", "));
  assert.ok(log.every((e) => !e.details.includes("not-a-real-secret")));
  assert.ok(!Number.isNaN(Date.parse(log[0].time)));
});

test("reads Things, endpoints, and policies", async () => {
  installFakeAws();
  const session = await AwsSession.open(credentials, "us-east-1");
  const { things, has_more } = await session.listThings();
  assert.deepEqual(things.map((t) => t.name), ["sensor-1", "sensor-2"]);
  assert.deepEqual(things[0].attributes, { location: "Seattle" });
  assert.equal(has_more, true);

  const { endpoints } = await session.listDataEndpoints();
  assert.equal(endpoints[0].domain_name, "abc-ats.iot.us-east-1.amazonaws.com");
  assert.equal(endpoints[0].is_default, true);

  assert.deepEqual(await session.listPolicies(), ["a", "b"]);
  assert.match(await session.getPolicyDocument("a"), /"Version": "2012-10-17"/);
});

test("reads the broker's view of a connection and its subscriptions", async () => {
  const requests = installFakeAws();
  const session = await AwsSession.open(credentials, "us-east-1");
  const endpoint = "abc-ats.iot.us-east-1.amazonaws.com";

  const info = await session.getConnection(endpoint, "sensor-1", true);
  assert.equal(info.connected, true);
  assert.equal(info.clean_session, false);
  assert.equal(info.keep_alive_secs, 30);
  assert.equal(info.session_expiry_secs, 3600);
  assert.equal(info.connected_since, "2023-11-14T22:13:20Z");
  assert.equal(info.disconnected_since, undefined); // absent fields are undefined
  assert.equal(info.source, "203.0.113.5:51234");
  assert.ok(requests.some((r) => r.url.includes("includeSocketInformation=true")));

  assert.deepEqual(await session.listSubscriptions(endpoint, "sensor-1"), [
    { topic_filter: "a/+", qos: 0 },
    { topic_filter: "z/#", qos: 1 },
  ]);
});

test("failed calls reject with a categorized Error", async () => {
  installFakeAws();
  const session = await AwsSession.open(credentials, "us-east-1");
  await assert.rejects(session.describeThing("missing"), (error) => {
    assert.ok(error instanceof Error);
    assert.match(error.message, /doesn't exist/);
    assert.equal(error.category, "Configuration");
    assert.ok(error.action);
    return true;
  });
  assert.equal((await session.describeThing("sensor-1")).name, "sensor-1");
});

test("provisioning returns the new keys and lists what it did", async () => {
  const requests = installFakeAws();
  const session = await AwsSession.open(credentials, "us-east-1");
  const result = await session.provisionCertificate(
    { Thing: "sensor-1" },
    { New: { name: "new-policy", document: '{"Version":"2012-10-17","Statement":{"Effect":"Allow","Action":"iot:Connect","Resource":"*"}}' } },
  );
  assert.equal(result.certificate.certificate_id, "abc123");
  assert.match(result.certificate.private_key_pem, /BEGIN RSA PRIVATE KEY/);
  assert.equal(result.completed.length, 5, result.completed.join("; "));
  assert.match(result.completed[2], /in memory/);
  const writes = requests.filter((r) => r.method !== "GET" && !r.url.includes("sts."));
  assert.deepEqual(writes.map((r) => r.method), ["POST", "POST", "PUT", "PUT"]);
});

test("presigns an MQTT over WebSocket URL with the host's credentials", async () => {
  installFakeAws();
  const session = await AwsSession.open(credentials, "us-east-1");
  const url = await session.mqttWebSocketUrl("abc-ats.iot.us-east-1.amazonaws.com");
  assert.match(url, /^wss:\/\/abc-ats\.iot\.us-east-1\.amazonaws\.com\/mqtt\?X-Amz-Algorithm=AWS4-HMAC-SHA256&/);
  assert.match(url, /X-Amz-Credential=AKIDEXAMPLE%2F\d{8}%2Fus-east-1%2Fiotdevicegateway%2Faws4_request/);
  assert.match(url, /X-Amz-Signature=[0-9a-f]{64}/);
  assert.match(url, /X-Amz-Security-Token=token-from-the-host/);
  await assert.rejects(session.mqttWebSocketUrl(""), (e) => e.category === "Configuration");
});

test("the TypeScript declarations describe the API", () => {
  const dts = readFileSync(join(dir, "iot_aws_js.d.ts"), "utf8");
  for (const declaration of [
    "export class AwsSession",
    "static open(credentials: HostCredentials, region: string, on_log?: (entry: ApiLogEntry) => void): Promise<AwsSession>",
    "export interface ApiLogEntry",
    "listThings(): Promise<ThingList>",
    "provisionCertificate(identity: Identity, policy: PolicyToAttach): Promise<Provisioned>",
    "export interface HostCredentials",
    "mqttWebSocketUrl(endpoint: string): Promise<string>",
    "getConnection(data_endpoint: string, client_id: string, include_socket_information?: boolean): Promise<ConnectionInfo>",
    "listSubscriptions(data_endpoint: string, client_id: string): Promise<SubscriptionInfo[]>",
    "export interface ConnectionInfo",
    "export interface SubscriptionInfo",
  ]) {
    assert.ok(dts.includes(declaration), `missing: ${declaration}`);
  }
});
