use super::*;

/// Transient form state only; secret values are never persisted in Stronghold settings.
pub struct Editor {
    pub open: bool,
    pub name: String,
    pub transport: crate::mcp_servers::Transport,
    pub address: String,
    pub args: String,
    pub values: Vec<(String, String)>,
    pub targets: crate::mcp_servers::manage::Targets,
    replace: bool,
    remove: Option<(String, crate::mcp_servers::manage::Targets)>,
    error: Option<String>,
    focus_remove: bool,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            transport: crate::mcp_servers::Transport::Http,
            address: String::new(),
            args: String::new(),
            values: vec![],
            targets: Default::default(),
            replace: false,
            remove: None,
            error: None,
            focus_remove: false,
        }
    }
}
impl Editor {
    pub fn form(
        &mut self,
        ui: &mut egui::Ui,
        runtime: &crate::mcp_servers::Runtime,
    ) -> Option<crate::mcp_servers::manage::Operation> {
        if runtime.editing() {
            form::hint(ui, "Updating CLI configs…");
        }
        if let Some(error) = &runtime.edit_report.error {
            form::callout(ui, Tone::Danger, error);
        }
        for result in &runtime.edit_report.outcomes {
            form::callout(
                ui,
                if result.success {
                    Tone::Success
                } else {
                    Tone::Danger
                },
                &format!("{}: {}", result.source.title(), result.message),
            );
        }
        if runtime.edit_report.outcomes.iter().any(|r| r.success)
            && runtime.edit_report.outcomes.iter().any(|r| !r.success)
        {
            form::callout(
                ui,
                Tone::Warning,
                "Partial result: only some targets succeeded. Review each CLI result and the refreshed inventory before retrying.",
            );
        }
        let operation = ui
            .add_enabled_ui(!runtime.busy(), |ui| self.controls(ui, runtime))
            .inner;
        ui.add_space(space::LG);
        operation
    }

    fn controls(
        &mut self,
        ui: &mut egui::Ui,
        runtime: &crate::mcp_servers::Runtime,
    ) -> Option<crate::mcp_servers::manage::Operation> {
        let mut operation = None;
        if !self.open && ui.add(form::action("Add server")).clicked() {
            self.open = true;
        }
        if self.open {
            operation = form::card(ui, "mcp_add", |ui| {
                form::block(ui, |ui| self.add_form(ui, runtime))
            });
        }
        if self.focus_remove {
            ui.scroll_to_cursor(Some(egui::Align::Min));
            self.focus_remove = false;
        }
        if self.remove.is_some() {
            let removal = form::card(ui, "mcp_remove", |ui| {
                form::block(ui, |ui| self.remove_form(ui))
            });
            operation = removal.or(operation);
        }
        operation
    }

    fn add_form(
        &mut self,
        ui: &mut egui::Ui,
        runtime: &crate::mcp_servers::Runtime,
    ) -> Option<crate::mcp_servers::manage::Operation> {
        use crate::mcp_servers::{
            Transport,
            manage::{Add, Operation, parse_args, parse_values},
        };
        ui.label("New MCP server");
        ui.label("Name");
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("cloudflare-api")
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.replace = false;
        }
        ui.horizontal(|ui| {
            ui.label("Transport");
            let previous = self.transport;
            ui.selectable_value(&mut self.transport, Transport::Http, "HTTP");
            ui.selectable_value(&mut self.transport, Transport::Stdio, "stdio");
            if previous != self.transport {
                self.address.clear();
                self.args.clear();
                self.values.clear();
                self.replace = false;
            }
        });
        ui.label(if self.transport == Transport::Http {
            "URL"
        } else {
            "Command (executable only)"
        });
        ui.add(egui::TextEdit::singleline(&mut self.address).desired_width(f32::INFINITY));
        if self.transport == Transport::Stdio {
            ui.label("Arguments (JSON array; no shell expansion)");
            ui.add(
                egui::TextEdit::singleline(&mut self.args)
                    .password(true)
                    .hint_text(r#"["--flag", "two words"]"#)
                    .desired_width(f32::INFINITY),
            );
        }
        let previous_targets = self.targets;
        target_picker(ui, &mut self.targets);
        if previous_targets != self.targets {
            self.replace = false;
        }
        self.value_fields(ui);
        let exists = runtime
            .snapshot
            .servers
            .iter()
            .any(|server| server.name == self.name.trim());
        if exists {
            ui.checkbox(
                &mut self.replace,
                "Replace existing server in selected targets",
            );
            form::hint(
                ui,
                "Replacement discards that target's previous definition. If Claude removal succeeds but adding fails, its old entry is gone.",
            );
        } else {
            self.replace = false;
        }
        if let Some(error) = &self.error {
            form::callout(ui, Tone::Danger, error);
        }
        let mut operation = None;
        ui.horizontal(|ui| {
            if ui
                .add(form::action(if self.replace {
                    "Replace server"
                } else {
                    "Add server"
                }))
                .clicked()
            {
                let parsed = (|| {
                    let add = Add {
                        name: self.name.trim().into(),
                        transport: self.transport,
                        address: self.address.trim().into(),
                        args: parse_args(&self.args)?,
                        values: parse_values(&self.values, self.transport)?,
                        targets: self.targets,
                        replace: self.replace,
                    };
                    add.validate()?;
                    Ok::<_, &'static str>(add)
                })();
                match parsed {
                    Ok(add) => {
                        operation = Some(Operation::Add(add));
                        *self = Self::default();
                    }
                    Err(error) => self.error = Some(error.into()),
                }
            }
            if ui.button("Cancel").clicked() {
                *self = Self::default();
            }
        });
        operation
    }

    fn value_fields(&mut self, ui: &mut egui::Ui) {
        let http = self.transport == crate::mcp_servers::Transport::Http;
        ui.label(if http {
            "Optional headers"
        } else {
            "Optional environment variables"
        });
        let mut remove = None;
        for (index, (key, value)) in self.values.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.add(
                    egui::TextEdit::singleline(key)
                        .hint_text("Name")
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .password(true)
                            .hint_text("Value (hidden)")
                            .desired_width((ui.available_width() - 80.0).max(60.0)),
                    );
                    if ui.small_button("Delete").clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.values.remove(index);
        }
        if ui.small_button("Add value").clicked() {
            self.values.push(Default::default());
        }
        if http {
            form::hint(
                ui,
                "Custom headers are supported by Claude only. Codex's add command has no header flag. For OAuth, leave headers empty and authenticate after adding.",
            );
        }
    }

    fn remove_form(&mut self, ui: &mut egui::Ui) -> Option<crate::mcp_servers::manage::Operation> {
        let (name, targets) = self.remove.as_mut()?;
        ui.label(format!("Remove {name} from user configs?"));
        target_picker(ui, targets);
        form::hint(
            ui,
            "New sessions will no longer get this server. This does not revoke saved logins.",
        );
        let mut cancel = false;
        let mut operation = None;
        ui.horizontal(|ui| {
            if ui.button("Confirm remove").clicked() {
                operation = Some(crate::mcp_servers::manage::Operation::Remove {
                    name: name.clone(),
                    targets: *targets,
                });
                cancel = true;
            }
            if ui.button("Cancel removal").clicked() {
                cancel = true;
            }
        });
        if cancel {
            self.remove = None;
        }
        operation
    }

    pub fn server_actions(
        &mut self,
        ui: &mut egui::Ui,
        server: &crate::mcp_servers::ServerView,
        busy: bool,
    ) {
        use crate::mcp_servers::{Source, manage::Targets};
        if ui.add_enabled(!busy, form::action("Remove")).clicked() {
            let targets = match server.presence.as_slice() {
                [Source::Claude] => Targets::Claude,
                [Source::Codex] => Targets::Codex,
                _ => Targets::Both,
            };
            self.remove = Some((server.name.clone(), targets));
            self.focus_remove = true;
        }
        if server
            .endpoints
            .iter()
            .any(|e| e.status == Status::OAuthRequired)
        {
            form::hint(ui, "CLI login is separate from Stronghold login:");
            if server.presence.contains(&Source::Codex) {
                // Imported names are untrusted; quote them before showing a shell command.
                let name = format!("'{}'", server.name.replace('\'', "'\\''"));
                kit::code_block(ui, None, &format!("codex mcp login -- {name}"));
            }
            if server.presence.contains(&Source::Claude) {
                form::hint(ui, "Claude: /mcp → select this server → Authenticate");
            }
        }
    }
}
fn target_picker(ui: &mut egui::Ui, targets: &mut crate::mcp_servers::manage::Targets) {
    use crate::mcp_servers::manage::Targets;
    ui.horizontal_wrapped(|ui| {
        ui.label("Targets");
        ui.selectable_value(targets, Targets::Both, "Both");
        ui.selectable_value(targets, Targets::Claude, "Claude");
        ui.selectable_value(targets, Targets::Codex, "Codex");
    });
}
