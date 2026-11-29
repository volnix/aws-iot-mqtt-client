// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

//! The "Connection kit" view: code and credentials that reproduce the live MQTT session on a
//! device, for C (FreeRTOS), Python, or MicroPython. Shown only while connected.

use std::path::PathBuf;

use egui::RichText;

use super::{MqttApp, View};
use crate::icons;
use crate::kit::{self, KitInput, Language};
use crate::mqtt::KEEP_ALIVE;
use crate::theme::{self, Palette, Severity};

/// The Kit view's choices.
#[derive(Default)]
pub(super) struct KitState {
    pub language: Language,
    /// The file previewed, by name.
    pub selected: Option<String>,
}

impl MqttApp {
    /// The live session, as a kit's input. `None` when not connected.
    pub(super) fn kit_input(&self) -> Option<KitInput> {
        let config = self.session_config.as_ref()?;
        Some(KitInput {
            endpoint: config.endpoint.clone(),
            port: config.port,
            client_id: config.client_id.clone(),
            version: config.version,
            clean_session: config.clean_session,
            session_expiry_secs: config.session_expiry_secs,
            keep_alive_secs: KEEP_ALIVE.as_secs() as u16,
            last_will: config.last_will.clone(),
            user_properties: config.user_properties.clone(),
            subscriptions: self.subscription_details.clone(),
            certificate_pem: String::from_utf8_lossy(&config.certificate_pem).into_owned(),
            private_key_pem: String::from_utf8_lossy(&config.private_key_pem).into_owned(),
        })
    }

    pub(super) fn kit_view(&mut self, ui: &mut egui::Ui) {
        let Some(input) = self.kit_input() else {
            theme::card(ui, |ui| {
                theme::hint(
                    ui,
                    "Connect on the Client tab to build a kit for that session.",
                );
                if theme::link_button(ui, "Go to Client").clicked() {
                    self.settings.view = View::Client;
                }
            });
            return;
        };
        let files = match kit::build(&input, self.kit.language) {
            Ok(files) => files,
            Err(e) => {
                theme::card(ui, |ui| {
                    ui.label(RichText::new(e).color(Palette::of(ui).err));
                });
                return;
            }
        };
        let gap = theme::metrics(ui).gap;
        if let Some(notice) = self.notice.clone() {
            if theme::banner(ui, Severity::Success, icons::CHECK, true, |ui| {
                ui.label(RichText::new(notice));
            }) {
                self.notice = None;
            }
            ui.add_space(gap);
        }
        let bottom = ui.max_rect().bottom();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(340.0);
                theme::card_to(ui, bottom, |ui| self.kit_summary(ui, &input, &files));
            });
            ui.vertical(|ui| {
                theme::card_to(ui, bottom, |ui| self.kit_preview(ui, &files));
            });
        });
    }

    /// Language, what the kit reproduces, and Save.
    fn kit_summary(&mut self, ui: &mut egui::Ui, input: &KitInput, files: &[kit::KitFile]) {
        let p = Palette::of(ui);
        theme::card_title(ui, "Build a kit", |_| {});
        theme::hint(
            ui,
            "Code and credentials that connect a device the way this session does, with the \
             same subscriptions. Each kit has a README with install steps.",
        );
        ui.add_space(8.0);
        theme::field_label(ui, "Language");
        let before = self.kit.language;
        theme::segmented(
            ui,
            &mut self.kit.language,
            &Language::ALL.map(|l| (l, l.label())),
            true,
        );
        if self.kit.language != before {
            self.kit.selected = None;
        }

        ui.add_space(10.0);
        theme::section_label(ui, "From this session");
        let mut rows: Vec<(&str, String)> = vec![
            ("Endpoint", format!("{}:{}", input.endpoint, input.port)),
            ("Client ID", input.client_id.clone()),
            ("Protocol", input.version.label().to_owned()),
        ];
        if let Some(w) = &input.last_will {
            rows.push(("Last will", w.topic.clone()));
        }
        if input.subscriptions.is_empty() {
            rows.push(("Subscriptions", "none yet".into()));
        }
        for s in &input.subscriptions {
            let props = match s.user_properties.len() {
                0 => String::new(),
                1 => " · 1 property".into(),
                n => format!(" · {n} properties"),
            };
            rows.push(("Subscribes", format!("{} (QoS {}){props}", s.filter, s.qos)));
        }
        egui::Grid::new("kit_session")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (label, value) in rows {
                    ui.label(RichText::new(label).small().color(p.muted));
                    ui.label(RichText::new(value).small());
                    ui.end_row();
                }
            });
        match (self.kit.language, input.version) {
            (Language::MicroPython, crate::mqtt::MqttVersion::V5) => theme::hint(
                ui,
                "umqtt.simple speaks MQTT 3.1.1, so MQTT 5 settings are listed as comments.",
            ),
            (Language::C, crate::mqtt::MqttVersion::V5) => theme::hint(
                ui,
                "MQTT 5 settings are sent with coreMQTT v5; coreMQTT v2 (MQTT 3.1.1) skips them.",
            ),
            _ => {}
        }

        ui.add_space(10.0);
        theme::banner(ui, Severity::Warning, icons::KEY, false, |ui| {
            ui.label(RichText::new("The kit contains the device's private key.").small());
            ui.label(
                RichText::new("Keep it private and out of source control.")
                    .small()
                    .color(p.muted),
            );
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add(theme::primary_button(
                    ui,
                    format!("{} Save kit…", icons::FOLDER),
                ))
                .clicked()
            {
                self.save_kit(input);
            }
            theme::hint(ui, format!("{} files", files.len()));
        });
    }

    fn save_kit(&mut self, input: &KitInput) {
        let Some(parent) = self.pick_kit_folder() else {
            return;
        };
        match kit::write(&parent, input, self.kit.language) {
            Ok(dir) => {
                self.notice = Some(format!(
                    "Saved the {} kit to {}. See README.md there to install it.",
                    self.kit.language.label(),
                    dir.display()
                ));
            }
            Err(e) => {
                self.action_error = Some(
                    crate::error::AppError::configuration("Couldn't save the kit")
                        .with_details(e)
                        .with_action("Choose a folder you can write to."),
                );
            }
        }
    }

    fn pick_kit_folder(&self) -> Option<PathBuf> {
        #[cfg(test)]
        return self.test_export_path.clone();
        #[cfg(not(test))]
        rfd::FileDialog::new()
            .set_title("Folder to save the connection kit in")
            .pick_folder()
    }

    /// The kit's files, with the selected one previewed.
    fn kit_preview(&mut self, ui: &mut egui::Ui, files: &[kit::KitFile]) {
        let p = Palette::of(ui);
        let selected = self
            .kit
            .selected
            .clone()
            .filter(|name| files.iter().any(|f| &f.name == name))
            .unwrap_or_else(|| files[0].name.clone());
        theme::card_title(ui, "Files", |_| {});
        ui.horizontal_wrapped(|ui| {
            for file in files {
                let label = if file.secret {
                    format!("{} {}", icons::KEY, file.name)
                } else {
                    file.name.clone()
                };
                if theme::tab(ui, file.name == selected, label).clicked() {
                    self.kit.selected = Some(file.name.clone());
                }
            }
        });
        ui.add_space(6.0);
        let Some(file) = files.iter().find(|f| f.name == selected) else {
            return;
        };
        let text = file.preview();
        ui.horizontal(|ui| {
            ui.label(RichText::new(&file.name).small().color(p.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let copy = text.clone();
                theme::copy_button(ui, ("kit_file", &file.name), || copy, "File", "Copy file");
            });
        });
        theme::inset(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(("kit_preview", &file.name))
                .auto_shrink([false, false])
                .max_height((ui.available_height() - 12.0).max(200.0))
                .show(ui, |ui| {
                    // Monospace at a smaller size (`.small()` would switch to the UI font).
                    let font = egui::FontId::monospace(theme::metrics(ui).font_small);
                    ui.add(egui::Label::new(RichText::new(text).font(font)).extend());
                });
        });
    }
}
