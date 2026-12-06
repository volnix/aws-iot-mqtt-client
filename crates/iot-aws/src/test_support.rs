// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Test helpers: an in-process fake of the AWS HTTP endpoints, so `Session` calls run offline
//! against canned responses. Nothing here makes a network call or needs credentials.

use std::sync::{Arc, Mutex};

use aws_credential_types::provider::SharedCredentialsProvider;
use aws_credential_types::Credentials;
use aws_smithy_http_client::test_util::infallible_client_fn;
use aws_smithy_types::body::SdkBody;
use aws_smithy_types::retry::RetryConfig;

use crate::{session_from_config, ApiLogSink, Session};
use iot_core::packet_log::PacketLogEntry;

/// A request the fake received.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    /// Path without the query string, still percent-encoded.
    pub path: String,
    pub query: String,
    pub body: String,
}

#[derive(Clone)]
struct Route {
    method: &'static str,
    path: String,
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: String,
    /// Answers only one request; used for successive pages of a paginated call.
    once: bool,
}

/// Routes requests by method and exact path to canned responses. Unrouted requests get a 400
/// `UnroutedTestRequest` error, so a missing route shows up as a failed call.
#[derive(Clone, Default)]
pub struct FakeAws {
    routes: Arc<Mutex<Vec<Route>>>,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl FakeAws {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(self, route: Route) -> Self {
        self.routes.lock().unwrap().push(route);
        self
    }

    /// A JSON (`application/json`) response.
    pub fn json(self, method: &'static str, path: &str, body: serde_json::Value) -> Self {
        self.push(Route {
            method,
            path: path.to_owned(),
            status: 200,
            headers: vec![
                ("content-type", "application/json".into()),
                ("x-amzn-requestid", "req-1234".into()),
            ],
            body: body.to_string(),
            once: false,
        })
    }

    /// Like [`FakeAws::json`], but answers a single request; later ones fall through to the
    /// next matching route. Register pages in order.
    pub fn json_once(self, method: &'static str, path: &str, body: serde_json::Value) -> Self {
        let fake = self.json(method, path, body);
        fake.routes.lock().unwrap().last_mut().unwrap().once = true;
        fake
    }

    /// A REST-JSON service error, such as `UnauthorizedException` with status 401.
    pub fn error(self, method: &'static str, path: &str, status: u16, code: &str) -> Self {
        self.push(Route {
            method,
            path: path.to_owned(),
            status,
            headers: vec![
                ("content-type", "application/json".into()),
                ("x-amzn-errortype", code.to_owned()),
                ("x-amzn-requestid", "req-err".into()),
            ],
            body: serde_json::json!({ "message": format!("{code} from the fake") }).to_string(),
            once: false,
        })
    }

    /// A successful `sts:GetCallerIdentity` (query protocol, XML).
    pub fn caller_identity(self, account: &str, arn: &str) -> Self {
        self.push(Route {
            method: "POST",
            path: "/".into(),
            status: 200,
            headers: vec![("content-type", "text/xml".into())],
            body: format!(
                "<GetCallerIdentityResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\">\
                 <GetCallerIdentityResult><Arn>{arn}</Arn><UserId>AIDATEST</UserId>\
                 <Account>{account}</Account></GetCallerIdentityResult>\
                 <ResponseMetadata><RequestId>sts-req</RequestId></ResponseMetadata>\
                 </GetCallerIdentityResponse>"
            ),
            once: false,
        })
    }

    /// Every request received so far, in order.
    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    /// Requests to one method and path.
    pub fn requests_to(&self, method: &str, path: &str) -> Vec<Recorded> {
        self.requests()
            .into_iter()
            .filter(|r| r.method == method && r.path == path)
            .collect()
    }

    fn respond(&self, req: http::Request<SdkBody>) -> http::Response<SdkBody> {
        let recorded = Recorded {
            method: req.method().as_str().to_owned(),
            path: req.uri().path().to_owned(),
            query: req.uri().query().unwrap_or("").to_owned(),
            body: req
                .body()
                .bytes()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default(),
        };
        self.requests.lock().unwrap().push(recorded.clone());

        let mut routes = self.routes.lock().unwrap();
        let found = routes
            .iter()
            .position(|r| r.method == recorded.method && r.path == recorded.path);
        let route = match found {
            Some(i) if routes[i].once => routes.remove(i),
            Some(i) => routes[i].clone(),
            None => Route {
                method: "",
                path: String::new(),
                status: 400,
                headers: vec![("x-amzn-errortype", "UnroutedTestRequest".into())],
                body: format!(
                    "{{\"message\":\"no fake route for {} {}\"}}",
                    recorded.method, recorded.path
                ),
                once: false,
            },
        };
        let mut builder = http::Response::builder().status(route.status);
        for (k, v) in &route.headers {
            builder = builder.header(*k, v);
        }
        builder.body(SdkBody::from(route.body)).unwrap()
    }

    /// An SDK config that sends every request to this fake, with static test credentials.
    pub fn sdk_config(&self) -> aws_types::SdkConfig {
        self.sdk_config_with(SharedCredentialsProvider::new(Credentials::for_tests()))
    }

    pub fn sdk_config_with(&self, creds: SharedCredentialsProvider) -> aws_types::SdkConfig {
        let fake = self.clone();
        aws_types::SdkConfig::builder()
            .behavior_version(aws_sdk_iot::config::BehaviorVersion::latest())
            .region(aws_types::region::Region::new("us-east-1"))
            .credentials_provider(creds)
            .retry_config(RetryConfig::disabled())
            .http_client(infallible_client_fn(move |req| fake.respond(req)))
            .build()
    }

    /// Opens a [`Session`] against this fake. Register `caller_identity` first if the test
    /// needs an account; without it the identity lookup fails, which is non-fatal.
    pub async fn session(&self) -> (Session, LogCapture) {
        let log = LogCapture::default();
        let session = session_from_config(self.sdk_config(), Some("test"), log.sink())
            .await
            .expect("session against the fake");
        (session, log)
    }
}

/// Collects API log entries for assertions.
#[derive(Clone, Default)]
pub struct LogCapture(Arc<Mutex<Vec<PacketLogEntry>>>);

impl LogCapture {
    pub fn sink(&self) -> ApiLogSink {
        let entries = self.0.clone();
        Arc::new(move |e| entries.lock().unwrap().push(e))
    }

    pub fn entries(&self) -> Vec<PacketLogEntry> {
        self.0.lock().unwrap().clone()
    }

    /// Every log line, joined, for `contains` checks.
    pub fn text(&self) -> String {
        self.entries()
            .iter()
            .map(|e| format!("{} {} {}", e.direction.arrow(), e.kind, e.details))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
