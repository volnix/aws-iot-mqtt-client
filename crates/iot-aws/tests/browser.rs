// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The browser module in a real WebAssembly runtime (Node): `scripts/wasm.sh test`.
//! A fake global `fetch` answers instead of AWS, so nothing goes over the network.

#![cfg(target_family = "wasm")]

use std::time::Duration;

use aws_credential_types::Credentials;
use aws_smithy_async::rt::sleep::AsyncSleep;
use iot_aws::{browser, discard_log, session_from_config};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen(inline_js = r#"
export function install_fake_fetch(fail) {
  globalThis.__fetched = [];
  globalThis.fetch = async (req) => {
    globalThis.__fetched.push({
      method: req.method,
      url: req.url,
      authorization: req.headers.get("authorization") || "",
      token: req.headers.get("x-amz-security-token") || "",
      date: req.headers.get("x-amz-date") || "",
    });
    if (fail) throw new TypeError("network down");
    if (req.url.includes("sts.")) {
      return new Response(
        `<GetCallerIdentityResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/">
           <GetCallerIdentityResult>
             <Arn>arn:aws:iam::123456789012:role/Dev</Arn><UserId>AIDEXAMPLE</UserId>
             <Account>123456789012</Account>
           </GetCallerIdentityResult>
           <ResponseMetadata><RequestId>sts-1</RequestId></ResponseMetadata>
         </GetCallerIdentityResponse>`,
        { status: 200, headers: { "content-type": "text/xml" } });
    }
    return new Response(
      JSON.stringify({ things: [{ thingName: "sensor-2" }, { thingName: "sensor-1", thingTypeName: "Sensor" }] }),
      { status: 200, headers: { "content-type": "application/json", "x-amzn-requestid": "iot-1" } });
  };
}
export function fetched() { return JSON.stringify(globalThis.__fetched); }
"#)]
extern "C" {
    fn install_fake_fetch(fail: bool);
    fn fetched() -> String;
}

fn host_credentials() -> Credentials {
    Credentials::new(
        "AKIDEXAMPLE",
        "not-a-real-secret",
        Some("token-from-the-host".into()),
        None,
        "host",
    )
}

#[wasm_bindgen_test]
async fn lists_things_with_host_credentials_through_fetch() {
    install_fake_fetch(false);
    let config = browser::sdk_config(host_credentials(), "eu-west-1");
    let session = session_from_config(config, None, discard_log())
        .await
        .unwrap();
    assert_eq!(session.region, "eu-west-1");
    assert_eq!(session.account(), Some("123456789012"));

    let page = session.list_things_first_page().await.unwrap();
    let names: Vec<_> = page.things.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["sensor-1", "sensor-2"]);

    // Requests were signed (SigV4 with the JavaScript clock) with the host's credentials.
    let requests: serde_json::Value = serde_json::from_str(&fetched()).unwrap();
    let list = requests
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["url"].as_str().unwrap().contains("/things"))
        .expect("a ListThings request");
    assert_eq!(list["method"], "GET");
    assert!(list["url"]
        .as_str()
        .unwrap()
        .starts_with("https://iot.eu-west-1.amazonaws.com/"));
    let auth = list["authorization"].as_str().unwrap();
    assert!(
        auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{auth}"
    );
    assert!(auth.contains("/eu-west-1/iot/aws4_request"), "{auth}");
    assert_eq!(list["token"], "token-from-the-host");
    let year = js_sys::Date::new_0().get_utc_full_year().to_string();
    assert!(list["date"].as_str().unwrap().starts_with(&year));
}

#[wasm_bindgen_test]
async fn fetch_failures_become_network_errors() {
    install_fake_fetch(true);
    let config = browser::sdk_config(host_credentials(), "us-east-1");
    let session = session_from_config(config, None, discard_log())
        .await
        .unwrap();
    // The identity lookup failed too, which is non-fatal.
    assert_eq!(session.account(), None);
    let err = session.list_things_first_page().await.unwrap_err();
    assert!(err.full().contains("network down"), "{}", err.full());
}

#[wasm_bindgen_test]
async fn js_sleep_waits() {
    let start = js_sys::Date::now();
    browser::JsSleep.sleep(Duration::from_millis(30)).await;
    assert!(js_sys::Date::now() - start >= 25.0);
}
