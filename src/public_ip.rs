// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Finds this computer's public IP address, the value AWS IoT would see as `aws:SourceIp`
//! for a connection from here. Only runs when the user asks (the policy simulator's
//! "Use my public IP"); it sends one HTTPS GET to [`SERVICE_HOST`] and nothing else.

use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::error::AppError;

/// AWS's public "what is my IP" service: the response body is the caller's address.
pub const SERVICE_HOST: &str = "checkip.amazonaws.com";
const TIMEOUT: Duration = Duration::from_secs(10);
/// The response is a short line; anything much larger isn't the expected service.
const MAX_RESPONSE: u64 = 16 * 1024;

/// Looks up the public IP address (blocking I/O, run on tokio's blocking pool).
pub async fn lookup() -> Result<IpAddr, AppError> {
    tokio::task::spawn_blocking(lookup_blocking)
        .await
        .map_err(|e| AppError::network("Public IP lookup failed").with_details(e.to_string()))?
}

fn lookup_blocking() -> Result<IpAddr, AppError> {
    let fail = |details: String| {
        AppError::network(format!(
            "Couldn't get the public IP address from {SERVICE_HOST}"
        ))
        .with_details(details)
        .with_action("Check your internet connection, or type the address.")
    };
    let addr = (SERVICE_HOST, 443)
        .to_socket_addrs()
        .map_err(|e| fail(e.to_string()))?
        .next()
        .ok_or_else(|| fail("No address found".into()))?;
    let tcp = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| fail(e.to_string()))?;
    tcp.set_read_timeout(Some(TIMEOUT))
        .and_then(|()| tcp.set_write_timeout(Some(TIMEOUT)))
        .map_err(|e| fail(e.to_string()))?;

    let config = ClientConfig::builder()
        .with_root_certificates(crate::mqtt::root_store())
        .with_no_client_auth();
    let name = ServerName::try_from(SERVICE_HOST).map_err(|e| fail(e.to_string()))?;
    let conn = ClientConnection::new(Arc::new(config), name).map_err(|e| fail(e.to_string()))?;
    let mut tls = StreamOwned::new(conn, tcp);

    // HTTP/1.0, so the body is never chunked and the server closes the connection.
    let request = format!(
        "GET / HTTP/1.0\r\nHost: {SERVICE_HOST}\r\nUser-Agent: aws-iot-mqtt-client\r\nAccept: text/plain\r\n\r\n"
    );
    tls.write_all(request.as_bytes())
        .map_err(|e| fail(e.to_string()))?;
    let mut response = Vec::new();
    match (&mut tls).take(MAX_RESPONSE).read_to_end(&mut response) {
        Ok(_) => {}
        // Some servers close without a TLS close_notify; the response is complete by then.
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && !response.is_empty() => {}
        Err(e) => return Err(fail(e.to_string())),
    }
    parse_response(&response).map_err(fail)
}

/// Extracts the address from an HTTP response whose body is the IP address.
pub fn parse_response(response: &[u8]) -> Result<IpAddr, String> {
    let text = String::from_utf8_lossy(response);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("The response has no body")?;
    let status = head.lines().next().unwrap_or_default();
    if status.split_whitespace().nth(1) != Some("200") {
        return Err(format!("Unexpected response: {status}"));
    }
    let body = body.trim();
    body.parse()
        .map_err(|_| format!("The response isn't an IP address: {body:.40}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_address_from_the_body() {
        let ok = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n203.0.113.10\n";
        assert_eq!(
            parse_response(ok).unwrap(),
            "203.0.113.10".parse::<IpAddr>().unwrap()
        );
        let v6 = b"HTTP/1.0 200 OK\r\n\r\n2001:db8::1\n";
        assert!(parse_response(v6).unwrap().is_ipv6());
    }

    #[test]
    fn rejects_errors_and_unexpected_bodies() {
        assert!(parse_response(b"HTTP/1.1 503 Service Unavailable\r\n\r\n").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\n\r\n<html>").is_err());
        assert!(parse_response(b"garbage").is_err());
    }
}
