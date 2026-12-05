// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! AWS IoT Core policies for MQTT: an offline simulator ([`sim`]) that decides whether a policy
//! accepts an operation and explains why, and best-practice policy templates ([`templates`]).
//! No I/O, so it builds for native targets and for `wasm32-unknown-unknown`.

pub mod inputs;
pub mod sim;
pub mod templates;
