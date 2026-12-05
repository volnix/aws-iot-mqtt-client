// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Authoring AWS IoT policies: the best-practice default documents, ARN scopes, and the name
//! and document checks AWS applies.

use serde::{Deserialize, Serialize};

/// Who the certificate is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub enum Identity {
    /// The certificate is attached to this Thing, and the client ID must equal its name.
    Thing(String),
    /// No Thing: the certificate is only authorized (via policy) to connect as this client ID.
    ClientId(String),
}

impl Identity {
    pub fn name(&self) -> &str {
        match self {
            Identity::Thing(n) | Identity::ClientId(n) => n,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Identity::Thing(n) => format!("Thing {n}"),
            Identity::ClientId(n) => format!("client ID {n}"),
        }
    }
}

/// Where policy ARNs point: partition, region, and account (`*` if unknown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct ArnScope {
    pub partition: String,
    pub region: String,
    pub account: String,
}

impl ArnScope {
    pub fn new(partition: &str, region: &str, account: Option<&str>) -> Self {
        Self {
            partition: partition.to_owned(),
            region: region.to_owned(),
            account: account.filter(|a| !a.is_empty()).unwrap_or("*").to_owned(),
        }
    }

    fn prefix(&self) -> String {
        format!(
            "arn:{}:iot:{}:{}",
            self.partition, self.region, self.account
        )
    }
}

/// Default policy document.
///
/// For a Thing, this follows the AWS IoT thing-policy best practice: the client may connect
/// only with a client ID equal to its Thing name (`${iot:Connection.Thing.ThingName}`), and only
/// when the certificate is attached to that Thing (`iot:Connection.Thing.IsAttached`). See
/// <https://docs.aws.amazon.com/iot/latest/developerguide/thing-policy-examples.html>.
///
/// For a bare client ID, connect is limited to that literal client ID, since there is no Thing
/// for the policy variables to resolve against.
///
/// Both allow publish, receive, and subscribe on every topic.
pub fn default_policy_document(identity: &Identity, scope: &ArnScope) -> String {
    let prefix = scope.prefix();
    let connect = match identity {
        Identity::Thing(_) => format!(
            r#"    {{
      "Effect": "Allow",
      "Action": "iot:Connect",
      "Resource": "{prefix}:client/${{iot:Connection.Thing.ThingName}}",
      "Condition": {{
        "Bool": {{
          "iot:Connection.Thing.IsAttached": "true"
        }}
      }}
    }}"#
        ),
        Identity::ClientId(client_id) => format!(
            r#"    {{
      "Effect": "Allow",
      "Action": "iot:Connect",
      "Resource": "{prefix}:client/{}"
    }}"#,
            json_escape(client_id)
        ),
    };
    format!(
        r#"{{
  "Version": "2012-10-17",
  "Statement": [
{connect},
    {{
      "Effect": "Allow",
      "Action": ["iot:Publish", "iot:Receive"],
      "Resource": "{prefix}:topic/*"
    }},
    {{
      "Effect": "Allow",
      "Action": "iot:Subscribe",
      "Resource": "{prefix}:topicfilter/*"
    }}
  ]
}}
"#
    )
}

/// Account ID from an IoT ARN such as a Thing ARN (fallback when STS is unavailable).
pub fn account_from_arn(arn: &str) -> Option<&str> {
    parse_arn(arn).map(|(_, _, account)| account)
}

pub fn default_policy_name(name: &str) -> String {
    let base: String = name
        .chars()
        .map(|c| if is_policy_name_char(c) { c } else { '-' })
        .collect();
    let mut name = format!("{base}-policy");
    name.truncate(128);
    name
}

/// IoT policy names: 1-128 chars of `[A-Za-z0-9_+=,.@-]`.
pub fn validate_policy_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 {
        return Err("Policy name must be 1-128 characters".into());
    }
    if !name.chars().all(is_policy_name_char) {
        return Err("Policy name may only contain letters, digits, and _ + = , . @ -".into());
    }
    Ok(())
}

/// Checks the document is a JSON object with a `Statement`. AWS validates the full grammar.
pub fn validate_policy_document(document: &str) -> Result<(), String> {
    let value: serde_json::Value =
        serde_json::from_str(document).map_err(|e| format!("Invalid JSON: {e}"))?;
    let obj = value
        .as_object()
        .ok_or("Policy document must be a JSON object")?;
    match obj.get("Statement") {
        Some(serde_json::Value::Array(a)) if !a.is_empty() => Ok(()),
        Some(serde_json::Value::Object(_)) => Ok(()),
        _ => Err("Policy document needs a non-empty \"Statement\"".into()),
    }
}

fn is_policy_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_+=,.@-".contains(c)
}

fn json_escape(s: &str) -> String {
    let quoted = serde_json::to_string(s).unwrap_or_default();
    quoted[1..quoted.len() - 1].to_owned()
}

/// `arn:<partition>:iot:<region>:<account>:...` → `(partition, region, account)`.
fn parse_arn(arn: &str) -> Option<(&str, &str, &str)> {
    let mut parts = arn.splitn(6, ':');
    let (Some("arn"), Some(partition), Some("iot"), Some(region), Some(account)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    (!partition.is_empty() && !region.is_empty() && !account.is_empty())
        .then_some((partition, region, account))
}

/// Re-indents JSON for display; returns the input unchanged if it isn't valid JSON.
pub fn pretty_json(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> ArnScope {
        ArnScope::new("aws", "eu-west-1", Some("123456789012"))
    }

    #[test]
    fn thing_policy_follows_best_practice() {
        let doc = default_policy_document(&Identity::Thing("sensor-1".into()), &scope());
        validate_policy_document(&doc).unwrap();
        let v: serde_json::Value = serde_json::from_str(&doc).unwrap();
        let stmts = v["Statement"].as_array().unwrap();
        assert_eq!(stmts[0]["Action"], "iot:Connect");
        assert_eq!(
            stmts[0]["Resource"],
            "arn:aws:iot:eu-west-1:123456789012:client/${iot:Connection.Thing.ThingName}"
        );
        assert_eq!(
            stmts[0]["Condition"]["Bool"]["iot:Connection.Thing.IsAttached"],
            "true"
        );
        assert_eq!(
            stmts[1]["Action"],
            serde_json::json!(["iot:Publish", "iot:Receive"])
        );
        assert_eq!(
            stmts[1]["Resource"],
            "arn:aws:iot:eu-west-1:123456789012:topic/*"
        );
        assert_eq!(stmts[2]["Action"], "iot:Subscribe");
        assert_eq!(
            stmts[2]["Resource"],
            "arn:aws:iot:eu-west-1:123456789012:topicfilter/*"
        );
    }

    #[test]
    fn client_id_policy_uses_literal_client_id() {
        let doc = default_policy_document(&Identity::ClientId("my-app_1".into()), &scope());
        validate_policy_document(&doc).unwrap();
        let v: serde_json::Value = serde_json::from_str(&doc).unwrap();
        let connect = &v["Statement"][0];
        assert_eq!(
            connect["Resource"],
            "arn:aws:iot:eu-west-1:123456789012:client/my-app_1"
        );
        assert!(connect.get("Condition").is_none());
    }

    #[test]
    fn unknown_account_uses_wildcard_and_partition_is_respected() {
        let s = ArnScope::new("aws-cn", "cn-north-1", None);
        let doc = default_policy_document(&Identity::Thing("t".into()), &s);
        assert!(doc.contains("arn:aws-cn:iot:cn-north-1:*:client/"));
        validate_policy_document(&doc).unwrap();
    }

    #[test]
    fn account_from_thing_arn() {
        assert_eq!(
            account_from_arn("arn:aws:iot:us-east-1:111122223333:thing/t"),
            Some("111122223333")
        );
        assert_eq!(account_from_arn("nope"), None);
    }

    #[test]
    fn pretty_json_reindents_or_passes_through() {
        assert_eq!(pretty_json(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_json("not json"), "not json");
    }

    #[test]
    fn policy_name_rules() {
        assert!(validate_policy_name("my-thing_policy.v1@x").is_ok());
        assert!(validate_policy_name("").is_err());
        assert!(validate_policy_name("has space").is_err());
        assert!(validate_policy_name(&"a".repeat(129)).is_err());
        assert_eq!(default_policy_name("a:b"), "a-b-policy");
        assert!(validate_policy_name(&default_policy_name(&"x".repeat(128))).is_ok());
    }

    #[test]
    fn policy_document_rules() {
        assert!(validate_policy_document("not json").is_err());
        assert!(validate_policy_document("[]").is_err());
        assert!(validate_policy_document(r#"{"Version":"2012-10-17"}"#).is_err());
        assert!(validate_policy_document(r#"{"Statement":[]}"#).is_err());
        assert!(validate_policy_document(r#"{"Statement":{"Effect":"Allow"}}"#).is_ok());
    }
}
