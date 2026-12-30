//! Model configuration is process-local; credentials and user config files are never rewritten.
use crate::{AgentBuilder, Error, Result, Session, schema::*};
use serde::Serialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
mod opencode_config;

/// A model registered before spawning the agent. `id` is the provider's real model ID.
#[derive(Debug, Clone)]
pub struct Model {
    id: String,
    name: String,
    context_window: Option<u64>,
}
impl Model {
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            context_window: None,
        }
    }
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
    pub fn context_window(mut self, tokens: u64) -> Self {
        self.context_window = Some(tokens);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Responses,
    Messages,
    ChatCompletions,
    Google,
}
#[derive(Clone)]
enum Credential {
    Env(String),
    Key(String),
}
/// One custom backend per agent process. Protocol compatibility is checked before spawn.
#[derive(Clone)]
pub struct Provider {
    protocol: Protocol,
    base_url: String,
    credential: Option<Credential>,
}
impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("protocol", &self.protocol)
            .field("base_url", &self.base_url)
            .field(
                "credential",
                &self.credential.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}
impl Provider {
    pub fn responses(base_url: impl Into<String>) -> Self {
        Self {
            protocol: Protocol::Responses,
            base_url: base_url.into(),
            credential: None,
        }
    }
    pub fn messages(base_url: impl Into<String>) -> Self {
        Self {
            protocol: Protocol::Messages,
            ..Self::responses(base_url)
        }
    }
    pub fn chat_completions(base_url: impl Into<String>) -> Self {
        Self {
            protocol: Protocol::ChatCompletions,
            ..Self::responses(base_url)
        }
    }
    pub fn google(base_url: impl Into<String>) -> Self {
        Self {
            protocol: Protocol::Google,
            ..Self::responses(base_url)
        }
    }
    pub fn api_key_env(mut self, name: impl Into<String>) -> Self {
        self.credential = Some(Credential::Env(name.into()));
        self
    }
    pub fn api_key(mut self, key: impl Into<String>) -> Self {
        self.credential = Some(Credential::Key(key.into()));
        self
    }
}

/// Agent-advertised choice. Listing is not proof of inference access.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct ModelList {
    pub current: String,
    pub models: Vec<ModelInfo>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Adapter {
    #[default]
    Acp,
    Codex,
    Claude,
    OpenCode,
}
#[derive(Clone, Default)]
pub(crate) struct Settings {
    kind: Option<crate::AgentKind>,
    opencode_provider: Option<String>,
    opencode_config: Option<PathBuf>,
    adapter: Adapter,
    definitions: Vec<Model>,
    provider: Option<Provider>,
    pub default: Option<String>,
    // Catalog stays available for the entire agent/session lifetime.
    files: Option<Arc<tempfile::TempDir>>,
    home: Option<Arc<tempfile::TempDir>>,
}
impl Settings {
    pub(crate) fn opencode(&self) -> bool {
        self.adapter == Adapter::OpenCode
    }
    fn wire_id(&self, id: &str) -> String {
        if self.adapter == Adapter::OpenCode
            && self.provider.is_some()
            && self.definitions.iter().any(|m| m.id == id)
        {
            format!("sdk/{id}")
        } else {
            id.to_owned()
        }
    }
}
impl AgentBuilder {
    pub(crate) fn model_adapter(mut self, adapter: Adapter, kind: crate::AgentKind) -> Self {
        self.models.kind = Some(kind);
        self.models.adapter = adapter;
        self
    }
    /// Default for new sessions only. Resume preserves the session's saved model.
    pub fn model(mut self, id: impl Into<String>) -> Self {
        self.models.default = Some(id.into());
        self
    }
    /// Register a model in this agent process; does not change machine-wide settings.
    pub fn add_model(mut self, model: Model) -> Self {
        self.models.definitions.push(model);
        self
    }
    /// Use one custom backend for this process. Spawn a separate Agent for another backend.
    pub fn provider(mut self, provider: Provider) -> Self {
        self.models.provider = Some(provider);
        self
    }
    fn env_value(&self, key: &str) -> Option<String> {
        self.command
            .env
            .get(key)
            .cloned()
            .or_else(|| std::env::var(key).ok())
    }
    fn json_env(&self, key: &str) -> Result<Value> {
        let value: Value = match self.env_value(key) {
            Some(v) => serde_json::from_str(&v)
                .map_err(|_| Error::InvalidConfig(format!("{key} must contain a JSON object")))?,
            None => json!({}),
        };
        if !value.is_object() {
            return Err(Error::InvalidConfig(format!(
                "{key} must contain a JSON object"
            )));
        }
        Ok(value)
    }
    pub(crate) fn prepare_models(&mut self) -> Result<()> {
        self.import_opencode()?;
        let settings = self.models.clone();
        if settings.adapter == Adapter::Claude
            && self.defaults.approval.is_some()
            && self.defaults.mode.as_ref().is_some_and(|m| m != "build")
        {
            return Err(Error::InvalidConfig("Claude combines planning and approval in one selector; choose .mode(plan) or .approval_mode(...), or combine approval with build".into()));
        }
        let mut seen = std::collections::HashSet::new();
        for model in &settings.definitions {
            if model.id.trim().is_empty() || !seen.insert(&model.id) {
                return Err(Error::InvalidConfig(
                    "model IDs must be nonempty and unique".into(),
                ));
            }
            if model.context_window == Some(0) {
                return Err(Error::InvalidConfig(
                    "model context window must be positive".into(),
                ));
            }
            if settings.adapter == Adapter::Claude && model.context_window.is_some() {
                return Err(Error::Unsupported(
                    "per-model context window registration is not exposed by this Claude adapter"
                        .into(),
                ));
            }
        }
        if settings
            .default
            .as_ref()
            .is_some_and(|v| v.trim().is_empty())
        {
            return Err(Error::InvalidConfig(
                "default model must not be empty".into(),
            ));
        }
        if settings.adapter == Adapter::Acp && settings.provider.is_none() {
            if !settings.definitions.is_empty() {
                return Err(Error::Unsupported(
                    "custom model registration requires a supported provider".into(),
                ));
            }
            return Ok(());
        }
        let key_env = if let Some(provider) = &settings.provider {
            let url = provider.base_url.parse::<http::Uri>().map_err(|_| {
                Error::InvalidConfig("provider URL must be an absolute HTTP(S) URL".into())
            })?;
            if !matches!(url.scheme_str(), Some("http" | "https"))
                || url.host().is_none()
                || url.authority().is_some_and(|a| a.as_str().contains('@'))
                || url.query().is_some()
                || provider.base_url.contains('#')
            {
                return Err(Error::InvalidConfig("provider URL must use HTTP(S), without embedded credentials, query or fragment".into()));
            }
            let supported = match settings.adapter {
                Adapter::Codex => provider.protocol == Protocol::Responses,
                Adapter::Claude => provider.protocol == Protocol::Messages,
                Adapter::OpenCode => true,
                Adapter::Acp => self.accepts_protocol(provider.protocol),
            };
            if !supported {
                return Err(Error::Unsupported(
                    "provider API protocol is incompatible with this agent".into(),
                ));
            }
            if settings.adapter == Adapter::OpenCode && settings.definitions.is_empty() {
                return Err(Error::InvalidConfig(
                    "add at least one model for an OpenCode custom provider".into(),
                ));
            }
            match &provider.credential {
                Some(Credential::Env(name)) => {
                    if name.is_empty()
                        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    {
                        return Err(Error::InvalidConfig(
                            "invalid API key environment variable name".into(),
                        ));
                    }
                    if self.env_value(name).is_none_or(|v| v.is_empty()) {
                        return Err(Error::InvalidConfig(format!(
                            "API key environment variable {name} is missing or empty"
                        )));
                    }
                    Some(name.clone())
                }
                Some(Credential::Key(key)) if !key.is_empty() => {
                    let name = "AGENT_ACP_PROVIDER_API_KEY".to_owned();
                    self.command.env.insert(name.clone(), key.clone());
                    Some(name)
                }
                Some(_) => return Err(Error::InvalidConfig("API key must not be empty".into())),
                None => None,
            }
        } else {
            None
        };
        match settings.adapter {
            Adapter::OpenCode => {
                if settings.definitions.is_empty()
                    && settings.default.is_none()
                    && self.defaults.approval.is_none()
                {
                    return Ok(());
                }
                let mut config = self.json_env("OPENCODE_CONFIG_CONTENT")?;
                if let Some(approval) = &self.defaults.approval {
                    let value = match approval.as_str() {
                        "ask" => "ask", "allow" | "yolo" => "allow", "deny" => "deny",
                        _ => return Err(Error::Unsupported("OpenCode startup approval supports ask, allow/yolo or deny; native automatic risk review is not available".into())),
                    };
                    let permissions = config
                        .as_object_mut()
                        .unwrap()
                        .entry("permissions")
                        .or_insert_with(|| json!([]));
                    permissions
                        .as_array_mut()
                        .ok_or_else(|| {
                            Error::InvalidConfig("OpenCode permissions must be an array".into())
                        })?
                        .push(json!({"action":"*","resource":"*","effect":value}));
                }
                if let Some(provider) = &settings.provider {
                    // Explicit provider configuration owns this process's provider allowlist.
                    // Otherwise a native global enabled_providers list could hide our provider.
                    let policies = config
                        .as_object_mut()
                        .unwrap()
                        .entry("policies")
                        .or_insert_with(|| json!([]));
                    policies
                        .as_array_mut()
                        .ok_or_else(|| {
                            Error::InvalidConfig("OpenCode policies must be an array".into())
                        })?
                        .push(json!({"action":"provider.use","resource":"sdk","effect":"allow"}));
                    if config.get("providers").is_some_and(|v| !v.is_object()) {
                        return Err(Error::InvalidConfig(
                            "OpenCode provider must be an object".into(),
                        ));
                    }
                    if config["providers"].get("sdk").is_some() {
                        return Err(Error::InvalidConfig(
                            "OpenCode provider ID sdk is reserved by this builder".into(),
                        ));
                    }
                    let npm = match provider.protocol {
                        Protocol::Responses => "aisdk:@ai-sdk/openai",
                        Protocol::Messages => "aisdk:@ai-sdk/anthropic",
                        Protocol::ChatCompletions => "@opencode/ai/providers/openai-compatible",
                        Protocol::Google => "aisdk:@ai-sdk/google",
                    };
                    let mut options = json!({"baseURL":provider.base_url});
                    if let Some(key) = &key_env {
                        options["apiKey"] = json!(format!("{{env:{key}}}"));
                    }
                    config["providers"]["sdk"] = json!({"name":"SDK provider", "package":npm, "settings":options,"models":{}});
                    if let Some(key) = &key_env {
                        config["providers"]["sdk"]["env"] = json!([key]);
                    }
                }
                for model in &settings.definitions {
                    let (provider, id) = if settings.provider.is_some() {
                        ("sdk", model.id.as_str())
                    } else {
                        model.id.split_once('/').ok_or_else(|| Error::InvalidConfig("OpenCode native model ID must be provider/model; or supply .provider(...)".into()))?
                    };
                    object_path(&mut config, &["providers", provider, "models", id])?;
                    if config["providers"][provider]
                        .get("models")
                        .is_some_and(|v| !v.is_object())
                    {
                        return Err(Error::InvalidConfig(
                            "OpenCode models must be an object".into(),
                        ));
                    }
                    let entry = &mut config["providers"][provider]["models"][id];
                    if entry.is_null() {
                        *entry = json!({});
                    }
                    entry["name"] = json!(model.name);
                    if let Some(c) = model.context_window {
                        object_path(entry, &["limit"])?;
                        entry["limit"]["context"] = json!(c);
                    }
                }
                if let Some(id) = &settings.default {
                    config["model"] = json!(settings.wire_id(id));
                }
                if settings.provider.is_some() {
                    // Global provider policies also apply to virtual config. A custom
                    // backend gets a private user config; managed/system policy still wins.
                    let original = self
                        .env_value("OPENCODE_CONFIG_DIR")
                        .map(PathBuf::from)
                        .or_else(|| {
                            self.env_value("XDG_CONFIG_HOME")
                                .map(|p| PathBuf::from(p).join("opencode"))
                        })
                        .or_else(|| {
                            std::env::var_os("HOME")
                                .map(|p| PathBuf::from(p).join(".config/opencode"))
                        })
                        .ok_or_else(|| {
                            Error::InvalidConfig("OpenCode config location is unavailable".into())
                        })?;
                    let mut native:Value=match std::fs::read(original.join("opencode.json")) {
                        Ok(bytes)=>serde_json::from_slice(&bytes).map_err(|_|Error::InvalidConfig("OpenCode user config must be valid JSON for a scoped model override".into()))?,
                        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>json!({}),
                        Err(e)=>return Err(Error::Io(e.to_string())),
                    };
                    // Preserve existing tool restrictions and provider configuration, including
                    // V1 files the V2 runtime migrates. Add only the explicitly requested route.
                    if native.get("provider").is_some() {
                        let route = &config["providers"]["sdk"];
                        object_path(&mut native, &["provider"])?;
                        let npm = route["package"]
                            .as_str()
                            .unwrap()
                            .trim_start_matches("aisdk:")
                            .replace("@opencode/ai/providers/", "@ai-sdk/");
                        native["provider"]["sdk"] = json!({"name":route["name"],"npm":npm,"options":route["settings"],"models":route["models"]});
                        if let Some(allow) = native.get_mut("enabled_providers") {
                            let allow = allow.as_array_mut().ok_or_else(|| {
                                Error::InvalidConfig(
                                    "OpenCode enabled_providers must be an array".into(),
                                )
                            })?;
                            if !allow.iter().any(|v| v == "sdk") {
                                allow.push(json!("sdk"));
                            }
                        }
                    }
                    merge_config(&mut native, config.clone());
                    self.overlay_home(
                        "OPENCODE_CONFIG_DIR",
                        original,
                        "opencode.json",
                        &native.to_string(),
                    )?;
                }
                self.command
                    .env
                    .insert("OPENCODE_CONFIG_CONTENT".into(), config.to_string());
            }
            Adapter::Claude => {
                // Native stream-json needs startup credentials before its control handshake.
                let original = self.config_home("CLAUDE_CONFIG_DIR", ".claude")?;
                if let Ok(bytes) = std::fs::read(original.join("settings.json"))
                    && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(env) = value["env"].as_object()
                {
                    for (key, value) in env {
                        if let Some(value) = value.as_str()
                            && !self.command.env.contains_key(key)
                            && std::env::var_os(key).is_none()
                        {
                            self.command.env.insert(key.clone(), value.to_owned());
                        }
                    }
                }
                if let Some(provider) = &settings.provider {
                    self.command
                        .env
                        .insert("ANTHROPIC_BASE_URL".into(), provider.base_url.clone());
                    if let Some(name) = &key_env {
                        self.command
                            .env
                            .insert("ANTHROPIC_AUTH_TOKEN".into(), self.env_value(name).unwrap());
                        // Prevent an inherited API key from competing with explicit token auth.
                        self.command
                            .env
                            .insert("ANTHROPIC_API_KEY".into(), String::new());
                    }
                }
                if !settings.definitions.is_empty() || settings.provider.is_some() {
                    let original = self.config_home("CLAUDE_CONFIG_DIR", ".claude")?;
                    let mut native: Value = match std::fs::read(original.join("settings.json")) {
                        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
                            Error::InvalidConfig("invalid Claude settings JSON".into())
                        })?,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
                        Err(e) => return Err(Error::Io(e.to_string())),
                    };
                    if !native.is_object() {
                        return Err(Error::InvalidConfig(
                            "Claude settings must be an object".into(),
                        ));
                    }
                    let mut list = native
                        .get("availableModels")
                        .cloned()
                        .unwrap_or_else(|| json!(["default", "sonnet[1m]", "opus[1m]", "haiku"]));
                    let list_array = list.as_array_mut().ok_or_else(|| {
                        Error::InvalidConfig("Claude availableModels must be an array".into())
                    })?;
                    for model in &settings.definitions {
                        if !list_array.iter().any(|v| v.as_str() == Some(&model.id)) {
                            list_array.push(json!(model.id));
                        }
                    }
                    native["availableModels"] = list;
                    if let Some(provider) = &settings.provider {
                        object_path(&mut native, &["env"])?;
                        native["env"]["ANTHROPIC_BASE_URL"] = json!(provider.base_url);
                        if let Some(name) = &key_env {
                            native["env"]["ANTHROPIC_AUTH_TOKEN"] =
                                json!(self.env_value(name).unwrap());
                            native["env"]["ANTHROPIC_API_KEY"] = json!("");
                        }
                    }
                    self.overlay_home(
                        "CLAUDE_CONFIG_DIR",
                        original,
                        "settings.json",
                        &native.to_string(),
                    )?;
                }
            }
            Adapter::Codex => {
                if settings.definitions.is_empty()
                    && settings.provider.is_none()
                    && settings.default.is_none()
                {
                    return Ok(());
                }
                let mut config = self.json_env("CODEX_CONFIG")?;
                if let Some(provider) = &settings.provider {
                    object_path(&mut config, &["model_providers"])?;
                    config["model_provider"] = json!("agent-acp");
                    config["model_providers"]["agent-acp"] = json!({"name":"SDK provider","base_url":provider.base_url,"wire_api":"responses","requires_openai_auth":false});
                    if let Some(name) = &key_env {
                        config["model_providers"]["agent-acp"]["env_key"] = json!(name);
                    }
                    self.command
                        .env
                        .insert("MODEL_PROVIDER".into(), "agent-acp".into());
                }
                if !settings.definitions.is_empty() {
                    let mut catalog = if let Some(path) =
                        config.get("model_catalog_json").and_then(Value::as_str)
                    {
                        read_catalog(PathBuf::from(path))?
                    } else if settings.provider.is_none() {
                        let home = self.env_value("CODEX_HOME").map(PathBuf::from).or_else(|| {
                            std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".codex"))
                        });
                        // Preserve native metadata when the agent already has a catalog cache.
                        home.and_then(|p| read_catalog(p.join("models_cache.json")).ok())
                            .unwrap_or_else(|| json!({"models":[]}))
                    } else {
                        json!({"models":[]})
                    };
                    let entries = catalog["models"].as_array_mut().unwrap();
                    for model in &settings.definitions {
                        let index = entries
                            .iter()
                            .position(|m| m["slug"].as_str() == Some(&model.id));
                        let mut entry = index.map(|i| entries[i].clone()).unwrap_or_else(|| json!({
                            "slug":model.id,"display_name":model.name,"base_instructions":"Help the user with their coding tasks.",
                            "supported_reasoning_levels":[],"shell_type":"shell_command","visibility":"list","supported_in_api":true,
                            "priority":0,"support_verbosity":false,"truncation_policy":{"mode":"tokens","limit":10000},"experimental_supported_tools":[]
                        }));
                        entry["display_name"] = json!(model.name);
                        if let Some(c) = model.context_window {
                            entry["context_window"] = json!(c);
                        }
                        if let Some(i) = index {
                            entries[i] = entry;
                        } else {
                            entries.push(entry);
                        }
                    }
                    let files = tempfile::tempdir_in(self.model_cache()?)
                        .map_err(|e| Error::Io(e.to_string()))?;
                    let path = files.path().join("models.json");
                    std::fs::write(&path, catalog.to_string())
                        .map_err(|e| Error::Io(e.to_string()))?;
                    config["model_catalog_json"] = json!(path);
                    self.models.files = Some(Arc::new(files));
                }
                if self.command.backend == crate::native::Backend::Codex {
                    for (key, value) in config.as_object().unwrap() {
                        let value = toml::Value::try_from(value)
                            .map_err(|e| Error::InvalidConfig(e.to_string()))?;
                        self.command
                            .args
                            .extend(["-c".into(), format!("{key}={value}")]);
                    }
                    if let Some(files) = self.models.files.as_mut()
                        && let Some(files) = Arc::get_mut(files)
                    {
                        files.disable_cleanup(true);
                    }
                }
                self.command
                    .env
                    .insert("CODEX_CONFIG".into(), config.to_string());
            }
            Adapter::Acp => self.configure_acp_provider(&settings, key_env.as_deref())?,
        }
        Ok(())
    }
    fn config_home(&self, variable: &str, directory: &str) -> Result<PathBuf> {
        self.env_value(variable)
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(directory)))
            .ok_or_else(|| {
                Error::InvalidConfig(format!(
                    "{variable} or HOME is required for model registration"
                ))
            })
    }
    fn model_cache(&self) -> Result<PathBuf> {
        let root = self
            .env_value("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
            .ok_or_else(|| {
                Error::InvalidConfig("a cache location is required for Codex model profiles".into())
            })?
            .join("agent-acp/models");
        std::fs::create_dir_all(&root).map_err(|e| Error::Io(e.to_string()))?;
        Ok(root)
    }
    fn overlay_home(
        &mut self,
        variable: &str,
        original: PathBuf,
        filename: &str,
        content: &str,
    ) -> Result<()> {
        let original = if original.is_absolute() {
            original
        } else {
            std::env::current_dir()
                .map_err(|e| Error::Io(e.to_string()))?
                .join(original)
        };
        let home = tempfile::tempdir().map_err(|e| Error::Io(e.to_string()))?;
        // Link existing state (including auth and sessions), never rewrite
        // the original settings. TempDir owns only links and the overridden config file.
        match std::fs::read_dir(&original) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|e| Error::Io(e.to_string()))?;
                    if entry.file_name() == filename {
                        continue;
                    }
                    let target = home.path().join(entry.file_name());
                    #[cfg(unix)]
                    std::os::unix::fs::symlink(entry.path(), target)
                        .map_err(|e| Error::Io(e.to_string()))?;
                    #[cfg(windows)]
                    if entry.path().is_dir() {
                        std::os::windows::fs::symlink_dir(entry.path(), target)
                    } else {
                        std::os::windows::fs::symlink_file(entry.path(), target)
                    }
                    .map_err(|e| Error::Io(e.to_string()))?;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Io(e.to_string())),
        }
        std::fs::write(home.path().join(filename), content)
            .map_err(|e| Error::Io(e.to_string()))?;
        self.command
            .env
            .insert(variable.into(), home.path().to_string_lossy().into_owned());
        self.models.home = Some(Arc::new(home));
        Ok(())
    }
}
fn read_catalog(path: PathBuf) -> Result<Value> {
    let data = std::fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
    let catalog: Value = serde_json::from_slice(&data)
        .map_err(|_| Error::InvalidConfig("invalid Codex model catalog JSON".into()))?;
    if !catalog.get("models").is_some_and(Value::is_array) {
        return Err(Error::InvalidConfig(
            "Codex model catalog must contain a models array".into(),
        ));
    }
    Ok(catalog)
}
fn object_path(root: &mut Value, path: &[&str]) -> Result<()> {
    let mut node = root;
    for key in path {
        if node.is_null() {
            *node = json!({});
        }
        let object = node.as_object_mut().ok_or_else(|| {
            Error::InvalidConfig(
                "native configuration contains an object with an invalid type".into(),
            )
        })?;
        node = object.entry(*key).or_insert_with(|| json!({}));
    }
    if !node.is_object() {
        return Err(Error::InvalidConfig(
            "native configuration contains an object with an invalid type".into(),
        ));
    }
    Ok(())
}
fn merge_config(target: &mut Value, source: Value) {
    match (target, source) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                merge_config(target.entry(key).or_insert(Value::Null), value);
            }
        }
        (Value::Array(target), Value::Array(source)) => target.extend(source),
        (target, source) => *target = source,
    }
}

impl Session {
    /// A newly mounted OpenCode provider can be published in a later
    /// config_option_update. Wait for the exact ID without retrying any RPC.
    pub(crate) async fn initial_model(&self, name: &str) -> Result<()> {
        let settings = &self.0.agent.0.models;
        if settings.opencode() && settings.provider.is_some() {
            let expected = settings.wire_id(name);
            let mut events = self.events();
            let wait = async {
                while !self.models().is_ok_and(|list| {
                    list.current == expected || list.models.iter().any(|m| m.id == expected)
                }) {
                    events.next().await?;
                }
                Ok::<_, Error>(())
            };
            if let Ok(result) = tokio::time::timeout(std::time::Duration::from_secs(2), wait).await
            {
                result?;
            }
        }
        self.set_model(name).await
    }

    fn model_selector(&self) -> Result<SessionConfigOption> {
        let config = self.config().ok_or_else(|| {
            Error::Unsupported("agent has not advertised model configuration".into())
        })?;
        config
            .iter()
            .find(|c| c.category == Some(SessionConfigOptionCategory::Model))
            .or_else(|| config.iter().find(|c| c.id.0.as_ref() == "model"))
            .cloned()
            .ok_or_else(|| Error::Unsupported("agent has not advertised a model selector".into()))
    }
    /// Latest agent-advertised snapshot, including grouped model choices. No network request.
    pub fn models(&self) -> Result<ModelList> {
        let selector = self.model_selector()?;
        let SessionConfigKind::Select(select) = selector.kind else {
            return Err(Error::Unsupported(
                "agent model selector is not a select option".into(),
            ));
        };
        let mut models = Vec::new();
        let mut append = |options: Vec<SessionConfigSelectOption>, group: Option<String>| {
            models.extend(options.into_iter().map(|o| ModelInfo {
                id: o.value.0.to_string(),
                name: o.name,
                description: o.description,
                group: group.clone(),
            }));
        };
        match select.options {
            SessionConfigSelectOptions::Ungrouped(options) => append(options, None),
            SessionConfigSelectOptions::Grouped(groups) => {
                for group in groups {
                    append(group.options, Some(group.name));
                }
            }
            _ => return Err(Error::Unsupported("unknown model selector format".into())),
        }
        // Names supplied by the caller are display labels only. Never fabricate selectable IDs.
        for info in &mut models {
            if let Some(model) = self
                .0
                .agent
                .0
                .models
                .definitions
                .iter()
                .find(|m| self.0.agent.0.models.wire_id(&m.id) == info.id)
            {
                info.name = model.name.clone();
            }
        }
        Ok(ModelList {
            current: select.current_value.0.to_string(),
            models,
        })
    }
    pub fn model(&self) -> Result<String> {
        Ok(self.models()?.current)
    }
    /// Switch between turns. Unknown IDs, active/queued turns and unsupported agents return errors.
    pub async fn set_model(&self, id: impl AsRef<str>) -> Result<()> {
        let mut id = self.0.agent.0.models.wire_id(id.as_ref());
        let list = self.models()?;
        if self.0.agent.0.models.adapter == Adapter::Claude
            && matches!(id.as_str(), "sonnet" | "opus")
            && !list.models.iter().any(|m| m.id == id)
            && list.models.iter().any(|m| m.id == format!("{id}[1m]"))
        {
            id = format!("{id}[1m]");
        }
        if !list.models.iter().any(|m| m.id == id) && list.current != id {
            return Err(Error::UnknownModel(id));
        }
        let selector = self.model_selector()?;
        self.configure_confirmed(
            "session/set_config_option",
            json!({"sessionId":self.id(),"configId":selector.id,"value":id}),
            Some((Some(selector.id.0.to_string()), id.clone())),
        )
        .await?;
        if self.model()? != id {
            return Err(Error::InvalidConfig(
                "agent did not confirm the requested model".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Agent;
    #[test]
    fn opencode_provider_uses_v2_and_preserves_permissions() -> Result<()> {
        let mut b = Agent::opencode()
            .env(
                "OPENCODE_CONFIG_CONTENT",
                r#"{"permissions":[{"action":"edit","resource":"secret","effect":"deny"}]}"#,
            )
            .provider(
                Provider::chat_completions("https://example.com/v1").api_key("sensitive-value"),
            )
            .add_model(Model::new("coder").context_window(64000))
            .model("coder")
            .approval_mode("ask");
        b.prepare_models()?;
        let v: Value = serde_json::from_str(&b.command.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
        assert_eq!(
            v["providers"]["sdk"]["models"]["coder"]["limit"]["context"],
            64000
        );
        assert_eq!(
            v["providers"]["sdk"]["package"],
            "@opencode/ai/providers/openai-compatible"
        );
        assert_eq!(
            v["providers"]["sdk"]["env"][0],
            "AGENT_ACP_PROVIDER_API_KEY"
        );
        assert_eq!(v["model"], "sdk/coder");
        assert_eq!(v["permissions"][0]["effect"], "deny");
        assert_eq!(v["permissions"][1]["effect"], "ask");
        assert!(!v.to_string().contains("sensitive-value"));
        assert_eq!(
            b.command.env["AGENT_ACP_PROVIDER_API_KEY"],
            "sensitive-value"
        );
        Ok(())
    }
    #[test]
    fn scoped_homes_preserve_state_and_do_not_edit_original_config() -> Result<()> {
        {
            let (adapter, var, file, text) = (
                Adapter::Claude,
                "CLAUDE_CONFIG_DIR",
                "settings.json",
                r#"{"model":"native","availableModels":["existing"]}"#,
            );
            let original = tempfile::tempdir().unwrap();
            std::fs::write(original.path().join(file), text).unwrap();
            std::fs::create_dir(original.path().join("sessions")).unwrap();
            std::fs::write(original.path().join("sessions/keep"), "keep").unwrap();
            let mut b = Agent::command("unused")
                .model_adapter(adapter, crate::AgentKind::Claude)
                .env(var, original.path().to_string_lossy())
                .env(
                    "XDG_CACHE_HOME",
                    original.path().join("cache").to_string_lossy(),
                )
                .add_model(Model::new("custom"));
            b.prepare_models()?;
            let scope = PathBuf::from(&b.command.env[var]);
            assert_ne!(scope, original.path());
            assert_eq!(
                std::fs::read_to_string(original.path().join(file)).unwrap(),
                text
            );
            assert_eq!(
                std::fs::read_to_string(scope.join("sessions/keep")).unwrap(),
                "keep"
            );
            let config: Value =
                serde_json::from_slice(&std::fs::read(scope.join(file)).unwrap()).unwrap();
            assert_eq!(config["availableModels"], json!(["existing", "custom"]));
            drop(b);
            assert!(!scope.exists());
            assert_eq!(
                std::fs::read_to_string(original.path().join("sessions/keep")).unwrap(),
                "keep"
            );
        }
        Ok(())
    }
    #[test]
    fn malformed_native_overrides_return_errors() {
        for mut b in [
            Agent::opencode()
                .env(
                    "OPENCODE_CONFIG_CONTENT",
                    r#"{"providers":{"native":"bad"}}"#,
                )
                .add_model(Model::new("native/a")),
            Agent::codex()
                .env("CODEX_CONFIG", r#"{"model_providers":"bad"}"#)
                .provider(Provider::responses("https://example.com")),
            Agent::opencode()
                .env("OPENCODE_CONFIG_CONTENT", "[]")
                .add_model(Model::new("native/a")),
        ] {
            assert!(matches!(b.prepare_models(), Err(Error::InvalidConfig(_))));
        }
    }
}
