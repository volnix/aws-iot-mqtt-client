// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! AWS IoT control-plane access: credential resolution, endpoint and Thing discovery, policies,
//! connection details, and certificate provisioning. Every call goes through
//! [`Session::call`], which applies the timeout and logs the request and response.

mod session;
pub use session::*;

pub mod provision;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
