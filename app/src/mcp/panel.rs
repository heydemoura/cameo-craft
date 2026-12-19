use super::{Agents, local};
use crate::{Studio, egui::Ui, icon};
use craft::platform::clipboard::{Clipboard, SystemClipboard, Written};
use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::choice::Switch;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use serde_json::json;

fn config() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let command = exe.to_str().ok_or("The application path is not valid Unicode.")?;
    Ok(json!({"mcpServers":{"cameo-craft":{"command":command,"args":["--mcp"]}}}).to_string())
}

impl Studio {
    pub(crate) fn agent_panel(&mut self, ui: &mut Ui) {
        Section::fixed("Local access").show(ui, |ui, _| {
            let mut allow = self.agents.enabled();
            Switch::new(Bind::bound(&mut allow))
                .label("Allow agents on this design")
                .show(ui);
            if allow != self.agents.enabled() {
                self.agents = Agents::default();
                self.note.clear();
                if allow {
                    match local::Endpoint::open(ui.ctx()) {
                        Ok(endpoint) => self.agents.endpoint = Some(endpoint),
                        Err(err) => self.agents.problem = Some(err.to_string()),
                    }
                }
                ui.ctx().request_repaint();
            }
            let agents = &mut self.agents;
            if let Some(problem) = &agents.problem {
                Text::new(problem.clone()).show(ui);
            }
            if let Some(client) = agents.client() {
                let state = if agents.paused { "Paused" } else { "Connected" };
                Text::new(format!("{state} · {client}"))
                    .role(TypeRole::BodyStrong)
                    .elide(Elide::End)
                    .show(ui);
                if Button::new(if agents.paused { "Resume access" } else { "Pause access" })
                    .show(ui)
                    .clicked()
                {
                    agents.paused = !agents.paused;
                    agents.record(
                        if agents.paused {
                            "Access paused"
                        } else {
                            "Access resumed"
                        }
                        .into(),
                    );
                }
            } else if agents.enabled() {
                Text::new("Waiting for an MCP client…")
                    .role(TypeRole::BodyStrong)
                    .show(ui);
            }
            Text::new(
                "Apps running as you can inspect this design, draw shapes and trace images. Cutting stays manual.",
            )
            .show(ui);
        });
        if !self.agents.recent.is_empty() {
            Section::fixed("Recent activity").show(ui, |ui, _| {
                for (i, entry) in self.agents.recent.iter().enumerate() {
                    let label = Text::new(entry.clone()).elide(Elide::End);
                    if i == 0 {
                        label.role(TypeRole::BodyStrong).show(ui);
                    } else {
                        label.shade(Shade::Muted).show(ui);
                    }
                }
            });
        }
        let setup = if self.agents.client().is_some() {
            Section::new("MCP configuration").initially_open(false)
        } else {
            Section::fixed("Connect an agent")
        };
        setup.show(ui, |ui, _| {
            Text::new("Add the configuration to your client’s MCP settings, then reconnect the client.").show(ui);
            if Button::new("Copy MCP configuration")
                .icon(icon("copy"))
                .variant(Variant::PRIMARY)
                .show(ui)
                .clicked()
            {
                match config() {
                    Ok(json) => {
                        let clipboard = self
                            .agents
                            .clipboard
                            .get_or_insert_with(|| Clipboard::new(SystemClipboard::new()));
                        self.note = if matches!(clipboard.write_text(&json), Ok(Written::Written)) {
                            "MCP configuration copied"
                        } else {
                            "Clipboard unavailable. Run cameo-craft with --mcp in your client."
                        }
                        .into();
                    }
                    Err(e) => self.agents.problem = Some(e),
                }
            }
        });
    }
}
