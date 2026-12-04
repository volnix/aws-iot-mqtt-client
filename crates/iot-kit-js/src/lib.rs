// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! JavaScript bindings for [`iot_kit`]: device connection kits (C for FreeRTOS coreMQTT,
//! Python, MicroPython) and `mosquitto_pub`/`mosquitto_sub` commands that reproduce an MQTT
//! session. Kits are built in memory; the caller saves or downloads the files.
//!
//! ```js
//! const kit = buildKit({ endpoint, client_id: "sensor-1", certificate_pem, private_key_pem }, "Python");
//! for (const file of kit.files) save(`${kit.folder}/${file.name}`, file.contents, file.secret);
//! ```
//!
//! Values cross as plain objects (`Ts<T>`) and convert inside each function, so bad input is
//! an ordinary thrown `Error`. Field names are snake_case, as in the Rust types, and any field
//! may be left out of an input.

use iot_kit::cli_export::{self, Connection, Shell};
use iot_kit::{KitInput, Language};
use serde::{Deserialize, Serialize};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

fn js_error(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

/// One file of a kit.
#[derive(Debug, Serialize, Tsify)]
pub struct KitFile {
    pub name: String,
    #[serde(with = "serde_bytes")]
    #[tsify(type = "Uint8Array")]
    pub contents: Vec<u8>,
    /// The contents as text, or `undefined` for binary files (MicroPython's DER credentials).
    pub text: Option<String>,
    /// Holds the private key: save it readable only by its owner.
    pub secret: bool,
}

/// A kit: a suggested folder name and its files.
#[derive(Debug, Serialize, Tsify)]
pub struct Kit {
    pub folder: String,
    pub files: Vec<KitFile>,
}

/// Builds the kit for `language` ("C", "Python", or "MicroPython"). Throws if the certificate or
/// key isn't PEM, or another input isn't valid.
#[wasm_bindgen(js_name = buildKit)]
pub fn build_kit(input: Ts<KitInput>, language: Ts<Language>) -> Result<Ts<Kit>, JsError> {
    let input = input.to_rust().map_err(js_error)?;
    let language = language.to_rust().map_err(js_error)?;
    let files = iot_kit::build(&input, language).map_err(js_error)?;
    let kit = Kit {
        folder: iot_kit::folder_name(&input, language),
        files: files
            .into_iter()
            .map(|f| KitFile {
                text: String::from_utf8(f.contents.clone()).ok(),
                name: f.name,
                contents: f.contents,
                secret: f.secret,
            })
            .collect(),
    };
    Ts::from_rust(&kit).map_err(js_error)
}

/// A language's display name, such as "C (FreeRTOS)".
#[wasm_bindgen(js_name = languageLabel)]
pub fn language_label(language: Ts<Language>) -> Result<String, JsError> {
    Ok(language.to_rust().map_err(js_error)?.label().to_owned())
}

/// Amazon Root CA 1 (PEM), which AWS IoT Core's ATS endpoints chain to.
#[wasm_bindgen(js_name = amazonRootCa1)]
pub fn amazon_root_ca1() -> String {
    iot_kit::AMAZON_ROOT_CA1.to_owned()
}

/// A message to publish with `mosquitto_pub`.
#[derive(Debug, Default, Deserialize, Tsify)]
#[serde(default)]
pub struct PublishCommand {
    pub topic: String,
    pub qos: u8,
    pub retain: bool,
    pub payload: String,
    /// MQTT 5 User Properties, as `[name, value]` pairs.
    pub user_properties: Vec<(String, String)>,
    pub shell: Shell,
}

/// A topic filter to subscribe to with `mosquitto_sub`.
#[derive(Debug, Default, Deserialize, Tsify)]
#[serde(default)]
pub struct SubscribeCommand {
    pub filter: String,
    pub qos: u8,
    /// MQTT 5 User Properties, as `[name, value]` pairs.
    pub user_properties: Vec<(String, String)>,
    pub shell: Shell,
}

/// The `mosquitto_pub` command line for a publish over `connection`, quoted for the shell.
#[wasm_bindgen(js_name = mosquittoPub)]
pub fn mosquitto_pub(
    connection: Ts<Connection>,
    command: Ts<PublishCommand>,
) -> Result<String, JsError> {
    let c = connection.to_rust().map_err(js_error)?;
    let p = command.to_rust().map_err(js_error)?;
    Ok(cli_export::mosquitto_pub(
        &c,
        &p.topic,
        p.qos,
        p.retain,
        &p.payload,
        &p.user_properties,
        p.shell,
    ))
}

/// The `mosquitto_sub` command line for a subscription over `connection`.
#[wasm_bindgen(js_name = mosquittoSub)]
pub fn mosquitto_sub(
    connection: Ts<Connection>,
    command: Ts<SubscribeCommand>,
) -> Result<String, JsError> {
    let c = connection.to_rust().map_err(js_error)?;
    let s = command.to_rust().map_err(js_error)?;
    Ok(cli_export::mosquitto_sub(
        &c,
        &s.filter,
        s.qos,
        &s.user_properties,
        s.shell,
    ))
}
