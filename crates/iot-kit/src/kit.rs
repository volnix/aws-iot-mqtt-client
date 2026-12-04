// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Connection kits: ready-to-use code and credentials that reproduce the app's current MQTT
//! session on a device, for C (FreeRTOS coreMQTT), Python (paho-mqtt), or MicroPython
//! (umqtt.simple). Each kit includes a README with install steps.
//!
//! The C kit works with coreMQTT v5 (MQTT 5, so session expiry and User Properties are sent)
//! and v2 (MQTT 3.1.1, so they're skipped). umqtt.simple speaks MQTT 3.1.1, so the MicroPython
//! kit lists MQTT 5 settings as comments. The Python kit uses them. No UI code here.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};

use iot_core::mqtt::{LastWill, MqttVersion};
use serde::{Deserialize, Serialize};

/// Amazon Root CA 1, which AWS IoT Core's ATS endpoints chain to.
pub const AMAZON_ROOT_CA1: &str = iot_core::root_ca::AMAZON_ROOT_CA1;

/// One subscription in the session, with the QoS and User Properties it was made with.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct KitSubscription {
    pub filter: String,
    pub qos: u8,
    pub user_properties: Vec<(String, String)>,
}

/// The session a kit reproduces. When read (for example from JavaScript), missing fields take
/// the [`Default`] values: port 8883, MQTT 5, clean session, 30 s keep-alive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct KitInput {
    pub endpoint: String,
    pub port: u16,
    pub client_id: String,
    pub version: MqttVersion,
    pub clean_session: bool,
    /// MQTT 5 only.
    pub session_expiry_secs: Option<u32>,
    pub keep_alive_secs: u16,
    pub last_will: Option<LastWill>,
    /// MQTT 5 CONNECT User Properties.
    pub user_properties: Vec<(String, String)>,
    pub subscriptions: Vec<KitSubscription>,
    pub certificate_pem: String,
    pub private_key_pem: String,
}

impl Default for KitInput {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            port: iot_core::mqtt::DEFAULT_PORT,
            client_id: String::new(),
            version: MqttVersion::V5,
            clean_session: true,
            session_expiry_secs: None,
            keep_alive_secs: iot_core::mqtt::KEEP_ALIVE.as_secs() as u16,
            last_will: None,
            user_properties: Vec::new(),
            subscriptions: Vec::new(),
            certificate_pem: String::new(),
            private_key_pem: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub enum Language {
    /// C for FreeRTOS, with coreMQTT.
    #[default]
    C,
    /// Python 3 with paho-mqtt.
    Python,
    /// MicroPython with umqtt.simple.
    MicroPython,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::C, Language::Python, Language::MicroPython];

    pub fn label(self) -> &'static str {
        match self {
            Language::C => "C (FreeRTOS)",
            Language::Python => "Python",
            Language::MicroPython => "MicroPython",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Language::C => "c-freertos",
            Language::Python => "python",
            Language::MicroPython => "micropython",
        }
    }
}

/// One file in a kit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitFile {
    pub name: String,
    pub contents: Vec<u8>,
    /// Holds the private key: saved readable only by the owner.
    pub secret: bool,
}

impl KitFile {
    fn text(name: &str, contents: String) -> Self {
        Self {
            name: name.to_owned(),
            contents: contents.into_bytes(),
            secret: false,
        }
    }

    /// The contents as text, for previews (binary files show a note instead).
    pub fn preview(&self) -> String {
        match std::str::from_utf8(&self.contents) {
            Ok(text) => text.to_owned(),
            Err(_) => format!("(binary, {} bytes)", self.contents.len()),
        }
    }
}

/// A folder name such as `aws-iot-kit-sensor-1-python`.
pub fn folder_name(input: &KitInput, language: Language) -> String {
    let client: String = input
        .client_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("aws-iot-kit-{client}-{}", language.slug())
}

/// The kit's files for `language`.
pub fn build(input: &KitInput, language: Language) -> Result<Vec<KitFile>, String> {
    let pem_files = || {
        vec![
            KitFile::text("AmazonRootCA1.pem", AMAZON_ROOT_CA1.to_owned()),
            KitFile::text("certificate.pem.crt", input.certificate_pem.clone()),
            KitFile {
                secret: true,
                ..KitFile::text("private.pem.key", input.private_key_pem.clone())
            },
        ]
    };
    let mut files = match language {
        Language::C => vec![
            KitFile {
                secret: true,
                ..KitFile::text("aws_iot_kit.h", c_header(input))
            },
            KitFile::text("aws_iot_kit.c", c_source(input)),
        ],
        Language::Python => {
            let mut files = vec![
                KitFile::text("connect.py", python_script(input)),
                KitFile::text("requirements.txt", "paho-mqtt>=2.0\n".to_owned()),
            ];
            files.extend(pem_files());
            files
        }
        Language::MicroPython => {
            let mut files = vec![KitFile::text("main.py", micropython_script(input))];
            // MicroPython's TLS takes DER bytes, so the PEM files are converted.
            let ca = der_certificate(AMAZON_ROOT_CA1)?;
            let cert = der_certificate(&input.certificate_pem)?;
            let key = PrivateKeyDer::from_pem_slice(input.private_key_pem.as_bytes())
                .map_err(|e| format!("Couldn't read the private key: {e}"))?;
            files.push(KitFile {
                name: "AmazonRootCA1.der".into(),
                contents: ca,
                secret: false,
            });
            files.push(KitFile {
                name: "certificate.der".into(),
                contents: cert,
                secret: false,
            });
            files.push(KitFile {
                name: "private.der".into(),
                contents: key.secret_der().to_vec(),
                secret: true,
            });
            files
        }
    };
    files.push(KitFile::text("README.md", readme(input, language)));
    Ok(files)
}

fn der_certificate(pem: &str) -> Result<Vec<u8>, String> {
    CertificateDer::from_pem_slice(pem.as_bytes())
        .map(|der| der.to_vec())
        .map_err(|e| format!("Couldn't read a certificate: {e}"))
}

/// Writes the kit to a new folder inside `parent` and returns its path. Files holding the
/// private key are readable only by the owner on macOS and Linux.
pub fn write(parent: &Path, input: &KitInput, language: Language) -> Result<PathBuf, String> {
    let files = build(input, language)?;
    let dir = parent.join(folder_name(input, language));
    fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    for file in &files {
        let path = dir.join(&file.name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if file.secret { 0o600 } else { 0o644 });
        }
        options
            .open(&path)
            .and_then(|mut f| f.write_all(&file.contents))
            .map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    }
    Ok(dir)
}

// ---------------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------------

/// Notes on MQTT 5 settings that an MQTT 3.1.1 kit can't send, one per line.
fn mqtt5_notes(input: &KitInput) -> Vec<String> {
    if input.version != MqttVersion::V5 {
        return Vec::new();
    }
    let mut notes = Vec::new();
    if let Some(secs) = input.session_expiry_secs {
        notes.push(format!("Session expiry: {secs} seconds"));
    }
    for (name, value) in &input.user_properties {
        notes.push(format!("CONNECT user property: {name}={value}"));
    }
    if let Some(w) = &input.last_will {
        for (name, value) in &w.user_properties {
            notes.push(format!("Last will user property: {name}={value}"));
        }
    }
    for s in &input.subscriptions {
        for (name, value) in &s.user_properties {
            notes.push(format!(
                "SUBSCRIBE {} user property: {name}={value}",
                s.filter
            ));
        }
    }
    notes
}

/// A string literal that's valid in both Python and C for printable ASCII, with escapes for
/// everything else (JSON's escapes are a common subset).
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
}

/// A C string literal: printable ASCII as is, anything else as octal escapes (so the bytes
/// are exact, UTF-8 included).
fn c_string(text: &str) -> String {
    let mut out = String::from("\"");
    for b in text.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}

/// A PEM as a multi-line C string literal, one line per PEM line.
fn c_pem(pem: &str) -> String {
    pem.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| format!("    \"{l}\\n\""))
        .collect::<Vec<_>>()
        .join(" \\\n")
}

fn c_qos(qos: u8) -> &'static str {
    match qos {
        0 => "MQTTQoS0",
        1 => "MQTTQoS1",
        _ => "MQTTQoS2",
    }
}

fn header_comment(input: &KitInput, prefix: &str) -> String {
    format!(
        "{prefix} Generated by AWS IoT MQTT Client {} from a session to {} as {}.\n",
        env!("CARGO_PKG_VERSION"),
        input.endpoint,
        input.client_id
    )
}

// ---------------------------------------------------------------------------------------------
// C (FreeRTOS coreMQTT)
// ---------------------------------------------------------------------------------------------

fn c_header(input: &KitInput) -> String {
    let mut h = String::new();
    h.push_str("/*\n");
    h.push_str(&header_comment(input, " *"));
    h.push_str(
        " *\n * This file contains the device's private key. Keep it out of source control. In\n \
         * production, keep the key in a secure element or use corePKCS11 instead of compiling\n \
         * it in.\n */\n\n",
    );
    h.push_str("#ifndef AWS_IOT_KIT_H\n#define AWS_IOT_KIT_H\n\n");
    h.push_str("#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n\n");
    h.push_str("#include \"core_mqtt.h\"\n\n");
    h.push_str(&format!(
        "#define AWS_IOT_KIT_ENDPOINT              {}\n",
        c_string(&input.endpoint)
    ));
    h.push_str(&format!(
        "#define AWS_IOT_KIT_PORT                  {}U\n",
        input.port
    ));
    h.push_str(&format!(
        "#define AWS_IOT_KIT_CLIENT_ID             {}\n",
        c_string(&input.client_id)
    ));
    h.push_str(&format!(
        "#define AWS_IOT_KIT_KEEP_ALIVE_SECONDS    {}U\n",
        input.keep_alive_secs
    ));
    h.push_str(&format!(
        "#define AWS_IOT_KIT_CLEAN_SESSION         {}\n",
        input.clean_session
    ));
    if input.port == 443 {
        h.push_str(
            "/* AWS IoT accepts MQTT on port 443 only with this ALPN protocol; set it in the\n * \
             TLS transport. */\n#define AWS_IOT_KIT_ALPN                  \"x-amzn-mqtt-ca\"\n",
        );
    }
    h.push_str("\n/* Credentials, as PEM strings. */\n");
    for (name, pem) in [
        ("AWS_IOT_KIT_ROOT_CA_PEM", AMAZON_ROOT_CA1),
        (
            "AWS_IOT_KIT_CERTIFICATE_PEM",
            input.certificate_pem.as_str(),
        ),
        (
            "AWS_IOT_KIT_PRIVATE_KEY_PEM",
            input.private_key_pem.as_str(),
        ),
    ] {
        h.push_str(&format!("#define {name} \\\n{}\n\n", c_pem(pem)));
    }
    h.push_str(
        "/* The same values under the names the FreeRTOS coreMQTT demos use (demo_config.h). */\n",
    );
    for (demo, ours) in [
        ("democonfigMQTT_BROKER_ENDPOINT", "AWS_IOT_KIT_ENDPOINT"),
        ("democonfigMQTT_BROKER_PORT", "AWS_IOT_KIT_PORT"),
        ("democonfigCLIENT_IDENTIFIER", "AWS_IOT_KIT_CLIENT_ID"),
        ("democonfigROOT_CA_PEM", "AWS_IOT_KIT_ROOT_CA_PEM"),
        (
            "democonfigCLIENT_CERTIFICATE_PEM",
            "AWS_IOT_KIT_CERTIFICATE_PEM",
        ),
        (
            "democonfigCLIENT_PRIVATE_KEY_PEM",
            "AWS_IOT_KIT_PRIVATE_KEY_PEM",
        ),
    ] {
        h.push_str(&format!(
            "#ifndef {demo}\n    #define {demo} {ours}\n#endif\n"
        ));
    }
    let notes = mqtt5_notes(input);
    if !notes.is_empty() {
        h.push_str(
            "\n/* MQTT 5 settings from the session. aws_iot_kit.c sends them with coreMQTT v5;\n * \
             coreMQTT v2 speaks MQTT 3.1.1, so it skips them:\n",
        );
        for note in notes {
            h.push_str(&format!(" *   {note}\n"));
        }
        h.push_str(" */\n");
    }
    h.push_str(&format!(
        "\n#define AWS_IOT_KIT_SUBSCRIPTION_COUNT    {}U\n\n",
        input.subscriptions.len()
    ));
    if !input.subscriptions.is_empty() {
        h.push_str("/* The session's subscriptions, in the order they were made. */\n");
        h.push_str(
            "extern const MQTTSubscribeInfo_t awsIotKitSubscriptions[ AWS_IOT_KIT_SUBSCRIPTION_COUNT ];\n\n",
        );
    }
    h.push_str(
        "/* Fills in the client ID, keep-alive, and clean-session flag. */\n\
         void awsIotKitGetConnectInfo( MQTTConnectInfo_t * pConnectInfo );\n\n\
         /* The last will, or NULL if the session had none. */\n\
         const MQTTPublishInfo_t * awsIotKitGetWillInfo( void );\n\n\
         /* MQTT_Connect with the session's settings, on a context whose TLS connection is up. */\n\
         MQTTStatus_t awsIotKitConnect( MQTTContext_t * pContext,\n\
         \x20                              uint32_t timeoutMs,\n\
         \x20                              bool * pSessionPresent );\n\n\
         /* Subscribes to every topic filter in the session (MQTTSuccess if there are none). */\n\
         MQTTStatus_t awsIotKitSubscribeAll( MQTTContext_t * pContext );\n\n\
         #endif /* AWS_IOT_KIT_H */\n",
    );
    h
}

/// Bytes a properties buffer needs for these User Properties, plus optional extras.
fn props_size(props: &[(String, String)], extra: usize) -> usize {
    let users: usize = props.iter().map(|(k, v)| 5 + k.len() + v.len()).sum();
    (users + extra + 16).next_multiple_of(16)
}

/// C statements that add each User Property to `builder`, stopping at the first failure.
fn c_add_props(builder: &str, props: &[(String, String)], indent: &str) -> String {
    props
        .iter()
        .map(|(k, v)| {
            format!(
                "{indent}if( xStatus == MQTTSuccess )\n{indent}{{\n{indent}    xStatus = prvAddUserProperty( {builder}, {}, {} );\n{indent}}}\n",
                c_string(k),
                c_string(v)
            )
        })
        .collect()
}

fn c_source(input: &KitInput) -> String {
    let v5 = input.version == MqttVersion::V5;
    let will_props: &[(String, String)] = input
        .last_will
        .as_ref()
        .map_or(&[], |w| w.user_properties.as_slice());
    let connect_props =
        v5 && (input.session_expiry_secs.is_some() || !input.user_properties.is_empty());
    let will_has_props = v5 && !will_props.is_empty();
    let subscribe_props = v5
        && input
            .subscriptions
            .iter()
            .any(|s| !s.user_properties.is_empty());
    let any_user_props =
        (v5 && !input.user_properties.is_empty()) || will_has_props || subscribe_props;

    let mut c = String::from("/*\n");
    c.push_str(&header_comment(input, " *"));
    c.push_str(
        " *\n * Works with coreMQTT v5 (MQTT 5: session expiry and User Properties are sent) and\n \
         * v2 (MQTT 3.1.1: they're skipped).\n */\n\n\
         #include <string.h>\n\n#include \"aws_iot_kit.h\"\n\n\
         /* Only coreMQTT v5 defines MQTT_PROP_NO_VALIDATE. */\n\
         #ifdef MQTT_PROP_NO_VALIDATE\n    #define AWS_IOT_KIT_MQTT5    1\n#else\n    #define AWS_IOT_KIT_MQTT5    0\n#endif\n\n",
    );
    if !input.subscriptions.is_empty() {
        c.push_str(
            "const MQTTSubscribeInfo_t awsIotKitSubscriptions[ AWS_IOT_KIT_SUBSCRIPTION_COUNT ] =\n{\n",
        );
        for s in &input.subscriptions {
            let filter = c_string(&s.filter);
            c.push_str(&format!(
                "    {{ .qos = {}, .pTopicFilter = {filter}, .topicFilterLength = sizeof( {filter} ) - 1U }},\n",
                c_qos(s.qos)
            ));
        }
        c.push_str("};\n\n");
    }
    if any_user_props {
        c.push_str(
            "#if AWS_IOT_KIT_MQTT5\n\
             static MQTTStatus_t prvAddUserProperty( MQTTPropBuilder_t * pBuilder,\n\
             \x20                                       const char * pKey,\n\
             \x20                                       const char * pValue )\n{\n\
             \x20   MQTTUserProperty_t xProperty =\n    {\n\
             \x20       .pKey = pKey,\n\
             \x20       .keyLength = strlen( pKey ),\n\
             \x20       .pValue = pValue,\n\
             \x20       .valueLength = strlen( pValue )\n\
             \x20   };\n\n\
             \x20   return MQTTPropAdd_UserProp( pBuilder, &xProperty, MQTT_PROP_NO_VALIDATE );\n\
             }\n#endif\n\n",
        );
    }
    c.push_str(
        "void awsIotKitGetConnectInfo( MQTTConnectInfo_t * pConnectInfo )\n{\n\
         \x20   ( void ) memset( pConnectInfo, 0x00, sizeof( *pConnectInfo ) );\n\
         \x20   pConnectInfo->cleanSession = AWS_IOT_KIT_CLEAN_SESSION;\n\
         \x20   pConnectInfo->keepAliveSeconds = AWS_IOT_KIT_KEEP_ALIVE_SECONDS;\n\
         \x20   pConnectInfo->pClientIdentifier = AWS_IOT_KIT_CLIENT_ID;\n\
         \x20   pConnectInfo->clientIdentifierLength = sizeof( AWS_IOT_KIT_CLIENT_ID ) - 1U;\n\
         }\n\n",
    );
    match &input.last_will {
        Some(w) => {
            let topic = c_string(&w.topic);
            let payload = c_string(&String::from_utf8_lossy(&w.payload));
            c.push_str(&format!(
                "static const MQTTPublishInfo_t xWillInfo =\n{{\n\
                 \x20   .qos = {},\n\
                 \x20   .retain = {},\n\
                 \x20   .dup = false,\n\
                 \x20   .pTopicName = {topic},\n\
                 \x20   .topicNameLength = sizeof( {topic} ) - 1U,\n\
                 \x20   .pPayload = {payload},\n\
                 \x20   .payloadLength = sizeof( {payload} ) - 1U\n\
                 }};\n\n\
                 const MQTTPublishInfo_t * awsIotKitGetWillInfo( void )\n{{\n\
                 \x20   return &xWillInfo;\n}}\n\n",
                c_qos(w.qos),
                w.retain
            ));
        }
        None => c.push_str(
            "const MQTTPublishInfo_t * awsIotKitGetWillInfo( void )\n{\n    return NULL;\n}\n\n",
        ),
    }

    // Connect, with the CONNECT and will properties on coreMQTT v5.
    c.push_str(
        "MQTTStatus_t awsIotKitConnect( MQTTContext_t * pContext,\n\
         \x20                              uint32_t timeoutMs,\n\
         \x20                              bool * pSessionPresent )\n{\n\
         \x20   MQTTConnectInfo_t xConnectInfo;\n\n\
         \x20   awsIotKitGetConnectInfo( &xConnectInfo );\n\n\
         #if AWS_IOT_KIT_MQTT5\n",
    );
    if connect_props || will_has_props {
        c.push_str("    MQTTStatus_t xStatus = MQTTSuccess;\n");
    }
    if connect_props {
        let size = props_size(&input.user_properties, 5);
        c.push_str(&format!(
            "    static uint8_t ucConnectProperties[ {size} ];\n\
             \x20   MQTTPropBuilder_t xConnectProperties;\n\n\
             \x20   xStatus = MQTTPropertyBuilder_Init( &xConnectProperties, ucConnectProperties, sizeof( ucConnectProperties ) );\n"
        ));
        if let Some(secs) = input.session_expiry_secs {
            c.push_str(&format!(
                "    if( xStatus == MQTTSuccess )\n    {{\n        xStatus = MQTTPropAdd_SessionExpiry( &xConnectProperties, {secs}U, MQTT_PROP_NO_VALIDATE );\n    }}\n"
            ));
        }
        c.push_str(&c_add_props(
            "&xConnectProperties",
            &input.user_properties,
            "    ",
        ));
        c.push('\n');
    }
    if will_has_props {
        let size = props_size(will_props, 0);
        c.push_str(&format!(
            "    static uint8_t ucWillProperties[ {size} ];\n\
             \x20   MQTTPropBuilder_t xWillProperties;\n\n\
             \x20   if( xStatus == MQTTSuccess )\n    {{\n\
             \x20       xStatus = MQTTPropertyBuilder_Init( &xWillProperties, ucWillProperties, sizeof( ucWillProperties ) );\n    }}\n"
        ));
        c.push_str(&c_add_props("&xWillProperties", will_props, "    "));
        c.push('\n');
    }
    if connect_props || will_has_props {
        c.push_str("    if( xStatus != MQTTSuccess )\n    {\n        return xStatus;\n    }\n\n");
    }
    c.push_str(&format!(
        "    return MQTT_Connect( pContext, &xConnectInfo, awsIotKitGetWillInfo(), timeoutMs, pSessionPresent,\n\
         \x20                        {}, {} );\n\
         #else\n\
         \x20   return MQTT_Connect( pContext, &xConnectInfo, awsIotKitGetWillInfo(), timeoutMs, pSessionPresent );\n\
         #endif\n}}\n\n",
        if connect_props { "&xConnectProperties" } else { "NULL" },
        if will_has_props { "&xWillProperties" } else { "NULL" },
    ));

    // Subscribe: one SUBSCRIBE per topic filter, as in the session, each with its own properties.
    if input.subscriptions.is_empty() {
        c.push_str(
            "MQTTStatus_t awsIotKitSubscribeAll( MQTTContext_t * pContext )\n{\n\
             \x20   ( void ) pContext;\n\n    return MQTTSuccess;\n}\n",
        );
        return c;
    }
    c.push_str("static MQTTStatus_t prvSubscribe( MQTTContext_t * pContext,\n                                 size_t index )\n{\n#if AWS_IOT_KIT_MQTT5\n");
    if subscribe_props {
        let size = input
            .subscriptions
            .iter()
            .map(|s| props_size(&s.user_properties, 0))
            .max()
            .unwrap_or(16);
        c.push_str(&format!(
            "    static uint8_t ucProperties[ {size} ];\n\
             \x20   MQTTPropBuilder_t xProperties;\n\
             \x20   MQTTPropBuilder_t * pProperties = NULL;\n\
             \x20   MQTTStatus_t xStatus = MQTTPropertyBuilder_Init( &xProperties, ucProperties, sizeof( ucProperties ) );\n\n\
             \x20   switch( index )\n    {{\n"
        ));
        for (i, s) in input.subscriptions.iter().enumerate() {
            if s.user_properties.is_empty() {
                continue;
            }
            c.push_str(&format!(
                "        case {i}U: /* {} */\n            pProperties = &xProperties;\n",
                s.filter.replace("*/", "* /")
            ));
            c.push_str(&c_add_props(
                "&xProperties",
                &s.user_properties,
                "            ",
            ));
            c.push_str("            break;\n\n");
        }
        c.push_str(
            "        default:\n            break;\n    }\n\n\
             \x20   if( xStatus != MQTTSuccess )\n    {\n        return xStatus;\n    }\n\n\
             \x20   return MQTT_Subscribe( pContext, &awsIotKitSubscriptions[ index ], 1U,\n\
             \x20                          MQTT_GetPacketId( pContext ), pProperties );\n",
        );
    } else {
        c.push_str(
            "    return MQTT_Subscribe( pContext, &awsIotKitSubscriptions[ index ], 1U,\n\
             \x20                          MQTT_GetPacketId( pContext ), NULL );\n",
        );
    }
    c.push_str(
        "#else\n\
         \x20   return MQTT_Subscribe( pContext, &awsIotKitSubscriptions[ index ], 1U,\n\
         \x20                          MQTT_GetPacketId( pContext ) );\n\
         #endif\n}\n\n\
         MQTTStatus_t awsIotKitSubscribeAll( MQTTContext_t * pContext )\n{\n\
         \x20   MQTTStatus_t xStatus = MQTTSuccess;\n\
         \x20   size_t i;\n\n\
         \x20   for( i = 0U; ( i < AWS_IOT_KIT_SUBSCRIPTION_COUNT ) && ( xStatus == MQTTSuccess ); i++ )\n    {\n\
         \x20       xStatus = prvSubscribe( pContext, i );\n    }\n\n\
         \x20   return xStatus;\n}\n",
    );
    c
}

// ---------------------------------------------------------------------------------------------
// Python (paho-mqtt)
// ---------------------------------------------------------------------------------------------

fn python_pairs(pairs: &[(String, String)]) -> String {
    let items: Vec<String> = pairs
        .iter()
        .map(|(k, v)| format!("({}, {})", quoted(k), quoted(v)))
        .collect();
    format!("[{}]", items.join(", "))
}

fn python_script(input: &KitInput) -> String {
    let v5 = input.version == MqttVersion::V5;
    let mut py = String::new();
    py.push_str(&format!(
        "\"\"\"Connects to AWS IoT Core the way the AWS IoT MQTT Client session did, subscribes,\n\
         and prints every message received. Run: python connect.py\n\n{}\"\"\"\n",
        header_comment(input, "").trim_start()
    ));
    py.push_str("\nimport ssl\nfrom pathlib import Path\n\nimport paho.mqtt.client as mqtt\n");
    if v5 {
        py.push_str(
            "from paho.mqtt.packettypes import PacketTypes\nfrom paho.mqtt.properties import Properties\n",
        );
    }
    py.push_str("\nHERE = Path(__file__).resolve().parent\n\n");
    py.push_str(&format!("ENDPOINT = {}\n", quoted(&input.endpoint)));
    py.push_str(&format!("PORT = {}\n", input.port));
    py.push_str(&format!("CLIENT_ID = {}\n", quoted(&input.client_id)));
    py.push_str(&format!("KEEP_ALIVE = {}\n", input.keep_alive_secs));
    py.push_str(&format!(
        "CLEAN_SESSION = {}\n",
        if input.clean_session { "True" } else { "False" }
    ));
    if v5 {
        py.push_str(&format!(
            "SESSION_EXPIRY = {}  # seconds; None = ends with the connection\n",
            input
                .session_expiry_secs
                .map_or("None".to_owned(), |s| s.to_string())
        ));
        py.push_str(&format!(
            "CONNECT_USER_PROPERTIES = {}\n",
            python_pairs(&input.user_properties)
        ));
    }
    match &input.last_will {
        Some(w) => {
            py.push_str(&format!(
                "WILL = {{\"topic\": {}, \"payload\": {}, \"qos\": {}, \"retain\": {}",
                quoted(&w.topic),
                quoted(&String::from_utf8_lossy(&w.payload)),
                w.qos,
                if w.retain { "True" } else { "False" }
            ));
            if v5 {
                py.push_str(&format!(
                    ", \"user_properties\": {}",
                    python_pairs(&w.user_properties)
                ));
            }
            py.push_str("}\n");
        }
        None => py.push_str("WILL = None\n"),
    }
    py.push_str("# (topic filter, QoS, user properties)\nSUBSCRIPTIONS = [\n");
    for s in &input.subscriptions {
        py.push_str(&format!(
            "    ({}, {}, {}),\n",
            quoted(&s.filter),
            s.qos,
            python_pairs(&s.user_properties)
        ));
    }
    py.push_str("]\n\n");

    if v5 {
        py.push_str(
            "\ndef properties(packet_type, user_properties=(), **values):\n\
             \x20   \"\"\"MQTT 5 properties for a packet, or None if there are none.\"\"\"\n\
             \x20   values = {name: value for name, value in values.items() if value is not None}\n\
             \x20   if not values and not user_properties:\n\
             \x20       return None\n\
             \x20   props = Properties(packet_type)\n\
             \x20   for name, value in values.items():\n\
             \x20       setattr(props, name, value)\n\
             \x20   if user_properties:\n\
             \x20       props.UserProperty = list(user_properties)\n\
             \x20   return props\n\n",
        );
    }
    py.push_str(
        "\ndef on_connect(client, userdata, flags, reason_code, props):\n\
         \x20   if reason_code.is_failure:\n\
         \x20       print(f\"Connection refused: {reason_code}\")\n\
         \x20       return\n\
         \x20   print(f\"Connected to {ENDPOINT} as {CLIENT_ID}\")\n\
         \x20   for topic, qos, user_properties in SUBSCRIPTIONS:\n",
    );
    if v5 {
        py.push_str(
            "        sub_props = properties(PacketTypes.SUBSCRIBE, user_properties)\n\
             \x20       client.subscribe(topic, qos=qos, properties=sub_props)\n",
        );
    } else {
        py.push_str("        client.subscribe(topic, qos=qos)\n");
    }
    py.push_str("        print(f\"Subscribed to {topic} (QoS {qos})\")\n\n");
    py.push_str(
        "\ndef on_message(client, userdata, message):\n\
         \x20   print(f\"{message.topic}: {message.payload.decode(errors='replace')}\")\n\n\n\
         def main():\n",
    );
    if v5 {
        py.push_str(
            "    client = mqtt.Client(\n\
             \x20       mqtt.CallbackAPIVersion.VERSION2, client_id=CLIENT_ID, protocol=mqtt.MQTTv5\n\
             \x20   )\n",
        );
    } else {
        py.push_str(
            "    client = mqtt.Client(\n\
             \x20       mqtt.CallbackAPIVersion.VERSION2,\n\
             \x20       client_id=CLIENT_ID,\n\
             \x20       protocol=mqtt.MQTTv311,\n\
             \x20       clean_session=CLEAN_SESSION,\n\
             \x20   )\n",
        );
    }
    py.push_str(
        "    context = ssl.create_default_context(cafile=str(HERE / \"AmazonRootCA1.pem\"))\n\
         \x20   context.load_cert_chain(\n\
         \x20       certfile=str(HERE / \"certificate.pem.crt\"), keyfile=str(HERE / \"private.pem.key\")\n\
         \x20   )\n\
         \x20   if PORT == 443:\n\
         \x20       # AWS IoT accepts MQTT on port 443 only with this ALPN protocol.\n\
         \x20       context.set_alpn_protocols([\"x-amzn-mqtt-ca\"])\n\
         \x20   client.tls_set_context(context)\n\
         \x20   if WILL:\n",
    );
    if v5 {
        py.push_str(
            "        will_props = properties(PacketTypes.WILLMESSAGE, WILL[\"user_properties\"])\n\
             \x20       client.will_set(\n\
             \x20           WILL[\"topic\"], WILL[\"payload\"], WILL[\"qos\"], WILL[\"retain\"], properties=will_props\n\
             \x20       )\n",
        );
    } else {
        py.push_str(
            "        client.will_set(WILL[\"topic\"], WILL[\"payload\"], WILL[\"qos\"], WILL[\"retain\"])\n",
        );
    }
    py.push_str("    client.on_connect = on_connect\n    client.on_message = on_message\n");
    if v5 {
        py.push_str(
            "    connect_props = properties(\n\
             \x20       PacketTypes.CONNECT, CONNECT_USER_PROPERTIES, SessionExpiryInterval=SESSION_EXPIRY\n\
             \x20   )\n\
             \x20   client.connect(\n\
             \x20       ENDPOINT, PORT, keepalive=KEEP_ALIVE, clean_start=CLEAN_SESSION, properties=connect_props\n\
             \x20   )\n",
        );
    } else {
        py.push_str("    client.connect(ENDPOINT, PORT, keepalive=KEEP_ALIVE)\n");
    }
    py.push_str("    client.loop_forever()\n\n\nif __name__ == \"__main__\":\n    main()\n");
    py
}

// ---------------------------------------------------------------------------------------------
// MicroPython (umqtt.simple)
// ---------------------------------------------------------------------------------------------

fn micropython_script(input: &KitInput) -> String {
    let mut py = String::new();
    py.push_str(&format!(
        "\"\"\"Connects to AWS IoT Core the way the AWS IoT MQTT Client session did, subscribes,\n\
         and prints every message received. Copy this and the .der files to the board.\n\n{}\"\"\"\n",
        header_comment(input, "").trim_start()
    ));
    py.push_str("\nimport ssl\nimport time\n\nfrom umqtt.simple import MQTTClient\n\n");
    py.push_str(&format!("ENDPOINT = {}\n", quoted(&input.endpoint)));
    // umqtt.simple can't set the ALPN protocol port 443 needs, so the kit uses 8883.
    let port = if input.port == 443 { 8883 } else { input.port };
    py.push_str(&format!("PORT = {port}\n"));
    py.push_str(&format!("CLIENT_ID = {}\n", quoted(&input.client_id)));
    py.push_str(&format!("KEEP_ALIVE = {}\n", input.keep_alive_secs));
    py.push_str(&format!(
        "CLEAN_SESSION = {}\n",
        if input.clean_session { "True" } else { "False" }
    ));
    match &input.last_will {
        Some(w) => py.push_str(&format!(
            "WILL = ({}, {}, {}, {})  # topic, payload, QoS, retain\n",
            quoted(&w.topic),
            quoted(&String::from_utf8_lossy(&w.payload)),
            w.qos.min(1),
            if w.retain { "True" } else { "False" }
        )),
        None => py.push_str("WILL = None\n"),
    }
    py.push_str("# (topic filter, QoS); umqtt.simple supports QoS 0 and 1.\nSUBSCRIPTIONS = [\n");
    for s in &input.subscriptions {
        py.push_str(&format!("    ({}, {}),\n", quoted(&s.filter), s.qos.min(1)));
    }
    py.push_str("]\n");
    let notes = mqtt5_notes(input);
    if !notes.is_empty() {
        py.push_str(
            "\n# MQTT 5 settings from the session. umqtt.simple speaks MQTT 3.1.1, so they aren't\n\
             # sent; they're listed for reference:\n",
        );
        for note in notes {
            py.push_str(&format!("#   {note}\n"));
        }
    }
    py.push_str(
        "\n\ndef read(name):\n\
         \x20   with open(name, \"rb\") as f:\n\
         \x20       return f.read()\n\n\n\
         def on_message(topic, message):\n\
         \x20   print(topic.decode(), message.decode())\n\n\n\
         def main():\n\
         \x20   # TLS checks the certificate dates, so the clock has to be right.\n\
         \x20   try:\n\
         \x20       import ntptime\n\n\
         \x20       ntptime.settime()\n\
         \x20   except Exception as e:\n\
         \x20       print(\"Couldn't set the time:\", e)\n\n\
         \x20   context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)\n\
         \x20   context.verify_mode = ssl.CERT_REQUIRED\n\
         \x20   context.load_verify_locations(cadata=read(\"AmazonRootCA1.der\"))\n\
         \x20   context.load_cert_chain(read(\"certificate.der\"), read(\"private.der\"))\n\n\
         \x20   client = MQTTClient(CLIENT_ID, ENDPOINT, port=PORT, keepalive=KEEP_ALIVE, ssl=context)\n\
         \x20   if WILL:\n\
         \x20       topic, payload, qos, retain = WILL\n\
         \x20       client.set_last_will(topic, payload, retain=retain, qos=qos)\n\
         \x20   client.set_callback(on_message)\n\
         \x20   client.connect(clean_session=CLEAN_SESSION)\n\
         \x20   print(\"Connected to\", ENDPOINT, \"as\", CLIENT_ID)\n\
         \x20   for topic, qos in SUBSCRIPTIONS:\n\
         \x20       client.subscribe(topic, qos)\n\
         \x20       print(\"Subscribed to\", topic)\n\n\
         \x20   # umqtt.simple doesn't send keep-alive pings itself.\n\
         \x20   last_ping = time.time()\n\
         \x20   while True:\n\
         \x20       client.check_msg()\n\
         \x20       if time.time() - last_ping >= KEEP_ALIVE // 2:\n\
         \x20           client.ping()\n\
         \x20           last_ping = time.time()\n\
         \x20       time.sleep(0.1)\n\n\n\
         main()\n",
    );
    py
}

// ---------------------------------------------------------------------------------------------
// README
// ---------------------------------------------------------------------------------------------

fn readme(input: &KitInput, language: Language) -> String {
    let mut md = format!(
        "# AWS IoT connection kit ({})\n\n\
         Generated by AWS IoT MQTT Client {} from a session to `{}` as `{}`.\n\n",
        language.label(),
        env!("CARGO_PKG_VERSION"),
        input.endpoint,
        input.client_id
    );
    md.push_str(
        "> **This kit contains the device's private key.** Keep it private, and don't commit it\n\
         > to source control. Anyone with it can connect as this device.\n\n\
         AWS IoT allows one connection per client ID, so connecting with this kit disconnects any\n\
         other client using the same ID, including AWS IoT MQTT Client.\n\n",
    );
    md.push_str("## What's in the session\n\n");
    md.push_str(&format!(
        "- Endpoint: `{}`, port {}\n",
        input.endpoint, input.port
    ));
    md.push_str(&format!("- Client ID: `{}`\n", input.client_id));
    md.push_str(&format!(
        "- {} (the kit uses {})\n",
        input.version.label(),
        match (language, input.version) {
            (Language::Python, MqttVersion::V5) => "MQTT 5",
            (Language::C, _) => "MQTT 5 with coreMQTT v5, MQTT 3.1.1 with v2",
            _ => "MQTT 3.1.1",
        }
    ));
    md.push_str(&format!(
        "- Keep-alive {} s, clean session {}\n",
        input.keep_alive_secs, input.clean_session
    ));
    if let Some(w) = &input.last_will {
        md.push_str(&format!("- Last will on `{}` (QoS {})\n", w.topic, w.qos));
    }
    if input.subscriptions.is_empty() {
        md.push_str("- No subscriptions\n");
    }
    for s in &input.subscriptions {
        md.push_str(&format!("- Subscribes to `{}` (QoS {})\n", s.filter, s.qos));
    }
    let notes = mqtt5_notes(input);
    if !notes.is_empty() && language != Language::Python {
        md.push_str(match language {
            Language::C => {
                "\nThese MQTT 5 settings are sent with coreMQTT v5. coreMQTT v2 speaks MQTT 3.1.1, \
                 so it skips them:\n\n"
            }
            _ => {
                "\numqtt.simple speaks MQTT 3.1.1, so these MQTT 5 settings are listed in the code \
                 as comments but not sent:\n\n"
            }
        });
        for note in notes {
            md.push_str(&format!("- {note}\n"));
        }
    }
    md.push('\n');
    md.push_str(match language {
        Language::C => C_STEPS,
        Language::Python => PYTHON_STEPS,
        Language::MicroPython => MICROPYTHON_STEPS,
    });
    md
}

const C_STEPS: &str = r#"## Use it in a FreeRTOS project

1. Add [coreMQTT](https://github.com/FreeRTOS/coreMQTT) to the project, plus a TLS transport.
   The FreeRTOS coreMQTT demos include transports for FreeRTOS-Plus-TCP with mbedTLS, and most
   vendor SDKs ship one. The kit works with coreMQTT v5, which speaks MQTT 5 and sends the
   session's MQTT 5 settings, and with v2 (MQTT 3.1.1), which skips them.
2. Copy `aws_iot_kit.h` and `aws_iot_kit.c` into the project and add `aws_iot_kit.c` to the
   build (for CMake, `target_sources(app PRIVATE aws_iot_kit.c)`).
3. Give the TLS transport the credentials: `AWS_IOT_KIT_ROOT_CA_PEM`,
   `AWS_IOT_KIT_CERTIFICATE_PEM`, and `AWS_IOT_KIT_PRIVATE_KEY_PEM`. Their sizes are
   `sizeof( AWS_IOT_KIT_ROOT_CA_PEM )` and so on. If you started from a FreeRTOS coreMQTT demo,
   the `democonfig...` names it uses are already defined.
4. Connect TLS to `AWS_IOT_KIT_ENDPOINT` on `AWS_IOT_KIT_PORT`, call `MQTT_Init` as usual, then:

   ```c
   bool sessionPresent = false;
   MQTTStatus_t status = awsIotKitConnect( &mqttContext, 5000U, &sessionPresent );

   if( status == MQTTSuccess )
   {
       status = awsIotKitSubscribeAll( &mqttContext );
   }
   ```

5. Call `MQTT_ProcessLoop` regularly, as in the coreMQTT demos, to receive messages and keep
   the connection alive.

The private key is compiled in for convenience. For production, keep it in a secure element
or use [corePKCS11](https://github.com/FreeRTOS/corePKCS11).
"#;

const PYTHON_STEPS: &str = r#"## Run it

Needs Python 3.8 or later.

```sh
python3 -m venv .venv
source .venv/bin/activate        # Windows: .venv\Scripts\activate
pip install -r requirements.txt
python connect.py
```

It connects, subscribes, and prints each message. Press Ctrl+C to stop. To publish, add
`client.publish("topic", "payload", qos=1)` in `on_connect`, or anywhere after connecting.
"#;

const MICROPYTHON_STEPS: &str = r#"## Install it on a board

Needs MicroPython 1.22 or later on a board with TLS and Wi-Fi, such as an ESP32. TLS needs
about 50 KB of free memory.

1. Install the MQTT library and copy the kit's files to the board, using
   [mpremote](https://docs.micropython.org/en/latest/reference/mpremote.html):

   ```sh
   mpremote mip install umqtt.simple
   mpremote cp AmazonRootCA1.der certificate.der private.der :
   mpremote cp main.py :
   ```

2. Connect to Wi-Fi in `boot.py` (it runs before `main.py`):

   ```python
   import network, time
   wlan = network.WLAN(network.STA_IF)
   wlan.active(True)
   wlan.connect("your-ssid", "your-password")
   while not wlan.isconnected():
       time.sleep(0.5)
   ```

3. Reset the board (`mpremote reset`). `main.py` sets the clock, connects, subscribes, and
   prints each message (`mpremote repl` shows the output).

If the session used port 443, the kit uses 8883 instead: umqtt.simple can't set the ALPN
protocol that AWS IoT needs on 443.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> (String, String) {
        let ck = rcgen::generate_simple_self_signed(vec!["sensor-1".into()]).unwrap();
        (ck.cert.pem(), ck.signing_key.serialize_pem())
    }

    fn input(version: MqttVersion) -> KitInput {
        let (cert, key) = identity();
        KitInput {
            endpoint: "abc-ats.iot.us-east-1.amazonaws.com".into(),
            port: 8883,
            client_id: "sensor-1".into(),
            version,
            clean_session: false,
            session_expiry_secs: Some(3600),
            keep_alive_secs: 30,
            last_will: Some(LastWill {
                topic: "status/sensor-1".into(),
                payload: b"offline \"now\"".to_vec(),
                qos: 1,
                retain: true,
                user_properties: vec![("reason".into(), "lost power".into())],
            }),
            user_properties: vec![("app".into(), "kit-test".into())],
            subscriptions: vec![
                KitSubscription {
                    filter: "sensors/#".into(),
                    qos: 1,
                    user_properties: vec![("source".into(), "kit".into())],
                },
                KitSubscription {
                    filter: "cmd/+/run".into(),
                    qos: 2,
                    user_properties: vec![],
                },
            ],
            certificate_pem: cert,
            private_key_pem: key,
        }
    }

    fn file<'a>(files: &'a [KitFile], name: &str) -> &'a KitFile {
        files
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn every_language_builds_with_a_readme_and_marks_secrets() {
        for language in Language::ALL {
            let files = build(&input(MqttVersion::V5), language).unwrap();
            let readme = file(&files, "README.md").preview();
            assert!(
                readme.contains("contains the device's private key"),
                "{language:?}"
            );
            assert!(readme.contains("sensors/#"), "{language:?}");
            assert!(
                files.iter().any(|f| f.secret),
                "{language:?} marks the key file"
            );
        }
    }

    #[test]
    fn c_kit_embeds_credentials_and_mirrors_the_session() {
        let i = input(MqttVersion::V5);
        let files = build(&i, Language::C).unwrap();
        let h = file(&files, "aws_iot_kit.h").preview();
        assert!(h.contains(
            "#define AWS_IOT_KIT_ENDPOINT              \"abc-ats.iot.us-east-1.amazonaws.com\""
        ));
        assert!(h.contains("\"-----BEGIN CERTIFICATE-----\\n\""));
        assert!(h.contains("PRIVATE KEY-----\\n\""));
        assert!(h.contains("#define democonfigCLIENT_IDENTIFIER AWS_IOT_KIT_CLIENT_ID"));
        assert!(h.contains("Session expiry: 3600 seconds"), "MQTT 5 notes");
        assert!(h.contains("#define AWS_IOT_KIT_SUBSCRIPTION_COUNT    2U"));
        let c = file(&files, "aws_iot_kit.c").preview();
        assert!(c.contains(".qos = MQTTQoS2, .pTopicFilter = \"cmd/+/run\""));
        assert!(
            c.contains(".pPayload = \"offline \\\"now\\\"\""),
            "quotes are escaped"
        );
        assert!(file(&files, "aws_iot_kit.h").secret);
    }

    #[test]
    fn python_kit_uses_mqtt5_properties() {
        let files = build(&input(MqttVersion::V5), Language::Python).unwrap();
        let py = file(&files, "connect.py").preview();
        assert!(py.contains("protocol=mqtt.MQTTv5"));
        assert!(py.contains("SESSION_EXPIRY = 3600"));
        assert!(py.contains("CONNECT_USER_PROPERTIES = [(\"app\", \"kit-test\")]"));
        assert!(py.contains("(\"sensors/#\", 1, [(\"source\", \"kit\")])"));
        assert_eq!(
            file(&files, "requirements.txt").preview(),
            "paho-mqtt>=2.0\n"
        );
        assert!(file(&files, "private.pem.key").secret);
        let v311 = build(&input(MqttVersion::V311), Language::Python).unwrap();
        let py = file(&v311, "connect.py").preview();
        assert!(py.contains("protocol=mqtt.MQTTv311"));
        assert!(!py.contains("Properties"), "no MQTT 5 code for 3.1.1");
    }

    #[test]
    fn micropython_kit_has_der_credentials_and_caps_qos() {
        let files = build(&input(MqttVersion::V5), Language::MicroPython).unwrap();
        let py = file(&files, "main.py").preview();
        assert!(
            py.contains("(\"cmd/+/run\", 1)"),
            "QoS 2 isn't supported, so it's 1"
        );
        assert!(py.contains("#   CONNECT user property: app=kit-test"));
        let der = file(&files, "certificate.der");
        assert_eq!(der.contents[0], 0x30, "DER starts with a SEQUENCE");
        assert!(file(&files, "private.der").secret);
        assert!(file(&files, "AmazonRootCA1.der").contents.len() > 500);
    }

    #[test]
    fn port_443_adds_alpn_or_falls_back() {
        let mut i = input(MqttVersion::V311);
        i.port = 443;
        let c = build(&i, Language::C).unwrap();
        assert!(file(&c, "aws_iot_kit.h")
            .preview()
            .contains("x-amzn-mqtt-ca"));
        let mpy = build(&i, Language::MicroPython).unwrap();
        assert!(file(&mpy, "main.py").preview().contains("PORT = 8883"));
    }

    #[test]
    fn writes_a_folder_with_private_key_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let i = input(MqttVersion::V5);
        let out = write(dir.path(), &i, Language::Python).unwrap();
        assert!(out.ends_with("aws-iot-kit-sensor-1-python"));
        assert!(out.join("connect.py").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(out.join("private.pem.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn c_strings_escape_everything_unusual() {
        assert_eq!(c_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(
            c_string("é"),
            "\"\\303\\251\"",
            "UTF-8 bytes as octal escapes"
        );
    }

    /// Compiles the C kit against minimal stand-ins for the coreMQTT declarations it uses, when a
    /// C compiler is available.
    #[test]
    fn c_kit_compiles() {
        let Some(cc) = ["cc", "gcc", "clang"].into_iter().find(|c| {
            std::process::Command::new(c)
                .arg("--version")
                .output()
                .is_ok()
        }) else {
            eprintln!("no C compiler; skipping");
            return;
        };
        for i in [
            input(MqttVersion::V5),
            KitInput {
                subscriptions: vec![],
                last_will: None,
                ..input(MqttVersion::V311)
            },
        ] {
            let dir = tempfile::tempdir().unwrap();
            for f in build(&i, Language::C).unwrap() {
                fs::write(dir.path().join(&f.name), &f.contents).unwrap();
            }
            for (version, stub) in [("v2", CORE_MQTT_V2_STUB), ("v5", CORE_MQTT_V5_STUB)] {
                fs::write(dir.path().join("core_mqtt.h"), stub).unwrap();
                let out = std::process::Command::new(cc)
                    .args([
                        "-std=c99",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-c",
                        "aws_iot_kit.c",
                        "-o",
                        "kit.o",
                    ])
                    .current_dir(dir.path())
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "coreMQTT {version}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
    }

    /// Checks the Python and MicroPython scripts are valid Python, when Python is available.
    #[test]
    fn python_kits_are_valid_python() {
        let Some(python) = ["python3", "python"].into_iter().find(|p| {
            std::process::Command::new(p)
                .arg("--version")
                .output()
                .is_ok()
        }) else {
            eprintln!("no Python; skipping");
            return;
        };
        for version in [MqttVersion::V5, MqttVersion::V311] {
            for (language, script) in [
                (Language::Python, "connect.py"),
                (Language::MicroPython, "main.py"),
            ] {
                let dir = tempfile::tempdir().unwrap();
                let files = build(&input(version), language).unwrap();
                let path = dir.path().join(script);
                fs::write(&path, &file(&files, script).contents).unwrap();
                let out = std::process::Command::new(python)
                    .args(["-I", "-m", "py_compile"])
                    .arg(&path)
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "{language:?} {version:?}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
    }

    /// The parts of coreMQTT v2's API (MQTT 3.1.1) the kit uses, with the same names and fields.
    const CORE_MQTT_V2_STUB: &str = r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
typedef enum { MQTTSuccess = 0, MQTTBadParameter } MQTTStatus_t;
typedef enum { MQTTQoS0 = 0, MQTTQoS1 = 1, MQTTQoS2 = 2 } MQTTQoS_t;
typedef struct MQTTContext { int unused; } MQTTContext_t;
typedef struct MQTTConnectInfo {
    bool cleanSession;
    uint16_t keepAliveSeconds;
    const char * pClientIdentifier;
    uint16_t clientIdentifierLength;
    const char * pUserName;
    uint16_t userNameLength;
    const char * pPassword;
    uint16_t passwordLength;
} MQTTConnectInfo_t;
typedef struct MQTTPublishInfo {
    MQTTQoS_t qos;
    bool retain;
    bool dup;
    const char * pTopicName;
    uint16_t topicNameLength;
    const void * pPayload;
    size_t payloadLength;
} MQTTPublishInfo_t;
typedef struct MQTTSubscribeInfo {
    MQTTQoS_t qos;
    const char * pTopicFilter;
    uint16_t topicFilterLength;
} MQTTSubscribeInfo_t;
MQTTStatus_t MQTT_Connect( MQTTContext_t * pContext, const MQTTConnectInfo_t * pConnectInfo,
                           const MQTTPublishInfo_t * pWillInfo, uint32_t timeoutMs, bool * pSessionPresent );
MQTTStatus_t MQTT_Subscribe( MQTTContext_t * pContext, const MQTTSubscribeInfo_t * pSubscriptionList,
                             size_t subscriptionCount, uint16_t packetId );
uint16_t MQTT_GetPacketId( MQTTContext_t * pContext );
"#;

    /// The parts of coreMQTT v5's API (MQTT 5) the kit uses, with the same names and fields.
    const CORE_MQTT_V5_STUB: &str = r#"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
typedef enum { MQTTSuccess = 0, MQTTBadParameter } MQTTStatus_t;
typedef enum { MQTTQoS0 = 0, MQTTQoS1 = 1, MQTTQoS2 = 2 } MQTTQoS_t;
typedef enum { retainSendOnSub = 0 } MQTTRetainHandling_t;
typedef struct MQTTContext { int unused; } MQTTContext_t;
typedef struct MQTTPropBuilder {
    uint8_t * pBuffer;
    size_t bufferLength;
    size_t currentIndex;
    uint32_t fieldSet;
} MQTTPropBuilder_t;
typedef struct MQTTUserProperty {
    const char * pKey;
    size_t keyLength;
    const char * pValue;
    size_t valueLength;
} MQTTUserProperty_t;
#define MQTT_PROP_NO_VALIDATE ( NULL )
typedef struct MQTTConnectInfo {
    bool cleanSession;
    uint16_t keepAliveSeconds;
    const char * pClientIdentifier;
    size_t clientIdentifierLength;
    const char * pUserName;
    size_t userNameLength;
    const char * pPassword;
    size_t passwordLength;
} MQTTConnectInfo_t;
typedef struct MQTTPublishInfo {
    MQTTQoS_t qos;
    bool retain;
    bool dup;
    const char * pTopicName;
    size_t topicNameLength;
    const void * pPayload;
    size_t payloadLength;
    size_t propertyLength;
} MQTTPublishInfo_t;
typedef struct MQTTSubscribeInfo {
    MQTTQoS_t qos;
    const char * pTopicFilter;
    size_t topicFilterLength;
    bool noLocalOption;
    bool retainAsPublishedOption;
    MQTTRetainHandling_t retainHandlingOption;
} MQTTSubscribeInfo_t;
MQTTStatus_t MQTTPropertyBuilder_Init( MQTTPropBuilder_t * pPropertyBuilder, uint8_t * buffer, size_t length );
MQTTStatus_t MQTTPropAdd_UserProp( MQTTPropBuilder_t * pPropertyBuilder, const MQTTUserProperty_t * userProperty,
                                   const uint8_t * pOptionalMqttPacketType );
MQTTStatus_t MQTTPropAdd_SessionExpiry( MQTTPropBuilder_t * pPropertyBuilder, uint32_t sessionExpiry,
                                        const uint8_t * pOptionalMqttPacketType );
MQTTStatus_t MQTT_Connect( MQTTContext_t * pContext, const MQTTConnectInfo_t * pConnectInfo,
                           const MQTTPublishInfo_t * pWillInfo, uint32_t timeoutMs, bool * pSessionPresent,
                           MQTTPropBuilder_t * pPropertyBuilder, const MQTTPropBuilder_t * pWillPropertyBuilder );
MQTTStatus_t MQTT_Subscribe( MQTTContext_t * pContext, const MQTTSubscribeInfo_t * pSubscriptionList,
                             size_t subscriptionCount, uint16_t packetId, const MQTTPropBuilder_t * pPropertyBuilder );
uint16_t MQTT_GetPacketId( MQTTContext_t * pContext );
"#;
}
