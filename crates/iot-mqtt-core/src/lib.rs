// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! A transport-independent ("sans-IO") MQTT 3.1.1 and 5 client for AWS IoT Core.
//!
//! [`MqttClient`] does no I/O and reads no clock. The caller owns the connection (a WebSocket,
//! a TLS socket, anything that carries bytes) and drives the client:
//!
//! 1. Call [`MqttClient::connect`] once the transport is open, then write
//!    [`MqttClient::take_outgoing`] to it.
//! 2. Pass every chunk received to [`MqttClient::handle_bytes`].
//! 3. Call [`MqttClient::poll`] at [`MqttClient::next_deadline`] (keep-alive pings and
//!    timeouts).
//! 4. After each call, send [`MqttClient::take_outgoing`], handle
//!    [`MqttClient::drain_events`], and close the transport if [`MqttClient::should_close`].
//! 5. Report the transport closing with [`MqttClient::transport_closed`].
//!
//! Events are the same [`MqttEvent`]s the native client reports (state changes, packet log
//! entries, and received messages), so a UI works with either.
//!
//! AWS IoT Core supports QoS 0 and 1 only, so this client doesn't offer QoS 2.
//!
//! On `wasm32-unknown-unknown`, the final binary must enable `jiff`'s `js` feature:
//! received messages are timestamped.

use std::collections::BTreeMap;
use std::time::Duration;

use bytes::Bytes;
use jiff::ZonedDateTime;
use mqtt5_protocol::packet::connack::ConnAckPacket;
use mqtt5_protocol::packet::connect::ConnectPacket;
use mqtt5_protocol::packet::disconnect::DisconnectPacket;
use mqtt5_protocol::packet::puback::PubAckPacket;
use mqtt5_protocol::packet::publish::PublishPacket;
use mqtt5_protocol::packet::suback::SubAckPacket;
use mqtt5_protocol::packet::subscribe::SubscribePacket;
use mqtt5_protocol::packet::unsubscribe::UnsubscribePacket;
use mqtt5_protocol::packet::{FixedHeader, MqttPacket};
use mqtt5_protocol::protocol::v5::properties::{Properties, PropertyId, PropertyValue};
use mqtt5_protocol::{Packet, QoS, ReasonCode, WillMessage};
use web_time::Instant;

use iot_core::error::{AppError, ErrorCategory};
use iot_core::packet_log::{format_payload, Direction, PacketLogEntry, Replay};
use iot_core::validators::{validate_client_id, validate_publish_topic, validate_topic_filter};

pub use iot_core::mqtt::*;

/// How long to wait for CONNACK after sending CONNECT.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// AWS IoT Core's largest message (128 KB), used to reject corrupt length prefixes early.
pub const MAX_PACKET_SIZE: usize = 128 * 1024 + 1024;
const LOG_PAYLOAD_MAX: usize = 512;

/// Why AWS IoT closes a SigV4 or custom-authorizer connection without a reason.
pub const SIGV4_POLICY_HINT: &str = "AWS IoT closes the connection without a reason when \
the credentials' IAM policy (or the custom authorizer's policy) doesn't allow iot:Connect for \
this client ID, or another client connected with the same client ID.";

/// What the client connects with.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub client_id: String,
    pub version: MqttVersion,
    /// Clean session (3.1.1) / clean start (5).
    pub clean_session: bool,
    pub keep_alive: Duration,
    /// MQTT 5 only: seconds the broker keeps the session after disconnect.
    pub session_expiry_secs: Option<u32>,
    pub last_will: Option<LastWill>,
    /// MQTT 5 only: sent in CONNECT.
    pub user_properties: UserProperties,
    /// For custom authorizers that read the MQTT username and password.
    pub username: Option<String>,
    pub password: Option<Vec<u8>>,
    /// What a connection that closes without a reason most likely means, for the error.
    pub close_hint: String,
    /// Where the transport connects, such as `mqtts://host:8883`, shown in the CONNECT log.
    pub address: Option<String>,
}

impl ClientOptions {
    pub fn new(client_id: impl Into<String>, version: MqttVersion) -> Self {
        Self {
            client_id: client_id.into(),
            version,
            clean_session: true,
            keep_alive: KEEP_ALIVE,
            session_expiry_secs: None,
            last_will: None,
            user_properties: Vec::new(),
            username: None,
            password: None,
            close_hint: SIGV4_POLICY_HINT.to_owned(),
            address: None,
        }
    }

    /// The CONNECT log line: address, client ID, session settings, Last Will, and version.
    pub fn describe_connect(&self) -> String {
        let v5 = self.version == MqttVersion::V5;
        let mut details = String::new();
        if let Some(address) = &self.address {
            details.push_str(address);
            details.push(' ');
        }
        details.push_str(&format!(
            "client_id={} {}={} keep_alive={}s",
            self.client_id,
            if v5 { "clean_start" } else { "clean_session" },
            self.clean_session,
            self.keep_alive.as_secs()
        ));
        if v5 {
            if let Some(exp) = self.session_expiry_secs {
                details.push_str(&format!(" session_expiry={exp}s"));
            }
            details.push_str(&describe_properties(&self.user_properties));
        }
        if let Some(w) = &self.last_will {
            details.push_str(&format!(
                " will(topic={} qos={} retain={} payload={}{})",
                w.topic,
                w.qos,
                w.retain,
                format_payload(&w.payload, 64),
                if v5 {
                    describe_properties(&w.user_properties)
                } else {
                    String::new()
                }
            ));
        }
        details.push_str(&format!(" ({})", self.version.label()));
        details
    }

    pub fn validate(&self) -> Result<(), AppError> {
        validate_client_id(&self.client_id).map_err(AppError::configuration)?;
        if let Some(will) = &self.last_will {
            validate_publish_topic(&will.topic)
                .map_err(|e| AppError::configuration(format!("Last will topic: {e}")))?;
            check_qos(will.qos)?;
        }
        if self
            .session_expiry_secs
            .is_some_and(|s| s > MAX_SESSION_EXPIRY_SECS)
        {
            return Err(AppError::configuration(format!(
                "Session expiry can be at most {MAX_SESSION_EXPIRY_SECS} seconds (7 days)"
            )));
        }
        if self.keep_alive.as_secs() > u64::from(u16::MAX) {
            return Err(AppError::configuration(
                "Keep-alive can be at most 65535 seconds",
            ));
        }
        Ok(())
    }
}

fn check_qos(qos: u8) -> Result<QoS, AppError> {
    match qos {
        0 => Ok(QoS::AtMostOnce),
        1 => Ok(QoS::AtLeastOnce),
        _ => Err(AppError::configuration(
            "AWS IoT Core supports QoS 0 and 1 only",
        )),
    }
}

fn user_properties_of(properties: &Properties) -> UserProperties {
    properties
        .iter()
        .filter_map(|(id, value)| match (id, value) {
            (PropertyId::UserProperty, PropertyValue::Utf8StringPair(k, v)) => {
                Some((k.clone(), v.clone()))
            }
            _ => None,
        })
        .collect()
}

fn properties_with(user_properties: &[(String, String)]) -> Properties {
    let mut properties = Properties::default();
    for (k, v) in user_properties {
        properties.add_user_property(k.clone(), v.clone());
    }
    properties
}

/// Something the client sent and is waiting for the broker to acknowledge.
#[derive(Debug, Clone)]
enum Pending {
    Publish,
    Subscribe { filter: String },
    Unsubscribe { filter: String },
}

/// The client. See the [crate docs](crate) for how to drive it.
#[derive(Debug)]
pub struct MqttClient {
    options: ClientOptions,
    state: ConnectionState,
    outgoing: Vec<u8>,
    incoming: Vec<u8>,
    events: Vec<MqttEvent>,
    next_packet_id: u16,
    pending: BTreeMap<u16, Pending>,
    connect_sent: Option<Instant>,
    last_sent: Option<Instant>,
    ping_sent: Option<Instant>,
    close: bool,
}

impl MqttClient {
    /// A client for `options`, not yet connected. Fails if an option isn't valid.
    pub fn new(options: ClientOptions) -> Result<Self, AppError> {
        options.validate()?;
        Ok(Self {
            options,
            state: ConnectionState::Disconnected,
            outgoing: Vec::new(),
            incoming: Vec::new(),
            events: Vec::new(),
            next_packet_id: 1,
            pending: BTreeMap::new(),
            connect_sent: None,
            last_sent: None,
            ping_sent: None,
            close: false,
        })
    }

    pub fn state(&self) -> ConnectionState {
        self.state
    }

    pub fn options(&self) -> &ClientOptions {
        &self.options
    }

    /// The transport should be closed (after sending [`MqttClient::take_outgoing`]).
    pub fn should_close(&self) -> bool {
        self.close
    }

    /// Bytes to write to the transport, in order.
    pub fn take_outgoing(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outgoing)
    }

    /// Events since the last call, in order.
    pub fn drain_events(&mut self) -> Vec<MqttEvent> {
        std::mem::take(&mut self.events)
    }

    /// When [`MqttClient::poll`] next has work: a connect timeout, a keep-alive ping, or a
    /// missing ping response.
    pub fn next_deadline(&self) -> Option<Instant> {
        match self.state {
            ConnectionState::Connecting => self.connect_sent.map(|t| t + CONNECT_TIMEOUT),
            ConnectionState::Connected if !self.options.keep_alive.is_zero() => {
                let keep_alive = self.options.keep_alive;
                match self.ping_sent {
                    Some(sent) => Some(sent + keep_alive),
                    None => self.last_sent.map(|t| t + keep_alive),
                }
            }
            _ => None,
        }
    }

    fn version_byte(&self) -> u8 {
        match self.options.version {
            MqttVersion::V311 => 4,
            MqttVersion::V5 => 5,
        }
    }

    fn v5(&self) -> bool {
        self.options.version == MqttVersion::V5
    }

    fn set_state(&mut self, state: ConnectionState, error: Option<AppError>) {
        self.state = state;
        self.events.push(MqttEvent::State { state, error });
    }

    fn log(&mut self, entry: PacketLogEntry) {
        self.events.push(MqttEvent::Packet(entry));
    }

    fn fail(&mut self, error: AppError) {
        self.close = true;
        self.pending.clear();
        self.set_state(ConnectionState::Error, Some(error));
    }

    fn send<P: MqttPacket>(&mut self, packet: &P, now: Instant) {
        if let Err(e) = packet.encode(&mut self.outgoing) {
            self.fail(
                AppError::configuration("Couldn't encode an MQTT packet")
                    .with_details(e.to_string()),
            );
            return;
        }
        self.last_sent = Some(now);
    }

    fn take_packet_id(&mut self) -> u16 {
        let id = self.next_packet_id;
        self.next_packet_id = self.next_packet_id.checked_add(1).unwrap_or(1);
        if self.next_packet_id == 0 {
            self.next_packet_id = 1;
        }
        id
    }

    fn require_connected(&self) -> Result<(), AppError> {
        if self.state == ConnectionState::Connected {
            Ok(())
        } else {
            Err(AppError::configuration("Not connected"))
        }
    }

    /// Queues CONNECT. Call once the transport is open.
    pub fn connect(&mut self, now: Instant) {
        if self.state.is_active() {
            return;
        }
        let o = self.options.clone();
        let v5 = self.v5();
        let mut properties = Properties::default();
        let mut will_properties = Properties::default();
        if v5 {
            if let Some(exp) = o.session_expiry_secs {
                let _ = properties.add(
                    PropertyId::SessionExpiryInterval,
                    PropertyValue::FourByteInteger(exp),
                );
            }
            properties = merge_user_properties(properties, &o.user_properties);
            if let Some(w) = &o.last_will {
                will_properties = merge_user_properties(will_properties, &w.user_properties);
            }
        }
        let will = o.last_will.as_ref().map(|w| {
            let mut will = WillMessage::new(w.topic.clone(), w.payload.clone());
            will.qos = if w.qos == 1 {
                QoS::AtLeastOnce
            } else {
                QoS::AtMostOnce
            };
            will.retain = w.retain;
            will
        });
        let packet = ConnectPacket {
            protocol_version: self.version_byte(),
            clean_start: o.clean_session,
            keep_alive: o.keep_alive.as_secs() as u16,
            client_id: o.client_id.clone(),
            username: o.username.clone(),
            password: o.password.clone(),
            will,
            properties,
            will_properties,
        };
        self.close = false;
        self.incoming.clear();
        self.ping_sent = None;
        self.set_state(ConnectionState::Connecting, None);
        self.send(&packet, now);
        self.connect_sent = Some(now);
        let details = o.describe_connect();
        self.log(PacketLogEntry::new(Direction::Sent, "CONNECT", details));
    }

    /// Queues a PUBLISH. QoS 1 messages are acknowledged with PUBACK.
    pub fn publish(
        &mut self,
        topic: &str,
        payload: &[u8],
        qos: u8,
        retain: bool,
        user_properties: &[(String, String)],
        now: Instant,
    ) -> Result<(), AppError> {
        self.require_connected()?;
        validate_publish_topic(topic).map_err(AppError::configuration)?;
        let q = check_qos(qos)?;
        let mut packet =
            PublishPacket::new(topic, Bytes::copy_from_slice(payload), q).with_retain(retain);
        packet.protocol_version = self.version_byte();
        if self.v5() {
            packet.properties = properties_with(user_properties);
        }
        let mut pkid = 0;
        if q == QoS::AtLeastOnce {
            pkid = self.take_packet_id();
            packet = packet.with_packet_id(pkid);
            self.pending.insert(pkid, Pending::Publish);
        }
        self.send(&packet, now);
        let props = if self.v5() {
            describe_properties(user_properties)
        } else {
            String::new()
        };
        let replay = Replay::publish(
            topic,
            qos,
            retain,
            payload,
            if self.v5() { user_properties } else { &[] },
        );
        self.log(
            PacketLogEntry::new(
                Direction::Sent,
                "PUBLISH",
                format!(
                    "pkid={pkid} topic={topic} qos={qos} retain={retain}{props} payload={}",
                    format_payload(payload, LOG_PAYLOAD_MAX)
                ),
            )
            .with_replay(replay),
        );
        Ok(())
    }

    /// Queues a SUBSCRIBE for one topic filter.
    pub fn subscribe(
        &mut self,
        filter: &str,
        qos: u8,
        user_properties: &[(String, String)],
        now: Instant,
    ) -> Result<(), AppError> {
        self.require_connected()?;
        validate_topic_filter(filter).map_err(AppError::configuration)?;
        let q = check_qos(qos)?;
        let pkid = self.take_packet_id();
        let mut packet = SubscribePacket::new(pkid).add_filter(filter, q);
        packet.protocol_version = self.version_byte();
        if self.v5() {
            packet.properties = properties_with(user_properties);
        }
        self.pending.insert(
            pkid,
            Pending::Subscribe {
                filter: filter.to_owned(),
            },
        );
        self.send(&packet, now);
        let props = if self.v5() {
            describe_properties(user_properties)
        } else {
            String::new()
        };
        self.log(
            PacketLogEntry::new(
                Direction::Sent,
                "SUBSCRIBE",
                format!("pkid={pkid} filter={filter} qos={qos}{props}"),
            )
            .with_replay(Some(Replay::Subscribe {
                filter: filter.to_owned(),
                qos,
                user_properties: if self.v5() {
                    user_properties.to_vec()
                } else {
                    Vec::new()
                },
            })),
        );
        Ok(())
    }

    /// Queues an UNSUBSCRIBE for one topic filter. `user_properties` are sent with MQTT 5.
    pub fn unsubscribe(
        &mut self,
        filter: &str,
        user_properties: &[(String, String)],
        now: Instant,
    ) -> Result<(), AppError> {
        self.require_connected()?;
        validate_topic_filter(filter).map_err(AppError::configuration)?;
        let pkid = self.take_packet_id();
        let mut packet = UnsubscribePacket::new(pkid).add_filter(filter);
        packet.protocol_version = self.version_byte();
        let props = if self.v5() {
            describe_properties(user_properties)
        } else {
            String::new()
        };
        if self.v5() {
            packet.properties = properties_with(user_properties);
        }
        self.pending.insert(
            pkid,
            Pending::Unsubscribe {
                filter: filter.to_owned(),
            },
        );
        self.send(&packet, now);
        self.log(PacketLogEntry::new(
            Direction::Sent,
            "UNSUBSCRIBE",
            format!("pkid={pkid} filter={filter}{props}"),
        ));
        Ok(())
    }

    /// Queues DISCONNECT and asks for the transport to close.
    pub fn disconnect(&mut self, now: Instant) {
        if !self.state.is_active() {
            return;
        }
        let connected = self.state == ConnectionState::Connected;
        self.close = true;
        self.set_state(ConnectionState::Disconnecting, None);
        if connected {
            self.send(&DisconnectPacket::normal(), now);
            self.log(PacketLogEntry::new(
                Direction::Sent,
                "DISCONNECT",
                "normal disconnection",
            ));
        }
    }

    /// Reports that the transport closed. `reason` is what the transport said, if anything.
    pub fn transport_closed(&mut self, reason: Option<&str>) {
        match self.state {
            ConnectionState::Disconnecting => {
                self.pending.clear();
                self.set_state(ConnectionState::Disconnected, None);
            }
            ConnectionState::Connecting | ConnectionState::Connected => {
                let was_connected = self.state == ConnectionState::Connected;
                let message = if was_connected {
                    "Connection lost"
                } else {
                    "Connection failed"
                };
                let mut error =
                    AppError::network(message).with_action(self.options.close_hint.clone());
                if let Some(r) = reason.filter(|r| !r.is_empty()) {
                    error = error.with_details(r.to_owned());
                }
                self.fail(error);
            }
            ConnectionState::Disconnected | ConnectionState::Error => {}
        }
    }

    /// Reports that the transport failed, including before it opened (for example a
    /// WebSocket that couldn't connect). Ignored once the client is disconnecting, has
    /// disconnected after [`MqttClient::disconnect`], or has already failed.
    pub fn transport_error(&mut self, error: AppError) {
        match self.state {
            ConnectionState::Connecting | ConnectionState::Connected => self.fail(error),
            ConnectionState::Disconnected if self.connect_sent.is_none() && !self.close => {
                self.fail(error)
            }
            _ => {}
        }
    }

    /// Handles timers: the CONNACK timeout, keep-alive pings, and a missing PINGRESP.
    pub fn poll(&mut self, now: Instant) {
        match self.state {
            ConnectionState::Connecting
                if self
                    .connect_sent
                    .is_some_and(|t| now.duration_since(t) >= CONNECT_TIMEOUT) =>
            {
                self.fail(AppError::network(format!(
                    "Connection timed out after {} seconds",
                    CONNECT_TIMEOUT.as_secs()
                )));
            }
            ConnectionState::Connected => {
                let keep_alive = self.options.keep_alive;
                if keep_alive.is_zero() {
                    return;
                }
                if let Some(sent) = self.ping_sent {
                    if now.duration_since(sent) >= keep_alive {
                        self.fail(
                            AppError::network("Connection lost: no response to a ping")
                                .with_action(self.options.close_hint.clone()),
                        );
                    }
                } else if self
                    .last_sent
                    .is_some_and(|t| now.duration_since(t) >= keep_alive)
                {
                    self.send(
                        &mqtt5_protocol::packet::pingreq::PingReqPacket::default(),
                        now,
                    );
                    self.ping_sent = Some(now);
                    self.log(PacketLogEntry::new(Direction::Sent, "PINGREQ", ""));
                }
            }
            _ => {}
        }
    }

    /// Handles bytes received from the transport. Partial packets are kept until the rest
    /// arrives.
    pub fn handle_bytes(&mut self, data: &[u8], now: Instant) {
        if !self.state.is_active() {
            return;
        }
        self.incoming.extend_from_slice(data);
        loop {
            match split_frame(&self.incoming) {
                Ok(Some(len)) => {
                    let frame: Vec<u8> = self.incoming.drain(..len).collect();
                    match decode(&frame, self.version_byte()) {
                        Ok(packet) => self.handle_packet(packet, now),
                        Err(e) => {
                            self.fail(
                                AppError::network("The broker sent a malformed MQTT packet")
                                    .with_details(e),
                            );
                        }
                    }
                    if self.close {
                        return;
                    }
                }
                Ok(None) => return,
                Err(e) => {
                    self.fail(
                        AppError::network("The broker sent a malformed MQTT packet")
                            .with_details(e),
                    );
                    return;
                }
            }
        }
    }

    fn handle_packet(&mut self, packet: Packet, now: Instant) {
        match packet {
            Packet::ConnAck(ack) => self.on_connack(&ack),
            Packet::Publish(p) => self.on_publish(p, now),
            Packet::PubAck(ack) => {
                self.pending.remove(&ack.packet_id);
                let props = if self.v5() {
                    describe_properties(&user_properties_of(&ack.properties))
                } else {
                    String::new()
                };
                self.log(PacketLogEntry::new(
                    Direction::Received,
                    "PUBACK",
                    format!("pkid={} reason={:?}{props}", ack.packet_id, ack.reason_code),
                ));
            }
            Packet::SubAck(ack) => self.on_suback(&ack),
            Packet::UnsubAck(ack) => {
                let filter = match self.pending.remove(&ack.packet_id) {
                    Some(Pending::Unsubscribe { filter }) => format!(" filter={filter}"),
                    _ => String::new(),
                };
                self.log(PacketLogEntry::new(
                    Direction::Received,
                    "UNSUBACK",
                    format!("pkid={}{filter}", ack.packet_id),
                ));
            }
            Packet::PingResp => {
                self.ping_sent = None;
                self.log(PacketLogEntry::new(Direction::Received, "PINGRESP", ""));
            }
            Packet::Disconnect(d) => {
                let reason = format!("{:?}", d.reason_code);
                self.log(PacketLogEntry::new(
                    Direction::Received,
                    "DISCONNECT",
                    format!("reason={reason}"),
                ));
                self.fail(
                    AppError::network(format!("Broker closed the connection: {reason}"))
                        .with_action(self.options.close_hint.clone()),
                );
            }
            other => {
                // PUBREC/PUBREL/PUBCOMP (QoS 2), AUTH, or a packet a broker shouldn't send.
                self.log(PacketLogEntry::new(
                    Direction::Received,
                    other.packet_type_name(),
                    "(ignored)",
                ));
            }
        }
    }

    fn on_connack(&mut self, ack: &ConnAckPacket) {
        let props = if self.v5() {
            describe_properties(&user_properties_of(&ack.properties))
        } else {
            String::new()
        };
        self.log(PacketLogEntry::new(
            Direction::Received,
            "CONNACK",
            format!(
                "reason={:?} session_present={}{props}",
                ack.reason_code, ack.session_present
            ),
        ));
        if self.state != ConnectionState::Connecting {
            return;
        }
        if ack.reason_code == ReasonCode::Success {
            self.connect_sent = None;
            self.set_state(ConnectionState::Connected, None);
            return;
        }
        let category = match ack.reason_code {
            ReasonCode::NotAuthorized
            | ReasonCode::BadUsernameOrPassword
            | ReasonCode::BadAuthenticationMethod
            | ReasonCode::Banned => ErrorCategory::Authentication,
            ReasonCode::ClientIdentifierNotValid => ErrorCategory::Configuration,
            _ => ErrorCategory::Network,
        };
        self.fail(
            AppError::new(
                category,
                format!("Broker refused the connection: {:?}", ack.reason_code),
            )
            .with_action(self.options.close_hint.clone()),
        );
    }

    fn on_suback(&mut self, ack: &SubAckPacket) {
        let filter = match self.pending.remove(&ack.packet_id) {
            Some(Pending::Subscribe { filter }) => format!(" filter={filter}"),
            _ => String::new(),
        };
        let props = if self.v5() {
            describe_properties(&user_properties_of(&ack.properties))
        } else {
            String::new()
        };
        self.log(PacketLogEntry::new(
            Direction::Received,
            "SUBACK",
            format!(
                "pkid={}{filter} codes=[{}]{props}",
                ack.packet_id,
                ack.reason_codes
                    .iter()
                    .map(|c| suback_code(*c))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }

    fn on_publish(&mut self, p: PublishPacket, now: Instant) {
        let qos = match p.qos {
            QoS::AtMostOnce => 0,
            QoS::AtLeastOnce => 1,
            QoS::ExactlyOnce => 2,
        };
        let user_properties = if self.v5() {
            user_properties_of(&p.properties)
        } else {
            Vec::new()
        };
        let pkid = p.packet_id.unwrap_or(0);
        let replay = Replay::publish(&p.topic_name, qos, p.retain, &p.payload, &user_properties);
        self.log(
            PacketLogEntry::new(
                Direction::Received,
                "RECEIVE",
                format!(
                    "topic={} qos={qos} retain={} pkid={pkid}{} payload={}",
                    p.topic_name,
                    p.retain,
                    describe_properties(&user_properties),
                    format_payload(&p.payload, LOG_PAYLOAD_MAX)
                ),
            )
            .with_replay(replay),
        );
        // The message is reported before the acknowledgement, as the native client did.
        self.events.push(MqttEvent::Message(ReceivedMessage {
            timestamp: ZonedDateTime::now(),
            topic: p.topic_name,
            payload: p.payload.to_vec(),
            qos,
            retain: p.retain,
            user_properties,
        }));
        if qos == 1 {
            self.send(&PubAckPacket::new(pkid), now);
            self.log(PacketLogEntry::new(
                Direction::Sent,
                "PUBACK",
                format!("pkid={pkid}"),
            ));
        }
    }
}

/// `Success(AtLeastOnce)` for a granted subscription, otherwise the reason (`NotAuthorized`).
/// The app checks SUBACKs for "Success".
fn suback_code(code: mqtt5_protocol::packet::suback::SubAckReasonCode) -> String {
    use mqtt5_protocol::packet::suback::SubAckReasonCode as C;
    match code {
        C::GrantedQoS0 => "Success(AtMostOnce)".into(),
        C::GrantedQoS1 => "Success(AtLeastOnce)".into(),
        C::GrantedQoS2 => "Success(ExactlyOnce)".into(),
        other => format!("{other:?}"),
    }
}

fn merge_user_properties(mut properties: Properties, pairs: &[(String, String)]) -> Properties {
    for (k, v) in pairs {
        properties.add_user_property(k.clone(), v.clone());
    }
    properties
}

/// The length of the first complete packet in `buf`, `None` if more bytes are needed, or an
/// error for a malformed length.
fn split_frame(buf: &[u8]) -> Result<Option<usize>, String> {
    if buf.is_empty() {
        return Ok(None);
    }
    let mut remaining: usize = 0;
    let mut multiplier: usize = 1;
    for i in 1..=4 {
        let Some(&byte) = buf.get(i) else {
            return Ok(None);
        };
        remaining += usize::from(byte & 0x7F) * multiplier;
        if byte & 0x80 == 0 {
            let total = 1 + i + remaining;
            if total > MAX_PACKET_SIZE {
                return Err(format!(
                    "packet of {total} bytes is larger than AWS IoT allows"
                ));
            }
            return Ok((buf.len() >= total).then_some(total));
        }
        multiplier *= 128;
    }
    Err("invalid remaining length".into())
}

fn decode(frame: &[u8], version: u8) -> Result<Packet, String> {
    let mut buf = frame;
    let header = FixedHeader::decode(&mut buf).map_err(|e| e.to_string())?;
    Packet::decode_from_body_with_version(header.packet_type, &header, &mut buf, version)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
