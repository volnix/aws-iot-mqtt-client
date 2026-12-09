// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! JavaScript bindings for [`iot_aws`]: AWS IoT control-plane calls from a JavaScript host,
//! with credentials the host supplies. Requests go through the host's `fetch`, signed with
//! SigV4 in WebAssembly.
//!
//! ```js
//! const session = await AwsSession.open(
//!   { access_key_id, secret_access_key, session_token },
//!   "us-east-1",
//!   (entry) => console.log(entry.direction, entry.kind, entry.details), // optional API log
//! );
//! const { things } = await session.listThings();
//! const { connected } = await session.getConnection(endpoint, "my-client");
//! const subscriptions = await session.listSubscriptions(endpoint, "my-client");
//! ```
//!
//! Failed calls reject with an `Error` that also has `category` ("Credential", "Network",
//! "Authentication", or "Configuration"), `details`, and `action` (a suggested fix).
//!
//! `createPolicy` and `provisionCertificate` change the AWS account. Call them only after the
//! user has confirmed. Nothing here deletes or detaches anything.
//!
//! Natively this crate is empty; use `iot-aws` directly.

#![cfg(target_family = "wasm")]

use std::sync::Arc;

use aws_credential_types::Credentials;
use iot_aws::provision::{MemoryStore, PolicyChoice};
use iot_aws::{browser, Session};
use iot_core::error::{AppError, ErrorCategory};
use iot_core::packet_log::{Direction, PacketLogEntry};
use iot_policy::templates::Identity;
use send_wrapper::SendWrapper;
use serde::{Deserialize, Serialize};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

/// AWS credentials from the host. Temporary credentials include `session_token`.
#[derive(Debug, Deserialize, Tsify)]
pub struct HostCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    #[serde(default)]
    pub session_token: Option<String>,
}

/// One API log entry: a request (`Sent`) or its response (`Received`). Secrets are never
/// included.
#[derive(Debug, Serialize, Tsify)]
pub struct ApiLogEntry {
    /// When, as an ISO 8601 timestamp.
    pub time: String,
    /// "Sent" or "Received".
    pub direction: String,
    /// The operation, such as "ListThings".
    pub kind: String,
    pub details: String,
}

fn log_entry(entry: &PacketLogEntry) -> ApiLogEntry {
    ApiLogEntry {
        time: entry.timestamp.timestamp().to_string(),
        direction: match entry.direction {
            Direction::Sent => "Sent",
            Direction::Received => "Received",
        }
        .to_owned(),
        kind: entry.kind.clone(),
        details: entry.details.clone(),
    }
}

/// A JavaScript `Error` carrying the [`AppError`]'s category, details, and suggested action.
fn js_error(e: AppError) -> JsValue {
    let error = js_sys::Error::new(&e.message);
    let set = |key: &str, value: Option<&str>| {
        if let Some(v) = value {
            let _ = js_sys::Reflect::set(&error, &key.into(), &v.into());
        }
    };
    set(
        "category",
        Some(match e.category {
            ErrorCategory::Credential => "Credential",
            ErrorCategory::Network => "Network",
            ErrorCategory::Authentication => "Authentication",
            ErrorCategory::Configuration => "Configuration",
        }),
    );
    set("details", e.details.as_deref());
    set("action", e.action.as_deref());
    error.into()
}

fn convert_error(e: impl std::fmt::Display) -> JsValue {
    js_error(AppError::configuration(e.to_string()))
}

fn to_js<T: Tsify + Serialize>(value: &T) -> Result<JsValue, JsValue> {
    Ts::from_rust(value)
        .map(JsValue::from)
        .map_err(convert_error)
}

/// A Thing in the registry.
#[derive(Debug, Serialize, Tsify)]
#[tsify(hashmap_as_object)]
pub struct Thing {
    pub name: String,
    pub thing_type: Option<String>,
    pub arn: Option<String>,
    pub attributes: std::collections::BTreeMap<String, String>,
}

impl From<iot_aws::ThingSummary> for Thing {
    fn from(t: iot_aws::ThingSummary) -> Self {
        Thing {
            name: t.name,
            thing_type: t.thing_type,
            arn: t.arn,
            attributes: t.attributes,
        }
    }
}

/// The first page of the account's Things.
#[derive(Debug, Serialize, Tsify)]
#[tsify(hashmap_as_object)]
pub struct ThingList {
    pub things: Vec<Thing>,
    /// The account has more Things; look others up by name with `describeThing`.
    pub has_more: bool,
}

/// A data endpoint a device can connect to.
#[derive(Debug, Serialize, Tsify)]
pub struct Endpoint {
    /// "Default" for the account's iot:Data-ATS endpoint, otherwise the domain configuration.
    pub label: String,
    pub domain_name: String,
    pub is_default: bool,
    pub enabled: bool,
    /// "ENDPOINT", "AWS_MANAGED", or "CUSTOMER_MANAGED".
    pub domain_type: Option<String>,
}

/// The account's data endpoints, and a warning if some couldn't be read.
#[derive(Debug, Serialize, Tsify)]
pub struct EndpointList {
    pub endpoints: Vec<Endpoint>,
    pub warning: Option<String>,
}

/// The broker's view of a client connection (`GetConnection`). Times are ISO 8601 UTC.
#[derive(Debug, Serialize, Tsify)]
pub struct ConnectionInfo {
    pub client_id: Option<String>,
    pub thing_name: Option<String>,
    pub connected: bool,
    pub clean_session: bool,
    pub keep_alive_secs: i32,
    pub session_expiry_secs: i64,
    pub connected_since: Option<String>,
    pub disconnected_since: Option<String>,
    pub disconnect_reason: Option<String>,
    /// `ip:port` of the client, when socket information was requested and authorized.
    pub source: Option<String>,
    /// `ip:port` of the AWS IoT endpoint.
    pub target: Option<String>,
    pub vpc_endpoint_id: Option<String>,
}

impl From<iot_aws::ConnectionInfo> for ConnectionInfo {
    fn from(c: iot_aws::ConnectionInfo) -> Self {
        let utc = |t: Option<jiff::ZonedDateTime>| t.map(|t| t.timestamp().to_string());
        ConnectionInfo {
            client_id: c.client_id,
            thing_name: c.thing_name,
            connected: c.connected,
            clean_session: c.clean_session,
            keep_alive_secs: c.keep_alive_secs,
            session_expiry_secs: c.session_expiry_secs,
            connected_since: utc(c.connected_since),
            disconnected_since: utc(c.disconnected_since),
            disconnect_reason: c.disconnect_reason,
            source: c.source,
            target: c.target,
            vpc_endpoint_id: c.vpc_endpoint_id,
        }
    }
}

/// One subscription the broker holds for a client (`ListSubscriptions`).
#[derive(Debug, Serialize, Tsify)]
pub struct SubscriptionInfo {
    pub topic_filter: String,
    pub qos: i32,
}

/// A new certificate and its keys. AWS returns the private key only once: store it now.
#[derive(Debug, Serialize, Tsify)]
pub struct NewCertificate {
    pub certificate_id: String,
    pub certificate_arn: String,
    pub certificate_pem: String,
    pub private_key_pem: String,
    pub public_key_pem: Option<String>,
}

/// What provisioning did, in order, and the new certificate if it was created. On failure
/// the promise rejects; the error's `details` list the steps already done in the account.
#[derive(Debug, Serialize, Tsify)]
pub struct Provisioned {
    pub completed: Vec<String>,
    pub certificate: NewCertificate,
}

/// The policy to attach: an existing one by name, or a new one to create first.
#[derive(Debug, Deserialize, Tsify)]
pub enum PolicyToAttach {
    Existing(String),
    New { name: String, document: String },
}

/// An AWS session for AWS IoT calls.
#[wasm_bindgen]
pub struct AwsSession {
    session: Session,
}

#[wasm_bindgen]
impl AwsSession {
    /// Opens a session: checks the credentials and looks up the account (STS). `on_log`, if
    /// given, is called as `on_log(entry: ApiLogEntry)` for every request and response.
    #[wasm_bindgen(unchecked_return_type = "Promise<AwsSession>")]
    pub fn open(
        credentials: Ts<HostCredentials>,
        region: String,
        #[wasm_bindgen(unchecked_optional_param_type = "(entry: ApiLogEntry) => void")]
        on_log: Option<js_sys::Function>,
    ) -> js_sys::Promise {
        wasm_bindgen_futures::future_to_promise(async move {
            let creds = credentials.to_rust().map_err(convert_error)?;
            let credentials = Credentials::new(
                creds.access_key_id,
                creds.secret_access_key,
                creds.session_token,
                None,
                "host",
            );
            let log: iot_aws::ApiLogSink = match on_log {
                Some(callback) => {
                    let callback = SendWrapper::new(callback);
                    Arc::new(move |entry: PacketLogEntry| {
                        if let Ok(value) = Ts::from_rust(&log_entry(&entry)) {
                            let _ = callback.call1(&JsValue::UNDEFINED, &value.into());
                        }
                    })
                }
                None => iot_aws::discard_log(),
            };
            let config = browser::sdk_config(credentials, &region);
            let session = iot_aws::session_from_config(config, None, log)
                .await
                .map_err(js_error)?;
            Ok(AwsSession { session }.into())
        })
    }

    #[wasm_bindgen(getter)]
    pub fn region(&self) -> String {
        self.session.region.clone()
    }

    /// The account ID, or `undefined` if STS couldn't be reached.
    #[wasm_bindgen(getter)]
    pub fn account(&self) -> Option<String> {
        self.session.account().map(str::to_owned)
    }

    /// "aws", "aws-cn", or "aws-us-gov".
    #[wasm_bindgen(getter)]
    pub fn partition(&self) -> String {
        self.session.partition().to_owned()
    }

    /// The account's default data endpoint and its domain configurations.
    #[wasm_bindgen(js_name = listDataEndpoints, unchecked_return_type = "Promise<EndpointList>")]
    pub fn list_data_endpoints(&self) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let found = session.list_data_endpoints().await.map_err(js_error)?;
            to_js(&EndpointList {
                endpoints: found
                    .endpoints
                    .into_iter()
                    .map(|e| Endpoint {
                        enabled: e.is_enabled(),
                        label: e.label,
                        domain_name: e.domain_name,
                        is_default: e.is_default,
                        domain_type: e.domain_type,
                    })
                    .collect(),
                warning: found.warning.map(|w| w.summary()),
            })
        })
    }

    /// The first page of Things (up to 100), sorted by name.
    #[wasm_bindgen(js_name = listThings, unchecked_return_type = "Promise<ThingList>")]
    pub fn list_things(&self) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let page = session.list_things_first_page().await.map_err(js_error)?;
            to_js(&ThingList {
                things: page.things.into_iter().map(Thing::from).collect(),
                has_more: page.has_more,
            })
        })
    }

    /// One Thing by its exact name. Rejects if it doesn't exist.
    #[wasm_bindgen(js_name = describeThing, unchecked_return_type = "Promise<Thing>")]
    pub fn describe_thing(&self, name: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let thing = session.describe_thing(&name).await.map_err(js_error)?;
            to_js(&Thing::from(thing))
        })
    }

    /// The names of the Thing's named shadows. `dataEndpoint` is the account's default
    /// endpoint hostname (from `listDataEndpoints`).
    #[wasm_bindgen(js_name = listNamedShadows, unchecked_return_type = "Promise<string[]>")]
    pub fn list_named_shadows(&self, data_endpoint: String, thing: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let names = session
                .list_named_shadows(Some(&data_endpoint), &thing)
                .await
                .map_err(js_error)?;
            Ok(names
                .into_iter()
                .map(JsValue::from)
                .collect::<js_sys::Array>()
                .into())
        })
    }

    /// The broker's view of a client's connection: whether it's connected, its session
    /// settings, and (with `includeSocketInformation`) its source address. `dataEndpoint` is the
    /// account's default endpoint hostname (from `listDataEndpoints`).
    #[wasm_bindgen(js_name = getConnection, unchecked_return_type = "Promise<ConnectionInfo>")]
    pub fn get_connection(
        &self,
        data_endpoint: String,
        client_id: String,
        #[wasm_bindgen(unchecked_optional_param_type = "boolean")]
        include_socket_information: Option<bool>,
    ) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let info = session
                .get_connection(
                    Some(&data_endpoint),
                    &client_id,
                    include_socket_information.unwrap_or(false),
                )
                .await
                .map_err(js_error)?;
            to_js(&ConnectionInfo::from(info))
        })
    }

    /// Every subscription the broker holds for the client, sorted by topic filter.
    /// `dataEndpoint` is the account's default endpoint hostname.
    #[wasm_bindgen(js_name = listSubscriptions, unchecked_return_type = "Promise<SubscriptionInfo[]>")]
    pub fn list_subscriptions(&self, data_endpoint: String, client_id: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let subs = session
                .list_subscriptions(Some(&data_endpoint), &client_id)
                .await
                .map_err(js_error)?;
            let array = js_sys::Array::new();
            for sub in subs {
                array.push(&to_js(&SubscriptionInfo {
                    topic_filter: sub.topic_filter,
                    qos: sub.qos,
                })?);
            }
            Ok(array.into())
        })
    }

    /// The account's policy names, sorted.
    #[wasm_bindgen(js_name = listPolicies, unchecked_return_type = "Promise<string[]>")]
    pub fn list_policies(&self) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let names = session.list_policies().await.map_err(js_error)?;
            Ok(names
                .into_iter()
                .map(JsValue::from)
                .collect::<js_sys::Array>()
                .into())
        })
    }

    /// A policy's default version document, re-indented.
    #[wasm_bindgen(js_name = getPolicyDocument, unchecked_return_type = "Promise<string>")]
    pub fn get_policy_document(&self, name: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let document = session.get_policy_document(&name).await.map_err(js_error)?;
            Ok(document.into())
        })
    }

    /// A SigV4-presigned `wss://<endpoint>/mqtt` URL for MQTT over WebSockets, signed with the
    /// session's credentials. Open it within 5 minutes (for example with `connectWebSocket` from
    /// `iot-mqtt-js`). The connection is authorized by the credentials' IAM policy.
    #[wasm_bindgen(js_name = mqttWebSocketUrl, unchecked_return_type = "Promise<string>")]
    pub fn mqtt_web_socket_url(&self, endpoint: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let url = session
                .mqtt_websocket_url(&endpoint)
                .await
                .map_err(js_error)?;
            Ok(url.into())
        })
    }

    /// Creates a policy and resolves to its ARN. **Changes the account**: call it only after
    /// the user confirms.
    #[wasm_bindgen(js_name = createPolicy, unchecked_return_type = "Promise<string>")]
    pub fn create_policy(&self, name: String, document: String) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let arn = session
                .create_policy(&name, &document)
                .await
                .map_err(js_error)?;
            Ok(arn.into())
        })
    }

    /// Creates an active certificate and key pair, attaches the policy (creating it first if
    /// new), and attaches the certificate to the Thing for a `{ Thing: name }` identity.
    /// **Changes the account**: call it only after the user confirms. The new keys are only
    /// returned, never stored.
    #[wasm_bindgen(js_name = provisionCertificate, unchecked_return_type = "Promise<Provisioned>")]
    pub fn provision_certificate(
        &self,
        identity: Ts<Identity>,
        policy: Ts<PolicyToAttach>,
    ) -> js_sys::Promise {
        let session = self.session.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            let identity = identity.to_rust().map_err(convert_error)?;
            let policy = match policy.to_rust().map_err(convert_error)? {
                PolicyToAttach::Existing(name) => PolicyChoice::Existing(name),
                PolicyToAttach::New { name, document } => PolicyChoice::New { name, document },
            };
            let outcome = session
                .provision_certificate_with(&identity, &policy, &MemoryStore)
                .await;
            if let Some(error) = outcome.error {
                return Err(js_error(error));
            }
            let keys = outcome
                .saved
                .ok_or_else(|| js_error(AppError::network("No certificate was created")))?;
            to_js(&Provisioned {
                completed: outcome.completed,
                certificate: NewCertificate {
                    certificate_id: keys.certificate_id,
                    certificate_arn: keys.certificate_arn,
                    certificate_pem: keys.certificate_pem,
                    private_key_pem: keys.private_key_pem,
                    public_key_pem: keys.public_key_pem,
                },
            })
        })
    }
}
