//! Shared data conversion for the Node and Python bindings; no new agent runtime.
use acp_rs::{
    Agent, AgentBuilder, AgentKind, Error, Interaction, InteractionKind, InteractionResponse,
    Model, PermissionDecision, Provider, Session, SessionOptions, TurnOutcome, schema::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Amortize async host/runtime crossings, without waiting to fill a batch or
/// introducing another producer/queue. Errors after partial progress are surfaced
/// on the next read so successfully read events are never discarded.
pub struct EventReader {
    turn: acp_rs::Turn,
    pending_error: Option<Error>,
}
impl EventReader {
    pub fn new(turn: acp_rs::Turn) -> Self {
        Self {
            turn,
            pending_error: None,
        }
    }
    pub async fn next_event(&mut self) -> acp_rs::Result<Option<Value>> {
        if let Some(error) = self.pending_error.take() {
            return Err(error);
        }
        Ok(self.turn.next_event().await?.map(event))
    }
    pub async fn next_events(&mut self) -> acp_rs::Result<Vec<Value>> {
        let Some(first) = self.next_event().await? else {
            return Ok(Vec::new());
        };
        let mut events = Vec::with_capacity(64);
        events.push(first);
        while events.len() < 64 {
            match self.turn.try_next_event() {
                Ok(Some(next)) => events.push(event(next)),
                Ok(None) => break,
                Err(error) => {
                    self.pending_error = Some(error);
                    break;
                }
            }
        }
        Ok(events)
    }
}
fn parse<T: for<'de> Deserialize<'de>>(input: Value) -> acp_rs::Result<T> {
    serde_json::from_value(input).map_err(|e| Error::InvalidConfig(e.to_string()))
}
pub fn value(input: impl Serialize) -> acp_rs::Result<Value> {
    serde_json::to_value(input).map_err(|e| Error::Json(e.to_string()))
}
pub fn error(error: &Error) -> Value {
    json!({"native":error,"message":error.to_string()})
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Kap {
    port: u16,
    cwd: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    kap: Option<Kap>,
    doubao_work_model: Option<String>,
    transport: Option<String>,
    runtime: Option<acp_rs::Runtime>,
    agent: Option<String>,
    executable: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
    #[serde(default)]
    offline: bool,
    model: Option<String>,
    thinking_effort: Option<String>,
    mode: Option<String>,
    approval_mode: Option<String>,
    #[serde(default)]
    models: Vec<ModelOptions>,
    provider: Option<ProviderOptions>,
    opencode_provider: Option<String>,
    opencode_config: Option<String>,
    #[serde(default)]
    allow_url_elicitation: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelOptions {
    id: String,
    name: Option<String>,
    context_window: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderOptions {
    protocol: String,
    base_url: String,
    api_key_env: Option<String>,
    api_key: Option<String>,
}
/// The core owns scanning, ranking, validation and every active check.
pub async fn discover(search: Value, selection: Option<Value>) -> acp_rs::Result<Value> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Selection {
        edition: String,
        #[serde(default)]
        preference: acp_rs::Preference,
    }
    let search: acp_rs::Search = parse(search)?;
    let found = search.discover().await?;
    if let Some(selection) = selection {
        let request: Selection = parse(selection)?;
        return value(found.select(&request.edition, request.preference)?);
    }
    value(found)
}

pub async fn probe(runtime: Value, options: Value) -> acp_rs::Result<Value> {
    let runtime: acp_rs::Runtime = parse(runtime)?;
    value(runtime.probe(parse(options)?).await?)
}

pub async fn spawn_builder(mut input: Value) -> acp_rs::Result<AgentBuilder> {
    let Some(request) = input.as_object_mut().and_then(|o| o.remove("connect")) else {
        return builder(input);
    };
    let request: acp_rs::ConnectOptions = parse(request)?;
    let mut options: Options = parse(input)?;
    if options.agent.is_some()
        || options.executable.is_some()
        || options.runtime.is_some()
        || options.kap.is_some()
        || options.doubao_work_model.is_some()
        || options.transport.is_some()
        || !options.args.is_empty()
        || options.env.keys().any(|k| {
            k.starts_with("ACP_KAP_")
                || matches!(
                    k.as_str(),
                    "ACP_DESKTOP_PROTOCOL" | "ACP_DOUBAO_MODEL" | "ACP_QWENWORK_CLI"
                )
        })
    {
        return Err(Error::InvalidConfig(
            "conflicting automatic connection options".into(),
        ));
    }
    options.offline = true;
    configure(request.builder().await?, options)
}

pub fn builder(options: Value) -> acp_rs::Result<AgentBuilder> {
    let mut options: Options = parse(options)?;
    if options.transport.is_some()
        && (options.runtime.is_none() || options.transport.as_deref() != Some("stream-json"))
    {
        return Err(Error::InvalidConfig(
            "stream-json requires an explicit runtime".into(),
        ));
    }
    let mut builder = if options.kap.is_some() || options.doubao_work_model.is_some() {
        if (options.kap.is_some() && options.doubao_work_model.is_some())
            || options.agent.is_some()
            || options.runtime.is_some()
            || options.executable.is_some()
            || !options.args.is_empty()
            || options.env.keys().any(|k| {
                matches!(
                    k.as_str(),
                    "ACP_KAP_ORIGIN" | "ACP_KAP_CWD" | "ACP_DESKTOP_PROTOCOL" | "ACP_DOUBAO_MODEL"
                )
            })
        {
            return Err(Error::InvalidConfig(
                "conflicting desktop transport options".into(),
            ));
        }
        if let Some(kap) = options.kap.take() {
            Agent::kimi_desktop(kap.port, kap.cwd)?
        } else {
            Agent::doubao_work(options.doubao_work_model.take().unwrap())?
        }
    } else {
        match (&options.runtime, &options.agent) {
            (Some(runtime), None)
                if options.executable.is_none() && options.transport.is_some() =>
            {
                runtime.stream_json_builder()?
            }
            (Some(runtime), None) if options.executable.is_none() => runtime.builder()?,
            (Some(_), _) => {
                return Err(Error::InvalidConfig(
                    "runtime conflicts with agent or executable".into(),
                ));
            }
            (None, Some(name)) => name.parse::<AgentKind>()?.builder(),
            (None, None) => Agent::command(options.executable.as_ref().ok_or_else(|| {
                acp_rs::Error::InvalidConfig("agent or executable is required".into())
            })?),
        }
    };
    if let Some(executable) = options.executable.take() {
        builder = builder.executable(executable);
    }
    configure(builder, options)
}

fn configure(mut builder: AgentBuilder, options: Options) -> acp_rs::Result<AgentBuilder> {
    builder = builder.args(options.args).offline(options.offline);
    for (key, val) in options.env {
        builder = builder.env(key, val);
    }
    if let Some(model) = options.model {
        builder = builder.model(model);
    }
    if let Some(provider) = options.opencode_provider {
        builder = builder.opencode_provider(provider);
    }
    if let Some(path) = options.opencode_config {
        builder = builder.opencode_config(path);
    }
    if let Some(effort) = options.thinking_effort {
        builder = builder.thinking_effort(effort);
    }
    if let Some(mode) = options.mode {
        builder = builder.mode(mode);
    }
    if let Some(mode) = options.approval_mode {
        builder = builder.approval_mode(mode);
    }
    for entry in options.models {
        let mut model = Model::new(entry.id);
        if let Some(name) = entry.name {
            model = model.name(name);
        }
        if let Some(size) = entry.context_window {
            model = model.context_window(size);
        }
        builder = builder.add_model(model);
    }
    if let Some(entry) = options.provider {
        let mut provider = match entry.protocol.as_str() {
            "responses" => Provider::responses(entry.base_url),
            "messages" => Provider::messages(entry.base_url),
            "chat-completions" => Provider::chat_completions(entry.base_url),
            "google" => Provider::google(entry.base_url),
            _ => {
                return Err(acp_rs::Error::InvalidConfig(
                    "unknown provider protocol".into(),
                ));
            }
        };
        if entry.api_key.is_some() && entry.api_key_env.is_some() {
            return Err(acp_rs::Error::InvalidConfig(
                "choose apiKey or apiKeyEnv".into(),
            ));
        }
        if let Some(key) = entry.api_key_env {
            provider = provider.api_key_env(key);
        }
        if let Some(key) = entry.api_key {
            provider = provider.api_key(key);
        }
        builder = builder.provider(provider);
    }
    Ok(builder.allow_url_elicitation(options.allow_url_elicitation))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionInput {
    cwd: String,
    model: Option<String>,
    queue_capacity: Option<usize>,
    #[serde(default)]
    mcp_servers: Vec<McpServer>,
    meta: Option<Meta>,
}
pub fn workbuddy_command(input: Value) -> acp_rs::Result<acp_rs::WorkBuddyCommand> {
    parse(input)
}
pub fn session_options(input: Value) -> acp_rs::Result<SessionOptions> {
    let input: SessionInput = parse(input)?;
    let mut options = SessionOptions::new(input.cwd);
    options.model = input.model;
    options.mcp_servers = input.mcp_servers;
    options.meta = input.meta;
    if let Some(capacity) = input.queue_capacity {
        options.queue_capacity = capacity;
    }
    Ok(options)
}
pub fn outcome(input: TurnOutcome) -> Value {
    match input {
        TurnOutcome::Agent(response) => {
            json!({"status":if response.stop_reason==StopReason::Cancelled {"cancelled"} else {"completed"},"stopReason":response.stop_reason,"response":response})
        }
        TurnOutcome::NotStarted(reason) => json!({"status":"not_started","reason":reason}),
    }
}
pub fn event(event: acp_rs::Event) -> Value {
    use acp_rs::EventKind;
    let mut result = json!({"sessionId":event.session_id,"turnId":event.turn_id.to_string(),"sequence":event.sequence});
    match &event.kind {
        EventKind::Acp(n) => {
            result["type"] = json!(if event.text().is_some() {
                "text"
            } else if event.thought().is_some() {
                "thought"
            } else {
                "update"
            });
            result["update"] = json!(n.update);
            if let Some(text) = event.text() {
                result["text"] = json!(text);
            }
            if let Some(text) = event.thought() {
                result["thought"] = json!(text);
            }
        }
        EventKind::Interaction(i) => {
            result["type"] = json!("interaction");
            result["interaction"] = json!(i);
        }
        EventKind::Queued => result["type"] = json!("queued"),
        EventKind::Submitted => result["type"] = json!("submitted"),
        EventKind::SteerAccepted(v) => {
            result["type"] = json!("steer");
            result["data"] = v.clone();
        }
        EventKind::Finished(r) => {
            result["type"] = json!("finished");
            match r {
                Ok(r) => result["outcome"] = outcome(r.clone()),
                Err(e) => result["error"] = json!({"native":e,"message":e.to_string()}),
            }
        }
    }
    result
}
pub fn interaction(request: &Interaction) -> Value {
    let (kind, body) = match &request.kind {
        InteractionKind::Permission(p) => ("permission", json!(p)),
        InteractionKind::Elicitation(p) => ("question", json!(p)),
    };
    json!({"id":request.id.0.to_string(),"sessionId":request.session_id,"turnId":request.turn_id.map(|id|id.to_string()),"blocking":request.blocking,"type":kind,"request":body})
}
pub fn interaction_response(request: &Interaction, answer: Value) -> InteractionResponse {
    match &request.kind {
        InteractionKind::Permission(_) => {
            let decision = match answer.as_str() {
                Some("allow-once") => PermissionDecision::AllowOnce,
                Some("reject-once") => PermissionDecision::RejectOnce,
                _ if answer.as_bool()==Some(true) => PermissionDecision::AllowOnce,
                _ if answer.as_bool()==Some(false) => PermissionDecision::RejectOnce,
                _ => match answer.get("optionId").and_then(Value::as_str) {
                    Some(id) => PermissionDecision::Select(id.into()),
                    None => return InteractionResponse::Error(Error::InvalidConfig("permission callback must return a boolean, allow-once, reject-once or {optionId}".into())),
                },
            };
            InteractionResponse::Permission(decision)
        }
        InteractionKind::Elicitation(_) => match serde_json::from_value(answer) {
            Ok(response) => InteractionResponse::Elicitation(response),
            Err(e) => InteractionResponse::Error(Error::InvalidConfig(format!(
                "invalid question response: {e}"
            ))),
        },
    }
}
pub fn agent_snapshot(agent: &Agent) -> Value {
    json!({"info":agent.info(),"capabilities":agent.capabilities(),"authentication":agent.authentication(),"authMethods":agent.auth_methods(),"pendingInteractions":agent.pending_interactions(),"closed":agent.is_closed()})
}
pub fn agent_field(agent: &Agent, field: &str) -> acp_rs::Result<Value> {
    match field {
        "route" => value(agent.route()),
        "info" => value(agent.info()),
        "capabilities" => value(agent.capabilities()),
        "authentication" => value(agent.authentication()),
        "authMethods" => value(agent.auth_methods()),
        "pendingInteractions" => value(agent.pending_interactions()),
        "closed" => value(agent.is_closed()),
        _ => Err(Error::InvalidConfig(format!(
            "unknown agent field: {field}"
        ))),
    }
}
pub fn session_snapshot(session: &Session) -> Value {
    json!({"state":session.state(),"settings":session.settings(),"usage":session.usage(),"plan":session.plan(),"commands":session.commands(),"pendingInteractions":session.pending_interactions(),"queue":session.queue().iter().map(u64::to_string).collect::<Vec<_>>()})
}
pub fn session_field(session: &Session, field: &str) -> acp_rs::Result<Value> {
    match field {
        "history" => value(session.history()),
        "state" => value(session.state()),
        "settings" => value(session.settings()),
        "usage" => value(session.usage()),
        "plan" => value(session.plan()),
        "commands" => value(session.commands()),
        "pendingInteractions" => value(session.pending_interactions()),
        "queue" => value(
            session
                .queue()
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>(),
        ),
        _ => Err(Error::InvalidConfig(format!(
            "unknown session field: {field}"
        ))),
    }
}
