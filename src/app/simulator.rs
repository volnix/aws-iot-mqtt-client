// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The "Policy simulator" tab: edit an IoT policy, pick an MQTT operation and connection
//! context, and see whether AWS IoT Core would accept or reject it. Evaluation is local and
//! live: the inputs and their evaluation are `iot_policy::inputs` (re-exported here), and this
//! module is the egui UI for them. AWS calls are reads that fill in the context (policies,
//! Things), plus `CreatePolicy` after the user confirms in the Create policy dialog.

use std::net::IpAddr;

use egui::RichText;

use super::{modal_frame, show_error, AppMsg, IdentityMode, MqttApp};
use crate::aws::ThingSummary;
use crate::error::AppError;
use crate::icons;
use crate::policy_sim::{self, Decision, Effect, Outcome, Simulation};
use crate::provision;
use crate::public_ip;
use crate::theme::{self, Palette, Severity};

pub use iot_policy::inputs::*;

/// With at most this many Things in the account, the Thing is picked from a list; otherwise
/// it's typed and checked with `DescribeThing`.
pub const THING_DROPDOWN_MAX: usize = 10;

/// The Create policy dialog.
pub struct CreatePolicyDialog {
    pub name: String,
    pub running: bool,
    pub error: Option<AppError>,
}

/// Non-persisted simulator UI state.
#[derive(Default)]
pub struct SimState {
    pub policies: Option<Result<Vec<String>, AppError>>,
    pub policies_loading: bool,
    pub selected_policy: Option<String>,
    pub document_loading: bool,
    pub load_error: Option<AppError>,
    /// The document as loaded, to show "Edited" once it changes.
    pub loaded_document: Option<String>,
    pub show_context: bool,
    pub show_trace: bool,
    pub show_extra: bool,
    /// A typed Thing name being checked with `DescribeThing`.
    pub thing_lookup_loading: bool,
    pub thing_lookup_error: Option<AppError>,
    /// The Thing name last confirmed to exist in the registry.
    pub thing_verified: Option<String>,
    pub public_ip_loading: bool,
    pub public_ip_error: Option<AppError>,
    pub create: Option<CreatePolicyDialog>,
}

impl MqttApp {
    /// Region and account from the AWS session (example values without one).
    pub(super) fn sim_env(&self) -> SimEnv {
        match &self.aws.session {
            Some(session) => SimEnv {
                partition: session.partition().to_owned(),
                region: session.region.clone(),
                account: session.account().unwrap_or(EXAMPLE_ACCOUNT).to_owned(),
                from_session: session.account().is_some(),
            },
            None => SimEnv::example(),
        }
    }

    /// Copies the Client tab's connection settings into the simulator.
    fn sim_use_client_context(&mut self) {
        if let Some(client_id) = self.effective_client_id() {
            self.settings.sim.client_id = client_id;
        }
        match self.settings.mode {
            IdentityMode::Thing => {
                if let Some(name) = self.settings.thing.clone() {
                    match self.aws.things.iter().find(|t| t.name == name) {
                        Some(thing) => {
                            apply_registry_thing(&mut self.settings.sim, thing);
                            self.sim.thing_verified = Some(name);
                        }
                        None => self.settings.sim.thing_name = name,
                    }
                }
            }
            IdentityMode::ClientId => self.settings.sim.clear_thing(),
        }
        let endpoint = self.settings.endpoint.trim();
        if !endpoint.is_empty() {
            self.settings.sim.domain_custom =
                !self.aws.endpoints.iter().any(|e| e.domain_name == endpoint);
            self.settings.sim.domain_name = endpoint.to_owned();
        }
        self.settings.sim.persistent_session = !self.settings.clean_session;
        self.settings.sim.last_will = self.settings.will_enabled;
        self.settings.sim.last_will_topic = self.settings.will_topic.trim().to_owned();
    }

    fn sim_load_policy_list(&mut self, ctx: &egui::Context) {
        let Some(session) = self.aws.session.clone() else {
            return;
        };
        self.sim.policies_loading = true;
        self.sim.load_error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = session.list_policies().await;
            let _ = tx.send(AppMsg::SimPolicies { result });
            ctx.request_repaint();
        });
    }

    pub(super) fn sim_load_document(&mut self, ctx: &egui::Context, name: String) {
        let Some(session) = self.aws.session.clone() else {
            return;
        };
        self.sim.document_loading = true;
        self.sim.load_error = None;
        self.sim.selected_policy = Some(name.clone());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = session.get_policy_document(&name).await;
            let _ = tx.send(AppMsg::SimPolicyDocument { name, result });
            ctx.request_repaint();
        });
    }

    /// Checks a typed Thing name: the loaded list first, then `DescribeThing`.
    fn sim_lookup_thing(&mut self, ctx: &egui::Context) {
        let name = self.settings.sim.thing_name.trim().to_owned();
        if name.is_empty() {
            return;
        }
        if let Some(thing) = self.aws.things.iter().find(|t| t.name == name).cloned() {
            self.apply_sim_thing(Ok(thing));
            return;
        }
        let Some(session) = self.aws.session.clone() else {
            return;
        };
        self.sim.thing_lookup_loading = true;
        self.sim.thing_lookup_error = None;
        let generation = self.aws.generation;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = session.describe_thing(&name).await;
            let _ = tx.send(AppMsg::SimThingLookup { generation, result });
            ctx.request_repaint();
        });
    }

    fn sim_lookup_public_ip(&mut self, ctx: &egui::Context) {
        self.sim.public_ip_loading = true;
        self.sim.public_ip_error = None;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        self.rt.spawn(async move {
            let result = public_ip::lookup().await;
            let _ = tx.send(AppMsg::SimPublicIp { result });
            ctx.request_repaint();
        });
    }

    pub(super) fn apply_sim_policies(&mut self, result: Result<Vec<String>, AppError>) {
        self.sim.policies_loading = false;
        self.sim.policies = Some(result);
    }

    pub(super) fn apply_sim_document(&mut self, name: String, result: Result<String, AppError>) {
        if self.sim.selected_policy.as_deref() != Some(name.as_str()) {
            return;
        }
        self.sim.document_loading = false;
        match result {
            Ok(document) => {
                self.settings.sim.policy = document.clone();
                self.sim.loaded_document = Some(document);
            }
            Err(e) => self.sim.load_error = Some(e),
        }
    }

    pub(super) fn apply_sim_thing(&mut self, result: Result<ThingSummary, AppError>) {
        self.sim.thing_lookup_loading = false;
        match result {
            Ok(thing) => {
                apply_registry_thing(&mut self.settings.sim, &thing);
                self.sim.thing_verified = Some(thing.name);
                self.sim.thing_lookup_error = None;
            }
            Err(e) => {
                self.sim.thing_verified = None;
                self.sim.thing_lookup_error = Some(e);
            }
        }
    }

    pub(super) fn apply_sim_public_ip(&mut self, result: Result<IpAddr, AppError>) {
        self.sim.public_ip_loading = false;
        match result {
            Ok(ip) => self.settings.sim.source_ip = ip.to_string(),
            Err(e) => self.sim.public_ip_error = Some(e),
        }
    }

    pub(super) fn apply_sim_policy_created(
        &mut self,
        ctx: &egui::Context,
        name: String,
        document: String,
        result: Result<String, AppError>,
    ) {
        let Some(dialog) = self.sim.create.as_mut() else {
            return;
        };
        dialog.running = false;
        match result {
            Ok(_arn) => {
                self.sim.create = None;
                self.sim.selected_policy = Some(name.clone());
                self.sim.loaded_document = Some(document);
                if let Some(Ok(list)) = &mut self.sim.policies {
                    if !list.contains(&name) {
                        list.push(name.clone());
                        list.sort_by_key(|n| n.to_lowercase());
                    }
                }
                theme::show_toast(ctx, format!("Created policy {name}"));
            }
            Err(e) => dialog.error = Some(e),
        }
    }

    // -----------------------------------------------------------------------------------------
    // UI
    // -----------------------------------------------------------------------------------------

    pub(super) fn simulator_view(&mut self, ui: &mut egui::Ui) {
        let gap = theme::metrics(ui).gap;
        let env = self.sim_env();
        let result = evaluate(&self.settings.sim, &env);
        // Both columns' last cards extend to the bottom, so they end level.
        let bottom = ui.max_rect().bottom();
        ui.spacing_mut().item_spacing.x = gap;
        ui.columns(2, |columns| {
            // Left: the editor fills the column height.
            theme::card_to(&mut columns[0], bottom, |ui| {
                self.sim_policy_editor(ui, &env)
            });
            // Right: request and result scroll together when details are expanded.
            egui::ScrollArea::vertical()
                .id_salt("sim_right")
                .auto_shrink([false, false])
                .show(&mut columns[1], |ui| {
                    ui.spacing_mut().item_spacing.y = gap;
                    theme::card(ui, |ui| self.sim_request(ui, &env));
                    theme::card_to(ui, bottom, |ui| self.sim_result(ui, &result));
                });
        });
    }

    fn sim_policy_editor(&mut self, ui: &mut egui::Ui, env: &SimEnv) {
        let p = Palette::of(ui);
        theme::card_title(ui, "Policy document", |ui| {
            if theme::link_button(ui, "Reset to example").clicked() {
                self.settings.sim.policy = example_policy(env);
                self.sim.selected_policy = None;
                self.sim.loaded_document = None;
            }
        });
        self.sim_policy_loader(ui);

        let parsed = policy_sim::parse_policy(&self.settings.sim.policy);
        // Fill the column, leaving room under the editor for the status and create lines.
        let reserve = if self.aws.session.is_some() {
            110.0
        } else {
            70.0
        };
        let height = (ui.available_height() - reserve).clamp(220.0, 4000.0);
        theme::inset(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("sim_policy")
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.settings.sim.policy)
                            .code_editor()
                            .frame(egui::Frame::new())
                            .desired_rows(22)
                            .desired_width(f32::INFINITY),
                    );
                });
        });
        match &parsed {
            Ok(policy) => {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(icons::CHECK).small().color(p.ok));
                    let n = policy.statements.len();
                    theme::hint(
                        ui,
                        format!("{n} statement{}", if n == 1 { "" } else { "s" }),
                    );
                    if self
                        .sim
                        .loaded_document
                        .as_ref()
                        .is_some_and(|d| *d != self.settings.sim.policy)
                    {
                        theme::pill(ui, "Edited", p.info);
                    }
                    if theme::link_button(ui, "Format").clicked() {
                        self.settings.sim.policy =
                            provision::pretty_json(&self.settings.sim.policy);
                    }
                });
                for warning in &policy.warnings {
                    ui.label(
                        RichText::new(format!("{} {warning}", icons::WARNING))
                            .small()
                            .color(p.warn),
                    );
                }
            }
            Err(e) => {
                ui.label(
                    RichText::new(format!("{} {e}", icons::WARNING))
                        .small()
                        .color(p.err),
                );
            }
        }

        if self.aws.session.is_some() {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let button = theme::primary_button(ui, format!("{} Create policy…", icons::CLOUD));
                if ui
                    .add_enabled(parsed.is_ok() && self.sim.create.is_none(), button)
                    .on_hover_text("Create this policy in your AWS account (CreatePolicy)")
                    .clicked()
                {
                    self.sim.create = Some(CreatePolicyDialog {
                        name: self.sim_default_policy_name(),
                        running: false,
                        error: None,
                    });
                }
                theme::hint(ui, format!("In {} · {}", env.region, env.account));
            });
        }
    }

    /// A free name based on the Thing or client ID.
    fn sim_default_policy_name(&self) -> String {
        let sim = &self.settings.sim;
        let base = [sim.thing_name.trim(), sim.client_id.trim()]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or("simulated");
        let name = provision::default_policy_name(base);
        let taken = |n: &String| matches!(&self.sim.policies, Some(Ok(list)) if list.contains(n));
        if !taken(&name) {
            return name;
        }
        (2..100)
            .map(|i| format!("{name}-{i}"))
            .find(|n| !taken(n))
            .unwrap_or(name)
    }

    /// "Load from account": pick an existing policy (ListPolicies, then GetPolicy).
    fn sim_policy_loader(&mut self, ui: &mut egui::Ui) {
        if self.aws.session.is_none() {
            theme::hint(
                ui,
                "Paste a policy, or load your AWS account in the Client tab to pick an existing one.",
            );
            return;
        }
        let mut pick: Option<String> = None;
        ui.horizontal(|ui| match &self.sim.policies {
            None => {
                let button = theme::ghost_button(ui, format!("{} Load from account", icons::CLOUD));
                if ui.add_enabled(!self.sim.policies_loading, button).clicked() {
                    self.sim_load_policy_list(ui.ctx());
                }
                if self.sim.policies_loading {
                    ui.spinner();
                }
            }
            Some(Ok(list)) if list.is_empty() => {
                theme::hint(ui, "No policies in this account and region.");
            }
            Some(Ok(list)) => {
                let label = self
                    .sim
                    .selected_policy
                    .clone()
                    .unwrap_or_else(|| "Choose a policy…".into());
                egui::ComboBox::from_id_salt("sim_policy_pick")
                    .selected_text(label)
                    .width((ui.available_width() - 40.0).max(160.0))
                    .show_ui(ui, |ui| {
                        for name in list {
                            let selected = self.sim.selected_policy.as_deref() == Some(name);
                            if ui.selectable_label(selected, name).clicked() {
                                pick = Some(name.clone());
                            }
                        }
                    });
                if self.sim.document_loading {
                    ui.spinner();
                } else if theme::icon_button(ui, icons::REFRESH, "Reload policy list", true)
                    .clicked()
                {
                    self.sim.policies = None;
                    self.sim_load_policy_list(ui.ctx());
                }
            }
            Some(Err(e)) => {
                ui.label(
                    RichText::new(e.summary())
                        .small()
                        .color(Palette::of(ui).err),
                )
                .on_hover_text(e.full());
                if theme::link_button(ui, "Retry").clicked() {
                    self.sim.policies = None;
                    self.sim_load_policy_list(ui.ctx());
                }
            }
        });
        if let Some(name) = pick {
            self.sim_load_document(ui.ctx(), name);
        }
        if self.sim.load_error.is_some() {
            show_error(ui, self.sim.load_error.as_ref());
        }
    }

    fn sim_request(&mut self, ui: &mut egui::Ui, env: &SimEnv) {
        let p = Palette::of(ui);
        theme::card_title(ui, "MQTT operation", |_| {});
        theme::segmented(
            ui,
            &mut self.settings.sim.operation,
            &[
                (SimOp::Connect, "CONNECT"),
                (SimOp::Publish, "PUBLISH"),
                (SimOp::Subscribe, "SUBSCRIBE"),
                (SimOp::Receive, "Receive"),
            ],
            true,
        );
        let sim = &mut self.settings.sim;
        let (explain, action) = match sim.operation {
            SimOp::Connect => (
                "The client opens a connection.",
                "iot:Connect on client/<client ID>",
            ),
            SimOp::Publish => (
                "The client publishes a message.",
                "iot:Publish on topic/<topic>, plus iot:RetainPublish if retained",
            ),
            SimOp::Subscribe => (
                "The client subscribes to a topic filter.",
                "iot:Subscribe on topicfilter/<filter>",
            ),
            SimOp::Receive => (
                "The broker delivers a PUBLISH to this client (it must also be subscribed).",
                "iot:Receive on topic/<topic>",
            ),
        };
        theme::hint(ui, explain);
        ui.label(RichText::new(action).small().monospace().color(p.muted));

        egui::Grid::new("sim_request_grid")
            .num_columns(2)
            .spacing([16.0, 10.0])
            .show(ui, |ui| {
                match sim.operation {
                    SimOp::Connect => {
                        theme::field_label(ui, "Session");
                        ui.vertical(|ui| {
                            ui.checkbox(
                                &mut sim.persistent_session,
                                "Persistent session (clean session off)",
                            )
                            .on_hover_text("Adds PersistentConnect to iot:ConnectAttributes");
                            ui.checkbox(&mut sim.last_will, "Last Will").on_hover_text(
                                "Adds LastWill to iot:ConnectAttributes and sets iot:LastWillTopic",
                            );
                            if sim.last_will {
                                ui.add(
                                    egui::TextEdit::singleline(&mut sim.last_will_topic)
                                        .hint_text("Last Will topic")
                                        .desired_width(260.0),
                                );
                            }
                        });
                        ui.end_row();
                    }
                    SimOp::Publish | SimOp::Receive => {
                        theme::field_label(ui, "Topic");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut sim.topic)
                                    .hint_text("sensors/room-1/temperature")
                                    .desired_width(260.0),
                            );
                            if sim.operation == SimOp::Publish {
                                ui.checkbox(&mut sim.retain, "Retain");
                            }
                        });
                        ui.end_row();
                    }
                    SimOp::Subscribe => {
                        theme::field_label(ui, "Topic filter");
                        ui.add(
                            egui::TextEdit::singleline(&mut sim.filter)
                                .hint_text("sensors/+/temperature")
                                .desired_width(260.0),
                        );
                        ui.end_row();
                    }
                }
                theme::field_label(ui, "Client ID");
                if sim.any_client_id() {
                    ui.vertical(|ui| {
                        ui.label("Any");
                        theme::hint(
                            ui,
                            "The certificate is attached exclusively to the Thing, so the client ID doesn't have to match its name.",
                        );
                    });
                } else {
                    ui.add(
                        egui::TextEdit::singleline(&mut sim.client_id)
                            .hint_text("Client ID in CONNECT")
                            .desired_width(260.0),
                    );
                }
                ui.end_row();
            });

        ui.horizontal(|ui| {
            theme::disclosure(ui, &mut self.sim.show_context, "Connection context");
            if !self.sim.show_context {
                theme::hint(ui, self.settings.sim.context_summary(env));
            }
        });
        if self.sim.show_context {
            self.sim_context(ui, env);
        }
    }

    fn sim_context(&mut self, ui: &mut egui::Ui, env: &SimEnv) {
        let have_client = self.effective_client_id().is_some() || self.aws.session.is_some();
        if have_client
            && theme::link_button(ui, "Use the Client tab's connection settings").clicked()
        {
            self.sim_use_client_context();
        }
        theme::inset(ui, |ui| {
            egui::Grid::new("sim_context_grid")
                .num_columns(2)
                .spacing([16.0, 9.0])
                .show(ui, |ui| {
                    theme::field_label(ui, "Thing");
                    self.sim_thing_picker(ui);
                    ui.end_row();

                    let sim = &mut self.settings.sim;
                    if !sim.thing_name.trim().is_empty() {
                        theme::field_label(ui, "Attachment");
                        ui.vertical(|ui| {
                            ui.checkbox(&mut sim.attached, "Certificate is attached to the Thing");
                            ui.add_enabled(
                                sim.attached,
                                egui::Checkbox::new(&mut sim.exclusive, "Exclusive attachment"),
                            )
                            .on_hover_text(
                                "With a non-exclusive attachment, thing policy variables only resolve when the client ID equals the Thing name.",
                            );
                        });
                        ui.end_row();

                        theme::field_label(ui, "Thing type");
                        ui.add(
                            egui::TextEdit::singleline(&mut sim.thing_type)
                                .hint_text("None")
                                .desired_width(220.0),
                        );
                        ui.end_row();

                        theme::field_label(ui, "Attributes");
                        ui.vertical(|ui| attributes_editor(ui, &mut sim.thing_attributes));
                        ui.end_row();
                    }

                    theme::field_label(ui, "Domain name");
                    self.sim_domain_picker(ui);
                    ui.end_row();

                    theme::field_label(ui, "Source IP");
                    self.sim_source_ip(ui);
                    ui.end_row();

                    theme::field_label(ui, "Account");
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("{} · {}", env.region, env.account))
                                .monospace(),
                        );
                        theme::hint(
                            ui,
                            if env.from_session {
                                format!("From AWS profile {}", self.settings.profile)
                            } else {
                                "Example values. Load your AWS account in the Client tab to use yours."
                                    .to_owned()
                            },
                        );
                    });
                    ui.end_row();
                });
        });

        theme::disclosure(ui, &mut self.sim.show_extra, "Other condition keys");
        if self.sim.show_extra {
            theme::hint(
                ui,
                "One key=value per line, such as aws:CurrentTime. These override the values above.",
            );
            ui.add(
                egui::TextEdit::multiline(&mut self.settings.sim.extra)
                    .hint_text("aws:CurrentTime=2026-01-01T00:00:00Z")
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
        }
    }

    /// A list of the account's Things when there are only a few; otherwise a name that's
    /// checked against the registry. Without an AWS session, a plain name field.
    fn sim_thing_picker(&mut self, ui: &mut egui::Ui) {
        let p = Palette::of(ui);
        if self.aws.session.is_none() {
            ui.add(
                egui::TextEdit::singleline(&mut self.settings.sim.thing_name)
                    .hint_text("None")
                    .desired_width(220.0),
            );
            return;
        }
        if self.aws.things_loading {
            ui.spinner();
            return;
        }
        let few = self.aws.things.len() <= THING_DROPDOWN_MAX && !self.aws.things_has_more;
        if few {
            let current = self.settings.sim.thing_name.trim().to_owned();
            let selected_text = if current.is_empty() {
                "None".to_owned()
            } else if self.aws.things.iter().any(|t| t.name == current) {
                current.clone()
            } else {
                format!("{current} (not in this account)")
            };
            let mut picked: Option<Option<ThingSummary>> = None;
            egui::ComboBox::from_id_salt("sim_thing")
                .selected_text(selected_text)
                .width(220.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(current.is_empty(), "None").clicked() {
                        picked = Some(None);
                    }
                    for thing in &self.aws.things {
                        let response = ui.selectable_label(current == thing.name, &thing.name);
                        let response = match &thing.thing_type {
                            Some(kind) => response.on_hover_text(format!("Type: {kind}")),
                            None => response,
                        };
                        if response.clicked() {
                            picked = Some(Some(thing.clone()));
                        }
                    }
                });
            match picked {
                Some(Some(thing)) => {
                    self.sim.thing_verified = Some(thing.name.clone());
                    apply_registry_thing(&mut self.settings.sim, &thing);
                }
                Some(None) => {
                    self.sim.thing_verified = None;
                    self.settings.sim.clear_thing();
                }
                None => {}
            }
            return;
        }

        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let response = ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sim.thing_name)
                        .hint_text("Thing name, or empty for none")
                        .desired_width(220.0),
                );
                let typed = self.settings.sim.thing_name.trim().to_owned();
                let can_check = !typed.is_empty() && !self.sim.thing_lookup_loading;
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let check = ui
                    .add_enabled(can_check, theme::ghost_button(ui, "Check"))
                    .on_hover_text("Look up this exact Thing name in the account (DescribeThing)")
                    .clicked();
                if can_check && (check || enter) {
                    self.sim_lookup_thing(ui.ctx());
                }
                if self.sim.thing_lookup_loading {
                    ui.spinner();
                } else if !typed.is_empty() {
                    if self.sim.thing_verified.as_deref() == Some(typed.as_str()) {
                        ui.label(RichText::new(icons::CHECK).small().color(p.ok))
                            .on_hover_text("Found in the registry");
                    } else {
                        theme::hint(ui, "Not checked");
                    }
                }
            });
            theme::hint(
                ui,
                format!(
                    "This account has more than {THING_DROPDOWN_MAX} Things. Type a name and check it."
                ),
            );
            if self.sim.thing_lookup_error.is_some() {
                show_error(ui, self.sim.thing_lookup_error.as_ref());
            }
        });
    }

    /// The account's endpoints (from the Client tab's discovery), "Not set", or a typed domain.
    fn sim_domain_picker(&mut self, ui: &mut egui::Ui) {
        let p = Palette::of(ui);
        let sim = &mut self.settings.sim;
        let endpoints: Vec<_> = self
            .aws
            .endpoints
            .iter()
            .filter(|e| e.is_enabled())
            .collect();
        if endpoints.is_empty() {
            ui.add(
                egui::TextEdit::singleline(&mut sim.domain_name)
                    .hint_text("Not set")
                    .desired_width(260.0),
            );
            return;
        }
        let domain = sim.domain_name.trim().to_owned();
        let current = (!sim.domain_custom)
            .then(|| endpoints.iter().find(|e| e.domain_name == domain))
            .flatten();
        let selected_text = match current {
            Some(e) => e.label.clone(),
            None if sim.domain_custom || !domain.is_empty() => "Custom".to_owned(),
            None => "Not set".to_owned(),
        };
        let show_text = sim.domain_custom || (current.is_none() && !domain.is_empty());
        ui.vertical(|ui| {
            egui::ComboBox::from_id_salt("sim_domain")
                .selected_text(selected_text)
                .width(220.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(!sim.domain_custom && domain.is_empty(), "Not set")
                        .clicked()
                    {
                        sim.domain_name.clear();
                        sim.domain_custom = false;
                    }
                    for endpoint in &endpoints {
                        let selected = !sim.domain_custom && domain == endpoint.domain_name;
                        if ui
                            .selectable_label(selected, &endpoint.label)
                            .on_hover_text(&endpoint.domain_name)
                            .clicked()
                        {
                            sim.domain_name = endpoint.domain_name.clone();
                            sim.domain_custom = false;
                        }
                    }
                    if ui.selectable_label(sim.domain_custom, "Custom…").clicked() {
                        sim.domain_custom = true;
                    }
                });
            if show_text {
                ui.add(
                    egui::TextEdit::singleline(&mut sim.domain_name)
                        .hint_text("iot.example.com")
                        .desired_width(260.0),
                );
            } else if current.is_some() {
                ui.label(RichText::new(&domain).monospace().small().color(p.muted));
            }
        });
    }

    fn sim_source_ip(&mut self, ui: &mut egui::Ui) {
        let p = Palette::of(ui);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.settings.sim.source_ip)
                        .hint_text("Not set")
                        .desired_width(160.0),
                );
                let button = theme::ghost_button(ui, "Use my public IP");
                if ui
                    .add_enabled(!self.sim.public_ip_loading, button)
                    .on_hover_text(format!(
                        "Asks {} for the address this computer connects from",
                        public_ip::SERVICE_HOST
                    ))
                    .clicked()
                {
                    self.sim_lookup_public_ip(ui.ctx());
                }
                if self.sim.public_ip_loading {
                    ui.spinner();
                }
            });
            let ip = self.settings.sim.source_ip.trim();
            if !ip.is_empty() && ip.parse::<IpAddr>().is_err() {
                ui.label(
                    RichText::new("Not an IPv4 or IPv6 address")
                        .small()
                        .color(p.warn),
                );
            }
            if self.sim.public_ip_error.is_some() {
                show_error(ui, self.sim.public_ip_error.as_ref());
            }
        });
    }

    fn sim_result(&mut self, ui: &mut egui::Ui, result: &Result<Simulation, String>) {
        let p = Palette::of(ui);
        let sim = match result {
            Ok(sim) => sim,
            Err(e) => {
                theme::card_title(ui, "Result", |_| {});
                ui.label(RichText::new(e).color(p.warn));
                return;
            }
        };
        let (word, color, icon) = match sim.decision {
            Decision::Accept => ("Accept", p.ok, icons::CHECK),
            Decision::Reject => ("Reject", p.err, icons::CLOSE),
        };
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(color.gamma_multiply(0.14))
                .corner_radius(egui::CornerRadius::same(theme::metrics(ui).control_radius))
                .inner_margin(egui::Margin::symmetric(10, 3))
                .show(ui, |ui| {
                    ui.label(theme::title(format!("{icon} {word}")).color(color));
                });
            if !sim.certain {
                theme::pill(ui, "Not certain", p.warn);
            }
        });
        ui.label(RichText::new(&sim.summary));
        if !sim.certain {
            theme::banner(ui, Severity::Warning, icons::WARNING, false, |ui| {
                ui.label(
                    RichText::new(
                        "Part of the policy uses a feature the simulator can't evaluate, and it could change this result. Check the details below.",
                    )
                    .small(),
                );
            });
        }
        if !sim.unresolved.is_empty() {
            theme::hint(
                ui,
                format!(
                    "No value for: {}. Statements that need these variables don't match.",
                    sim.unresolved
                        .iter()
                        .map(|v| format!("${{{v}}}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }

        theme::disclosure(ui, &mut self.sim.show_trace, "How this was decided");
        if !self.sim.show_trace {
            return;
        }
        for check in &sim.checks {
            theme::inset(ui, |ui| {
                ui.horizontal(|ui| {
                    let (mark, color) = if check.allowed {
                        (icons::CHECK, p.ok)
                    } else {
                        (icons::CLOSE, p.err)
                    };
                    ui.label(RichText::new(mark).small().color(color));
                    ui.label(theme::title(check.check.action).monospace());
                });
                ui.label(
                    RichText::new(&check.check.resource)
                        .small()
                        .monospace()
                        .color(p.muted),
                );
                ui.label(RichText::new(&check.summary).small());
                ui.add_space(2.0);
                for statement in &check.trace {
                    let effect = match statement.effect {
                        Effect::Allow => "Allow",
                        Effect::Deny => "Deny",
                    };
                    let (status, color) = match (statement.outcome, statement.effect) {
                        (Outcome::Applies, Effect::Allow) => ("applies", p.ok),
                        (Outcome::Applies, Effect::Deny) => ("applies", p.err),
                        (Outcome::Unknown, _) => ("can't evaluate", p.warn),
                        (Outcome::DoesNotApply, _) => ("doesn't apply", p.muted),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{} {effect}", statement.statement))
                                .small()
                                .monospace(),
                        );
                        ui.label(RichText::new(status).small().color(color));
                        ui.label(RichText::new(&statement.reason).small().color(p.muted));
                    });
                }
            });
        }
    }

    /// The Create policy dialog: name the policy, confirm, then `CreatePolicy`.
    pub(super) fn sim_create_dialog(&mut self, ctx: &egui::Context) {
        let Some(session) = self.aws.session.clone() else {
            self.sim.create = None;
            return;
        };
        let document = self.settings.sim.policy.clone();
        let existing: Vec<String> = match &self.sim.policies {
            Some(Ok(list)) => list.clone(),
            _ => Vec::new(),
        };
        let Some(d) = self.sim.create.as_mut() else {
            return;
        };
        let name = d.name.trim().to_owned();
        let validation = provision::validate_policy_name(&name)
            .err()
            .or_else(|| {
                existing
                    .contains(&name)
                    .then(|| format!("A policy named \"{name}\" already exists"))
            })
            .or_else(|| policy_sim::parse_policy(&document).err())
            .or_else(|| provision::validate_policy_document(&document).err());
        let account = session.account().unwrap_or("this account").to_owned();
        let mut cancel = false;
        let mut submit = false;

        let response = egui::Modal::new(egui::Id::unique("sim_create_policy"))
            .frame(modal_frame(ctx))
            .show(ctx, |ui| {
                let p = Palette::of(ui);
                ui.set_width(520.0);
                ui.label(RichText::new(format!("{} Create policy", icons::CLOUD)).heading());
                theme::hint(
                    ui,
                    "Creates the policy from the editor. It isn't attached to any certificate; attach it after you create it.",
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!d.running, |ui| {
                    theme::field_label(ui, "Policy name");
                    ui.add(
                        egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY),
                    );
                });
                if let Some(message) = &validation {
                    ui.label(RichText::new(message).small().color(p.err));
                }

                ui.add_space(8.0);
                theme::section_label(ui, "Changes in your AWS account");
                theme::inset(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Create IoT policy {} in {}, account {account}",
                            if name.is_empty() { "<policy>" } else { &name },
                            session.region
                        ))
                        .small(),
                    );
                });
                if d.error.is_some() {
                    show_error(ui, d.error.as_ref());
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let create = theme::primary_button(ui, "Create policy");
                    if ui
                        .add_enabled(!d.running && validation.is_none(), create)
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui
                        .add_enabled(!d.running, theme::ghost_button(ui, "Cancel"))
                        .clicked()
                    {
                        cancel = true;
                    }
                    if d.running {
                        ui.spinner();
                        theme::hint(ui, "Creating…");
                    }
                });
            });

        if (cancel || response.should_close()) && !d.running {
            self.sim.create = None;
            return;
        }
        if submit {
            d.running = true;
            d.error = None;
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            self.rt.spawn(async move {
                let result = session.create_policy(&name, &document).await;
                let _ = tx.send(AppMsg::SimPolicyCreated {
                    name,
                    document,
                    result,
                });
                ctx.request_repaint();
            });
        }
    }
}

/// Name/value rows for Thing attributes.
fn attributes_editor(ui: &mut egui::Ui, rows: &mut Vec<(String, String)>) {
    let mut remove = None;
    for (index, (name, value)) in rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(name)
                    .id_salt(("sim_attr_name", index))
                    .hint_text("name")
                    .desired_width(110.0),
            );
            ui.add(
                egui::TextEdit::singleline(value)
                    .id_salt(("sim_attr_value", index))
                    .hint_text("value")
                    .desired_width(110.0),
            );
            if theme::icon_button(ui, icons::CLOSE, "Remove attribute", true).clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        rows.remove(index);
    }
    if theme::link_button(ui, &format!("{} Add attribute", icons::ADD)).clicked() {
        rows.push((String::new(), String::new()));
    }
}

/// Fills the simulator's Thing fields from a registry entry.
fn apply_registry_thing(inputs: &mut SimInputs, thing: &ThingSummary) {
    inputs.apply_thing(
        &thing.name,
        thing.thing_type.as_deref(),
        thing.attributes.clone(),
    );
}
