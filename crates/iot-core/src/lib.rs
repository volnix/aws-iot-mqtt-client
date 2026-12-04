// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Shared model for the AWS IoT components: errors, input validation, the MQTT model, packet
//! logs, and traces. It does no I/O, so it builds for native targets and for
//! `wasm32-unknown-unknown`.
//!
//! On `wasm32-unknown-unknown`, the binary that uses this crate must enable `jiff`'s `js`
//! feature: log entries are timestamped with the current time.

pub mod error;
pub mod mqtt;
pub mod packet_log;
pub mod paths;
pub mod root_ca;
pub mod trace_export;
pub mod validators;
