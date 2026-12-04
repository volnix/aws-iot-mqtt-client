// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The sans-IO client driven over TLS against the repository's test broker, an independent
//! MQTT implementation the native client is also tested against.

#![cfg(not(target_family = "wasm"))]

use std::sync::Arc;
use std::time::{Duration, Instant};

use iot_core::error::ErrorCategory;
use iot_mqtt::broker::{self, Behavior};
use iot_mqtt_core::{ClientOptions, ConnectionState, MqttClient, MqttEvent, MqttVersion};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

async fn open(port: u16, roots: rustls::RootCertStore) -> TlsStream<tokio::net::TcpStream> {
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .unwrap()
}

/// Sends what the client queued, then reads and handles until `done` or the deadline.
async fn pump(
    client: &mut MqttClient,
    stream: &mut TlsStream<tokio::net::TcpStream>,
    events: &mut Vec<MqttEvent>,
    done: impl Fn(&[MqttEvent]) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buf = [0u8; 4096];
    loop {
        let out = client.take_outgoing();
        if !out.is_empty() {
            stream.write_all(&out).await.unwrap();
        }
        events.extend(client.drain_events());
        if done(events) || client.should_close() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out; events: {events:?}");
        match tokio::time::timeout(Duration::from_millis(200), stream.read(&mut buf)).await {
            Ok(Ok(0)) => client.transport_closed(Some("closed by the broker")),
            Ok(Ok(n)) => client.handle_bytes(&buf[..n], Instant::now()),
            Ok(Err(e)) => client.transport_closed(Some(&e.to_string())),
            Err(_) => client.poll(Instant::now()),
        }
    }
}

fn state_is(state: ConnectionState) -> impl Fn(&[MqttEvent]) -> bool {
    move |events| {
        events
            .iter()
            .any(|e| matches!(e, MqttEvent::State { state: s, .. } if *s == state))
    }
}

/// Runs `test` on its own runtime, against a broker on another.
fn with_broker<F: std::future::Future<Output = ()>>(
    behavior: Behavior,
    test: impl FnOnce(u16, rustls::RootCertStore) -> F,
) {
    let broker_rt = tokio::runtime::Runtime::new().unwrap();
    let (port, roots) = broker::start(&broker_rt, behavior);
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(test(port, roots));
}

#[test]
fn round_trips_with_the_test_broker_on_both_versions() {
    for version in [MqttVersion::V5, MqttVersion::V311] {
        with_broker(Behavior::Accept, |port, roots| {
            round_trip(version, port, roots)
        });
    }
}

async fn round_trip(version: MqttVersion, port: u16, roots: rustls::RootCertStore) {
    {
        let mut stream = open(port, roots).await;
        let mut options = ClientOptions::new("sensor-1", version);
        if version == MqttVersion::V5 {
            options.user_properties = vec![("app".into(), "core".into())];
        }
        let mut client = MqttClient::new(options).unwrap();
        let mut events = Vec::new();
        client.connect(Instant::now());
        pump(
            &mut client,
            &mut stream,
            &mut events,
            state_is(ConnectionState::Connected),
        )
        .await;
        assert_eq!(
            client.state(),
            ConnectionState::Connected,
            "{version:?}: {events:?}"
        );

        client
            .subscribe("sensors/#", 1, &[], Instant::now())
            .unwrap();
        client
            .publish("sensors/1", b"hello", 1, false, &[], Instant::now())
            .unwrap();
        // The broker acks the PUBLISH and echoes it back at QoS 1.
        pump(&mut client, &mut stream, &mut events, |e| {
            e.iter()
                .any(|e| matches!(e, MqttEvent::Message(m) if m.topic == "sensors/1"))
        })
        .await;
        let kinds: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                MqttEvent::Packet(p) => Some(format!("{} {}", p.direction.arrow(), p.kind)),
                _ => None,
            })
            .collect();
        for expected in [
            "→ CONNECT",
            "← CONNACK",
            "→ SUBSCRIBE",
            "← SUBACK",
            "→ PUBLISH",
            "← PUBACK",
            "← RECEIVE",
        ] {
            assert!(
                kinds.iter().any(|k| k == expected),
                "{version:?} missing {expected}: {kinds:?}"
            );
        }

        client.disconnect(Instant::now());
        let out = client.take_outgoing();
        stream.write_all(&out).await.unwrap();
        let _ = stream.shutdown().await;
        client.transport_closed(None);
        assert_eq!(client.state(), ConnectionState::Disconnected);
    }
}

#[test]
fn a_refusing_broker_is_an_authentication_error() {
    with_broker(Behavior::Refuse, refused);
}

async fn refused(port: u16, roots: rustls::RootCertStore) {
    let mut stream = open(port, roots).await;
    let mut client = MqttClient::new(ClientOptions::new("sensor-1", MqttVersion::V5)).unwrap();
    let mut events = Vec::new();
    client.connect(Instant::now());
    pump(
        &mut client,
        &mut stream,
        &mut events,
        state_is(ConnectionState::Error),
    )
    .await;
    let error = events
        .iter()
        .find_map(|e| match e {
            MqttEvent::State {
                error: Some(err), ..
            } => Some(err.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.category, ErrorCategory::Authentication);
}
