// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The shadow bindings as JavaScript calls them, in Node: `scripts/wasm.sh test`.

#![cfg(target_family = "wasm")]

use iot_shadow_js::*;
use tsify::Ts;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;

fn js(json: &str) -> JsValue {
    js_sys::JSON::parse(json).unwrap()
}

fn json(value: &JsValue) -> String {
    js_sys::JSON::stringify(value).unwrap().into()
}

fn get(value: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(value, &JsValue::from_str(key)).unwrap()
}

#[wasm_bindgen_test]
fn topics() {
    assert_eq!(
        request_topic("t1", None, "get"),
        "$aws/things/t1/shadow/get"
    );
    assert_eq!(
        request_topic("t1", Some("cfg".into()), "update"),
        "$aws/things/t1/shadow/name/cfg/update"
    );
    assert_eq!(
        request_topic("t1", Some(String::new()), "get"),
        "$aws/things/t1/shadow/get"
    );
    assert_eq!(subscription_filter("t1"), "$aws/things/t1/shadow/#");
    assert!(shadow_name_problem("bad name").is_some());
    assert_eq!(shadow_name_problem("cfg-1"), None);

    let topic: JsValue = parse_topic("t1", "$aws/things/t1/shadow/name/cfg/update/delta")
        .unwrap()
        .unwrap()
        .into();
    assert_eq!(get(&topic, "name"), "cfg");
    assert_eq!(get(&topic, "response"), "UpdateDelta");
    assert!(parse_topic("t1", "$aws/things/t2/shadow/get/accepted")
        .unwrap()
        .is_none());
}

#[wasm_bindgen_test]
fn tracker_follows_responses() {
    let mut tracker = ShadowTracker::new("t1");
    tracker.requested(None);
    let loading: JsValue = tracker.snapshot().unwrap().remove(0).into();
    assert_eq!(get(&loading, "status"), "loading");

    let doc = r#"{"state":{"desired":{"led":"on"},"reported":{"led":"off"},"delta":{"led":"on"}},"version":7,"timestamp":1700000000}"#;
    let result: JsValue = tracker
        .apply("$aws/things/t1/shadow/get/accepted", doc.as_bytes())
        .unwrap()
        .into();
    assert_eq!(get(&result, "handled"), JsValue::TRUE);
    assert!(get(&result, "refresh").is_undefined());

    let classic: JsValue = tracker.snapshot().unwrap().remove(0).into();
    assert_eq!(get(&classic, "status"), "loaded");
    assert_eq!(get(&classic, "version"), 7);
    // Documents are plain objects.
    assert_eq!(json(&get(&classic, "desired")), r#"{"led":"on"}"#);
    assert_eq!(json(&get(&classic, "delta")), r#"{"led":"on"}"#);

    // An accepted update asks for a refresh of the classic shadow ("").
    tracker.update_sent(None);
    let result: JsValue = tracker
        .apply(
            "$aws/things/t1/shadow/update/accepted",
            br#"{"state":{"desired":{"led":"off"}},"version":8}"#,
        )
        .unwrap()
        .into();
    assert_eq!(get(&result, "refresh"), "");

    // A missing named shadow, and messages that aren't shadow responses.
    tracker
        .apply(
            "$aws/things/t1/shadow/name/cfg/get/rejected",
            br#"{"code":404,"message":"No shadow exists"}"#,
        )
        .unwrap();
    let names: Vec<String> = tracker
        .snapshot()
        .unwrap()
        .into_iter()
        .map(|s| {
            let s: JsValue = s.into();
            format!(
                "{:?}={}",
                get(&s, "name").as_string(),
                get(&s, "status").as_string().unwrap()
            )
        })
        .collect();
    assert_eq!(names, ["None=loaded", "Some(\"cfg\")=missing"]);
    let other: JsValue = tracker.apply("sensors/1", b"{}").unwrap().into();
    assert_eq!(get(&other, "handled"), JsValue::FALSE);
}

#[wasm_bindgen_test]
fn unanswered_requests_expire() {
    let mut tracker = ShadowTracker::new("t1");
    tracker.requested(Some("cfg".into()));
    assert_eq!(tracker.expire(Some(0)), 1);
    let cfg: JsValue = tracker.snapshot().unwrap().remove(0).into();
    assert_eq!(get(&cfg, "status"), "error");
    assert!(get(&cfg, "error")
        .as_string()
        .unwrap()
        .contains("No response"));
}

#[wasm_bindgen_test]
fn delta_and_update_payloads() {
    let d = delta(js(r#"{"a":1,"b":{"c":2}}"#), js(r#"{"a":1,"b":{"c":3}}"#)).unwrap();
    assert_eq!(json(&d), r#"{"b":{"c":2}}"#);
    assert!(delta(js(r#"{"a":1}"#), js(r#"{"a":1}"#))
        .unwrap()
        .is_undefined());
    assert!(delta(JsValue::UNDEFINED, JsValue::UNDEFINED)
        .unwrap()
        .is_undefined());

    let payload = update_payload("desired", r#"{"led":"on"}"#).unwrap();
    assert_eq!(
        String::from_utf8(payload).unwrap(),
        r#"{"state":{"desired":{"led":"on"}}}"#
    );
    assert!(update_payload("desired", "[1]").is_err());
    assert!(update_payload("wanted", "{}").is_err());
}

#[wasm_bindgen_test]
fn form_fields_round_trip() {
    let form = form_fields(
        js(r#"{"led":"on","level":3,"cfg":{"mode":"eco"}}"#),
        JsValue::UNDEFINED,
    )
    .unwrap();
    assert_eq!(form.len(), 3);
    let value = form_value(form).unwrap();
    assert_eq!(
        json(&value),
        r#"{"cfg":{"mode":"eco"},"led":"on","level":3}"#
    );

    // An invalid number is reported with its path.
    let bad = js(r#"[{"id":1,"key":"level","value":{"Number":"abc"},"existing":false}]"#);
    let bad: Vec<Ts<iot_shadow::fields::Field>> = js_sys::Array::from(&bad)
        .iter()
        .map(Ts::new_unchecked)
        .collect();
    let err: JsValue = form_value(bad).unwrap_err().into();
    let message = js_sys::Error::from(err).message().as_string().unwrap();
    assert!(message.starts_with("level"), "{message}");
}
