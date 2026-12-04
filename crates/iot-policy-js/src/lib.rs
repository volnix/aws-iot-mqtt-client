// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! JavaScript bindings for [`iot_policy`]: simulate whether an AWS IoT policy accepts an MQTT
//! operation, and author policies from best-practice templates. Built with `wasm-bindgen`; the
//! generated `.d.ts` declares every input and result type (from `tsify`).
//!
//! ```js
//! import init, { defaultInputs, exampleEnv, simulate } from "./iot_policy_js.js";
//! await init();
//! const inputs = { ...defaultInputs(), operation: "Publish", topic: "my-thing/telemetry" };
//! const env = { partition: "aws", region: "us-east-1", account: "123456789012" };
//! const result = simulate(inputs, env); // result.decision is "Accept" or "Reject"
//! ```
//!
//! Every value crosses the boundary as a plain object (`Ts<T>`), and conversion happens inside
//! each function, so bad input is an ordinary thrown `Error` and leaks nothing. Objects use the
//! same snake_case field names as the Rust types; any field may be left out of an input and
//! takes its default.

use iot_policy::inputs::{self, SimEnv, SimInputs};
use iot_policy::sim::{self, Simulation};
use iot_policy::templates::{self, ArnScope, Identity};
use serde::Serialize;
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

fn js_error(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

/// The inputs a new simulator starts with: the example Thing policy and a CONNECT as that Thing.
#[wasm_bindgen(js_name = defaultInputs)]
pub fn default_inputs() -> Result<Ts<SimInputs>, JsError> {
    Ts::from_rust(&SimInputs::default()).map_err(js_error)
}

/// Example values for the environment (us-east-1, account 123456789012), for use before the
/// host knows the real region and account.
#[wasm_bindgen(js_name = exampleEnv)]
pub fn example_env() -> Result<Ts<SimEnv>, JsError> {
    Ts::from_rust(&SimEnv::example()).map_err(js_error)
}

/// Decides whether the policy in `inputs` accepts the operation, with a statement-by-statement
/// trace. Throws if the policy or an input isn't valid.
#[wasm_bindgen]
pub fn simulate(inputs: Ts<SimInputs>, env: Ts<SimEnv>) -> Result<Ts<Simulation>, JsError> {
    let inputs = inputs.to_rust().map_err(js_error)?;
    let env = env.to_rust().map_err(js_error)?;
    let result = inputs::evaluate(&inputs, &env).map_err(js_error)?;
    Ts::from_rust(&result).map_err(js_error)
}

/// A one-line description of the connection context, such as
/// "client my-thing · Thing my-thing (attached) · us-east-1 · 123456789012".
#[wasm_bindgen(js_name = contextSummary)]
pub fn context_summary(inputs: Ts<SimInputs>, env: Ts<SimEnv>) -> Result<String, JsError> {
    let inputs = inputs.to_rust().map_err(js_error)?;
    let env = env.to_rust().map_err(js_error)?;
    Ok(inputs.context_summary(&env))
}

/// What the simulator understood of a policy document.
#[derive(Debug, Serialize, Tsify)]
pub struct PolicySummary {
    /// Number of statements.
    pub statements: usize,
    /// Problems that don't stop evaluation but are worth fixing.
    pub warnings: Vec<String>,
}

/// Parses a policy document. Throws with a message if it isn't a valid IoT policy.
#[wasm_bindgen(js_name = parsePolicy)]
pub fn parse_policy(document: &str) -> Result<Ts<PolicySummary>, JsError> {
    let policy = sim::parse_policy(document).map_err(js_error)?;
    Ts::from_rust(&PolicySummary {
        statements: policy.statements.len(),
        warnings: policy.warnings,
    })
    .map_err(js_error)
}

/// The example Thing policy for the environment's partition, region, and account.
#[wasm_bindgen(js_name = examplePolicy)]
pub fn example_policy(env: Ts<SimEnv>) -> Result<String, JsError> {
    Ok(inputs::example_policy(&env.to_rust().map_err(js_error)?))
}

/// The best-practice policy for a Thing (`{ Thing: "name" }`) or a bare client ID
/// (`{ ClientId: "id" }`).
#[wasm_bindgen(js_name = defaultPolicyDocument)]
pub fn default_policy_document(
    identity: Ts<Identity>,
    scope: Ts<ArnScope>,
) -> Result<String, JsError> {
    let identity = identity.to_rust().map_err(js_error)?;
    let scope = scope.to_rust().map_err(js_error)?;
    Ok(templates::default_policy_document(&identity, &scope))
}

/// A valid policy name based on `name`, such as "my-thing-policy".
#[wasm_bindgen(js_name = defaultPolicyName)]
pub fn default_policy_name(name: &str) -> String {
    templates::default_policy_name(name)
}

/// Why AWS would reject this policy name, or `undefined` if it's valid.
#[wasm_bindgen(js_name = policyNameProblem)]
pub fn policy_name_problem(name: &str) -> Option<String> {
    templates::validate_policy_name(name).err()
}

/// Why AWS would reject this policy document, or `undefined` if it passes the basic checks.
/// `simulate` and `parsePolicy` check the full grammar the simulator supports.
#[wasm_bindgen(js_name = policyDocumentProblem)]
pub fn policy_document_problem(document: &str) -> Option<String> {
    templates::validate_policy_document(document).err()
}

/// Re-indents JSON; returns the text unchanged if it isn't valid JSON.
#[wasm_bindgen(js_name = prettyJson)]
pub fn pretty_json(text: &str) -> String {
    templates::pretty_json(text)
}
