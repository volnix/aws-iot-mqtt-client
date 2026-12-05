// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! MQTT 3.1.1 or MQTT 5 connection to AWS IoT Core using mutual TLS (X.509 client certificate),
//! for native targets.
//!
//! The protocol is [`iot_mqtt_core`], the same client the browser packages use; this crate is
//! its transport: a tokio task that opens TCP and TLS, then moves bytes between the socket and
//! the client and runs its timers. A [`Connection`] reports state changes, packet traffic, and
//! received messages through an [`EventSink`]. There's no automatic reconnect: when the
//! connection drops, the task ends and reports the error.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iot_mqtt_core::{ClientOptions, MqttClient};
use rustls::pki_types::pem::{self, PemObject};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use web_time::Instant;

pub use iot_core::mqtt::*;

#[cfg(any(test, feature = "test-support"))]
pub mod broker;

use iot_core::error::{categorize_message, AppError, ErrorCategory};
use iot_core::packet_log::{Direction, PacketLogEntry};
use iot_core::validators::{validate_client_id, validate_endpoint, validate_publish_topic};

pub const CONNECT_TIMEOUT: Duration = iot_mqtt_core::CONNECT_TIMEOUT;
pub const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// AWS IoT Core's ALPN protocol for X.509 client certificates on port 443.
pub const ALPN_PORT_443: &[u8] = b"x-amzn-mqtt-ca";

#[derive(Clone)]
pub struct ConnectionConfig {
    pub endpoint: String,
    pub port: u16,
    pub client_id: String,
    pub certificate_pem: Vec<u8>,
    pub private_key_pem: Vec<u8>,
    pub version: MqttVersion,
    /// Clean session (3.1.1) / clean start (5).
    pub clean_session: bool,
    /// MQTT 5 only: seconds the broker keeps the session after disconnect. `None` = not sent.
    pub session_expiry_secs: Option<u32>,
    pub last_will: Option<LastWill>,
    /// MQTT 5 only: sent in CONNECT.
    pub user_properties: UserProperties,
}

impl std::fmt::Debug for ConnectionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionConfig")
            .field("endpoint", &self.endpoint)
            .field("port", &self.port)
            .field("client_id", &self.client_id)
            .field("version", &self.version)
            .field("clean_session", &self.clean_session)
            .field("session_expiry_secs", &self.session_expiry_secs)
            .field("last_will", &self.last_will)
            .field("private_key_pem", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl ConnectionConfig {
    pub fn validate(&self) -> Result<(), AppError> {
        validate_endpoint(&self.endpoint).map_err(AppError::configuration)?;
        validate_client_id(&self.client_id).map_err(AppError::configuration)?;
        if self.port == 0 {
            return Err(AppError::configuration("Port must be between 1 and 65535"));
        }
        if let Some(will) = &self.last_will {
            validate_publish_topic(&will.topic)
                .map_err(|e| AppError::configuration(format!("Last will topic: {e}")))?;
        }
        if self
            .session_expiry_secs
            .is_some_and(|s| s > MAX_SESSION_EXPIRY_SECS)
        {
            return Err(AppError::configuration(format!(
                "Session expiry can be at most {MAX_SESSION_EXPIRY_SECS} seconds (7 days)"
            )));
        }
        Ok(())
    }

    /// The options for the shared MQTT client.
    fn client_options(&self) -> ClientOptions {
        let mut o = ClientOptions::new(self.client_id.clone(), self.version);
        o.clean_session = self.clean_session;
        o.keep_alive = KEEP_ALIVE;
        o.session_expiry_secs = self.session_expiry_secs;
        o.last_will = self.last_will.clone();
        o.user_properties = self.user_properties.clone();
        o.close_hint = POLICY_HINT.to_owned();
        o.address = Some(format!("mqtts://{}:{}", self.endpoint.trim(), self.port));
        o
    }

    /// One-line summary for the CONNECT log entry.
    #[cfg(test)]
    fn describe(&self) -> String {
        self.client_options().describe_connect()
    }
}

/// State shared by the [`Connection`] handle and its task.
struct Shared {
    id: u64,
    client: Mutex<MqttClient>,
    wake: Notify,
    sink: EventSink,
    disconnect_requested: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Shared {
    fn client(&self) -> std::sync::MutexGuard<'_, MqttClient> {
        self.client.lock().expect("MQTT client lock poisoned")
    }

    /// Reports the client's events (outside the lock).
    fn emit(&self) {
        let events = self.client().drain_events();
        for event in events {
            (self.sink)(self.id, event);
        }
    }

    fn report(&self, event: MqttEvent) {
        (self.sink)(self.id, event);
    }
}

/// Live connection handle. Dropping it does not close the connection; call [`Connection::disconnect`].
pub struct Connection {
    pub id: u64,
    pub version: MqttVersion,
    shared: Arc<Shared>,
    rt: Handle,
}

impl Connection {
    /// Validates the config and starts connecting in the background.
    pub fn start(
        rt: &Handle,
        id: u64,
        config: ConnectionConfig,
        sink: EventSink,
    ) -> Result<Self, AppError> {
        config.validate()?;
        let tls = build_tls_config(&config.certificate_pem, &config.private_key_pem)?;
        Self::start_with_tls(rt, id, config, tls, sink)
    }

    /// Starts connecting with a prepared TLS config, for example one that trusts other roots
    /// (see [`build_tls_config_with_roots`]).
    pub fn start_with_tls(
        rt: &Handle,
        id: u64,
        config: ConnectionConfig,
        tls: Arc<ClientConfig>,
        sink: EventSink,
    ) -> Result<Self, AppError> {
        let mut client = MqttClient::new(config.client_options())?;
        // CONNECT is queued now and written once TLS is up.
        client.connect(Instant::now());
        let shared = Arc::new(Shared {
            id,
            client: Mutex::new(client),
            wake: Notify::new(),
            sink,
            disconnect_requested: AtomicBool::new(false),
            task: Mutex::new(None),
        });
        shared.emit();

        let mut tls = (*tls).clone();
        if config.port == 443 {
            tls.alpn_protocols = vec![ALPN_PORT_443.to_vec()];
        }
        let task = rt.spawn(run(
            shared.clone(),
            config.endpoint.trim().to_owned(),
            config.port,
            Arc::new(tls),
        ));
        *shared.task.lock().expect("task lock poisoned") = Some(task);
        Ok(Self {
            id,
            version: config.version,
            shared,
            rt: rt.clone(),
        })
    }

    /// Sends DISCONNECT and waits up to [`DISCONNECT_TIMEOUT`] before force-closing.
    pub fn disconnect(&self) {
        if self
            .shared
            .disconnect_requested
            .swap(true, Ordering::SeqCst)
        {
            return;
        }
        let active = {
            let mut client = self.shared.client();
            let active = client.state().is_active();
            if active {
                client.disconnect(Instant::now());
            }
            active
        };
        if !active {
            // Already ended: report the disconnect the caller asked for.
            self.shared.report(MqttEvent::State {
                state: ConnectionState::Disconnecting,
                error: None,
            });
            self.shared.report(MqttEvent::State {
                state: ConnectionState::Disconnected,
                error: None,
            });
            return;
        }
        self.shared.emit();
        self.shared.wake.notify_one();

        let shared = self.shared.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(DISCONNECT_TIMEOUT).await;
            if shared.client().state() != ConnectionState::Disconnecting {
                return;
            }
            if let Some(task) = shared.task.lock().ok().and_then(|mut t| t.take()) {
                task.abort();
            }
            shared.report(MqttEvent::Packet(PacketLogEntry::new(
                Direction::Sent,
                "DISCONNECT",
                format!(
                    "No clean shutdown within {}s; connection closed forcefully",
                    DISCONNECT_TIMEOUT.as_secs()
                ),
            )));
            shared.client().transport_closed(None);
            shared.emit();
        });
    }

    /// Runs `f` on the client, then reports events and wakes the task to send.
    fn request(
        &self,
        f: impl FnOnce(&mut MqttClient, Instant) -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        let result = f(&mut self.shared.client(), Instant::now());
        self.shared.emit();
        self.shared.wake.notify_one();
        result
    }

    /// Publishes a message. `user_properties` are sent with MQTT 5 and ignored with 3.1.1.
    pub fn publish(
        &self,
        topic: &str,
        qos: u8,
        retain: bool,
        payload: Vec<u8>,
        user_properties: &[(String, String)],
    ) -> Result<(), AppError> {
        self.request(|c, now| c.publish(topic, &payload, qos, retain, user_properties, now))
    }

    /// Subscribes. `user_properties` are sent with MQTT 5 and ignored with 3.1.1.
    pub fn subscribe(
        &self,
        filter: &str,
        qos: u8,
        user_properties: &[(String, String)],
    ) -> Result<(), AppError> {
        self.request(|c, now| c.subscribe(filter, qos, user_properties, now))
    }

    /// Unsubscribes. `user_properties` are sent with MQTT 5 and ignored with 3.1.1.
    pub fn unsubscribe(
        &self,
        filter: &str,
        user_properties: &[(String, String)],
    ) -> Result<(), AppError> {
        self.request(|c, now| c.unsubscribe(filter, user_properties, now))
    }
}

type TlsStream = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;

/// Opens TCP, then TLS. Errors are classified for the user.
async fn open(host: &str, port: u16, tls: Arc<ClientConfig>) -> Result<TlsStream, AppError> {
    let tcp = tokio::net::TcpStream::connect((host, port))
        .await
        .map_err(|e| failure_to_error(Failure::Other, e.to_string(), false))?;
    let _ = tcp.set_nodelay(true);
    let name = ServerName::try_from(host.to_owned())
        .map_err(|e| AppError::configuration(format!("Invalid endpoint: {e}")))?;
    tokio_rustls::TlsConnector::from(tls)
        .connect(name, tcp)
        .await
        .map_err(|e| failure_to_error(Failure::Tls, e.to_string(), false))
}

/// The connection's task: connect, then move bytes and run timers until the client is done.
async fn run(shared: Arc<Shared>, host: String, port: u16, tls: Arc<ClientConfig>) {
    let opened = match tokio::time::timeout(CONNECT_TIMEOUT, open(&host, port, tls)).await {
        Ok(result) => result,
        Err(_) => Err(failure_to_error(Failure::Timeout, String::new(), false)),
    };
    let stream = match opened {
        Ok(stream) => stream,
        Err(error) => {
            {
                let mut client = shared.client();
                client.transport_error(error);
                // A disconnect asked for while connecting ends here, without an error.
                client.transport_closed(None);
            }
            shared.emit();
            return;
        }
    };
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let (out, close, deadline) = {
            let mut client = shared.client();
            (
                client.take_outgoing(),
                client.should_close(),
                client.next_deadline(),
            )
        };
        shared.emit();
        if !out.is_empty() {
            if let Err(e) = writer.write_all(&out).await {
                shared.client().transport_closed(Some(&e.to_string()));
                shared.emit();
                return;
            }
        }
        if close {
            let _ = tokio::time::timeout(DISCONNECT_TIMEOUT, writer.shutdown()).await;
            shared.client().transport_closed(None);
            shared.emit();
            return;
        }
        let sleep = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            read = reader.read(&mut buf) => {
                let mut client = shared.client();
                match read {
                    Ok(0) => client.transport_closed(Some("closed by the broker")),
                    Ok(n) => client.handle_bytes(&buf[..n], Instant::now()),
                    Err(e) => client.transport_closed(Some(&e.to_string())),
                }
            }
            _ = shared.wake.notified() => {}
            _ = sleep => shared.client().poll(Instant::now()),
        }
    }
}

const POLICY_HINT: &str =
    "AWS IoT closes the connection without a reason when the certificate isn't \
ACTIVE, isn't attached to a policy that allows iot:Connect for this client ID, or another client \
connected with the same client ID.";

/// Trust anchors: the Amazon Root CAs (used by every AWS IoT endpoint) plus the Mozilla root
/// set, so custom-domain endpoints whose server certificate comes from another public CA work.
pub fn root_store() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let pem = iot_core::root_ca::ALL.concat();
    for cert in CertificateDer::pem_slice_iter(pem.as_bytes()).flatten() {
        // Bundled certificates are verified by a unit test; a failure here can't happen.
        let _ = roots.add(cert);
    }
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots
}

/// Builds the mutual-TLS client config. Fails early (before any network I/O) if the PEMs are
/// unreadable or the private key doesn't belong to the certificate.
pub fn build_tls_config(
    certificate_pem: &[u8],
    private_key_pem: &[u8],
) -> Result<Arc<ClientConfig>, AppError> {
    build_tls_config_with_roots(certificate_pem, private_key_pem, root_store())
}

/// [`build_tls_config`] with the given trust anchors (tests use a local CA).
pub fn build_tls_config_with_roots(
    certificate_pem: &[u8],
    private_key_pem: &[u8],
    roots: RootCertStore,
) -> Result<Arc<ClientConfig>, AppError> {
    let certs = CertificateDer::pem_slice_iter(certificate_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            AppError::authentication("Could not read the certificate").with_details(e.to_string())
        })?;
    if certs.is_empty() {
        return Err(AppError::authentication(
            "The certificate file has no CERTIFICATE block",
        ));
    }
    let key = PrivateKeyDer::from_pem_slice(private_key_pem).map_err(|e| match e {
        pem::Error::NoItemsFound => {
            AppError::authentication("The private key file has no PRIVATE KEY block")
        }
        e => AppError::authentication("Could not read the private key").with_details(e.to_string()),
    })?;

    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_client_auth_cert(certs, key)
        .map_err(|e| {
            AppError::authentication("The certificate and private key can't be used together")
                .with_details(e.to_string())
                .with_action(
                    "Make sure the private key is the one generated with this certificate.",
                )
        })?;
    Ok(Arc::new(config))
}

/// How opening the transport failed.
enum Failure {
    Tls,
    Timeout,
    Other,
}

fn failure_to_error(failure: Failure, details: String, was_connected: bool) -> AppError {
    match failure {
        Failure::Tls => AppError::authentication("TLS setup or handshake failed")
            .with_details(details)
            .with_action("Verify the certificate and private key are a matching pair and the certificate is registered with AWS IoT."),
        Failure::Timeout => AppError::network(format!(
            "Connection timed out after {} seconds",
            CONNECT_TIMEOUT.as_secs()
        )),
        Failure::Other => {
            let category = match categorize_message(&details) {
                ErrorCategory::Authentication => ErrorCategory::Authentication,
                _ => ErrorCategory::Network,
            };
            let message = if was_connected { "Connection lost" } else { "Connection failed" };
            let e = AppError::new(category, message).with_details(details);
            if category == ErrorCategory::Network {
                e.with_action(format!("Check your network connection. {POLICY_HINT}"))
            } else {
                e
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ConnectionConfig {
        ConnectionConfig {
            endpoint: "abc-ats.iot.us-east-1.amazonaws.com".into(),
            port: DEFAULT_PORT,
            client_id: "thing-1".into(),
            certificate_pem: vec![],
            private_key_pem: b"SECRET".to_vec(),
            version: MqttVersion::V5,
            clean_session: true,
            session_expiry_secs: None,
            last_will: None,
            user_properties: Vec::new(),
        }
    }

    #[test]
    fn config_validation() {
        assert!(config().validate().is_ok());
        let mut c = config();
        c.client_id = "bad id".into();
        assert_eq!(
            c.validate().unwrap_err().category,
            ErrorCategory::Configuration
        );
        let mut c = config();
        c.endpoint = "mqtts://x".into();
        assert!(c.validate().is_err());
        let mut c = config();
        c.port = 0;
        assert!(c.validate().is_err());
    }

    #[test]
    fn last_will_and_expiry_validation() {
        let mut c = config();
        c.last_will = Some(LastWill {
            topic: "status/+".into(),
            payload: vec![],
            qos: 1,
            retain: false,
            user_properties: Vec::new(),
        });
        assert!(c.validate().unwrap_err().message.contains("Last will"));
        c.last_will.as_mut().unwrap().topic = "status/offline".into();
        assert!(c.validate().is_ok());
        c.session_expiry_secs = Some(MAX_SESSION_EXPIRY_SECS + 1);
        assert!(c.validate().is_err());
    }

    #[test]
    fn connect_description_reflects_options() {
        let mut c = config();
        c.session_expiry_secs = Some(3600);
        c.clean_session = false;
        c.last_will = Some(LastWill {
            topic: "lwt".into(),
            payload: b"bye".to_vec(),
            qos: 0,
            retain: true,
            user_properties: Vec::new(),
        });
        let d = c.describe();
        assert!(d.contains("clean_start=false"));
        assert!(d.contains("session_expiry=3600s"));
        assert!(d.contains("will(topic=lwt qos=0 retain=true payload=bye)"));
        assert!(d.ends_with("(MQTT 5)"));

        c.version = MqttVersion::V311;
        let d = c.describe();
        assert!(d.contains("clean_session=false"));
        assert!(!d.contains("session_expiry"), "expiry is MQTT 5 only");
        assert!(d.ends_with("(MQTT 3.1.1)"));
    }

    #[test]
    fn config_debug_redacts_key() {
        assert!(!format!("{:?}", config()).contains("SECRET"));
    }

    /// A self-signed certificate and its private key (PEM).
    fn test_identity() -> (Vec<u8>, Vec<u8>) {
        let ck = rcgen::generate_simple_self_signed(vec!["device".into()]).unwrap();
        (
            ck.cert.pem().into_bytes(),
            ck.signing_key.serialize_pem().into_bytes(),
        )
    }

    #[test]
    fn tls_config_accepts_matching_pair() {
        let (cert, key) = test_identity();
        build_tls_config(&cert, &key).unwrap();
    }

    #[test]
    fn tls_config_rejects_mismatched_key() {
        let (cert, _) = test_identity();
        let (_, other_key) = test_identity();
        let err = build_tls_config(&cert, &other_key).unwrap_err();
        assert_eq!(err.category, ErrorCategory::Authentication);
    }

    #[test]
    fn root_store_has_amazon_and_public_roots() {
        assert!(root_store().len() > iot_core::root_ca::ALL.len());
    }

    #[test]
    fn unreachable_endpoint_reports_error() {
        for version in [MqttVersion::V5, MqttVersion::V311] {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let sink: EventSink = Arc::new(move |id, ev| {
                let _ = tx.send((id, ev));
            });
            let (cert, key) = test_identity();
            let mut c = config();
            c.endpoint = "nonexistent.invalid".into();
            c.certificate_pem = cert;
            c.private_key_pem = key;
            c.version = version;
            c.last_will = Some(LastWill {
                topic: "lwt".into(),
                payload: b"gone".to_vec(),
                qos: 1,
                retain: false,
                user_properties: Vec::new(),
            });
            let _conn = Connection::start(rt.handle(), 7, c, sink).unwrap();

            let deadline = std::time::Instant::now() + Duration::from_secs(40);
            loop {
                let (id, ev) = rx
                    .recv_timeout(deadline - std::time::Instant::now())
                    .expect("no terminal event");
                assert_eq!(id, 7);
                if let MqttEvent::State {
                    state: ConnectionState::Error,
                    error,
                } = ev
                {
                    assert!(error.is_some(), "{version:?}");
                    break;
                }
            }
        }
    }
}

/// End-to-end tests against a minimal in-process MQTT broker over TLS on localhost.
#[cfg(test)]
mod broker_tests {
    use super::*;
    use crate::broker::{self, Behavior};
    use std::sync::mpsc::{channel, Receiver};

    struct Session {
        rt: tokio::runtime::Runtime,
        conn: Connection,
        events: Receiver<(u64, MqttEvent)>,
        seen: Vec<MqttEvent>,
    }

    impl Session {
        /// Waits for an event matching `want`, keeping every event seen for later checks.
        fn wait_for(&mut self, what: &str, want: impl Fn(&MqttEvent) -> bool) -> MqttEvent {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            loop {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                let (id, ev) = self.events.recv_timeout(left).unwrap_or_else(|_| {
                    panic!("timed out waiting for {what}; saw {:#?}", self.seen)
                });
                assert_eq!(id, 42);
                self.seen.push(ev.clone());
                if want(&ev) {
                    return ev;
                }
            }
        }

        fn wait_state(&mut self, state: ConnectionState) -> Option<AppError> {
            match self.wait_for(
                state.label(),
                |e| matches!(e, MqttEvent::State { state: s, .. } if *s == state),
            ) {
                MqttEvent::State { error, .. } => error,
                _ => unreachable!(),
            }
        }

        fn wait_packet(&mut self, direction: Direction, kind: &str) -> PacketLogEntry {
            match self.wait_for(
                kind,
                |e| matches!(e, MqttEvent::Packet(p) if p.direction == direction && p.kind == kind),
            ) {
                MqttEvent::Packet(p) => p,
                _ => unreachable!(),
            }
        }

        fn wait_message(&mut self) -> ReceivedMessage {
            match self.wait_for("a message", |e| matches!(e, MqttEvent::Message(_))) {
                MqttEvent::Message(m) => m,
                _ => unreachable!(),
            }
        }
    }

    fn connect(version: MqttVersion, behavior: Behavior) -> Session {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (port, roots) = broker::start(&rt, behavior);

        let ck = rcgen::generate_simple_self_signed(vec!["device".into()]).unwrap();
        let (cert, key) = (
            ck.cert.pem().into_bytes(),
            ck.signing_key.serialize_pem().into_bytes(),
        );
        let tls = build_tls_config_with_roots(&cert, &key, roots).unwrap();
        let config = ConnectionConfig {
            endpoint: "localhost".into(),
            port,
            client_id: "device-1".into(),
            certificate_pem: cert,
            private_key_pem: key,
            version,
            clean_session: true,
            session_expiry_secs: (version == MqttVersion::V5).then_some(60),
            last_will: Some(LastWill {
                topic: "status/device-1".into(),
                payload: b"offline".to_vec(),
                qos: 1,
                retain: false,
                user_properties: vec![("reason".into(), "test".into())],
            }),
            user_properties: vec![("app".into(), "unit-test".into())],
        };
        let (tx, events) = channel();
        let sink: EventSink = Arc::new(move |id, ev| {
            let _ = tx.send((id, ev));
        });
        let conn = Connection::start_with_tls(rt.handle(), 42, config, tls, sink).unwrap();
        Session {
            rt,
            conn,
            events,
            seen: Vec::new(),
        }
    }

    #[test]
    fn publish_subscribe_and_disconnect_on_both_versions() {
        for version in [MqttVersion::V5, MqttVersion::V311] {
            let mut s = connect(version, Behavior::Accept);
            assert_eq!(s.conn.version, version);
            s.wait_state(ConnectionState::Connecting);
            let v5 = version == MqttVersion::V5;
            // MQTT 5 User Properties: sent where set, shown on what comes back. 3.1.1 has none.
            let props = vec![("source".to_owned(), "unit-test".to_owned())];
            let shows = |details: &str, pairs: &str| {
                assert_eq!(
                    details.contains(&format!("user_properties=[{pairs}]")),
                    v5,
                    "{version:?}: {details}"
                );
            };
            let connect = s.wait_packet(Direction::Sent, "CONNECT");
            assert!(
                connect.details.contains("client_id=device-1"),
                "{}",
                connect.details
            );
            shows(&connect.details, "app=unit-test");
            shows(&connect.details, "reason=test");
            let connack = s.wait_packet(Direction::Received, "CONNACK");
            shows(&connack.details, "broker=fake");
            s.wait_state(ConnectionState::Connected);

            s.conn.subscribe("sensors/#", 1, &props).unwrap();
            let sub = s.wait_packet(Direction::Sent, "SUBSCRIBE");
            assert!(
                sub.details.contains("filter=sensors/# qos=1"),
                "{}",
                sub.details
            );
            shows(&sub.details, "source=unit-test");
            s.wait_packet(Direction::Received, "SUBACK");

            s.conn
                .publish("sensors/1", 1, false, b"{\"t\":21}".to_vec(), &props)
                .unwrap();
            let sent = s.wait_packet(Direction::Sent, "PUBLISH");
            assert!(
                sent.details.contains("topic=sensors/1 qos=1"),
                "{}",
                sent.details
            );
            s.wait_packet(Direction::Received, "PUBACK");
            shows(&sent.details, "source=unit-test");
            let received = s.wait_packet(Direction::Received, "RECEIVE");
            assert!(
                received.details.contains("topic=sensors/1"),
                "{}",
                received.details
            );
            shows(&received.details, "source=unit-test");
            let msg = s.wait_message();
            assert_eq!(msg.topic, "sensors/1");
            assert_eq!(msg.user_properties, if v5 { props.clone() } else { vec![] });
            assert_eq!(msg.payload, b"{\"t\":21}");
            assert_eq!(msg.qos, 1);
            s.wait_packet(Direction::Sent, "PUBACK");

            s.conn
                .publish("sensors/2", 0, true, b"zero".to_vec(), &[])
                .unwrap();
            assert_eq!(s.wait_message().payload, b"zero");

            // AWS IoT Core supports QoS 0 and 1 only.
            let qos2 = s
                .conn
                .publish("sensors/3", 2, false, b"two".to_vec(), &[])
                .unwrap_err();
            assert!(qos2.message.contains("QoS 0 and 1"), "{}", qos2.message);

            let err = s
                .conn
                .publish("sensors/+", 0, false, vec![], &[])
                .unwrap_err();
            assert_eq!(err.category, ErrorCategory::Configuration);
            assert!(s.conn.subscribe("", 0, &[]).is_err());

            s.conn.unsubscribe("sensors/#", &[]).unwrap();
            let unsub = s.wait_packet(Direction::Sent, "UNSUBSCRIBE");
            assert!(
                unsub.details.contains("filter=sensors/#"),
                "{}",
                unsub.details
            );
            s.wait_packet(Direction::Received, "UNSUBACK");

            s.conn.disconnect();
            s.conn.disconnect(); // a second call is a no-op
            s.wait_state(ConnectionState::Disconnecting);
            s.wait_packet(Direction::Sent, "DISCONNECT");
            assert!(s.wait_state(ConnectionState::Disconnected).is_none());
            drop(s.rt);
        }
    }

    #[test]
    fn refused_connection_is_an_authentication_error() {
        for version in [MqttVersion::V5, MqttVersion::V311] {
            let mut s = connect(version, Behavior::Refuse);
            let err = s.wait_state(ConnectionState::Error).expect("error");
            assert_eq!(
                err.category,
                ErrorCategory::Authentication,
                "{version:?}: {err:?}"
            );
            assert!(err.message.contains("refused"), "{}", err.message);
        }
    }

    #[test]
    fn broker_ending_the_session_is_reported() {
        let mut s = connect(MqttVersion::V5, Behavior::KickAfterConnect);
        s.wait_state(ConnectionState::Connected);
        let err = s.wait_state(ConnectionState::Error).expect("error");
        assert!(
            err.message.contains("Broker closed the connection"),
            "{}",
            err.message
        );
        assert!(err.action.unwrap().contains("iot:Connect"));

        let mut s = connect(MqttVersion::V311, Behavior::KickAfterConnect);
        s.wait_state(ConnectionState::Connected);
        let err = s.wait_state(ConnectionState::Error).expect("error");
        assert_eq!(err.message, "Connection lost");
    }

    #[test]
    fn requests_after_the_connection_ends_fail() {
        let mut s = connect(MqttVersion::V311, Behavior::Refuse);
        s.wait_state(ConnectionState::Error);
        // The connection is gone: requests fail instead of panicking.
        assert!(s.conn.publish("a/b", 0, false, vec![], &[]).is_err());
        s.conn.disconnect();
        s.wait_state(ConnectionState::Disconnecting);
    }
}
