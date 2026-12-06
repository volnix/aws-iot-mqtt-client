// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// The WebAssembly packages, built from the repository's Rust crates by `npm run wasm`:
// iot-aws-js (AWS IoT calls signed in WebAssembly) and iot-mqtt-js (the MQTT client).

import initAws from "./wasm/iot-aws-js/iot_aws_js.js";
import initMqtt from "./wasm/iot-mqtt-js/iot_mqtt_js.js";

export { AwsSession } from "./wasm/iot-aws-js/iot_aws_js.js";
export type { ApiLogEntry, EndpointList, HostCredentials } from "./wasm/iot-aws-js/iot_aws_js.js";
export { connectWebSocket, MqttSession } from "./wasm/iot-mqtt-js/iot_mqtt_js.js";
export type { MqttError, MqttOptions, MqttSessionEvent } from "./wasm/iot-mqtt-js/iot_mqtt_js.js";

let loading: Promise<unknown> | undefined;

/** Loads both modules once. */
export function loadWasm(): Promise<unknown> {
  loading ??= Promise.all([initAws(), initMqtt()]);
  return loading;
}
