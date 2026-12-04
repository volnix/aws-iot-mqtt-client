// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! JavaScript bindings for [`iot_mqtt_core`]: an MQTT 3.1.1 and 5 client for AWS IoT Core that
//! runs in a JavaScript host. Browsers can't present X.509 client certificates, so connect over
//! WebSockets with a SigV4-presigned URL (`AwsSession.mqttWebSocketUrl` in `iot-aws-js`) or a
//! custom authorizer.
//!
//! ```js
//! const url = await aws.mqttWebSocketUrl(endpoint);
//! const mqtt = connectWebSocket(url, { client_id: "console-1" }, (event) => {
//!   if (event.type === "state" && event.state === "connected") mqtt.subscribe("sensors/#", 1);
//!   if (event.type === "message") console.log(event.topic, event.text);
//! });
//! ```
//!
//! [`MqttSession`] works over any transport: give it `send(bytes)` and `close()`, then report
//! `opened()`, `received(bytes)`, and `closed(reason)`. [`connect_web_socket`] wires one to the
//! host's `WebSocket`. Keep-alive pings and timeouts run on the host's timers.
//!
//! Natively this crate is empty; use `iot-mqtt-core` directly.

#![cfg(target_family = "wasm")]

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use iot_core::error::{AppError, ErrorCategory};
use iot_core::mqtt::{ConnectionState, LastWill, MqttEvent, MqttVersion};
use iot_core::packet_log::Direction;
use iot_mqtt_core::{ClientOptions, MqttClient};
use serde::{Deserialize, Serialize};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_time::Instant;

/// What to connect with. Every field but `client_id` is optional.
#[derive(Debug, Deserialize, Tsify)]
#[serde(default)]
pub struct MqttOptions {
    pub client_id: String,
    /// "V5" (default) or "V311".
    pub version: MqttVersion,
    pub clean_session: bool,
    pub keep_alive_secs: u16,
    /// MQTT 5 only.
    pub session_expiry_secs: Option<u32>,
    pub last_will: Option<LastWill>,
    /// MQTT 5 CONNECT User Properties, as `[name, value]` pairs.
    pub user_properties: Vec<(String, String)>,
    /// For custom authorizers that read the MQTT username and password.
    pub username: Option<String>,
    pub password: Option<String>,
}

impl Default for MqttOptions {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            version: MqttVersion::V5,
            clean_session: true,
            keep_alive_secs: 30,
            session_expiry_secs: None,
            last_will: None,
            user_properties: Vec::new(),
            username: None,
            password: None,
        }
    }
}

/// A failure, with a suggested fix.
#[derive(Debug, Serialize, Tsify)]
pub struct MqttError {
    /// "Credential", "Network", "Authentication", or "Configuration".
    pub category: String,
    pub message: String,
    pub details: Option<String>,
    pub action: Option<String>,
}

impl From<&AppError> for MqttError {
    fn from(e: &AppError) -> Self {
        MqttError {
            category: match e.category {
                ErrorCategory::Credential => "Credential",
                ErrorCategory::Network => "Network",
                ErrorCategory::Authentication => "Authentication",
                ErrorCategory::Configuration => "Configuration",
            }
            .to_owned(),
            message: e.message.clone(),
            details: e.details.clone(),
            action: e.action.clone(),
        }
    }
}

/// What the session reports to `onEvent`.
#[derive(Debug, Serialize, Tsify)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum MqttSessionEvent {
    /// The connection state changed: "connecting", "connected", "disconnecting",
    /// "disconnected", or "error" (with `error`).
    State {
        state: String,
        error: Option<MqttError>,
    },
    /// A packet was sent ("Sent") or received ("Received"), for a log.
    Packet {
        time: String,
        direction: String,
        kind: String,
        details: String,
    },
    /// A message arrived.
    Message {
        time: String,
        topic: String,
        #[serde(with = "serde_bytes")]
        #[tsify(type = "Uint8Array")]
        payload: Vec<u8>,
        /// The payload as text, if it's UTF-8.
        text: Option<String>,
        qos: u8,
        retain: bool,
        user_properties: Vec<(String, String)>,
    },
}

fn state_name(state: ConnectionState) -> &'static str {
    match state {
        ConnectionState::Disconnected => "disconnected",
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Disconnecting => "disconnecting",
        ConnectionState::Error => "error",
    }
}

fn to_session_event(event: MqttEvent) -> MqttSessionEvent {
    match event {
        MqttEvent::State { state, error } => MqttSessionEvent::State {
            state: state_name(state).to_owned(),
            error: error.as_ref().map(MqttError::from),
        },
        MqttEvent::Packet(p) => MqttSessionEvent::Packet {
            time: p.timestamp.timestamp().to_string(),
            direction: match p.direction {
                Direction::Sent => "Sent",
                Direction::Received => "Received",
            }
            .to_owned(),
            kind: p.kind,
            details: p.details,
        },
        MqttEvent::Message(m) => MqttSessionEvent::Message {
            time: m.timestamp.timestamp().to_string(),
            text: String::from_utf8(m.payload.clone()).ok(),
            topic: m.topic,
            payload: m.payload,
            qos: m.qos,
            retain: m.retain,
            user_properties: m.user_properties,
        },
    }
}

/// A JavaScript `Error` with the failure's `category`, `details`, and `action`.
fn js_error(e: &AppError) -> JsValue {
    let error = js_sys::Error::new(&e.message);
    let info = MqttError::from(e);
    let set = |key: &str, value: Option<&str>| {
        if let Some(v) = value {
            let _ = js_sys::Reflect::set(&error, &key.into(), &v.into());
        }
    };
    set("category", Some(&info.category));
    set("details", info.details.as_deref());
    set("action", info.action.as_deref());
    error.into()
}

fn global(name: &str) -> Option<js_sys::Function> {
    js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str(name))
        .ok()
        .and_then(|f| f.dyn_into().ok())
}

struct Inner {
    client: MqttClient,
    on_event: js_sys::Function,
    send: js_sys::Function,
    close: js_sys::Function,
    transport: JsValue,
    timer: Option<JsValue>,
    timer_callback: Option<Closure<dyn FnMut()>>,
    /// Keeps the WebSocket's handlers alive (see `connect_web_socket`).
    socket_handlers: Vec<Closure<dyn FnMut(JsValue)>>,
    closing: bool,
}

impl Inner {
    /// Stops the WebSocket (if any) from calling the handlers.
    fn detach_socket_handlers(&mut self) {
        if self.socket_handlers.is_empty() {
            return;
        }
        for name in ["onopen", "onmessage", "onclose", "onerror"] {
            let _ = js_sys::Reflect::set(&self.transport, &name.into(), &JsValue::NULL);
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The handlers are about to be freed: the socket mustn't call them afterwards.
        self.detach_socket_handlers();
        if let (Some(timer), Some(clear)) = (self.timer.take(), global("clearTimeout")) {
            let _ = clear.call1(&JsValue::UNDEFINED, &timer);
        }
    }
}

/// An MQTT session over a transport the caller provides.
#[wasm_bindgen]
pub struct MqttSession {
    inner: Rc<RefCell<Inner>>,
}

impl MqttSession {
    fn with<R>(&self, f: impl FnOnce(&mut MqttClient, Instant) -> R) -> R {
        let result = f(&mut self.inner.borrow_mut().client, Instant::now());
        flush(&self.inner);
        result
    }
}

/// Sends queued bytes, reports events, closes the transport if asked, and sets the timer.
fn flush(inner: &Rc<RefCell<Inner>>) {
    let (out, events, close, deadline, send, close_fn, transport, on_event) = {
        let mut i = inner.borrow_mut();
        let out = i.client.take_outgoing();
        let events = i.client.drain_events();
        let close = i.client.should_close() && !i.closing;
        if close {
            i.closing = true;
        }
        (
            out,
            events,
            close,
            i.client.next_deadline(),
            i.send.clone(),
            i.close.clone(),
            i.transport.clone(),
            i.on_event.clone(),
        )
    };
    if !out.is_empty() {
        let bytes = js_sys::Uint8Array::from(out.as_slice());
        let _ = send.call1(&transport, &bytes);
    }
    let serializer = serde_wasm_bindgen::Serializer::new().serialize_maps_as_objects(true);
    for event in events {
        if let Ok(value) = to_session_event(event).serialize(&serializer) {
            let _ = on_event.call1(&JsValue::UNDEFINED, &value);
        }
    }
    if close {
        // Close on the next task: flush can run inside a transport callback, and some
        // transports (Node's WebSocket) dispatch events synchronously from close().
        let closer = Closure::once_into_js(move || {
            let _ = close_fn.call0(&transport);
        });
        match global("setTimeout") {
            Some(set_timeout) => {
                let _ = set_timeout.call2(&JsValue::UNDEFINED, &closer, &JsValue::from_f64(0.0));
            }
            None => {
                let _ = closer
                    .unchecked_ref::<js_sys::Function>()
                    .call0(&JsValue::UNDEFINED);
            }
        }
    }
    schedule(inner, deadline);
}

fn schedule(inner: &Rc<RefCell<Inner>>, deadline: Option<Instant>) {
    let (Some(set_timeout), Some(clear_timeout)) = (global("setTimeout"), global("clearTimeout"))
    else {
        return;
    };
    let mut i = inner.borrow_mut();
    if let Some(timer) = i.timer.take() {
        let _ = clear_timeout.call1(&JsValue::UNDEFINED, &timer);
    }
    i.timer_callback = None;
    let Some(deadline) = deadline else {
        return;
    };
    let delay = deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
    let weak: Weak<RefCell<Inner>> = Rc::downgrade(inner);
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let Some(inner) = weak.upgrade() {
            inner.borrow_mut().client.poll(Instant::now());
            flush(&inner);
        }
    });
    let timer = set_timeout
        .call2(
            &JsValue::UNDEFINED,
            callback.as_ref().unchecked_ref(),
            &JsValue::from_f64(delay.as_millis() as f64),
        )
        .ok();
    i.timer = timer;
    i.timer_callback = Some(callback);
}

fn client_options(options: Ts<MqttOptions>) -> Result<ClientOptions, JsValue> {
    let o = options
        .to_rust()
        .map_err(|e| js_error(&AppError::configuration(e.to_string())))?;
    let mut c = ClientOptions::new(o.client_id, o.version);
    c.clean_session = o.clean_session;
    c.keep_alive = Duration::from_secs(o.keep_alive_secs.into());
    c.session_expiry_secs = o.session_expiry_secs;
    c.last_will = o.last_will;
    c.user_properties = o.user_properties;
    c.username = o.username;
    c.password = o.password.map(String::into_bytes);
    Ok(c)
}

#[wasm_bindgen]
impl MqttSession {
    /// A session over `transport`, an object with `send(bytes: Uint8Array)` and `close()`.
    /// `on_event` receives every [`MqttSessionEvent`]. Throws if an option isn't valid.
    #[wasm_bindgen(constructor)]
    pub fn new(
        options: Ts<MqttOptions>,
        #[wasm_bindgen(unchecked_param_type = "(event: MqttSessionEvent) => void")]
        on_event: js_sys::Function,
        #[wasm_bindgen(unchecked_param_type = "{ send(bytes: Uint8Array): void; close(): void }")]
        transport: JsValue,
    ) -> Result<MqttSession, JsValue> {
        let method = |name: &str| -> Result<js_sys::Function, JsValue> {
            js_sys::Reflect::get(&transport, &JsValue::from_str(name))?
                .dyn_into()
                .map_err(|_| {
                    js_error(&AppError::configuration(format!(
                        "The transport has no {name}() method"
                    )))
                })
        };
        let send = method("send")?;
        let close = method("close")?;
        let client = MqttClient::new(client_options(options)?).map_err(|e| js_error(&e))?;
        Ok(MqttSession {
            inner: Rc::new(RefCell::new(Inner {
                client,
                on_event,
                send,
                close,
                transport,
                timer: None,
                timer_callback: None,
                socket_handlers: Vec::new(),
                closing: false,
            })),
        })
    }

    /// Call when the transport is open: sends CONNECT.
    pub fn opened(&self) {
        self.with(|c, now| c.connect(now));
    }

    /// Call with every chunk the transport receives.
    pub fn received(&self, bytes: &[u8]) {
        self.with(|c, now| c.handle_bytes(bytes, now));
    }

    /// Call when the transport closes.
    pub fn closed(&self, reason: Option<String>) {
        self.with(|c, _| c.transport_closed(reason.as_deref()));
        let mut i = self.inner.borrow_mut();
        // This may run inside one of the WebSocket's handlers, so detach them instead of
        // dropping them; they're dropped with the session.
        i.detach_socket_handlers();
        if let (Some(timer), Some(clear)) = (i.timer.take(), global("clearTimeout")) {
            let _ = clear.call1(&JsValue::UNDEFINED, &timer);
        }
    }

    /// Call when the transport fails to open or errors.
    pub fn failed(&self, message: String) {
        self.with(|c, _| {
            c.transport_error(
                AppError::network("The WebSocket connection failed").with_details(message),
            )
        });
    }

    /// Publishes a message. `payload` is text or bytes. Throws if not connected or a value
    /// isn't valid (AWS IoT supports QoS 0 and 1).
    pub fn publish(
        &self,
        topic: &str,
        #[wasm_bindgen(unchecked_param_type = "string | Uint8Array")] payload: JsValue,
        qos: u8,
        #[wasm_bindgen(unchecked_optional_param_type = "boolean")] retain: Option<bool>,
        #[wasm_bindgen(unchecked_optional_param_type = "[string, string][]")]
        user_properties: JsValue,
    ) -> Result<(), JsValue> {
        let payload = match payload.as_string() {
            Some(text) => text.into_bytes(),
            None => js_sys::Uint8Array::new(&payload).to_vec(),
        };
        let props = properties(user_properties)?;
        self.with(|c, now| c.publish(topic, &payload, qos, retain.unwrap_or(false), &props, now))
            .map_err(|e| js_error(&e))
    }

    /// Subscribes to a topic filter.
    pub fn subscribe(
        &self,
        filter: &str,
        qos: u8,
        #[wasm_bindgen(unchecked_optional_param_type = "[string, string][]")]
        user_properties: JsValue,
    ) -> Result<(), JsValue> {
        let props = properties(user_properties)?;
        self.with(|c, now| c.subscribe(filter, qos, &props, now))
            .map_err(|e| js_error(&e))
    }

    /// Unsubscribes from a topic filter.
    pub fn unsubscribe(
        &self,
        filter: &str,
        #[wasm_bindgen(unchecked_optional_param_type = "[string, string][]")]
        user_properties: JsValue,
    ) -> Result<(), JsValue> {
        let props = properties(user_properties)?;
        self.with(|c, now| c.unsubscribe(filter, &props, now))
            .map_err(|e| js_error(&e))
    }

    /// Sends DISCONNECT and closes the transport.
    pub fn disconnect(&self) {
        self.with(|c, now| c.disconnect(now));
    }

    /// "disconnected", "connecting", "connected", "disconnecting", or "error".
    #[wasm_bindgen(getter)]
    pub fn state(&self) -> String {
        state_name(self.inner.borrow().client.state()).to_owned()
    }
}

fn properties(value: JsValue) -> Result<Vec<(String, String)>, JsValue> {
    if value.is_undefined() || value.is_null() {
        return Ok(Vec::new());
    }
    serde_wasm_bindgen::from_value(value)
        .map_err(|e| js_error(&AppError::configuration(format!("User properties: {e}"))))
}

/// Connects over the host's `WebSocket` (subprotocol "mqtt") to `url`, such as a
/// SigV4-presigned `wss://<endpoint>/mqtt?...` URL.
#[wasm_bindgen(js_name = connectWebSocket)]
pub fn connect_web_socket(
    url: &str,
    options: Ts<MqttOptions>,
    #[wasm_bindgen(unchecked_param_type = "(event: MqttSessionEvent) => void")]
    on_event: js_sys::Function,
) -> Result<MqttSession, JsValue> {
    let socket = web_sys::WebSocket::new_with_str(url, "mqtt").map_err(|e| {
        js_error(
            &AppError::configuration("The WebSocket URL isn't valid")
                .with_details(format!("{e:?}")),
        )
    })?;
    socket.set_binary_type(web_sys::BinaryType::Arraybuffer);
    let session = MqttSession::new(options, on_event, socket.clone().into())?;

    let weak = Rc::downgrade(&session.inner);
    let handler = move |f: fn(&MqttSession, JsValue)| {
        let weak = weak.clone();
        Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            if let Some(inner) = weak.upgrade() {
                f(&MqttSession { inner }, event);
            }
        })
    };
    let on_open = handler(|s, _| s.opened());
    let on_message = handler(|s, event| {
        let data = js_sys::Reflect::get(&event, &"data".into()).unwrap_or_default();
        s.received(&js_sys::Uint8Array::new(&data).to_vec());
    });
    let on_close = handler(|s, event| {
        let reason = event
            .dyn_ref::<web_sys::CloseEvent>()
            .map(|e| format!("WebSocket closed (code {}) {}", e.code(), e.reason()))
            .map(|r| r.trim().to_owned());
        s.closed(reason);
    });
    let on_error = handler(|s, _| s.failed("WebSocket error".into()));
    socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    socket.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    session.inner.borrow_mut().socket_handlers = vec![on_open, on_message, on_close, on_error];
    Ok(session)
}
