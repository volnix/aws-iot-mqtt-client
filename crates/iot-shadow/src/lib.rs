// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! AWS IoT Device Shadows over MQTT: topics, request and response handling, the delta between
//! desired and reported state ([`shadow`], re-exported at the root), and the typed fields of the
//! shadow form editor ([`fields`]). No I/O: callers pass in the current time.

mod shadow;
pub use shadow::*;

pub mod fields;
