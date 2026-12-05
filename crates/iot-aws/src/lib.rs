// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! AWS IoT control-plane access: credential resolution, endpoint and Thing discovery, policies,
//! connection details, and certificate provisioning. Every call goes through
//! [`Session::call`], which applies the timeout and logs the request and response.
//!
//! Natively, [`open_session`] resolves credentials from AWS profiles and the default chain.
//! Anywhere else, build an [`aws_types::SdkConfig`] and pass it to [`session_from_config`]: on
//! `wasm32-unknown-unknown`, [`browser::sdk_config`] makes one from credentials the host
//! supplies.

mod session;
pub use session::*;

pub mod provision;

mod websocket;
pub use websocket::*;

#[cfg(target_family = "wasm")]
pub mod browser;

/// Fake AWS endpoints for tests (native targets).
#[cfg(all(any(test, feature = "test-support"), not(target_family = "wasm")))]
pub mod test_support;
