//! Import one explicitly named OpenCode route. Never run provider plugins or expand file directives.
use super::*;
use crate::AgentKind;
use std::{fs, path::Path};

fn invalid(message: &str) -> Error {
    Error::InvalidConfig(message.into())
}

fn read_config(path: &Path) -> Result<Value> {
    if !path.is_absolute() {
        return Err(invalid("OpenCode config path must be absolute"));
    }
    let bytes =
        fs::read(path).map_err(|e| Error::Io(format!("cannot read OpenCode config: {e}")))?;
    serde_json::from_slice(&bytes).map_err(|_| invalid("OpenCode config must be valid JSON"))
}

fn route(doc: &Value, provider: &str, model: &str) -> Result<(Provider, Model)> {
    if provider.is_empty() || model.trim().is_empty() {
        return Err(invalid("choose an OpenCode provider/model"));
    }
    for (field, allow) in [("enabled_providers", true), ("disabled_providers", false)] {
        if let Some(values) = doc.get(field) {
            let values = values
                .as_array()
                .ok_or_else(|| invalid("invalid OpenCode provider policy"))?;
            if values.iter().any(|x| x == provider) != allow {
                return Err(invalid("OpenCode provider is disabled"));
            }
        }
    }
    let v1 = doc["provider"].get(provider);
    let v2 = doc["providers"].get(provider);
    let (entry, package, options) = match (v1, v2) {
        (Some(v), None) => (v, "npm", "options"),
        (None, Some(v)) => (v, "package", "settings"),
        (None, None) => return Err(invalid("unknown OpenCode provider")),
        _ => return Err(invalid("ambiguous OpenCode provider")),
    };
    if entry["disabled"] == true || entry["enabled"] == false {
        return Err(invalid("OpenCode provider is disabled"));
    }
    let item = entry["models"]
        .get(model)
        .filter(|x| x.is_object())
        .ok_or_else(|| invalid("model is not declared by this OpenCode provider"))?;
    if item["disabled"] == true || item["enabled"] == false {
        return Err(invalid("OpenCode model is disabled"));
    }
    let opts = &entry[options];
    let base = opts["baseURL"]
        .as_str()
        .or_else(|| entry["api"].as_str())
        .filter(|s| !s.is_empty() && !s.contains(['{', '}']))
        .ok_or_else(|| invalid("OpenCode provider requires a literal baseURL"))?;
    let package = entry[package].as_str().unwrap_or_default();
    let mut result = match package.trim_start_matches("aisdk:") {
        "@ai-sdk/openai-compatible" | "@opencode/ai/providers/openai-compatible" => {
            Provider::chat_completions(base)
        }
        "@ai-sdk/anthropic" | "@opencode/ai/providers/anthropic" => Provider::messages(base),
        "@ai-sdk/openai" | "@opencode/ai/providers/openai" => Provider::responses(base),
        "@ai-sdk/google" | "@opencode/ai/providers/google" => Provider::google(base),
        _ => {
            return Err(Error::Unsupported(
                "unsupported OpenCode provider package".into(),
            ));
        }
    };
    if let Some(key) = opts.get("apiKey") {
        let key = key
            .as_str()
            .ok_or_else(|| invalid("invalid OpenCode API key"))?;
        if let Some(name) = key.strip_prefix("{env:").and_then(|s| s.strip_suffix('}')) {
            result = result.api_key_env(name);
        } else if key.starts_with('{') || key.starts_with("${") {
            return Err(invalid("only {env:NAME} API key references are supported"));
        } else {
            result = result.api_key(key);
        }
    } else if let Some(env) = entry.get("env") {
        let env = env
            .as_array()
            .filter(|a| a.len() == 1)
            .and_then(|a| a[0].as_str())
            .ok_or_else(|| invalid("specify one API key environment variable"))?;
        result = result.api_key_env(env);
    }
    let id = item["id"].as_str().unwrap_or(model);
    let mut definition = Model::new(id).name(item["name"].as_str().unwrap_or(model));
    if let Some(n) = item["limit"]["context"].as_u64() {
        definition = definition.context_window(n);
    }
    Ok((result, definition))
}

impl AgentBuilder {
    /// Select an OpenCode provider/model, or a provider plus a separate .model(id).
    pub fn opencode_provider(mut self, selection: impl Into<String>) -> Self {
        self.models.opencode_provider = Some(selection.into());
        self
    }
    /// Read an explicitly trusted OpenCode JSON file instead of the user default.
    pub fn opencode_config(mut self, path: impl Into<PathBuf>) -> Self {
        self.models.opencode_config = Some(path.into());
        self
    }

    pub(super) fn import_opencode(&mut self) -> Result<()> {
        let Some(selection) = self.models.opencode_provider.take() else {
            if self.models.opencode_config.is_some() {
                return Err(invalid("opencodeConfig requires opencodeProvider"));
            }
            return Ok(());
        };
        if self.models.provider.is_some() || !self.models.definitions.is_empty() {
            return Err(invalid(
                "opencodeProvider conflicts with provider or models",
            ));
        }
        let (provider, model) = match (selection.split_once('/'), self.models.default.as_deref()) {
            (Some(pair), None) => pair,
            (None, Some(model)) => (selection.as_str(), model),
            _ => return Err(invalid("select exactly one OpenCode provider/model")),
        };
        let path = self
            .models
            .opencode_config
            .take()
            .or_else(|| self.env_value("OPENCODE_CONFIG").map(PathBuf::from))
            .or_else(|| {
                self.env_value("OPENCODE_CONFIG_DIR")
                    .map(|p| PathBuf::from(p).join("opencode.json"))
            })
            .or_else(|| {
                self.env_value("XDG_CONFIG_HOME")
                    .map(|p| PathBuf::from(p).join("opencode/opencode.json"))
            })
            .or_else(|| {
                self.env_value("HOME")
                    .map(|p| PathBuf::from(p).join(".config/opencode/opencode.json"))
            })
            .ok_or_else(|| invalid("OpenCode config location unavailable"))?;
        let (mut backend, mut definition) = route(&read_config(&path)?, provider, model)?;
        if self.models.adapter == Adapter::Claude {
            definition.context_window = None;
            // Claude Code appends /v1/messages. AI SDK Anthropic URLs already include /v1.
            if let Some(root) = backend.base_url.trim_end_matches('/').strip_suffix("/v1") {
                backend.base_url = root.into();
            }
        }
        self.models.provider = Some(backend);
        self.models.default = Some(definition.id.clone());
        self.models.definitions.push(definition);
        Ok(())
    }

    fn target(&self) -> &str {
        self.runtime
            .as_ref()
            .map(|r| r.agent.as_str())
            .or_else(|| self.models.kind.map(AgentKind::id))
            .unwrap_or("custom")
    }

    fn legacy_kimi(&self) -> bool {
        if let Some(rt) = self.runtime.as_ref() {
            return rt.variant.as_deref() == Some("legacy-python");
        }
        use std::io::Read;
        let mut head = [0; 1024];
        crate::presets::which(&self.command.executable)
            .and_then(|p| fs::File::open(p).ok())
            .and_then(|mut f| f.read(&mut head).ok())
            .is_some_and(|n| head[..n].windows(8).any(|w| w == b"kimi_cli"))
    }

    pub(super) fn accepts_protocol(&self, protocol: Protocol) -> bool {
        use Protocol::*;
        match self.target() {
            "qwen" => protocol == ChatCompletions,
            "gemini" => protocol == Google,
            "copilot" => matches!(protocol, ChatCompletions | Messages),
            "kimi" | "kimi-preview" | "kimi-canary" => {
                !self.legacy_kimi() || matches!(protocol, ChatCompletions | Responses)
            }
            "dsh" => protocol == Messages,
            "codebuddy" | "workbuddy" | "workbuddy-ai" => {
                matches!(protocol, ChatCompletions | Responses)
            }
            _ => false,
        }
    }

    fn write_profile(&mut self, variable: &str, file: &str, content: &str) -> Result<()> {
        let dir = tempfile::tempdir().map_err(|e| Error::Io(e.to_string()))?;
        fs::write(dir.path().join(file), content).map_err(|e| Error::Io(e.to_string()))?;
        self.command
            .env
            .insert(variable.into(), dir.path().to_string_lossy().into_owned());
        self.models.files = Some(Arc::new(dir));
        Ok(())
    }

    pub(super) fn configure_acp_provider(
        &mut self,
        settings: &Settings,
        key_env: Option<&str>,
    ) -> Result<()> {
        let provider = settings
            .provider
            .as_ref()
            .expect("validated custom provider");
        let model = settings
            .default
            .as_deref()
            .ok_or_else(|| invalid("custom provider needs an explicit model"))?;
        if settings.definitions.iter().any(|m| m.id != model) {
            return Err(invalid("this agent supports one custom model per process"));
        }
        if self.command.args.iter().any(|a| {
            matches!(
                a.split('=').next(),
                Some("--model" | "-m" | "--auth-type" | "--openai-base-url" | "--openai-api-key")
            )
        }) {
            return Err(invalid(
                "provider conflicts with explicit routing arguments",
            ));
        }
        let key = key_env
            .and_then(|name| self.env_value(name))
            .ok_or_else(|| invalid("provide a provider key or a placeholder for a local server"))?;
        let base = provider.base_url.trim_end_matches('/');
        let target = self.target().to_owned();
        match target.as_str() {
            "qwen" => {
                self.command.env.insert("OPENAI_API_KEY".into(), key);
                self.command
                    .env
                    .insert("OPENAI_BASE_URL".into(), base.into());
                self.command.env.insert("OPENAI_MODEL".into(), model.into());
                self.command.args.extend(["--model".into(), model.into()]);
            }
            "gemini" => {
                self.command.env.insert("GEMINI_API_KEY".into(), key);
                self.command
                    .env
                    .insert("GOOGLE_GEMINI_BASE_URL".into(), base.into());
                self.command.args.extend(["--model".into(), model.into()]);
            }
            "copilot" => {
                let kind = if provider.protocol == Protocol::Messages {
                    "anthropic"
                } else {
                    "openai"
                };
                self.command
                    .env
                    .insert("COPILOT_PROVIDER_TYPE".into(), kind.into());
                self.command
                    .env
                    .insert("COPILOT_PROVIDER_API_KEY".into(), key);
                self.command
                    .env
                    .insert("COPILOT_PROVIDER_BASE_URL".into(), base.into());
                self.command
                    .env
                    .insert("COPILOT_MODEL".into(), model.into());
            }
            "dsh" => {
                if !matches!(
                    model,
                    "deepseek-v4-flash" | "deepseek-flash" | "deepseek-v4-pro"
                ) {
                    return Err(Error::Unsupported(
                        "DeepSeek Harness requires a native DeepSeek model ID".into(),
                    ));
                }
                self.command
                    .env
                    .insert("DEEPSEEK_BASE_URL".into(), base.into());
                self.command.env.insert("DEEPSEEK_API_KEY".into(), key);
                self.models.default = Some(json!(["deepseek-official", model]).to_string());
                return Ok(());
            }
            "kimi" | "kimi-preview" | "kimi-canary" if !self.legacy_kimi() => {
                let kind = match provider.protocol {
                    Protocol::ChatCompletions => "openai",
                    Protocol::Responses => "openai_responses",
                    Protocol::Messages => "anthropic",
                    Protocol::Google => "google-genai",
                };
                let limit = settings
                    .definitions
                    .first()
                    .and_then(|m| m.context_window)
                    .unwrap_or(32768);
                let profile = json!({"default_model":"sdk","models":{"sdk":{"provider":"sdk","model":model,"max_context_size":limit}},
                    "providers":{"sdk":{"type":kind,"api_key_env":"AGENT_ACP_PROVIDER_API_KEY","base_url":base}}});
                let toml =
                    toml::to_string(&profile).map_err(|_| invalid("invalid Kimi profile"))?;
                self.write_profile("KIMI_CODE_HOME", "config.toml", &toml)?;
                self.command
                    .env
                    .insert("AGENT_ACP_PROVIDER_API_KEY".into(), key);
            }
            "kimi" => {
                let kind = if provider.protocol == Protocol::Responses {
                    "openai_responses"
                } else {
                    "openai_legacy"
                };
                let limit = settings
                    .definitions
                    .first()
                    .and_then(|m| m.context_window)
                    .unwrap_or(32768);
                let profile = json!({"default_model":"sdk","models":{"sdk":{"provider":"sdk","model":model,"max_context_size":limit}},
                    "providers":{"sdk":{"type":kind,"api_key":"","base_url":base}}});
                let toml =
                    toml::to_string(&profile).map_err(|_| invalid("invalid Kimi profile"))?;
                self.write_profile("KIMI_SHARE_DIR", "config.toml", &toml)?;
                self.command.env.insert("OPENAI_API_KEY".into(), key);
                self.command
                    .env
                    .insert("OPENAI_BASE_URL".into(), base.into());
            }
            "workbuddy" | "workbuddy-ai" | "codebuddy" => {
                let (api, url) = if provider.protocol == Protocol::Responses {
                    ("openai-responses", base.to_owned())
                } else {
                    ("openai-completions", format!("{base}/chat/completions"))
                };
                let profile = json!({"models":[{"id":model,"name":model,"vendor":"sdk","api":api,"url":url,
                    "apiKey":"${AGENT_ACP_PROVIDER_API_KEY}","supportsToolCall":true}],"availableModels":[model]});
                self.write_profile("CODEBUDDY_CONFIG_DIR", "models.json", &profile.to_string())?;
                self.command
                    .env
                    .insert("AGENT_ACP_PROVIDER_API_KEY".into(), key);
                self.command
                    .env
                    .insert("CODEBUDDY_MODEL".into(), model.into());
            }
            _ => {
                return Err(Error::Unsupported(
                    "no native provider override for this agent".into(),
                ));
            }
        }
        // These CLIs consume the model at startup. They need not expose ACP model switching.
        self.models.default = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Agent;

    fn sample() -> Value {
        json!({"provider":{"local":{"npm":"@ai-sdk/openai-compatible",
            "options":{"baseURL":"http://127.0.0.1:9999/v1","apiKey":"{env:ACP_FIXTURE_KEY}"},
            "models":{"team/small":{"id":"upstream-v2","name":"Small","limit":{"context":32768}}}}}})
    }
    #[test]
    fn selected_v1_route_is_scoped_and_redacted() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.json");
        let original = sample().to_string();
        fs::write(&path, &original).unwrap();
        let mut b = Agent::qwen()
            .env("OPENCODE_CONFIG_DIR", dir.path().to_string_lossy())
            .env("ACP_FIXTURE_KEY", "only-in-child")
            .opencode_provider("local/team/small");
        b.prepare_models()?;
        assert_eq!(b.command.env["OPENAI_API_KEY"], "only-in-child");
        assert_eq!(b.command.env["OPENAI_MODEL"], "upstream-v2");
        assert!(!format!("{:?}", b.command).contains("only-in-child"));
        assert_eq!(fs::read_to_string(path).unwrap(), original);
        Ok(())
    }
    #[test]
    fn native_v2_route_and_literal_key() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.json");
        let cfg = json!({"providers":{"test":{"package":"@opencode/ai/providers/anthropic","settings":{
            "baseURL":"https://example.org/anthropic/v1","apiKey":"only-in-child"},"models":{"test":{}}}}});
        fs::write(&path, cfg.to_string()).unwrap();
        let mut b = Agent::copilot()
            .opencode_config(&path)
            .opencode_provider("test")
            .model("test");
        b.prepare_models()?;
        assert_eq!(b.command.env["COPILOT_PROVIDER_TYPE"], "anthropic");
        assert_eq!(b.command.env["COPILOT_PROVIDER_API_KEY"], "only-in-child");
        assert!(!format!("{:?}", b.models.provider).contains("only-in-child"));
        Ok(())
    }
    #[test]
    fn reject_missing_ambiguous_and_disallowed_routes() {
        let mut cfg = sample();
        assert!(route(&cfg, "local", "missing").is_err());
        cfg["disabled_providers"] = json!(["local"]);
        assert!(route(&cfg, "local", "team/small").is_err());
        cfg["disabled_providers"] = json!([]);
        cfg["providers"] = json!({"local":{}});
        assert!(route(&cfg, "local", "team/small").is_err());
        assert!(
            Agent::qwen()
                .opencode_provider("local/model")
                .model("other")
                .prepare_models()
                .is_err()
        );
        assert!(
            Agent::qwen()
                .opencode_provider("local/model")
                .provider(Provider::messages("https://example.org"))
                .prepare_models()
                .is_err()
        );
        assert!(
            Agent::cursor()
                .opencode_config("relative")
                .prepare_models()
                .is_err()
        );
    }
    #[test]
    fn incompatible_endpoints_fail_before_spawn() {
        for kind in [
            AgentKind::Cursor,
            AgentKind::Claude,
            AgentKind::Codex,
            AgentKind::Gemini,
        ] {
            let mut b = kind.builder().model("example").provider(
                Provider::chat_completions("https://example.org/v1").api_key("private-value"),
            );
            assert!(matches!(b.prepare_models(), Err(Error::Unsupported(_))));
            assert!(!b.command.env.values().any(|s| s == "private-value"));
        }
    }
}
