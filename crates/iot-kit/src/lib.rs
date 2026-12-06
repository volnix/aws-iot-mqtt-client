// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Code and commands that reproduce an MQTT session elsewhere: device connection kits for C
//! (FreeRTOS coreMQTT), Python, and MicroPython ([`kit`], re-exported at the root), and AWS CLI
//! commands ([`cli_export`]). Kits are built in memory ([`build`]); [`write`] saves one to a
//! folder on platforms with a file system.

mod kit;
pub use kit::*;

pub mod cli_export;
