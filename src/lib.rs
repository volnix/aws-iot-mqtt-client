// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! AWS IoT MQTT Client: a cross-platform desktop MQTT 3.1.1/5 client for AWS IoT Core.
//!
//! This crate is the desktop app: the egui UI, settings, and native integrations. The logic
//! lives in the component crates under `crates/`, re-exported here under the module names the
//! app uses.

pub mod app;
pub mod fonts;
pub mod icons;
pub mod public_ip;
pub mod theme;

pub use iot_aws as aws;
pub use iot_aws::provision;
pub use iot_certs as certs;
pub use iot_core::{error, packet_log, paths, trace_export, validators};
pub use iot_kit as kit;
pub use iot_kit::cli_export;
pub use iot_mqtt as mqtt;
pub use iot_policy::sim as policy_sim;
pub use iot_shadow as shadow;
pub use iot_shadow::fields as shadow_fields;

/// Fake AWS endpoints and a local MQTT broker, for the app's tests.
#[cfg(test)]
pub(crate) mod test_support {
    pub use iot_aws::test_support::*;
    pub use iot_mqtt::broker;
}
