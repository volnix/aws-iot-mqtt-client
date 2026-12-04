// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! Simulator inputs as a user edits them (policy text, operation, and connection fields such as
//! the Thing, domain, source IP, and CONNECT session settings), turned into a [`SimContext`]
//! and evaluated. Every front end uses this, so they all decide the same way. [`SimInputs`] is
//! serializable, for front ends that persist it.
//!
//! Region, account, and partition aren't inputs: they come from the AWS session ([`SimEnv`]).

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::sim::{self as policy_sim, MqttOperation, SimContext, Simulation, ThingContext};
use crate::templates::{default_policy_document, ArnScope, Identity};

pub const EXAMPLE_REGION: &str = "us-east-1";
pub const EXAMPLE_ACCOUNT: &str = "123456789012";
pub const EXAMPLE_THING: &str = "my-thing";
const CONNECT_ATTRIBUTES: &str = "iot:ConnectAttributes";
const LAST_WILL_TOPIC: &str = "iot:LastWillTopic";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub enum SimOp {
    #[default]
    Connect,
    Publish,
    Subscribe,
    Receive,
}

/// Simulator inputs, persisted between runs. Region and account aren't stored: they come
/// from the AWS session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct SimInputs {
    pub policy: String,
    pub operation: SimOp,
    pub topic: String,
    pub filter: String,
    pub retain: bool,
    pub client_id: String,
    pub thing_name: String,
    pub attached: bool,
    pub exclusive: bool,
    pub thing_type: String,
    /// Thing attributes, filled in from the registry when a Thing is picked.
    pub thing_attributes: Vec<(String, String)>,
    /// `iot:DomainName`; empty means the key isn't set.
    pub domain_name: String,
    /// The domain is typed rather than picked from the account's endpoints.
    pub domain_custom: bool,
    /// `aws:SourceIp`; empty means the key isn't set.
    pub source_ip: String,
    /// CONNECT with a persistent session (`PersistentConnect` in `iot:ConnectAttributes`).
    pub persistent_session: bool,
    /// CONNECT with a Last Will (`LastWill` in `iot:ConnectAttributes`).
    pub last_will: bool,
    /// The Last Will topic (`iot:LastWillTopic`).
    pub last_will_topic: String,
    /// `key=value` lines for other condition keys, such as `aws:CurrentTime`.
    pub extra: String,
}

impl Default for SimInputs {
    fn default() -> Self {
        Self {
            policy: example_policy(&SimEnv::example()),
            operation: SimOp::Connect,
            topic: format!("{EXAMPLE_THING}/telemetry"),
            filter: format!("{EXAMPLE_THING}/commands/#"),
            retain: false,
            client_id: EXAMPLE_THING.into(),
            thing_name: EXAMPLE_THING.into(),
            attached: true,
            exclusive: false,
            thing_type: String::new(),
            thing_attributes: Vec::new(),
            domain_name: String::new(),
            domain_custom: false,
            source_ip: String::new(),
            persistent_session: false,
            last_will: false,
            last_will_topic: String::new(),
            extra: String::new(),
        }
    }
}

/// Values that come from the app rather than the simulator's inputs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "ts", derive(tsify::Tsify))]
pub struct SimEnv {
    pub partition: String,
    pub region: String,
    pub account: String,
    /// Region and account come from the AWS session (otherwise they're example values).
    pub from_session: bool,
}

impl SimEnv {
    pub fn example() -> Self {
        Self {
            partition: "aws".into(),
            region: EXAMPLE_REGION.into(),
            account: EXAMPLE_ACCOUNT.into(),
            from_session: false,
        }
    }
}

/// The best-practice Thing policy the app creates, as a starting point.
pub fn example_policy(env: &SimEnv) -> String {
    default_policy_document(
        &Identity::Thing(EXAMPLE_THING.into()),
        &ArnScope::new(&env.partition, &env.region, Some(&env.account)),
    )
}

impl SimInputs {
    /// The MQTT operation to check.
    pub fn operation(&self) -> MqttOperation {
        match self.operation {
            SimOp::Connect => MqttOperation::Connect,
            SimOp::Publish => MqttOperation::Publish {
                topic: self.topic.trim().to_owned(),
                retain: self.retain,
            },
            SimOp::Subscribe => MqttOperation::Subscribe {
                filter: self.filter.trim().to_owned(),
            },
            SimOp::Receive => MqttOperation::Receive {
                topic: self.topic.trim().to_owned(),
            },
        }
    }

    /// The connection context the policy is evaluated in, or a message for the first input
    /// that isn't valid.
    pub fn context(&self, env: &SimEnv) -> Result<SimContext, String> {
        let mut extra = BTreeMap::new();
        let mut lists = BTreeMap::new();
        let domain = self.domain_name.trim();
        if !domain.is_empty() {
            extra.insert("iot:DomainName".to_owned(), domain.to_owned());
        }
        let ip = self.source_ip.trim();
        if !ip.is_empty() {
            ip.parse::<IpAddr>()
                .map_err(|_| format!("Source IP: {ip:?} isn't an IP address"))?;
            extra.insert("aws:SourceIp".to_owned(), ip.to_owned());
        }
        // Connect attributes describe the CONNECT packet, so only CONNECT has them.
        if self.operation == SimOp::Connect {
            let mut attributes = Vec::new();
            if self.persistent_session {
                attributes.push("PersistentConnect".to_owned());
            }
            if self.last_will {
                attributes.push("LastWill".to_owned());
                let topic = self.last_will_topic.trim();
                if !topic.is_empty() {
                    extra.insert(
                        LAST_WILL_TOPIC.to_owned(),
                        format!(
                            "arn:{}:iot:{}:{}:topic/{topic}",
                            env.partition, env.region, env.account
                        ),
                    );
                }
            }
            lists.insert(CONNECT_ATTRIBUTES.to_owned(), attributes);
        }
        extra.extend(
            policy_sim::parse_key_values(&self.extra)
                .map_err(|e| format!("Other condition keys: {e}"))?,
        );

        let thing_name = self.thing_name.trim();
        Ok(SimContext {
            partition: env.partition.clone(),
            region: env.region.clone(),
            account: env.account.clone(),
            client_id: self.client_id.trim().to_owned(),
            thing: (!thing_name.is_empty()).then(|| ThingContext {
                name: thing_name.to_owned(),
                attached: self.attached,
                exclusive: self.exclusive,
                thing_type: Some(self.thing_type.trim().to_owned()).filter(|t| !t.is_empty()),
                attributes: self
                    .thing_attributes
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty())
                    .map(|(k, v)| (k.trim().to_owned(), v.clone()))
                    .collect(),
            }),
            extra,
            lists,
        })
    }

    /// Short description of the connection context, shown when it's collapsed.
    pub fn context_summary(&self, env: &SimEnv) -> String {
        let mut parts = vec![if self.any_client_id() {
            "any client ID".to_owned()
        } else {
            format!("client {}", self.client_id.trim())
        }];
        let thing = self.thing_name.trim();
        if thing.is_empty() {
            parts.push("no Thing".into());
        } else if self.attached {
            parts.push(format!("Thing {thing} (attached)"));
        } else {
            parts.push(format!("Thing {thing} (not attached)"));
        }
        if !self.domain_name.trim().is_empty() {
            parts.push(self.domain_name.trim().to_owned());
        }
        if !self.source_ip.trim().is_empty() {
            parts.push(format!("from {}", self.source_ip.trim()));
        }
        if self.operation == SimOp::Connect {
            if self.persistent_session {
                parts.push("persistent session".into());
            }
            if self.last_will {
                parts.push("Last Will".into());
            }
        }
        parts.push(format!("{} · {}", env.region, env.account));
        parts.join(" · ")
    }

    /// The certificate is attached exclusively to the Thing, so the client may connect with
    /// any client ID.
    pub fn any_client_id(&self) -> bool {
        !self.thing_name.trim().is_empty() && self.attached && self.exclusive
    }

    /// Fills the Thing fields from a registry entry: name, type, and attributes. The client ID
    /// is left as it is.
    pub fn apply_thing(
        &mut self,
        name: &str,
        thing_type: Option<&str>,
        attributes: impl IntoIterator<Item = (String, String)>,
    ) {
        self.thing_name = name.to_owned();
        self.thing_type = thing_type.unwrap_or_default().to_owned();
        self.thing_attributes = attributes.into_iter().collect();
    }

    /// No Thing in the connection.
    pub fn clear_thing(&mut self) {
        self.thing_name.clear();
        self.thing_type.clear();
        self.thing_attributes.clear();
    }
}

/// Runs the simulation for the current inputs.
pub fn evaluate(inputs: &SimInputs, env: &SimEnv) -> Result<Simulation, String> {
    let policy = policy_sim::parse_policy(&inputs.policy)?;
    let ctx = inputs.context(env)?;
    if !inputs.any_client_id() {
        return policy_sim::simulate(&policy, &inputs.operation(), &ctx);
    }
    let (mut sim, client_id) =
        policy_sim::simulate_any_client_id(&policy, &inputs.operation(), &ctx)?;
    let note = if sim
        .checks
        .first()
        .is_some_and(|c| c.check.action == "iot:Connect" && !c.allowed)
    {
        "With the exclusive attachment the client ID can be anything, but the policy doesn't allow any to connect.".to_owned()
    } else if client_id == inputs.thing_name.trim() {
        format!("Checked with the Thing name, {client_id}, as the client ID.")
    } else {
        format!("With the exclusive attachment the client ID can be anything the policy allows; checked as {client_id}.")
    };
    sim.summary = format!("{} {note}", sim.summary);
    Ok(sim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Decision;

    fn env() -> SimEnv {
        SimEnv::example()
    }

    #[test]
    fn default_inputs_evaluate_and_accept_connect() {
        let settings = SimInputs::default();
        let sim = evaluate(&settings, &env()).unwrap();
        assert_eq!(sim.decision, Decision::Accept, "{}", sim.summary);
        assert!(sim.certain);
    }

    #[test]
    fn default_policy_rejects_connect_with_another_client_id() {
        let settings = SimInputs {
            client_id: "intruder".into(),
            ..Default::default()
        };
        let sim = evaluate(&settings, &env()).unwrap();
        assert_eq!(sim.decision, Decision::Reject);
    }

    #[test]
    fn every_operation_evaluates_with_defaults() {
        for op in [
            SimOp::Connect,
            SimOp::Publish,
            SimOp::Subscribe,
            SimOp::Receive,
        ] {
            let settings = SimInputs {
                operation: op,
                ..Default::default()
            };
            let sim = evaluate(&settings, &env()).unwrap();
            assert_eq!(sim.decision, Decision::Accept, "{op:?}: {}", sim.summary);
        }
    }

    #[test]
    fn bad_inputs_are_reported() {
        let settings = SimInputs {
            extra: "not a pair".into(),
            ..Default::default()
        };
        assert!(evaluate(&settings, &env())
            .unwrap_err()
            .starts_with("Other condition keys"));
        let settings = SimInputs {
            source_ip: "nope".into(),
            ..Default::default()
        };
        assert!(evaluate(&settings, &env())
            .unwrap_err()
            .starts_with("Source IP"));
    }

    #[test]
    fn connection_fields_become_condition_keys() {
        let settings = SimInputs {
            domain_name: "iot.example.com".into(),
            source_ip: "203.0.113.10".into(),
            persistent_session: true,
            last_will: true,
            last_will_topic: "my/will".into(),
            thing_attributes: vec![("envType".into(), "prod".into()), (" ".into(), "x".into())],
            ..Default::default()
        };
        let ctx = settings.context(&env()).unwrap();
        assert_eq!(ctx.extra["iot:DomainName"], "iot.example.com");
        assert_eq!(ctx.extra["aws:SourceIp"], "203.0.113.10");
        assert_eq!(
            ctx.extra[LAST_WILL_TOPIC],
            "arn:aws:iot:us-east-1:123456789012:topic/my/will"
        );
        assert_eq!(
            ctx.lists[CONNECT_ATTRIBUTES],
            ["PersistentConnect", "LastWill"]
        );
        let thing = ctx.thing.unwrap();
        assert_eq!(thing.attributes.len(), 1);
        assert_eq!(thing.attributes["envType"], "prod");

        // Connect attributes only exist for CONNECT; unset fields add no keys.
        let publish = SimInputs {
            operation: SimOp::Publish,
            ..settings
        };
        let ctx = publish.context(&env()).unwrap();
        assert!(!ctx.lists.contains_key(CONNECT_ATTRIBUTES));
        assert!(!ctx.extra.contains_key(LAST_WILL_TOPIC));
        let ctx = SimInputs::default().context(&env()).unwrap();
        assert!(!ctx.extra.contains_key("iot:DomainName"));
        assert!(!ctx.extra.contains_key("aws:SourceIp"));
        assert!(ctx.lists[CONNECT_ATTRIBUTES].is_empty());
    }

    #[test]
    fn domain_condition_follows_the_picked_domain() {
        let policy = r#"{"Version":"2012-10-17","Statement":{"Effect":"Allow","Action":"iot:Connect","Resource":"*","Condition":{"StringEquals":{"iot:DomainName":"iot.example.com"}}}}"#;
        let mut settings = SimInputs {
            policy: policy.into(),
            ..Default::default()
        };
        assert_eq!(
            evaluate(&settings, &env()).unwrap().decision,
            Decision::Reject
        );
        settings.domain_name = "iot.example.com".into();
        assert_eq!(
            evaluate(&settings, &env()).unwrap().decision,
            Decision::Accept
        );
    }

    #[test]
    fn exclusive_attachment_ignores_the_typed_client_id() {
        // The default policy pins the client ID to the Thing name.
        let mut settings = SimInputs {
            client_id: "anything".into(),
            ..Default::default()
        };
        assert_eq!(
            evaluate(&settings, &env()).unwrap().decision,
            Decision::Reject
        );
        settings.exclusive = true;
        assert!(settings.any_client_id());
        let sim = evaluate(&settings, &env()).unwrap();
        assert_eq!(sim.decision, Decision::Accept, "{}", sim.summary);
        assert!(sim.summary.contains("Thing name"), "{}", sim.summary);
        assert!(settings
            .context_summary(&env())
            .starts_with("any client ID"));
    }

    #[test]
    fn picking_a_thing_fills_type_and_attributes_but_keeps_the_client_id() {
        let mut settings = SimInputs::default();
        settings.apply_thing(
            "sensor-1",
            Some("Sensor"),
            [("location".to_owned(), "Seattle".to_owned())],
        );
        assert_eq!(settings.client_id, EXAMPLE_THING);
        assert_eq!(settings.thing_type, "Sensor");
        assert_eq!(
            settings.thing_attributes,
            [("location".into(), "Seattle".into())]
        );
        settings.clear_thing();
        assert!(settings.thing_name.is_empty() && settings.thing_attributes.is_empty());
    }

    #[test]
    fn context_summary_describes_thing_attachment() {
        let mut settings = SimInputs::default();
        assert!(settings.context_summary(&env()).contains("(attached)"));
        settings.attached = false;
        assert!(settings.context_summary(&env()).contains("not attached"));
        settings.thing_name.clear();
        assert!(settings.context_summary(&env()).contains("no Thing"));
    }

    /// Front ends in other languages read results as JSON; keep the shape stable.
    #[test]
    fn results_and_inputs_round_trip_as_json() {
        let inputs = SimInputs::default();
        let sim = evaluate(&inputs, &env()).unwrap();
        let json = serde_json::to_value(&sim).unwrap();
        assert_eq!(json["decision"], "Accept");
        assert_eq!(json["certain"], true);
        assert_eq!(json["checks"][0]["check"]["action"], "iot:Connect");
        assert_eq!(
            json["checks"][0]["check"]["resource"],
            "arn:aws:iot:us-east-1:123456789012:client/my-thing"
        );
        assert_eq!(json["checks"][0]["allowed"], true);
        let trace = &json["checks"][0]["trace"][0];
        assert_eq!(trace["effect"], "Allow");
        assert_eq!(trace["outcome"], "Applies");

        let text = serde_json::to_string(&inputs).unwrap();
        let back: SimInputs = serde_json::from_str(&text).unwrap();
        assert_eq!(back, inputs);
        // Every field is optional when reading, so a front end can send only what it sets.
        let partial: SimInputs =
            serde_json::from_str(r#"{"operation":"Publish","topic":"a/b"}"#).unwrap();
        assert_eq!(partial.operation, SimOp::Publish);
        assert_eq!(partial.client_id, EXAMPLE_THING);
    }

    #[test]
    fn old_settings_with_removed_fields_still_load() {
        let old = r#"{"policy":"{}","region":"eu-west-1","account":"123456789012","attributes":"a=b","client_id":"c"}"#;
        let settings: SimInputs = serde_json::from_str(old).unwrap();
        assert_eq!(settings.client_id, "c");
    }
}
