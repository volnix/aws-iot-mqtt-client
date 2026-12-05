// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The MQTT model shared by every transport: protocol versions, connection state, Last Will,
//! User Properties, received messages, and the events a connection reports.

use std::sync::Arc;
use std::time::Duration;

use jiff::ZonedDateTime;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::packet_log::PacketLogEntry;

/// MQTT over TLS with an X.509 client certificate.
pub const DEFAULT_PORT: u16 = 8883;
pub const KEEP_ALIVE: Duration = Duration::from_secs(30);
/// AWS IoT Core's maximum session expiry (7 days); the account default is 1 hour.
pub const MAX_SESSION_EXPIRY_SECS: u32 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub enum MqttVersion {
    /// MQTT 3.1.1
    V311,
    #[default]
    V5,
}

impl MqttVersion {
    pub fn label(self) -> &'static str {
        match self {
            MqttVersion::V311 => "MQTT 3.1.1",
            MqttVersion::V5 => "MQTT 5",
        }
    }

    /// "Clean session" in 3.1.1, "Clean start" in 5.
    pub fn clean_label(self) -> &'static str {
        match self {
            MqttVersion::V311 => "Clean session",
            MqttVersion::V5 => "Clean start",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Error,
}

impl ConnectionState {
    pub fn label(self) -> &'static str {
        match self {
            ConnectionState::Disconnected => "Disconnected",
            ConnectionState::Connecting => "Connecting…",
            ConnectionState::Connected => "Connected",
            ConnectionState::Disconnecting => "Disconnecting…",
            ConnectionState::Error => "Error",
        }
    }

    /// True while a connection task is (or may be) alive.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            ConnectionState::Connecting
                | ConnectionState::Connected
                | ConnectionState::Disconnecting
        )
    }
}

/// MQTT 5 User Properties: name/value string pairs, in order (names may repeat).
pub type UserProperties = Vec<(String, String)>;

/// `[k=v, k2=v2]` for logs; empty when there are none.
pub fn describe_properties(props: &[(String, String)]) -> String {
    if props.is_empty() {
        return String::new();
    }
    let pairs: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!(" user_properties=[{}]", pairs.join(", "))
}

/// Message the broker publishes on the client's behalf if it disconnects ungracefully.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct LastWill {
    pub topic: String,
    /// Bytes (a `Uint8Array` in JavaScript).
    #[serde(with = "serde_bytes")]
    #[cfg_attr(feature = "ts", tsify(type = "Uint8Array"))]
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
    /// MQTT 5 only.
    pub user_properties: UserProperties,
}

#[derive(Debug, Clone)]
pub struct ReceivedMessage {
    pub timestamp: ZonedDateTime,
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
    /// MQTT 5 User Properties sent with the message.
    pub user_properties: UserProperties,
}

#[derive(Debug, Clone)]
pub enum MqttEvent {
    State {
        state: ConnectionState,
        error: Option<AppError>,
    },
    Packet(PacketLogEntry),
    Message(ReceivedMessage),
}

/// Receives events tagged with the connection ID that produced them.
pub type EventSink = Arc<dyn Fn(u64, MqttEvent) + Send + Sync>;
