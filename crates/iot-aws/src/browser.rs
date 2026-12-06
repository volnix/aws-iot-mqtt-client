// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! What the AWS SDK needs to run on `wasm32-unknown-unknown` in a JavaScript host (a web page,
//! a worker, or Node): an HTTP client over `fetch`, a clock, and timers. Credentials come from
//! the host, so [`sdk_config`] takes them as a parameter instead of reading profiles.
//!
//! ```ignore
//! let creds = Credentials::new(access_key, secret_key, session_token, None, "host");
//! let session = iot_aws::session_from_config(iot_aws::browser::sdk_config(creds, "us-east-1"), None, log).await?;
//! ```
//!
//! The SDK requires `Send` futures, and JavaScript promises aren't `Send`. WebAssembly in a
//! JavaScript host is single-threaded, so the futures are wrapped in [`SendWrapper`], which
//! panics if one is ever touched from another thread.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_credential_types::provider::SharedCredentialsProvider;
use aws_credential_types::Credentials;
use aws_sdk_iot::config::BehaviorVersion;
use aws_smithy_async::rt::sleep::{AsyncSleep, SharedAsyncSleep, Sleep};
use aws_smithy_async::time::{SharedTimeSource, TimeSource};
use aws_smithy_runtime_api::client::http::{
    HttpClient, HttpConnector, HttpConnectorFuture, HttpConnectorSettings, SharedHttpClient,
    SharedHttpConnector,
};
use aws_smithy_runtime_api::client::orchestrator::{HttpRequest, HttpResponse};
use aws_smithy_runtime_api::client::result::ConnectorError;
use aws_smithy_runtime_api::client::runtime_components::RuntimeComponents;
use aws_smithy_runtime_api::http::StatusCode;
use aws_smithy_types::body::SdkBody;
use aws_types::region::Region;
use aws_types::SdkConfig;
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// An SDK config for a JavaScript host: [`FetchHttpClient`], [`JsClock`], [`JsSleep`], and the
/// given credentials and region.
pub fn sdk_config(credentials: Credentials, region: &str) -> SdkConfig {
    SdkConfig::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new(region.to_owned()))
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .http_client(SharedHttpClient::new(FetchHttpClient))
        .time_source(SharedTimeSource::new(JsClock))
        .sleep_impl(SharedAsyncSleep::new(JsSleep))
        .build()
}

/// Sends requests with the host's global `fetch` (pages, workers, and Node 18+).
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchHttpClient;

impl HttpClient for FetchHttpClient {
    fn http_connector(
        &self,
        _settings: &HttpConnectorSettings,
        _components: &RuntimeComponents,
    ) -> SharedHttpConnector {
        SharedHttpConnector::new(*self)
    }
}

impl HttpConnector for FetchHttpClient {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        HttpConnectorFuture::new(SendWrapper::new(fetch(request)))
    }
}

fn js_error(context: &str, value: JsValue) -> ConnectorError {
    let text = value
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| value.as_string())
        .unwrap_or_else(|| format!("{value:?}"));
    ConnectorError::io(format!("{context}: {text}").into())
}

fn global_function(name: &str) -> Result<js_sys::Function, ConnectorError> {
    js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str(name))
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .ok_or_else(|| {
            ConnectorError::other(format!("the host has no global {name}()").into(), None)
        })
}

async fn fetch(request: HttpRequest) -> Result<HttpResponse, ConnectorError> {
    let init = web_sys::RequestInit::new();
    init.set_method(request.method());
    let headers = web_sys::Headers::new().map_err(|e| js_error("Headers", e))?;
    for (name, value) in request.headers() {
        headers
            .append(name, value)
            .map_err(|e| js_error("Headers.append", e))?;
    }
    init.set_headers(&headers);
    if let Some(bytes) = request.body().bytes() {
        if !bytes.is_empty() {
            init.set_body(&js_sys::Uint8Array::from(bytes));
        }
    }
    let req = web_sys::Request::new_with_str_and_init(request.uri(), &init)
        .map_err(|e| js_error("Request", e))?;
    let promise = global_function("fetch")?
        .call1(&JsValue::UNDEFINED, &req)
        .map_err(|e| js_error("fetch", e))?;
    let response: web_sys::Response = JsFuture::from(js_sys::Promise::from(promise))
        .await
        .map_err(|e| js_error("fetch", e))?
        .dyn_into()
        .map_err(|e| js_error("fetch returned something other than a Response", e))?;
    let buffer = JsFuture::from(
        response
            .array_buffer()
            .map_err(|e| js_error("Response.arrayBuffer", e))?,
    )
    .await
    .map_err(|e| js_error("Response.arrayBuffer", e))?;
    let body = js_sys::Uint8Array::new(&buffer).to_vec();

    let status = StatusCode::try_from(response.status())
        .map_err(|e| ConnectorError::other(e.into(), None))?;
    let mut out = HttpResponse::new(status, SdkBody::from(body));
    if let Ok(Some(entries)) = js_sys::try_iter(&response.headers()) {
        for entry in entries.flatten() {
            let pair = js_sys::Array::from(&entry);
            if let (Some(name), Some(value)) = (pair.get(0).as_string(), pair.get(1).as_string()) {
                out.headers_mut().insert(name, value);
            }
        }
    }
    Ok(out)
}

/// The host's clock (`Date.now()`). `SystemTime::now()` panics on `wasm32-unknown-unknown`,
/// and SigV4 signing needs the time.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsClock;

impl TimeSource for JsClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(js_sys::Date::now() as u64)
    }
}

/// Timers with the host's `setTimeout`, for the SDK's retries and the session's timeouts.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsSleep;

impl AsyncSleep for JsSleep {
    fn sleep(&self, duration: Duration) -> Sleep {
        let millis = duration.as_millis().min(i32::MAX as u128) as f64;
        let promise = js_sys::Promise::new(&mut |resolve, reject| {
            let scheduled = global_function("setTimeout").map(|set_timeout| {
                set_timeout.call2(&JsValue::UNDEFINED, &resolve, &JsValue::from_f64(millis))
            });
            if !matches!(scheduled, Ok(Ok(_))) {
                let _ = reject.call1(&JsValue::UNDEFINED, &JsValue::from_str("no setTimeout"));
            }
        });
        Sleep::new(SendWrapper::new(async move {
            let _ = JsFuture::from(promise).await;
        }))
    }
}
