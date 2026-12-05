// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! JavaScript bindings for [`iot_shadow`]: AWS IoT Device Shadows over MQTT. The caller owns
//! the MQTT connection; these functions say which topics to use, what to publish, and what a
//! received message means.
//!
//! ```js
//! const shadows = new ShadowTracker("sensor-1");
//! client.subscribe(subscriptionFilter("sensor-1"));
//! shadows.requested();                                  // the classic shadow
//! client.publish(requestTopic("sensor-1", undefined, "get"), "");
//! client.on("message", (topic, payload) => {
//!   const result = shadows.apply(topic, payload);       // { handled, refresh }
//!   if (result.refresh !== undefined) client.publish(requestTopic("sensor-1", result.refresh || undefined, "get"), "");
//!   render(shadows.snapshot());
//! });
//! ```
//!
//! A shadow name of `undefined` (or `""`) means the classic, unnamed shadow. Shadow documents
//! cross as plain JavaScript objects.

use iot_shadow::fields::{self, Field};
use iot_shadow::{Applied, Section, ShadowName, Shadows, Status};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;
use web_time::Instant;

fn js_error(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

fn shadow_name(name: Option<String>) -> ShadowName {
    match name.filter(|n| !n.is_empty()) {
        Some(n) => ShadowName::Named(n),
        None => ShadowName::Classic,
    }
}

fn name_of(name: &ShadowName) -> Option<String> {
    match name {
        ShadowName::Classic => None,
        ShadowName::Named(n) => Some(n.clone()),
    }
}

/// Serializes JSON objects as plain JavaScript objects (not `Map`s), and missing values as
/// `undefined`, like the rest of the API.
fn serializer() -> serde_wasm_bindgen::Serializer {
    serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true)
}

fn to_js(value: &Value) -> Result<JsValue, JsError> {
    value.serialize(&serializer()).map_err(js_error)
}

fn from_js(value: JsValue) -> Result<Option<Value>, JsError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    serde_wasm_bindgen::from_value(value)
        .map(Some)
        .map_err(js_error)
}

/// The topic for a shadow request: `op` is "get", "update", or "delete".
#[wasm_bindgen(js_name = requestTopic)]
pub fn request_topic(thing: &str, name: Option<String>, op: &str) -> String {
    iot_shadow::request_topic(thing, &shadow_name(name), op)
}

/// The filter that receives every response for the Thing's shadows.
#[wasm_bindgen(js_name = subscriptionFilter)]
pub fn subscription_filter(thing: &str) -> String {
    iot_shadow::subscription_filter(thing)
}

/// Why AWS would reject this shadow name, or `undefined` if it's valid.
#[wasm_bindgen(js_name = shadowNameProblem)]
pub fn shadow_name_problem(name: &str) -> Option<String> {
    iot_shadow::validate_shadow_name(name).err()
}

/// Which response a topic is.
#[derive(Debug, Clone, Copy, Serialize, Tsify)]
pub enum Response {
    GetAccepted,
    GetRejected,
    UpdateAccepted,
    UpdateRejected,
    UpdateDelta,
    UpdateDocuments,
    Other,
}

/// A topic of one of the Thing's shadows.
#[derive(Debug, Serialize, Tsify)]
pub struct ShadowTopic {
    /// `undefined` for the classic shadow.
    pub name: Option<String>,
    pub response: Response,
}

/// What a topic is, or `undefined` if it isn't one of the Thing's shadow topics.
#[wasm_bindgen(js_name = parseTopic)]
pub fn parse_topic(thing: &str, topic: &str) -> Result<Option<Ts<ShadowTopic>>, JsError> {
    let Some((name, response)) = iot_shadow::parse_topic(thing, topic) else {
        return Ok(None);
    };
    let response = match response {
        iot_shadow::Response::GetAccepted => Response::GetAccepted,
        iot_shadow::Response::GetRejected => Response::GetRejected,
        iot_shadow::Response::UpdateAccepted => Response::UpdateAccepted,
        iot_shadow::Response::UpdateRejected => Response::UpdateRejected,
        iot_shadow::Response::UpdateDelta => Response::UpdateDelta,
        iot_shadow::Response::UpdateDocuments => Response::UpdateDocuments,
        iot_shadow::Response::Other => Response::Other,
    };
    let topic = ShadowTopic {
        name: name_of(&name),
        response,
    };
    Ts::from_rust(&topic).map(Some).map_err(js_error)
}

/// The `update` payload that sets `section` ("desired" or "reported") to the JSON `text`.
/// Throws if the text isn't a JSON object or null.
#[wasm_bindgen(js_name = updatePayload)]
pub fn update_payload(section: &str, text: &str) -> Result<Vec<u8>, JsError> {
    let section = match section {
        "desired" => Section::Desired,
        "reported" => Section::Reported,
        other => {
            return Err(js_error(format!(
                "section must be \"desired\" or \"reported\", not {other:?}"
            )))
        }
    };
    iot_shadow::update_payload(section, text).map_err(js_error)
}

/// The keys of `desired` that differ from `reported`, as the Device Shadow service computes
/// them, or `undefined` if there are none.
#[wasm_bindgen]
pub fn delta(desired: JsValue, reported: JsValue) -> Result<JsValue, JsError> {
    let desired = from_js(desired)?;
    let reported = from_js(reported)?;
    match iot_shadow::delta(desired.as_ref(), reported.as_ref()) {
        Some(d) => to_js(&d),
        None => Ok(JsValue::UNDEFINED),
    }
}

/// A form for a state section: one field per key. With `shadow`, fields it already has are
/// marked `existing`.
#[wasm_bindgen(js_name = formFields)]
pub fn form_fields(value: JsValue, shadow: JsValue) -> Result<Vec<Ts<Field>>, JsError> {
    let value = from_js(value)?;
    let shadow = from_js(shadow)?;
    fields::fields_against(value.as_ref(), shadow.as_ref())
        .iter()
        .map(|f| Ts::from_rust(f).map_err(js_error))
        .collect()
}

/// The form as a JSON object. Throws with every problem found, one per line, each prefixed
/// with the field's path.
#[wasm_bindgen(js_name = formValue)]
pub fn form_value(form: Vec<Ts<Field>>) -> Result<JsValue, JsError> {
    let form = form
        .iter()
        .map(|f| f.to_rust().map_err(js_error))
        .collect::<Result<Vec<Field>, _>>()?;
    match fields::to_value(&form) {
        Ok(v) => to_js(&v),
        Err(problems) => Err(js_error(problems.join("\n"))),
    }
}

/// What to do after [`ShadowTracker::apply`].
#[derive(Debug, Serialize, Tsify)]
pub struct ApplyResult {
    /// The message was one of the Thing's shadow responses.
    pub handled: bool,
    /// The shadow changed: send a `get` for it. `""` is the classic shadow; `undefined` means
    /// nothing to refresh.
    pub refresh: Option<String>,
}

/// One shadow as last known.
#[derive(Debug, Serialize, Tsify)]
pub struct ShadowState {
    /// `undefined` for the classic shadow.
    pub name: Option<String>,
    /// "loading", "loaded", "missing" (doesn't exist yet), or "error".
    pub status: String,
    pub error: Option<String>,
    #[tsify(type = "unknown")]
    pub desired: Option<Value>,
    #[tsify(type = "unknown")]
    pub reported: Option<Value>,
    #[tsify(type = "unknown")]
    pub delta: Option<Value>,
    pub version: Option<u64>,
    /// Seconds since the Unix epoch.
    pub timestamp: Option<i64>,
    /// An update was sent and hasn't been answered.
    pub updating: bool,
    pub update_error: Option<String>,
}

/// Tracks a Thing's shadows from the responses the caller receives.
#[wasm_bindgen]
pub struct ShadowTracker {
    shadows: Shadows,
}

#[wasm_bindgen]
impl ShadowTracker {
    #[wasm_bindgen(constructor)]
    pub fn new(thing: &str) -> ShadowTracker {
        ShadowTracker {
            shadows: Shadows::new(thing),
        }
    }

    /// Call after publishing a `get` for the shadow.
    pub fn requested(&mut self, name: Option<String>) {
        self.shadows.requested(shadow_name(name), Instant::now());
    }

    /// Call after publishing an `update` for the shadow.
    #[wasm_bindgen(js_name = updateSent)]
    pub fn update_sent(&mut self, name: Option<String>) {
        self.shadows
            .get_or_insert(shadow_name(name))
            .start_update(Instant::now());
    }

    /// Applies a received message.
    pub fn apply(&mut self, topic: &str, payload: &[u8]) -> Result<Ts<ApplyResult>, JsError> {
        let result = match self.shadows.apply(topic, payload) {
            Applied::NotShadow => ApplyResult {
                handled: false,
                refresh: None,
            },
            Applied::Handled => ApplyResult {
                handled: true,
                refresh: None,
            },
            Applied::Refresh(name) => ApplyResult {
                handled: true,
                refresh: Some(name_of(&name).unwrap_or_default()),
            },
        };
        Ts::from_rust(&result).map_err(js_error)
    }

    /// Marks requests unanswered for `timeout_ms` (default 10 s) as failed. Returns how many.
    pub fn expire(&mut self, timeout_ms: Option<u32>) -> usize {
        let timeout = timeout_ms
            .map(|ms| Duration::from_millis(ms.into()))
            .unwrap_or(iot_shadow::RESPONSE_TIMEOUT);
        self.shadows.expire(Instant::now(), timeout)
    }

    /// Every known shadow, classic first.
    pub fn snapshot(&self) -> Result<Vec<Ts<ShadowState>>, JsError> {
        self.shadows
            .items
            .iter()
            .map(|(name, s)| {
                let (status, error) = match &s.status {
                    Status::Loading(_) => ("loading", None),
                    Status::Loaded => ("loaded", None),
                    Status::Missing => ("missing", None),
                    Status::Error(e) => ("error", Some(e.clone())),
                };
                let state = ShadowState {
                    name: name_of(name),
                    status: status.to_owned(),
                    error,
                    desired: s.desired.clone(),
                    reported: s.reported.clone(),
                    delta: s.delta.clone(),
                    version: s.version,
                    timestamp: s.timestamp,
                    updating: s.updating,
                    update_error: s.update_error.clone(),
                };
                // Plain objects, not Maps, for the JSON documents.
                state
                    .serialize(&serializer())
                    .map(Ts::new_unchecked)
                    .map_err(js_error)
            })
            .collect()
    }
}
