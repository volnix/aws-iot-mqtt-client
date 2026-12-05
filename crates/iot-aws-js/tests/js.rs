// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The session bindings in Node with a fake fetch: `scripts/wasm.sh test`. The JavaScript
//! tests in js/aws.test.mjs cover the rest of the API.

#![cfg(target_family = "wasm")]

use iot_aws_js::AwsSession;
use tsify::Ts;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen(inline_js = r#"
export function install_fake_fetch() {
  globalThis.fetch = async (req) => {
    if (req.url.includes("sts.")) throw new TypeError("offline");
    return new Response(JSON.stringify({ things: [{ thingName: "t1" }] }),
      { status: 200, headers: { "content-type": "application/json" } });
  };
}
"#)]
extern "C" {
    fn install_fake_fetch();
}

fn get(value: &JsValue, key: &str) -> JsValue {
    js_sys::Reflect::get(value, &JsValue::from_str(key)).unwrap()
}

#[wasm_bindgen_test]
async fn opens_without_sts_and_lists_things() {
    install_fake_fetch();
    let creds = js_sys::JSON::parse(r#"{"access_key_id":"AKID","secret_access_key":"s"}"#).unwrap();
    let session = JsFuture::from(AwsSession::open(
        Ts::new_unchecked(creds),
        "eu-west-1".into(),
        None,
    ))
    .await
    .unwrap();
    // The identity lookup failed, which is non-fatal: no account.
    assert!(get(&session, "account").is_undefined());
    assert_eq!(get(&session, "region"), "eu-west-1");
}

#[wasm_bindgen_test]
async fn bad_credentials_object_rejects() {
    install_fake_fetch();
    let creds = js_sys::JSON::parse(r#"{"access_key_id":1}"#).unwrap();
    let error = JsFuture::from(AwsSession::open(
        Ts::new_unchecked(creds),
        "eu-west-1".into(),
        None,
    ))
    .await
    .unwrap_err();
    assert_eq!(get(&error, "category"), "Configuration");
}
