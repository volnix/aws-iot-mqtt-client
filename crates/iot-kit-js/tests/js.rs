// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The kit bindings as JavaScript calls them, in Node: `scripts/wasm.sh test`.

#![cfg(target_family = "wasm")]

use iot_kit_js::*;
use tsify::Ts;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::wasm_bindgen_test;

/// Placeholder PEM blocks: kits only decode the base64, so these needn't be real credentials.
const CERT: &str = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQ==\n-----END CERTIFICATE-----\n";
const KEY: &str = "-----BEGIN PRIVATE KEY-----\nCgsMDQ4PEBESEw==\n-----END PRIVATE KEY-----\n";

fn js(json: &str) -> JsValue {
    js_sys::JSON::parse(json).unwrap()
}

fn get(value: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(value, &JsValue::from_str(key)).unwrap()
}

fn input() -> JsValue {
    let value = js(
        r#"{"endpoint":"abc-ats.iot.us-east-1.amazonaws.com","client_id":"sensor-1",
        "subscriptions":[{"filter":"sensors/#","qos":1}]}"#,
    );
    js_sys::Reflect::set(&value, &"certificate_pem".into(), &CERT.into()).unwrap();
    js_sys::Reflect::set(&value, &"private_key_pem".into(), &KEY.into()).unwrap();
    value
}

fn file(kit: &JsValue, name: &str) -> JsValue {
    let files: js_sys::Array = get(kit, "files").into();
    files
        .iter()
        .find(|f| get(f, "name") == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

#[wasm_bindgen_test]
fn builds_every_language() {
    for (language, expected) in [
        ("C", "aws_iot_kit.c"),
        ("Python", "connect.py"),
        ("MicroPython", "main.py"),
    ] {
        let kit: JsValue = build_kit(
            Ts::new_unchecked(input()),
            Ts::new_unchecked(language.into()),
        )
        .unwrap_or_else(|e| panic!("{language}: {:?}", JsValue::from(e)))
        .into();
        assert!(get(&kit, "folder")
            .as_string()
            .unwrap()
            .contains("sensor-1"));
        let main = file(&kit, expected);
        assert!(get(&main, "text").as_string().unwrap().contains("sensor-1"));
        // Contents are bytes.
        assert!(get(&main, "contents").is_instance_of::<js_sys::Uint8Array>());
    }
}

#[wasm_bindgen_test]
fn secret_files_and_binary_files_are_marked() {
    let kit: JsValue = build_kit(
        Ts::new_unchecked(input()),
        Ts::new_unchecked("MicroPython".into()),
    )
    .unwrap()
    .into();
    let files: js_sys::Array = get(&kit, "files").into();
    let secret: Vec<String> = files
        .iter()
        .filter(|f| get(f, "secret") == JsValue::TRUE)
        .map(|f| get(&f, "name").as_string().unwrap())
        .collect();
    assert!(!secret.is_empty());
    // DER files are binary, so they have no text.
    let der = files
        .iter()
        .find(|f| get(f, "name").as_string().unwrap().ends_with(".der"))
        .unwrap();
    assert!(get(&der, "text").is_undefined());
}

#[wasm_bindgen_test]
fn bad_input_throws() {
    // MicroPython kits convert the PEM to DER, so they need real PEM blocks.
    let no_pem = js(r#"{"client_id":"x","certificate_pem":"nope","private_key_pem":"nope"}"#);
    assert!(build_kit(
        Ts::new_unchecked(no_pem),
        Ts::new_unchecked("MicroPython".into())
    )
    .is_err());
    assert!(build_kit(Ts::new_unchecked(input()), Ts::new_unchecked("Rust".into())).is_err());
    assert_eq!(
        language_label(Ts::new_unchecked("C".into())).unwrap(),
        "C (FreeRTOS)"
    );
}

#[wasm_bindgen_test]
fn mosquitto_commands() {
    let connection = Ts::new_unchecked(js(
        r#"{"endpoint":"abc-ats.iot.us-east-1.amazonaws.com","client_id":"sensor-1",
            "cert_path":"cert.pem","key_path":"key.pem"}"#,
    ));
    let publish = Ts::new_unchecked(js(
        r#"{"topic":"a/b","qos":1,"payload":"it's on","user_properties":[["k","v"]]}"#,
    ));
    let cmd = mosquitto_pub(connection.clone(), publish).unwrap();
    assert!(cmd.contains("\nmosquitto_pub"), "{cmd}");
    assert!(cmd.contains("-p 8883"), "{cmd}");
    assert!(cmd.contains("'it'\\''s on'"), "{cmd}");
    assert!(cmd.contains("-D publish user-property k v"), "{cmd}");

    let subscribe = Ts::new_unchecked(js(r#"{"filter":"a/#","shell":"PowerShell"}"#));
    let cmd = mosquitto_sub(connection, subscribe).unwrap();
    assert!(cmd.contains("mosquitto_sub"), "{cmd}");
    assert!(cmd.contains("'a/#'"), "{cmd}");
    assert!(amazon_root_ca1().starts_with("-----BEGIN CERTIFICATE-----"));
}
