// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The bindings as JavaScript calls them, in Node: `scripts/wasm.sh test`. Inputs are plain
//! objects from `JSON.parse`, like a caller's.

#![cfg(target_family = "wasm")]

use iot_policy_js::*;
use tsify::Ts;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::wasm_bindgen_test;

fn js(json: &str) -> JsValue {
    js_sys::JSON::parse(json).unwrap()
}

fn get(value: &JsValue, path: &[&str]) -> JsValue {
    path.iter().fold(value.clone(), |v, key| {
        js_sys::Reflect::get(&v, &JsValue::from_str(key)).unwrap()
    })
}

fn env() -> Ts<iot_policy::inputs::SimEnv> {
    Ts::new_unchecked(js(
        r#"{"partition":"aws","region":"eu-west-1","account":"111122223333","from_session":true}"#,
    ))
}

#[wasm_bindgen_test]
fn default_inputs_accept_connect() {
    let result: JsValue = simulate(default_inputs().unwrap(), example_env().unwrap())
        .unwrap()
        .into();
    assert_eq!(get(&result, &["decision"]), "Accept");
    assert_eq!(get(&result, &["certain"]), JsValue::TRUE);
    let check = get(&result, &["checks"]);
    let first = js_sys::Reflect::get_u32(&check, 0).unwrap();
    assert_eq!(get(&first, &["check", "action"]), "iot:Connect");
}

#[wasm_bindgen_test]
fn partial_inputs_take_defaults_and_follow_the_policy() {
    let policy = r#"{\"Version\":\"2012-10-17\",\"Statement\":{\"Effect\":\"Allow\",\"Action\":\"iot:Publish\",\"Resource\":\"arn:aws:iot:eu-west-1:111122223333:topic/sensors/*\"}}"#;
    let allowed = js(&format!(
        r#"{{"policy":"{policy}","operation":"Publish","topic":"sensors/1"}}"#
    ));
    let result: JsValue = simulate(Ts::new_unchecked(allowed), env()).unwrap().into();
    assert_eq!(get(&result, &["decision"]), "Accept");

    let denied = js(&format!(
        r#"{{"policy":"{policy}","operation":"Publish","topic":"other/1"}}"#
    ));
    let result: JsValue = simulate(Ts::new_unchecked(denied), env()).unwrap().into();
    assert_eq!(get(&result, &["decision"]), "Reject");
    let summary = get(&result, &["summary"]).as_string().unwrap();
    assert!(summary.contains("implicitly denied"), "{summary}");
}

#[wasm_bindgen_test]
fn bad_input_throws_an_error_instead_of_failing_the_boundary() {
    // A wrong type for a field, a bad policy, and an invalid source IP.
    let wrong_type = Ts::new_unchecked(js(r#"{"retain":"yes"}"#));
    assert!(simulate(wrong_type, env()).is_err());
    let bad_policy = Ts::new_unchecked(js(r#"{"policy":"not json"}"#));
    assert!(simulate(bad_policy, env()).is_err());
    let bad_ip = Ts::new_unchecked(js(r#"{"source_ip":"nope"}"#));
    assert!(simulate(bad_ip, env()).is_err());
    // The module still works afterwards.
    assert!(simulate(default_inputs().unwrap(), env()).is_ok());
}

#[wasm_bindgen_test]
fn templates_and_checks() {
    let thing = Ts::new_unchecked(js(r#"{"Thing":"sensor-1"}"#));
    let scope = Ts::new_unchecked(js(
        r#"{"partition":"aws","region":"eu-west-1","account":"111122223333"}"#,
    ));
    let doc = default_policy_document(thing, scope).unwrap();
    assert!(
        doc.contains("arn:aws:iot:eu-west-1:111122223333:client/${iot:Connection.Thing.ThingName}")
    );
    assert_eq!(policy_document_problem(&doc), None);
    let summary: JsValue = parse_policy(&doc).unwrap().into();
    assert_eq!(get(&summary, &["statements"]), 3);

    assert!(example_policy(env())
        .unwrap()
        .contains("eu-west-1:111122223333"));
    assert_eq!(default_policy_name("a:b"), "a-b-policy");
    assert_eq!(policy_name_problem("ok-name"), None);
    assert!(policy_name_problem("has space").is_some());
    assert!(policy_document_problem("[]").is_some());
    assert!(parse_policy("{}").is_err());
    assert_eq!(pretty_json(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
    let summary = context_summary(default_inputs().unwrap(), env()).unwrap();
    assert!(summary.ends_with("eu-west-1 · 111122223333"), "{summary}");
}
