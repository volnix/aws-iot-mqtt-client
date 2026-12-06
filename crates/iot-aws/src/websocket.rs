// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The SigV4-presigned URL for MQTT over WebSockets (`wss://<endpoint>/mqtt`), how a client
//! without an X.509 certificate (a browser, for example) connects to AWS IoT Core with AWS
//! credentials. The connection is then authorized by the credentials' IAM policy.
//!
//! As AWS IoT requires, the session token of temporary credentials is appended after signing
//! (`X-Amz-Security-Token` isn't part of the signature). See "MQTT over the WebSocket protocol"
//! in the AWS IoT Developer Guide.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{
    sign, SessionTokenMode, SignableBody, SignableRequest, SignatureLocation, SigningSettings,
};
use aws_sigv4::sign::v4;
use iot_core::error::AppError;
use iot_core::validators::validate_endpoint;

/// AWS IoT Core's signing name for MQTT over WebSockets.
pub const SIGNING_NAME: &str = "iotdevicegateway";
/// How long a presigned URL can be used to open a connection.
pub const DEFAULT_URL_EXPIRY: Duration = Duration::from_secs(300);

/// `wss://<endpoint>/mqtt?X-Amz-...`, presigned with `credentials` at `now`.
pub fn mqtt_websocket_url(
    credentials: &Credentials,
    region: &str,
    endpoint: &str,
    now: SystemTime,
    expires_in: Duration,
) -> Result<String, AppError> {
    let endpoint = endpoint.trim();
    validate_endpoint(endpoint).map_err(AppError::configuration)?;
    if region.trim().is_empty() {
        return Err(AppError::configuration(
            "A region is required to sign the connection",
        ));
    }
    let signing_error = |e: &dyn std::fmt::Display| {
        AppError::credential("Couldn't sign the WebSocket connection").with_details(e.to_string())
    };

    let mut settings = SigningSettings::default();
    settings.signature_location = SignatureLocation::QueryParams;
    settings.expires_in = Some(expires_in);
    settings.session_token_mode = SessionTokenMode::Exclude;
    let identity = credentials.clone().into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region.trim())
        .name(SIGNING_NAME)
        .time(now)
        .settings(settings)
        .build()
        .map_err(|e| signing_error(&e))?
        .into();
    let url = format!("https://{endpoint}/mqtt");
    let request = SignableRequest::new(
        "GET",
        url.as_str(),
        std::iter::once(("host", endpoint)),
        SignableBody::Bytes(&[]),
    )
    .map_err(|e| signing_error(&e))?;
    let (_, query) = sign(request, &params)
        .map_err(|e| signing_error(&e))?
        .into_parts()
        .0
        .into_parts();

    let mut pairs: Vec<String> = query
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect();
    // aws-sigv4 adds the token (unsigned) in this mode; add it if a future version doesn't.
    let has_token = query
        .iter()
        .any(|(name, _)| *name == "X-Amz-Security-Token");
    if let (Some(token), false) = (credentials.session_token(), has_token) {
        pairs.push(format!("X-Amz-Security-Token={}", encode(token)));
    }
    Ok(format!("wss://{endpoint}/mqtt?{}", pairs.join("&")))
}

/// RFC 3986 percent-encoding, as SigV4 requires: everything but `A-Z a-z 0-9 - _ . ~`.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

impl crate::Session {
    /// [`mqtt_websocket_url`] with this session's credentials, region, and clock.
    pub async fn mqtt_websocket_url(&self, endpoint: &str) -> Result<String, AppError> {
        use aws_credential_types::provider::ProvideCredentials;
        let provider = self
            .sdk_config()
            .credentials_provider()
            .ok_or_else(|| AppError::credential("No AWS credentials provider is available"))?;
        let credentials = provider.provide_credentials().await.map_err(|e| {
            AppError::credential("Couldn't get AWS credentials").with_details(e.to_string())
        })?;
        let now = match self.sdk_config().time_source() {
            Some(clock) => clock.now(),
            None => SystemTime::now(),
        };
        mqtt_websocket_url(
            &credentials,
            &self.region,
            endpoint,
            now,
            DEFAULT_URL_EXPIRY,
        )
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut key = if key.len() > 64 {
            Sha256::digest(key).to_vec()
        } else {
            key.to_vec()
        };
        key.resize(64, 0);
        let ipad: Vec<u8> = key.iter().map(|b| b ^ 0x36).collect();
        let opad: Vec<u8> = key.iter().map(|b| b ^ 0x5c).collect();
        let inner = Sha256::new()
            .chain_update(&ipad)
            .chain_update(data)
            .finalize();
        Sha256::new()
            .chain_update(&opad)
            .chain_update(inner)
            .finalize()
            .to_vec()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Recomputes the signature with the algorithm from the AWS IoT documentation's
    /// WebSocket example, independently of aws-sigv4.
    #[test]
    fn the_signature_matches_the_documented_algorithm() {
        let creds = Credentials::new(
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            Some("token/with+chars=".into()),
            None,
            "test",
        );
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000); // 2023-11-14T22:13:20Z
        let endpoint = "abc-ats.iot.us-east-1.amazonaws.com";
        let url = mqtt_websocket_url(&creds, "us-east-1", endpoint, now, Duration::from_secs(300))
            .unwrap();
        assert!(
            url.starts_with("wss://abc-ats.iot.us-east-1.amazonaws.com/mqtt?"),
            "{url}"
        );
        let query = url.split_once('?').unwrap().1;
        let mut params: Vec<(&str, &str)> = query
            .split('&')
            .map(|p| p.split_once('=').unwrap())
            .collect();
        let tokens: Vec<_> = params
            .iter()
            .filter(|(k, _)| *k == "X-Amz-Security-Token")
            .collect();
        assert_eq!(tokens.len(), 1, "exactly one token: {url}");
        assert_eq!(tokens[0].1, "token%2Fwith%2Bchars%3D");
        // The token isn't part of the signature.
        params.retain(|(k, _)| *k != "X-Amz-Security-Token");
        let signature = params
            .iter()
            .position(|(k, _)| *k == "X-Amz-Signature")
            .map(|i| params.remove(i).1)
            .unwrap()
            .to_owned();
        params.sort();

        let date = "20231114";
        let amz_date = "20231114T221320Z";
        let scope = format!("{date}/us-east-1/iotdevicegateway/aws4_request");
        let expected_query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIDEXAMPLE%2F{}&X-Amz-Date={amz_date}&X-Amz-Expires=300&X-Amz-SignedHeaders=host",
            scope.replace('/', "%2F")
        );
        let canonical_query: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(canonical_query.join("&"), expected_query);

        let canonical_request = format!(
            "GET\n/mqtt\n{expected_query}\nhost:{endpoint}\n\nhost\n{}",
            hex(&Sha256::digest(b""))
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            hex(&Sha256::digest(canonical_request.as_bytes()))
        );
        let k_date = hmac(
            b"AWS4wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            date.as_bytes(),
        );
        let k_region = hmac(&k_date, b"us-east-1");
        let k_service = hmac(&k_region, b"iotdevicegateway");
        let k_signing = hmac(&k_service, b"aws4_request");
        assert_eq!(signature, hex(&hmac(&k_signing, string_to_sign.as_bytes())));
    }

    #[test]
    fn long_term_credentials_have_no_token_and_bad_input_is_refused() {
        let creds = Credentials::new("AKID", "secret", None, None, "test");
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let url = mqtt_websocket_url(
            &creds,
            "eu-west-1",
            "x.iot.eu-west-1.amazonaws.com",
            now,
            DEFAULT_URL_EXPIRY,
        )
        .unwrap();
        assert!(!url.contains("X-Amz-Security-Token"));
        assert!(url.contains("%2Feu-west-1%2Fiotdevicegateway%2F"));
        assert!(mqtt_websocket_url(&creds, "eu-west-1", "", now, DEFAULT_URL_EXPIRY).is_err());
        assert!(mqtt_websocket_url(
            &creds,
            "",
            "x.iot.eu-west-1.amazonaws.com",
            now,
            DEFAULT_URL_EXPIRY
        )
        .is_err());
    }

    #[test]
    fn encoding_keeps_only_unreserved_characters() {
        assert_eq!(encode("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(encode("a/b+c= d"), "a%2Fb%2Bc%3D%20d");
    }
}
