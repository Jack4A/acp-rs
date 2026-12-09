//! Small convenience layer over live ACP selectors; no invented agent capabilities.
use crate::{AgentBuilder, Error, Result, Session, schema::*};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize)]
pub struct SettingChoice {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Setting {
    pub id: String,
    pub current: String,
    pub options: Vec<SettingChoice>,
}
#[derive(Debug, Clone, Serialize)]
pub struct SessionSettings {
    pub model: Option<Setting>,
    pub thinking_effort: Option<Setting>,
    pub mode: Option<Setting>,
    pub approval_mode: Option<Setting>,
}
#[derive(Clone, Default)]
pub(crate) struct Defaults {
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub approval: Option<String>,
}
impl AgentBuilder {
    /// Default for newly created sessions; resume preserves saved settings.
    pub fn thinking_effort(mut self, value: impl Into<String>) -> Self {
        self.defaults.effort = Some(value.into());
        self
    }
    pub fn mode(mut self, value: impl Into<String>) -> Self {
        self.defaults.mode = Some(value.into());
        self
    }
    /// Explicit permission selection. `yolo` means the agent's advertised full-access mode.
    pub fn approval_mode(mut self, value: impl Into<String>) -> Self {
        self.defaults.approval = Some(value.into());
        self
    }
}
fn setting(option: SessionConfigOption) -> Option<Setting> {
    let SessionConfigKind::Select(select) = option.kind else {
        return None;
    };
    let choices = match select.options {
        SessionConfigSelectOptions::Ungrouped(options) => options,
        SessionConfigSelectOptions::Grouped(groups) => {
            groups.into_iter().flat_map(|g| g.options).collect()
        }
        _ => return None,
    };
    Some(Setting {
        id: option.id.0.to_string(),
        current: select.current_value.0.to_string(),
        options: choices
            .into_iter()
            .map(|o| SettingChoice {
                id: o.value.0.to_string(),
                name: o.name,
                description: o.description,
            })
            .collect(),
    })
}
impl Setting {
    fn has(&self, id: &str) -> bool {
        self.options.iter().any(|o| o.id == id)
    }
    fn approval(&self) -> bool {
        self.has("bypassPermissions")
            || self.has("acceptEdits")
            || self.has("agent-full-access")
            || self.has("workspace-write")
            || self.id == "approval_mode"
            || self.id == "permission_mode"
    }
}
impl Session {
    /// Current values and advertised choices. None means the agent did not expose a selector.
    /// Claude uses one native selector for planning and permissions; both fields refer to it.
    pub fn settings(&self) -> SessionSettings {
        let config = self.config().unwrap_or_default();
        let find = |ids: &[&str], category: Option<SessionConfigOptionCategory>| {
            ids.iter()
                .find_map(|id| {
                    config
                        .iter()
                        .find(|o| o.id.0.as_ref() == *id)
                        .cloned()
                        .and_then(setting)
                })
                .or_else(|| {
                    category.and_then(|c| {
                        config
                            .iter()
                            .find(|o| o.category.as_ref() == Some(&c))
                            .cloned()
                            .and_then(setting)
                    })
                })
        };
        let mode = find(
            &["collaboration_mode", "mode"],
            Some(SessionConfigOptionCategory::Mode),
        )
        .or_else(|| {
            self.modes().map(|m| Setting {
                id: "mode".into(),
                current: m.current_mode_id.0.to_string(),
                options: m
                    .available_modes
                    .into_iter()
                    .map(|o| SettingChoice {
                        id: o.id.0.to_string(),
                        name: o.name,
                        description: o.description,
                    })
                    .collect(),
            })
        });
        let approval = find(&["approval_mode", "permission_mode", "mode"], None)
            .filter(Setting::approval)
            .or_else(|| mode.clone().filter(Setting::approval));
        SessionSettings {
            model: find(&["model"], Some(SessionConfigOptionCategory::Model)),
            thinking_effort: find(
                &["reasoning_effort", "effort", "thinking_effort"],
                Some(SessionConfigOptionCategory::ThoughtLevel),
            ),
            mode,
            approval_mode: approval,
        }
    }
    async fn select_setting(&self, setting: Setting, id: &str) -> Result<Value> {
        if !setting.has(id) {
            return Err(Error::Unsupported(format!(
                "{} does not offer {id}",
                setting.id
            )));
        }
        // Legacy agents may expose modes without configOptions.
        let legacy = setting.id == "mode"
            && !self
                .config()
                .unwrap_or_default()
                .iter()
                .any(|o| o.id.0.as_ref() == "mode");
        let response = if legacy {
            self.configure_confirmed(
                "session/set_mode",
                json!({"sessionId":self.id(),"modeId":id}),
                Some((None, id.to_owned())),
            )
            .await?
        } else {
            self.configure_confirmed(
                "session/set_config_option",
                json!({"sessionId":self.id(),"configId":setting.id,"value":id}),
                Some((Some(setting.id.clone()), id.to_owned())),
            )
            .await?
        };
        let confirmed = if legacy {
            self.modes().map(|m| m.current_mode_id.0.to_string())
        } else {
            self.config()
                .unwrap_or_default()
                .into_iter()
                .find(|o| o.id.0.as_ref() == setting.id)
                .and_then(super::settings::setting)
                .map(|s| s.current)
        };
        if confirmed.as_deref() != Some(id) {
            return Err(Error::Unsupported(format!(
                "agent did not confirm {}={id} (reported {confirmed:?})",
                setting.id
            )));
        }
        Ok(response)
    }
    pub async fn set_thinking_effort(&self, value: impl AsRef<str>) -> Result<()> {
        let setting = self.settings().thinking_effort.ok_or_else(|| {
            Error::Unsupported("agent/model has not advertised thinking effort".into())
        })?;
        self.select_setting(setting, value.as_ref()).await?;
        Ok(())
    }
    pub async fn set_approval_mode(&self, value: impl AsRef<str>) -> Result<()> {
        let setting = self.settings().approval_mode.ok_or_else(||Error::Unsupported("agent has not advertised runtime approval mode; OpenCode permission policy is startup-only".into()))?;
        let value = value.as_ref();
        let id = match value {
            "yolo" if setting.has("agent-full-access") => "agent-full-access",
            "yolo" if setting.has("bypassPermissions") => "bypassPermissions",
            "auto" if setting.has("agent") => "agent",
            "ask" if setting.has("read-only") => "read-only",
            "ask" if setting.has("default") => "default",
            "accept-edits" if setting.has("acceptEdits") => "acceptEdits",
            "accept-edits" if setting.has("workspace-write") => "workspace-write",
            v => v,
        };
        self.select_setting(setting, id).await?;
        Ok(())
    }
    pub(crate) async fn select_mode(&self, value: String) -> Result<Value> {
        if matches!(value.as_str(), "yolo" | "auto" | "ask" | "accept-edits") {
            self.set_approval_mode(&value).await?;
            return Ok(json!({"configOptions":self.config()}));
        }
        let settings = self.settings();
        let setting = settings
            .mode
            .ok_or_else(|| Error::Unsupported("agent has not advertised session modes".into()))?;
        let id = if value == "build" && !setting.has("build") && setting.has("default") {
            if setting.approval() && setting.current != "plan" {
                setting.current.clone()
            } else {
                "default".to_owned()
            }
        } else {
            value.clone()
        };
        if setting.has(&id) {
            return self.select_setting(setting, &id).await;
        }
        // Preserve native permission-mode IDs previously accepted by set_mode.
        if let Some(approval) = settings.approval_mode
            && approval.has(&value)
        {
            return self.select_setting(approval, &value).await;
        }
        Err(Error::Unsupported(format!(
            "agent does not offer mode {value}"
        )))
    }
}
