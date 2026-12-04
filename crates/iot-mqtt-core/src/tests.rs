// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The client against packets built the way a broker sends them.

use super::*;
use mqtt5_protocol::packet::pingresp::PingRespPacket;
use mqtt5_protocol::packet::suback::SubAckReasonCode;
use mqtt5_protocol::packet::unsuback::UnsubAckPacket;
use mqtt5_protocol::packet::PacketType;

fn encode<P: MqttPacket>(packet: &P) -> Vec<u8> {
    let mut out = Vec::new();
    packet.encode(&mut out).unwrap();
    out
}

/// Every packet in `bytes`, decoded the way the broker reads them.
fn sent(bytes: &[u8], version: u8) -> Vec<Packet> {
    let mut rest = bytes;
    let mut packets = Vec::new();
    while let Some(len) = split_frame(rest).unwrap() {
        packets.push(decode(&rest[..len], version).unwrap());
        rest = &rest[len..];
    }
    assert!(rest.is_empty(), "left over: {rest:?}");
    packets
}

fn states(events: &[MqttEvent]) -> Vec<ConnectionState> {
    events
        .iter()
        .filter_map(|e| match e {
            MqttEvent::State { state, .. } => Some(*state),
            _ => None,
        })
        .collect()
}

fn error(events: &[MqttEvent]) -> AppError {
    events
        .iter()
        .find_map(|e| match e {
            MqttEvent::State {
                error: Some(err), ..
            } => Some(err.clone()),
            _ => None,
        })
        .expect("an error")
}

fn logged(events: &[MqttEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            MqttEvent::Packet(p) => Some(format!("{} {}", p.direction.arrow(), p.kind)),
            _ => None,
        })
        .collect()
}

fn connack(success: bool) -> Vec<u8> {
    let code = if success {
        ReasonCode::Success
    } else {
        ReasonCode::NotAuthorized
    };
    encode(&ConnAckPacket::new(false, code))
}

/// A connected MQTT 5 client, with CONNECT and its events taken.
fn connected(options: ClientOptions, now: Instant) -> MqttClient {
    let mut client = MqttClient::new(options).unwrap();
    client.connect(now);
    client.take_outgoing();
    client.handle_bytes(&connack(true), now);
    client.drain_events();
    client
}

fn v5_options() -> ClientOptions {
    ClientOptions::new("sensor-1", MqttVersion::V5)
}

#[test]
fn connects_with_mqtt_5_settings() {
    let now = Instant::now();
    let mut options = v5_options();
    options.clean_session = false;
    options.session_expiry_secs = Some(3600);
    options.user_properties = vec![("app".into(), "test".into())];
    options.last_will = Some(LastWill {
        topic: "status/sensor-1".into(),
        payload: b"offline".to_vec(),
        qos: 1,
        retain: true,
        user_properties: vec![("reason".into(), "lost".into())],
    });
    let mut client = MqttClient::new(options).unwrap();
    client.connect(now);
    let packets = sent(&client.take_outgoing(), 5);
    let Packet::Connect(c) = &packets[0] else {
        panic!("{packets:?}")
    };
    assert_eq!(c.protocol_version, 5);
    assert_eq!(c.client_id, "sensor-1");
    assert!(!c.clean_start);
    assert_eq!(c.keep_alive, 30);
    assert_eq!(
        user_properties_of(&c.properties),
        [("app".into(), "test".into())]
    );
    let will = c.will.as_ref().unwrap();
    assert_eq!(will.topic, "status/sensor-1");
    assert_eq!(will.payload, b"offline");
    assert!(will.retain);
    assert_eq!(
        user_properties_of(&c.will_properties),
        [("reason".into(), "lost".into())]
    );

    let events = client.drain_events();
    assert_eq!(states(&events), [ConnectionState::Connecting]);
    let MqttEvent::Packet(entry) = &events[1] else {
        panic!()
    };
    assert!(
        entry.details.contains("session_expiry=3600s"),
        "{}",
        entry.details
    );
    assert!(entry
        .details
        .contains("will(topic=status/sensor-1 qos=1 retain=true"));

    client.handle_bytes(&connack(true), now);
    let events = client.drain_events();
    assert_eq!(logged(&events), ["← CONNACK"]);
    assert_eq!(states(&events), [ConnectionState::Connected]);
}

#[test]
fn connects_with_mqtt_3_1_1_and_no_properties() {
    let now = Instant::now();
    let mut options = ClientOptions::new("sensor-1", MqttVersion::V311);
    options.user_properties = vec![("ignored".into(), "on 3.1.1".into())];
    options.session_expiry_secs = Some(60);
    let mut client = MqttClient::new(options).unwrap();
    client.connect(now);
    let packets = sent(&client.take_outgoing(), 4);
    let Packet::Connect(c) = &packets[0] else {
        panic!()
    };
    assert_eq!(c.protocol_version, 4);
    assert!(c.properties.is_empty());

    // A 3.1.1 CONNACK: return code 0, accepted.
    client.handle_bytes(&[0x20, 0x02, 0x00, 0x00], now);
    assert_eq!(client.state(), ConnectionState::Connected);
}

#[test]
fn a_refused_connection_is_an_authentication_error() {
    let now = Instant::now();
    let mut client = MqttClient::new(v5_options()).unwrap();
    client.connect(now);
    client.handle_bytes(&connack(false), now);
    let events = client.drain_events();
    let err = error(&events);
    assert_eq!(err.category, ErrorCategory::Authentication);
    assert!(err.message.contains("NotAuthorized"), "{}", err.message);
    assert_eq!(client.state(), ConnectionState::Error);
    assert!(client.should_close());

    // 3.1.1 return code 5 (not authorized).
    let mut client = MqttClient::new(ClientOptions::new("c", MqttVersion::V311)).unwrap();
    client.connect(now);
    client.handle_bytes(&[0x20, 0x02, 0x00, 0x05], now);
    assert_eq!(
        error(&client.drain_events()).category,
        ErrorCategory::Authentication
    );
}

#[test]
fn publishes_and_subscribes_with_acks() {
    let now = Instant::now();
    let mut client = connected(v5_options(), now);
    client
        .subscribe("sensors/#", 1, &[("k".into(), "v".into())], now)
        .unwrap();
    client
        .publish("sensors/1", b"{\"t\":21}", 1, false, &[], now)
        .unwrap();
    client
        .publish("sensors/2", b"x", 0, true, &[], now)
        .unwrap();
    let packets = sent(&client.take_outgoing(), 5);
    let (Packet::Subscribe(s), Packet::Publish(p1), Packet::Publish(p0)) =
        (&packets[0], &packets[1], &packets[2])
    else {
        panic!("{packets:?}")
    };
    assert_eq!(s.filters[0].filter, "sensors/#");
    assert_eq!(
        user_properties_of(&s.properties),
        [("k".into(), "v".into())]
    );
    assert_eq!(p1.qos, QoS::AtLeastOnce);
    assert_eq!(p1.packet_id, Some(2));
    assert_eq!(&p1.payload[..], b"{\"t\":21}");
    assert_eq!(p0.qos, QoS::AtMostOnce);
    assert!(p0.retain);

    let events = client.drain_events();
    let subscribe = events
        .iter()
        .find_map(|e| match e {
            MqttEvent::Packet(p) if p.kind == "SUBSCRIBE" => Some(p.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        matches!(subscribe.replay, Some(Replay::Subscribe { ref filter, qos: 1, .. }) if filter == "sensors/#")
    );

    let suback =
        encode(&SubAckPacket::new(s.packet_id).add_reason_code(SubAckReasonCode::GrantedQoS1));
    let puback = encode(&PubAckPacket::new(2));
    client.handle_bytes(&[suback, puback].concat(), now);
    let log = client.drain_events();
    assert_eq!(logged(&log), ["← SUBACK", "← PUBACK"]);
    let MqttEvent::Packet(suback) = &log[0] else {
        panic!()
    };
    assert!(
        suback.details.contains("filter=sensors/#"),
        "{}",
        suback.details
    );
    // The app looks for "Success" in SUBACKs (the shadow subscription).
    assert!(
        suback.details.contains("codes=[Success(AtLeastOnce)]"),
        "{}",
        suback.details
    );

    client
        .unsubscribe("sensors/#", &[("why".into(), "done".into())], now)
        .unwrap();
    let Packet::Unsubscribe(u) = &sent(&client.take_outgoing(), 5)[0] else {
        panic!()
    };
    assert_eq!(
        user_properties_of(&u.properties),
        [("why".into(), "done".into())]
    );
    client.handle_bytes(
        &encode(&UnsubAckPacket::new(u.packet_id).add_success()),
        now,
    );
    assert_eq!(
        logged(&client.drain_events()),
        ["→ UNSUBSCRIBE", "← UNSUBACK"]
    );
}

#[test]
fn received_messages_are_reported_and_acknowledged() {
    let now = Instant::now();
    let mut client = connected(v5_options(), now);
    let mut publish =
        PublishPacket::new("cmd/sensor-1", Bytes::from_static(b"on"), QoS::AtLeastOnce)
            .with_packet_id(7);
    publish.properties = properties_with(&[("source".into(), "app".into())]);
    // Delivered one byte at a time.
    for byte in encode(&publish) {
        client.handle_bytes(&[byte], now);
    }
    let events = client.drain_events();
    let message = events
        .iter()
        .find_map(|e| match e {
            MqttEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .expect("a message");
    assert_eq!(message.topic, "cmd/sensor-1");
    assert_eq!(message.payload, b"on");
    assert_eq!(message.qos, 1);
    assert_eq!(message.user_properties, [("source".into(), "app".into())]);
    assert_eq!(logged(&events), ["← RECEIVE", "→ PUBACK"]);
    let Packet::PubAck(ack) = &sent(&client.take_outgoing(), 5)[0] else {
        panic!()
    };
    assert_eq!(ack.packet_id, 7);
}

#[test]
fn keep_alive_pings_and_a_missing_response_fails() {
    let start = Instant::now();
    let mut options = v5_options();
    options.keep_alive = Duration::from_secs(10);
    let mut client = connected(options, start);
    assert_eq!(
        client.next_deadline(),
        Some(start + Duration::from_secs(10))
    );

    client.poll(start + Duration::from_secs(9));
    assert!(client.take_outgoing().is_empty());
    let later = start + Duration::from_secs(10);
    client.poll(later);
    assert_eq!(sent(&client.take_outgoing(), 5).len(), 1);
    assert_eq!(logged(&client.drain_events()), ["→ PINGREQ"]);

    // Answered: the next ping is due a keep-alive after the last one.
    client.handle_bytes(&encode(&PingRespPacket::default()), later);
    assert_eq!(
        client.next_deadline(),
        Some(later + Duration::from_secs(10))
    );

    // Unanswered: the connection is reported lost.
    let ping2 = later + Duration::from_secs(10);
    client.poll(ping2);
    client.take_outgoing();
    client.poll(ping2 + Duration::from_secs(10));
    let err = error(&client.drain_events());
    assert_eq!(err.category, ErrorCategory::Network);
    assert!(err.message.contains("no response to a ping"));
}

#[test]
fn connecting_times_out() {
    let now = Instant::now();
    let mut client = MqttClient::new(v5_options()).unwrap();
    client.connect(now);
    assert_eq!(client.next_deadline(), Some(now + CONNECT_TIMEOUT));
    client.poll(now + CONNECT_TIMEOUT);
    assert!(error(&client.drain_events()).message.contains("timed out"));
}

#[test]
fn disconnecting_and_losing_the_connection() {
    let now = Instant::now();
    let mut client = connected(v5_options(), now);
    client.disconnect(now);
    assert!(matches!(
        sent(&client.take_outgoing(), 5)[0],
        Packet::Disconnect(_)
    ));
    assert!(client.should_close());
    client.transport_closed(None);
    assert_eq!(
        states(&client.drain_events()),
        [
            ConnectionState::Disconnecting,
            ConnectionState::Disconnected
        ]
    );

    let mut client = connected(v5_options(), now);
    client.transport_closed(Some("socket closed"));
    let err = error(&client.drain_events());
    assert_eq!(err.message, "Connection lost");
    assert_eq!(err.details.as_deref(), Some("socket closed"));
    assert_eq!(err.action.as_deref(), Some(SIGV4_POLICY_HINT));

    let mut client = connected(v5_options(), now);
    client.handle_bytes(
        &encode(&DisconnectPacket::new(ReasonCode::NotAuthorized)),
        now,
    );
    let err = error(&client.drain_events());
    assert!(err.message.contains("NotAuthorized"), "{}", err.message);
}

#[test]
fn a_transport_that_fails_before_opening_is_reported() {
    let mut client = MqttClient::new(v5_options()).unwrap();
    client.transport_error(AppError::network("The WebSocket connection failed"));
    let err = error(&client.drain_events());
    assert_eq!(err.message, "The WebSocket connection failed");
    // A failure after a deliberate disconnect isn't news.
    let now = Instant::now();
    let mut client = connected(v5_options(), now);
    client.disconnect(now);
    client.drain_events();
    client.transport_error(AppError::network("reset"));
    assert!(client.drain_events().is_empty());
}

#[test]
fn bad_requests_are_refused_without_sending() {
    let now = Instant::now();
    let mut client = MqttClient::new(v5_options()).unwrap();
    assert!(
        client.publish("a", b"", 0, false, &[], now).is_err(),
        "not connected"
    );
    let mut client = connected(v5_options(), now);
    let qos2 = client.publish("a", b"", 2, false, &[], now).unwrap_err();
    assert!(qos2.message.contains("QoS 0 and 1"));
    assert!(client.publish("a/#", b"", 0, false, &[], now).is_err());
    assert!(client.subscribe("a/#/b", 0, &[], now).is_err());
    assert!(client.take_outgoing().is_empty());

    assert!(MqttClient::new(ClientOptions::new("", MqttVersion::V5)).is_err());
    let mut bad_will = v5_options();
    bad_will.last_will = Some(LastWill {
        topic: "a/+".into(),
        ..Default::default()
    });
    assert!(MqttClient::new(bad_will).is_err());
}

#[test]
fn malformed_packets_fail_the_connection() {
    let now = Instant::now();
    let mut client = connected(v5_options(), now);
    // Packet type 0 is reserved.
    client.handle_bytes(&[0x00, 0x00], now);
    assert_eq!(client.state(), ConnectionState::Error);
    // A length prefix that never ends.
    let mut client = connected(v5_options(), now);
    client.handle_bytes(&[0x30, 0xFF, 0xFF, 0xFF, 0xFF], now);
    assert_eq!(client.state(), ConnectionState::Error);
}

#[test]
fn frames_are_split_on_length() {
    assert_eq!(split_frame(&[]), Ok(None));
    assert_eq!(split_frame(&[0x20]), Ok(None));
    assert_eq!(split_frame(&[0x20, 0x02, 0x00]), Ok(None));
    assert_eq!(split_frame(&[0x20, 0x02, 0x00, 0x00, 0xD0]), Ok(Some(4)));
    // Two-byte length: 200 bytes of body.
    let mut big = vec![0x30, 0xC8, 0x01];
    big.extend(std::iter::repeat_n(0, 200));
    assert_eq!(split_frame(&big), Ok(Some(203)));
    assert!(
        split_frame(&[0x30, 0xFF, 0xFF, 0xFF, 0x7F]).is_err(),
        "too large"
    );
    assert_eq!(
        FixedHeader::decode(&mut &[0xD0u8, 0x00][..])
            .unwrap()
            .packet_type,
        PacketType::PingResp
    );
}
