#![doc = include_str!("../README.md")]
//! Async local Agent SDK with its own ACP stdio client.
//! Wire types, transport, state and native CLI adapters are implemented here; no ACP SDK dependencies.
mod authentication;
mod connection;
pub use authentication::AuthenticationStatus;
mod interaction;
pub use interaction::{
    Interaction, InteractionEvent, InteractionEvents, InteractionId, InteractionKind,
    InteractionResolution, InteractionResponse,
};
mod models;
mod settings;
pub use settings::{SessionSettings, Setting, SettingChoice};
mod claude_sdk;
mod cursor;
mod lifecycle;
mod native;
mod presets;
mod setup;
mod tool_control;
mod tools;
pub use lifecycle::{LifecycleEvent, LifecycleEvents};
pub use setup::{AgentKind, Installation};
pub use tool_control::{AfterToolDecision, BeforeToolDecision, ToolRequest};
pub use tools::{HookStats, ToolEvent, ToolHooks, ToolPhase, ToolRecord};
pub mod schema;
use connection::{Connection, Elicitation, Permission};
pub use models::{Model, ModelInfo, ModelList, Provider};
use schema::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{broadcast, watch};
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, thiserror::Error, Serialize)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(String),
    #[error("invalid ACP data: {0}")]
    Json(String),
    #[error("agent RPC {code}: {message}")]
    Rpc {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    #[error("this session has a prompt running or queued")]
    Busy,
    #[error("unsupported capability: {0}")]
    Unsupported(String),
    #[error("prompt rejected by before_prompt")]
    PromptRejected,
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("unknown model: {0}")]
    UnknownModel(String),
    #[error("no active turn; steer was not applied")]
    NoActiveTurn,
    #[error("local input queue is full")]
    QueueFull,
    #[error("input was not sent: {0}")]
    NotStarted(String),
    #[error("event consumer missed {0} updates; output is incomplete")]
    Lagged(u64),
    #[error("agent connection closed; in-flight outcome may be unknown")]
    Closed,
    #[error("agent initialization exceeded 60 seconds")]
    InitializeTimeout,
    #[error("agent shutdown exceeded 10 seconds")]
    ShutdownTimeout,
    #[error("agent exited with {0}")]
    AgentExited(String),
    #[error("ACP frame exceeds 16 MiB")]
    FrameTooLarge,
}

/// Executable and separate arguments; no shell interpolation.
#[derive(Clone)]
pub struct Command {
    pub(crate) executable: PathBuf,
    pub(crate) args: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) backend: native::Backend,
}
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Command")
            .field("executable", &self.executable)
            .field("args", &self.args)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .finish()
    }
}
impl Command {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            executable: path.into(),
            args: vec![],
            env: BTreeMap::new(),
            backend: native::Backend::Acp,
        }
    }
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }
    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
    pub fn command(&self) -> &Path {
        &self.executable
    }
    pub fn arguments(&self) -> &[String] {
        &self.args
    }
}
#[derive(Clone)]
pub struct AgentBuilder {
    command: Command,
    permission: Permission,
    elicitation: Option<Elicitation>,
    interaction: Option<interaction::InteractionHandler>,
    url_elicitation: bool,
    package: Option<&'static str>,
    offline: bool,
    models: models::Settings,
    defaults: settings::Defaults,
    prompt_handler: Option<PromptHandler>,
    tool_handler: Option<tools::Handler>,
    tool_controls: tool_control::Controls,
    hook_limits: tools::Limits,
}
type PromptHandler = Arc<
    dyn Fn(
            Vec<ContentBlock>,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<Vec<ContentBlock>>> + Send>>
        + Send
        + Sync,
>;

impl AgentBuilder {
    /// Transform or reject prompts, queued inputs, slash commands and steering.
    /// A queued prompt is filtered once, before admission.
    pub fn before_prompt<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(Vec<ContentBlock>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<ContentBlock>>> + Send + 'static,
    {
        self.prompt_handler = Some(Arc::new(move |blocks| Box::pin(handler(blocks))));
        self
    }
    fn new(command: Command) -> Self {
        Self {
            command,
            elicitation: None,
            interaction: None,
            url_elicitation: false,
            package: None,
            offline: false,
            models: models::Settings::default(),
            defaults: settings::Defaults::default(),
            prompt_handler: None,
            tool_handler: None,
            tool_controls: Default::default(),
            hook_limits: Default::default(),
            permission: Arc::new(|_| {
                Box::pin(async {
                    RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
                })
            }),
        }
    }
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.command = self.command.arg(arg);
        self
    }
    pub fn args(mut self, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.command = self.command.args(args);
        self
    }
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.command = self.command.env(key, value);
        self
    }
    pub fn executable(mut self, path: impl Into<PathBuf>) -> Self {
        self.command.executable = path.into();
        self.package = None;
        self
    }
    /// Observe tool calls in order on a separate task per turn, including result-only turns.
    pub fn on_tool<F, Fut>(self, handler: F) -> Self
    where
        F: Fn(ToolEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.on_tool_fallible(move |event| {
            let future = handler(event);
            async move {
                future.await;
                Ok::<(), ()>(())
            }
        })
    }
    /// Errors count towards HookStats::failed without failing the turn.
    pub fn on_tool_fallible<F, Fut, E>(mut self, handler: F) -> Self
    where
        F: Fn(ToolEvent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), E>> + Send + 'static,
    {
        let previous = self.tool_handler.take();
        let handler = Arc::new(handler);
        self.tool_handler = Some(Arc::new(move |event| {
            let previous = previous.clone();
            let handler = handler.clone();
            Box::pin(async move {
                let first = if let Some(run) = previous {
                    run(event.clone()).await
                } else {
                    Ok(())
                };
                first.and(handler(event).await.map_err(|_| ()))
            })
        }));
        self
    }
    /// Set the callback and final drain timeout in milliseconds and per-turn queue capacity.
    pub fn tool_hook_limits(mut self, timeout_ms: u32, capacity: u32) -> Result<Self> {
        self.hook_limits = self.hook_limits.with_queue(timeout_ms, capacity)?;
        Ok(self)
    }
    /// Limit distinct tool IDs and cumulative JSON field bytes per turn.
    pub fn tool_limits(mut self, max_calls: usize, max_bytes: usize) -> Self {
        self.hook_limits.max_calls = max_calls;
        self.hook_limits.max_bytes = max_bytes;
        self
    }
    /// Hide display titles, arguments, results and content in snapshots and observers.
    /// Tool decisions always receive the original values.
    pub fn redact_tools(mut self, enabled: bool) -> Self {
        self.hook_limits.redact = enabled;
        self
    }
    pub fn on_permission<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(RequestPermissionRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PermissionDecision> + Send + 'static,
    {
        self.permission = Arc::new(move |request| {
            let future = handler(request.clone());
            Box::pin(async move { future.await.response(&request) })
        });
        self
    }
    /// Handle standard form elicitation asynchronously. No client-side UI is imposed.
    pub fn on_elicitation<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(CreateElicitationRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = CreateElicitationResponse> + Send + 'static,
    {
        self.elicitation = Some(Arc::new(move |request| Box::pin(handler(request))));
        self
    }
    /// One UI handler for permissions and structured questions, with stable local IDs.
    /// Takes precedence over the legacy per-kind callbacks.
    pub fn on_interaction<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(Arc<Interaction>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = InteractionResponse> + Send + 'static,
    {
        self.interaction = Some(Arc::new(move |request| Box::pin(handler(request))));
        self
    }
    /// Opt in only when the application's elicitation handler can present URL consent.
    pub fn allow_url_elicitation(mut self, enabled: bool) -> Self {
        self.url_elicitation = enabled;
        self
    }
    pub async fn spawn(self) -> Result<Agent> {
        if self.tool_controls.enabled() && self.command.backend == native::Backend::Codex {
            return Err(Error::Unsupported(
                "Codex does not support toolHooks v1".into(),
            ));
        }
        let mut configured = self;
        configured.prepare_models()?;
        let prepared = configured.prepare().await?;
        Agent::spawn_inner(prepared).await
    }
}
#[derive(Debug, Clone)]
pub enum PermissionDecision {
    AllowOnce,
    RejectOnce,
    Select(PermissionOptionId),
}
impl PermissionDecision {
    fn response(self, request: &RequestPermissionRequest) -> RequestPermissionResponse {
        let option = match self {
            Self::AllowOnce => request
                .options
                .iter()
                .find(|o| o.kind == PermissionOptionKind::AllowOnce)
                .map(|o| o.option_id.clone()),
            Self::RejectOnce => request
                .options
                .iter()
                .find(|o| o.kind == PermissionOptionKind::RejectOnce)
                .map(|o| o.option_id.clone()),
            Self::Select(id) => request
                .options
                .iter()
                .find(|o| o.option_id == id)
                .map(|o| o.option_id.clone()),
        };
        RequestPermissionResponse::new(
            option
                .map(|id| RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(id)))
                .unwrap_or(RequestPermissionOutcome::Cancelled),
        )
    }
}
struct AgentInner {
    lifecycle: std::sync::OnceLock<broadcast::Sender<LifecycleEvent>>,
    observed: AtomicU8,
    connection: Arc<Connection>,
    info: InitializeResponse,
    models: models::Settings,
    defaults: settings::Defaults,
    prompt_handler: Option<PromptHandler>,
    tool_handler: Option<tools::Handler>,
    tool_controls: tool_control::Controls,
    hook_limits: tools::Limits,
}
impl Drop for AgentInner {
    fn drop(&mut self) {
        self.connection.stop();
    }
}
#[derive(Clone)]
pub struct Agent(Arc<AgentInner>);
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// None until observed on this connection, including replay.
    pub tool_events: Option<bool>,
    pub tool_results: Option<bool>,
    pub usage: Option<bool>,
    /// Agent supports before_tool decisions, including denial and input replacement.
    pub tool_interception: bool,
    pub tool_output_replacement: bool,
    pub resume: bool,
    pub history: bool,
    pub steer: bool,
    pub close: bool,
    pub list: bool,
}
impl Agent {
    pub fn command(path: impl Into<PathBuf>) -> AgentBuilder {
        AgentBuilder::new(Command::new(path))
    }
    pub fn opencode() -> AgentBuilder {
        AgentKind::OpenCode.builder()
    }
    pub fn codex() -> AgentBuilder {
        AgentKind::Codex.builder()
    }
    pub fn claude() -> AgentBuilder {
        AgentKind::Claude.builder()
    }
    pub fn gemini() -> AgentBuilder {
        AgentKind::Gemini.builder()
    }
    pub fn qwen() -> AgentBuilder {
        AgentKind::Qwen.builder()
    }
    pub fn kimi() -> AgentBuilder {
        AgentKind::Kimi.builder()
    }
    pub fn copilot() -> AgentBuilder {
        AgentKind::Copilot.builder()
    }
    pub fn cursor() -> AgentBuilder {
        AgentKind::Cursor.builder()
    }
    /// Explicit ACP command entrypoint, retained for programmatic callers.
    pub async fn spawn<F, Fut>(command: Command, handler: F) -> Result<Self>
    where
        F: Fn(RequestPermissionRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = RequestPermissionResponse> + Send + 'static,
    {
        let mut builder = AgentBuilder::new(command);
        builder.permission = Arc::new(move |request| Box::pin(handler(request)));
        Self::spawn_inner(builder).await
    }
    async fn spawn_inner(builder: AgentBuilder) -> Result<Self> {
        let AgentBuilder {
            command,
            permission,
            elicitation,
            interaction,
            url_elicitation,
            models,
            defaults,
            prompt_handler,
            tool_handler,
            tool_controls,
            hook_limits,
            ..
        } = builder;
        let has_elicitation = elicitation.is_some() || interaction.is_some();
        if url_elicitation && !has_elicitation {
            return Err(Error::Unsupported(
                "URL elicitation requires a handler".into(),
            ));
        }
        let connection = Connection::spawn(
            command,
            connection::Handlers {
                permission,
                elicitation,
                interaction,
                url_elicitation,
            },
        )?;
        let mut capabilities = json!({"session":{"compaction":{},"notices":{}}});
        if has_elicitation {
            capabilities["elicitation"] = json!({"form":{}});
            if url_elicitation {
                capabilities["elicitation"]["url"] = json!({});
            }
        }
        let mut params = json!({
            "protocolVersion":1,
            "clientInfo":{"name":"agent-acp","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":capabilities,
        });
        if tool_controls.enabled() {
            params["_meta"] = json!({"toolHooks":tool_controls.offer(hook_limits.timeout)});
        }
        let initialize = connection.request("initialize", params);
        let info = match tokio::time::timeout(Duration::from_secs(60), initialize).await {
            Ok(Ok(info)) => info,
            Ok(Err(error)) => {
                let _ = connection.shutdown().await;
                return Err(error);
            }
            Err(_) => {
                let _ = connection.shutdown().await;
                return Err(Error::InitializeTimeout);
            }
        };
        if let Err(error) = tool_controls.check(&info) {
            let _ = connection.shutdown().await;
            return Err(error);
        }
        Ok(Self(Arc::new(AgentInner {
            lifecycle: Default::default(),
            observed: AtomicU8::new(0),
            connection,
            info,
            models,
            defaults,
            prompt_handler,
            tool_handler,
            tool_controls,
            hook_limits,
        })))
    }
    pub fn info(&self) -> &InitializeResponse {
        &self.0.info
    }
    async fn filter_prompt(&self, input: Vec<ContentBlock>) -> Result<Vec<ContentBlock>> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let Some(filter) = &self.0.prompt_handler else {
            return Ok(input);
        };
        let filtered = tokio::time::timeout(self.0.hook_limits.timeout, filter(input))
            .await
            .map_err(|_| Error::PromptRejected)??;
        if self.is_closed() {
            return Err(Error::Closed);
        }
        Ok(filtered)
    }
    pub fn capabilities(&self) -> Capabilities {
        let c = &self.info().agent_capabilities;
        let observed = self.0.observed.load(Ordering::Relaxed);
        Capabilities {
            tool_events: (observed & SEEN_TOOL != 0).then_some(true),
            tool_results: (observed & SEEN_RESULT != 0).then_some(true),
            usage: (observed & SEEN_USAGE != 0).then_some(true),
            tool_interception: tool_control::supported(self.info(), "before"),
            tool_output_replacement: tool_control::supported(self.info(), "after"),
            resume: c.session_capabilities.resume.is_some() || c.load_session,
            history: c.load_session,
            steer: self
                .info()
                .meta
                .as_ref()
                .and_then(|m| m.get("steering"))
                .and_then(|m| m.get("supported"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            close: c.session_capabilities.close.is_some(),
            list: c.session_capabilities.list.is_some(),
        }
    }
    pub fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.0.connection.stderr.lock().unwrap()).into_owned()
    }
    pub async fn session(&self, cwd: impl Into<PathBuf>) -> Result<Session> {
        let options = SessionOptions::new(cwd);
        self.session_with(options).await
    }
    pub async fn session_with(&self, options: SessionOptions) -> Result<Session> {
        let agent = self.clone();
        let mut pending = tokio::spawn(async move { agent.create_session(options).await })
            .await
            .map_err(|e| Error::Io(e.to_string()))??;
        Ok(pending.claim(false))
    }
    async fn create_session(&self, options: SessionOptions) -> Result<UnclaimedSession> {
        let cwd = absolute(options.cwd)?;
        let response: NewSessionResponse = self
            .0
            .connection
            .request(
                "session/new",
                NewSessionRequest::new(cwd.clone())
                    .mcp_servers(options.mcp_servers)
                    .meta(options.meta),
            )
            .await?;
        let session = self.attach(response.session_id, cwd, options.queue_capacity)?;
        let mut pending = UnclaimedSession(Some(session.clone()));
        if response.config_options.is_some() {
            *session.0.config.lock().unwrap() = response.config_options;
        }
        if response.modes.is_some() {
            *session.0.modes.lock().unwrap() = response.modes;
        }
        let configured = async {
            if let Some(model) = options.model.as_ref().or(self.0.models.default.as_ref()) {
                session.set_model(model).await?;
            }
            if let Some(effort) = &self.0.defaults.effort {
                session.set_thinking_effort(effort).await?;
            }
            if let Some(approval) = &self.0.defaults.approval
                && !self.0.models.opencode()
            {
                session.set_approval_mode(approval).await?;
            }
            if let Some(mode) = &self.0.defaults.mode {
                session.set_mode(mode).await?;
            }
            Ok::<_, Error>(())
        }
        .await;
        if let Err(error) = configured {
            pending.cleanup().await;
            return Err(error);
        }
        Ok(pending)
    }
    fn attach(&self, id: SessionId, cwd: PathBuf, capacity: usize) -> Result<Session> {
        let state = Arc::new(SessionState {
            claimed: AtomicBool::new(false),
            agent: self.clone(),
            id: id.clone(),
            cwd,
            events: broadcast::channel(256).0,
            control: Mutex::new(Control {
                current: None,
                queue: VecDeque::new(),
                closed: false,
                closing: None,
                pending_controls: 0,
            }),
            next: AtomicU64::new(1),
            sequence: AtomicU64::new(1),
            queue_capacity: capacity,
            commands: Mutex::new(None),
            config: Mutex::new(None),
            modes: Mutex::new(None),
            usage: Mutex::new(None),
            plan: Mutex::new(None),
            config_revision: AtomicU64::new(0),
        });
        self.0.connection.register(&state)?;
        Ok(Session(state))
    }
    pub async fn resume(
        &self,
        id: impl Into<SessionId>,
        cwd: impl Into<PathBuf>,
    ) -> Result<Session> {
        self.resume_with_options(id, SessionOptions::new(cwd)).await
    }
    pub async fn resume_with_options(
        &self,
        id: impl Into<SessionId>,
        options: SessionOptions,
    ) -> Result<Session> {
        let id = id.into();
        let agent = self.clone();
        let mut pending = tokio::spawn(async move { agent.restore_session(id, options).await })
            .await
            .map_err(|e| Error::Io(e.to_string()))??;
        Ok(pending.claim(true))
    }
    async fn restore_session(
        &self,
        id: SessionId,
        options: SessionOptions,
    ) -> Result<UnclaimedSession> {
        let cwd = absolute(options.cwd)?;
        if !self.capabilities().resume {
            return Err(Error::Unsupported("resume".into()));
        }
        let session = self.attach(id, cwd, options.queue_capacity)?;
        let mut pending = UnclaimedSession(Some(session.clone()));
        let method = if self
            .info()
            .agent_capabilities
            .session_capabilities
            .resume
            .is_some()
        {
            "session/resume"
        } else {
            "session/load"
        };
        let restored = async {
            let response: Value = self
                .0
                .connection
                .request(
                    method,
                    LoadSessionRequest::new(session.id().clone(), session.0.cwd.clone())
                        .mcp_servers(options.mcp_servers)
                        .meta(options.meta),
                )
                .await?;
            session.apply_metadata(&response);
            if let Some(model) = options.model {
                session.set_model(model).await?;
            }
            Ok::<_, Error>(())
        }
        .await;
        if let Err(error) = restored {
            pending.cleanup().await;
            return Err(error);
        }
        Ok(pending)
    }
    fn attach_restore(&self, id: SessionId, cwd: PathBuf) -> Result<Session> {
        if self
            .0
            .connection
            .routes
            .lock()
            .unwrap()
            .get(&id)
            .and_then(Weak::upgrade)
            .is_some()
        {
            return Err(Error::Busy);
        }
        self.attach(id, cwd, 32)
    }
    pub async fn resume_with<F>(
        &self,
        id: impl Into<SessionId>,
        cwd: impl Into<PathBuf>,
        mut history: F,
    ) -> Result<Session>
    where
        F: FnMut(SessionNotification),
    {
        if !self.capabilities().history {
            return Err(Error::Unsupported("history replay".into()));
        }
        let session = self.attach_restore(id.into(), absolute(cwd.into())?)?;
        let mut pending = UnclaimedSession(Some(session.clone()));
        let mut events = session.events();
        let load = self.0.connection.request::<_, Value>(
            "session/load",
            json!({"sessionId":session.id(),"cwd":session.0.cwd,"mcpServers":[]}),
        );
        tokio::pin!(load);
        loop {
            tokio::select! {biased;event=events.next()=>history(event?),r=&mut load=>{session.apply_metadata(&r?);break;}}
        }
        Ok(pending.claim(true))
    }
    pub async fn list_sessions(
        &self,
        cwd: Option<PathBuf>,
        cursor: Option<String>,
    ) -> Result<ListSessionsResponse> {
        if !self.capabilities().list {
            return Err(Error::Unsupported("session list".into()));
        }
        self.0
            .connection
            .request("session/list", json!({"cwd":cwd,"cursor":cursor}))
            .await
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.0.connection.shutdown().await
    }
}
fn absolute(path: PathBuf) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|e| Error::Io(e.to_string()))
    }
}
#[derive(Clone)]
pub struct SessionOptions {
    pub meta: Option<Meta>,
    pub cwd: PathBuf,
    /// Explicit selection for this new or resumed session, independent of agent defaults.
    pub model: Option<String>,
    pub mcp_servers: Vec<McpServer>,
    pub queue_capacity: usize,
}
impl SessionOptions {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            meta: None,
            cwd: cwd.into(),
            model: None,
            mcp_servers: vec![],
            queue_capacity: 32,
        }
    }
    pub fn model(mut self, id: impl Into<String>) -> Self {
        self.model = Some(id.into());
        self
    }
}
struct Control {
    current: Option<Arc<TurnState>>,
    queue: VecDeque<Arc<TurnState>>,
    closed: bool,
    closing: Option<watch::Receiver<Option<Result<()>>>>,
    pending_controls: usize,
}
const SEEN_TOOL: u8 = 1;
const SEEN_RESULT: u8 = 2;
const SEEN_USAGE: u8 = 4;
pub(crate) struct SessionState {
    claimed: AtomicBool,
    agent: Agent,
    id: SessionId,
    cwd: PathBuf,
    events: broadcast::Sender<Arc<SessionNotification>>,
    control: Mutex<Control>,
    next: AtomicU64,
    sequence: AtomicU64,
    queue_capacity: usize,
    commands: Mutex<Option<Vec<AvailableCommand>>>,
    config: Mutex<Option<Vec<SessionConfigOption>>>,
    modes: Mutex<Option<SessionModeState>>,
    usage: Mutex<Option<UsageUpdate>>,
    plan: Mutex<Option<Plan>>,
    config_revision: AtomicU64,
}
impl SessionState {
    pub fn publish(&self, notification: Arc<SessionNotification>) {
        let tool = match &notification.update {
            SessionUpdate::ToolCall(call) => Some((&call.extra, !call.content.is_empty())),
            SessionUpdate::ToolCallUpdate(call) => Some((
                &call.extra,
                call.content.as_ref().is_some_and(|v| !v.is_empty()),
            )),
            _ => None,
        };
        if let Some((extra, content)) = tool {
            let result = content || extra.get("rawOutput").is_some_and(|v| !v.is_null());
            self.agent.0.observed.fetch_or(
                SEEN_TOOL | if result { SEEN_RESULT } else { 0 },
                Ordering::Relaxed,
            );
        }
        if let SessionUpdate::AvailableCommandsUpdate(update) = &notification.update {
            *self.commands.lock().unwrap() = Some(update.available_commands.clone());
        }
        if let SessionUpdate::ConfigOptionUpdate(update) = &notification.update {
            *self.config.lock().unwrap() = Some(update.config_options.clone());
            self.config_revision.fetch_add(1, Ordering::Release);
        }
        if let SessionUpdate::CurrentModeUpdate(update) = &notification.update
            && let Some(modes) = self.modes.lock().unwrap().as_mut()
        {
            modes.current_mode_id = update.current_mode_id.clone();
            self.config_revision.fetch_add(1, Ordering::Release);
        }
        if let SessionUpdate::UsageUpdate(update) = &notification.update {
            self.agent
                .0
                .observed
                .fetch_or(SEEN_USAGE, Ordering::Relaxed);
            *self.usage.lock().unwrap() = Some(update.clone());
        }
        if let SessionUpdate::Plan(update) = &notification.update {
            *self.plan.lock().unwrap() = Some(update.clone());
        }
        let _ = self.events.send(notification.clone());
        let turn = self.control.lock().unwrap().current.clone();
        if let Some(turn) = turn {
            if let Some(tools) = &turn.tools {
                tools.observe(turn.id, &notification);
            }
            match &notification.update {
                SessionUpdate::UsageUpdate(usage) => {
                    self.agent.notify(|| LifecycleEvent::UsageUpdated {
                        session_id: self.id.clone(),
                        turn_id: turn.id.to_string(),
                        usage: usage.clone(),
                    })
                }
                SessionUpdate::CompactionUpdate(c) => {
                    let mut active = turn.compactions.lock().unwrap();
                    active.insert(c.compaction_id.clone(), c.status.clone());
                }
                SessionUpdate::CompactionSummaryChunk(c) => {
                    turn.compactions
                        .lock()
                        .unwrap()
                        .entry(c.compaction_id.clone())
                        .or_insert(CompactionStatus::InProgress);
                }
                _ => {}
            }
            self.emit(&turn, EventKind::Acp(notification));
        }
    }
    fn emit(&self, turn: &TurnState, kind: EventKind) {
        let _ = turn.events.send(Event {
            sequence: self.sequence.fetch_add(1, Ordering::Relaxed),
            session_id: self.id.clone(),
            turn_id: turn.id,
            kind,
        });
    }
}
#[derive(Clone)]
pub struct Session(Arc<SessionState>);
// The factory owns an unclaimed session even after its caller is cancelled.
// A detached task's result is dropped by Tokio, triggering the same cleanup.
struct UnclaimedSession(Option<Session>);
impl UnclaimedSession {
    fn claim(&mut self, resumed: bool) -> Session {
        let session = self.0.take().unwrap();
        session.0.claimed.store(true, Ordering::Release);
        session.0.agent.notify(|| LifecycleEvent::SessionStarted {
            session_id: session.id().clone(),
            resumed,
        });
        session
    }
    async fn cleanup(&mut self) {
        if let Some(session) = self.0.take()
            && session.0.agent.capabilities().close
        {
            let _ = session.close().await;
        }
    }
}
impl Drop for UnclaimedSession {
    fn drop(&mut self) {
        if let Some(session) = self.0.take()
            && session.0.agent.capabilities().close
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let _ = session.close().await;
            });
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub enum TurnOutcome {
    Agent(PromptResponse),
    NotStarted(String),
}
impl TurnOutcome {
    fn into_response(self) -> Result<PromptResponse> {
        match self {
            Self::Agent(response) => Ok(response),
            Self::NotStarted(reason) => Err(Error::NotStarted(reason)),
        }
    }

    pub fn stop_reason(&self) -> Option<&StopReason> {
        if let Self::Agent(r) = self {
            Some(&r.stop_reason)
        } else {
            None
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub enum EventKind {
    Acp(Arc<SessionNotification>),
    Interaction(InteractionEvent),
    Queued,
    Submitted,
    SteerAccepted(Value),
    Finished(Result<TurnOutcome>),
}
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub sequence: u64,
    pub session_id: SessionId,
    pub turn_id: u64,
    pub kind: EventKind,
}
impl Event {
    pub fn text(&self) -> Option<&str> {
        if let EventKind::Acp(n) = &self.kind
            && let SessionUpdate::AgentMessageChunk(c) = &n.update
            && let ContentBlock::Text(t) = &c.content
        {
            Some(&t.text)
        } else {
            None
        }
    }
    /// Native message grouping ID, when supplied. Never synthesized by the SDK.
    pub fn message_id(&self) -> Option<&MessageId> {
        match &self.native()?.update {
            SessionUpdate::AgentMessageChunk(c)
            | SessionUpdate::AgentThoughtChunk(c)
            | SessionUpdate::UserMessageChunk(c) => c.message_id.as_ref(),
            _ => None,
        }
    }
    pub fn thought(&self) -> Option<&str> {
        if let SessionUpdate::AgentThoughtChunk(c) = &self.native()?.update
            && let ContentBlock::Text(t) = &c.content
        {
            Some(&t.text)
        } else {
            None
        }
    }
    pub fn tool_call(&self) -> Option<&ToolCall> {
        if let SessionUpdate::ToolCall(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn tool_update(&self) -> Option<&ToolCallUpdate> {
        if let SessionUpdate::ToolCallUpdate(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn plan(&self) -> Option<&Plan> {
        if let SessionUpdate::Plan(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn usage(&self) -> Option<&UsageUpdate> {
        if let SessionUpdate::UsageUpdate(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn compaction(&self) -> Option<&CompactionUpdate> {
        if let SessionUpdate::CompactionUpdate(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn compaction_summary(&self) -> Option<&CompactionSummaryChunk> {
        if let SessionUpdate::CompactionSummaryChunk(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn notice(&self) -> Option<&Notice> {
        if let SessionUpdate::Notice(c) = &self.native()?.update {
            Some(c)
        } else {
            None
        }
    }
    pub fn interaction(&self) -> Option<&InteractionEvent> {
        if let EventKind::Interaction(event) = &self.kind {
            Some(event)
        } else {
            None
        }
    }
    pub fn native(&self) -> Option<&SessionNotification> {
        if let EventKind::Acp(n) = &self.kind {
            Some(n)
        } else {
            None
        }
    }
}
const TURN_QUEUED: u8 = 0;
const TURN_SUBMITTED: u8 = 1;
const TURN_FINISHED: u8 = 2;

struct TurnState {
    tools: Option<Box<tools::Tracker>>,
    id: u64,
    input: Mutex<Option<Vec<ContentBlock>>>,
    events: broadcast::Sender<Event>,
    completion: watch::Sender<Option<Result<TurnOutcome>>>,
    submitted: watch::Sender<bool>,
    cancel_requested: AtomicBool,
    requested_compaction: bool,
    compactions: Mutex<HashMap<CompactionId, CompactionStatus>>,
    status: AtomicU8,
}
pub struct Turn {
    session: Session,
    state: Arc<TurnState>,
    events: broadcast::Receiver<Event>,
    finished_event: bool,
}
/// Controls and completion for a turn, without subscribing to its output.
#[derive(Clone)]
pub struct TurnControl {
    session: Session,
    state: Arc<TurnState>,
}
#[derive(Debug, Clone)]
pub struct Reply {
    pub tool_calls: Vec<ToolRecord>,
    pub hook_stats: HookStats,
    pub text: String,
    pub response: PromptResponse,
}
impl Deref for Reply {
    type Target = PromptResponse;
    fn deref(&self) -> &Self::Target {
        &self.response
    }
}
impl Session {
    fn apply_metadata(&self, response: &Value) {
        if let Some(config) = response.get("configOptions") {
            *self.0.config.lock().unwrap() = serde_json::from_value(config.clone()).ok();
        }
        if let Some(modes) = response.get("modes") {
            *self.0.modes.lock().unwrap() = serde_json::from_value(modes.clone()).ok();
        }
    }
    pub fn id(&self) -> &SessionId {
        &self.0.id
    }
    pub fn events(&self) -> Events {
        Events {
            receiver: self.0.events.subscribe(),
            connection: self.0.agent.0.connection.clone(),
        }
    }
    pub fn config(&self) -> Option<Vec<SessionConfigOption>> {
        self.0.config.lock().unwrap().clone()
    }
    pub fn modes(&self) -> Option<SessionModeState> {
        self.0.modes.lock().unwrap().clone()
    }
    pub fn commands(&self) -> Option<Vec<AvailableCommand>> {
        self.0.commands.lock().unwrap().clone()
    }
    /// Local controller state, including actual pending host requests and disconnection.
    pub fn state(&self) -> SessionStatus {
        let c = self.0.control.lock().unwrap();
        if c.closed || self.0.agent.is_closed() {
            return SessionStatus::Closed;
        }
        if c.closing.is_some() {
            return SessionStatus::Closing;
        }
        let current = c
            .current
            .as_ref()
            .filter(|t| t.completion.borrow().is_none());
        if let Some(t) = current
            && t.cancel_requested.load(Ordering::Acquire)
        {
            return SessionStatus::Cancelling { turn_id: t.id };
        }
        let waiting = self
            .pending_interactions()
            .iter()
            .filter(|i| i.blocking)
            .count();
        if waiting > 0 {
            return SessionStatus::Waiting {
                turn_id: current.map(|t| t.id),
                interactions: waiting,
            };
        }
        if let Some(t) = current {
            if t.is_compacting() {
                SessionStatus::Compacting { turn_id: t.id }
            } else {
                SessionStatus::Running { turn_id: t.id }
            }
        } else if c.pending_controls > 0 {
            SessionStatus::Updating
        } else {
            SessionStatus::Idle
        }
    }
    /// Last native usage snapshot; absent reporting stays None, never fabricated zero.
    pub fn usage(&self) -> Option<UsageUpdate> {
        self.0.usage.lock().unwrap().clone()
    }
    /// Last native plan, not proof of task acceptance or a generated SDK todo list.
    pub fn plan(&self) -> Option<Plan> {
        self.0.plan.lock().unwrap().clone()
    }
    pub async fn start_blocks(&self, input: Vec<ContentBlock>) -> Result<Turn> {
        self.begin_turn(input, false, false, false).await
    }
    pub async fn enqueue_blocks(&self, input: Vec<ContentBlock>) -> Result<Turn> {
        self.begin_turn(input, true, false, false).await
    }
    pub async fn start(&self, input: impl Into<String>) -> Result<Turn> {
        self.start_blocks(vec![ContentBlock::Text(TextContent::new(input.into()))])
            .await
    }
    pub async fn enqueue(&self, input: impl Into<String>) -> Result<Turn> {
        self.enqueue_blocks(vec![ContentBlock::Text(TextContent::new(input.into()))])
            .await
    }
    /// Start a turn with ordered, per-call history available via TurnControl::tool_calls.
    pub async fn start_blocks_with_tools(&self, input: Vec<ContentBlock>) -> Result<Turn> {
        self.begin_turn(input, false, false, true).await
    }
    /// Queue a turn with history, or submit immediately if the session is idle.
    pub async fn enqueue_blocks_with_tools(&self, input: Vec<ContentBlock>) -> Result<Turn> {
        self.begin_turn(input, true, false, true).await
    }
    pub async fn start_with_tools(&self, input: impl Into<String>) -> Result<Turn> {
        self.start_blocks_with_tools(vec![ContentBlock::Text(TextContent::new(input.into()))])
            .await
    }
    pub async fn enqueue_with_tools(&self, input: impl Into<String>) -> Result<Turn> {
        self.enqueue_blocks_with_tools(vec![ContentBlock::Text(TextContent::new(input.into()))])
            .await
    }
    async fn begin_turn(
        &self,
        input: Vec<ContentBlock>,
        queue: bool,
        compacting: bool,
        collect: bool,
    ) -> Result<Turn> {
        let input = self.0.agent.filter_prompt(input).await?;
        advance(self);
        let state = Arc::new(TurnState {
            tools: tools::Tracker::new(
                self.0.agent.0.tool_handler.as_ref(),
                collect,
                self.0.agent.0.hook_limits,
            ),
            id: self.0.next.fetch_add(1, Ordering::Relaxed),
            input: Mutex::new(Some(input)),
            events: broadcast::channel(256).0,
            completion: watch::channel(None).0,
            submitted: watch::channel(false).0,
            cancel_requested: AtomicBool::new(false),
            requested_compaction: compacting,
            compactions: Default::default(),
            status: AtomicU8::new(TURN_QUEUED),
        });
        let turn = Turn {
            session: self.clone(),
            events: state.events.subscribe(),
            state: state.clone(),
            finished_event: false,
        };
        let mut control = self.0.control.lock().unwrap();
        if control.closed {
            return Err(Error::Closed);
        }
        if control.closing.is_some() {
            return Err(Error::Busy);
        }
        if control.current.is_none() && control.pending_controls > 0 {
            return Err(Error::Busy);
        }
        if control.current.is_some() {
            if !queue {
                return Err(Error::Busy);
            }
            if control.queue.len() >= self.0.queue_capacity {
                return Err(Error::QueueFull);
            }
            self.0.agent.notify(|| LifecycleEvent::TurnQueued {
                session_id: self.id().clone(),
                turn_id: state.id.to_string(),
            });
            self.0.emit(&state, EventKind::Queued);
            control.queue.push_back(state);
        } else {
            control.current = Some(state.clone());
            drop(control);
            launch(self.clone(), state);
        }
        Ok(turn)
    }
    pub async fn prompt(&self, input: impl Into<String>) -> Result<Reply> {
        self.prompt_inner(self.start(input).await?, false).await
    }
    pub async fn prompt_with_tools(&self, input: impl Into<String>) -> Result<Reply> {
        let turn = self.start_with_tools(input).await?;
        self.prompt_inner(turn, true).await
    }
    async fn prompt_inner(&self, turn: Turn, collect: bool) -> Result<Reply> {
        let control = turn.control();
        let mut text = String::new();
        let response = turn
            .consume(|event| {
                if let Some(chunk) = event.text() {
                    text.push_str(chunk);
                }
            })
            .await?;
        Ok(Reply {
            text,
            response,
            tool_calls: if collect {
                control.tool_calls()
            } else {
                Vec::new()
            },
            hook_stats: control.hook_stats(),
        })
    }
    pub async fn prompt_blocks(&self, input: Vec<ContentBlock>) -> Result<PromptResponse> {
        // Drop the event receiver immediately: only the final response is requested.
        let control = self.start_blocks(input).await?.control();
        control.result().await?.into_response()
    }
    pub async fn prompt_with<F>(
        &self,
        input: impl Into<String>,
        mut callback: F,
    ) -> Result<PromptResponse>
    where
        F: FnMut(SessionNotification),
    {
        self.start(input)
            .await?
            .consume(|event| {
                if let EventKind::Acp(notification) = event.kind {
                    callback(Arc::unwrap_or_clone(notification));
                }
            })
            .await
    }
    pub async fn cancel(&self) -> Result<()> {
        let current = self.0.control.lock().unwrap().current.clone();
        if let Some(state) = current {
            cancel_turn(self, state).await
        } else {
            Ok(())
        }
    }
    pub async fn clear_queue(&self) {
        let mut c = self.0.control.lock().unwrap();
        abort_queue(self, &mut c, "queue cleared");
    }
    pub async fn cancel_all(&self) -> Result<()> {
        self.clear_queue().await;
        self.cancel().await
    }
    pub fn queue(&self) -> Vec<u64> {
        self.0
            .control
            .lock()
            .unwrap()
            .queue
            .iter()
            .map(|t| t.id)
            .collect()
    }
    pub async fn close(&self) -> Result<()> {
        if !self.0.agent.capabilities().close {
            return Err(Error::Unsupported("session close".into()));
        }
        let mut completion = {
            let mut c = self.0.control.lock().unwrap();
            if let Some(completion) = &c.closing {
                completion.clone()
            } else {
                if c.closed {
                    return Ok(());
                }
                if c.pending_controls > 0 {
                    return Err(Error::Busy);
                }
                abort_queue(self, &mut c, "session closed");
                let (tx, rx) = watch::channel(None);
                c.closing = Some(rx.clone());
                let session = self.clone();
                tokio::spawn(async move {
                    let result = async {
                        session.cancel().await?;
                        session.0.agent.0.connection.cancel_inputs(session.id());
                        let current = session.0.control.lock().unwrap().current.clone();
                        if let Some(state) = current {
                            let mut done = state.completion.subscribe();
                            while done.borrow().is_none() {
                                done.changed().await.map_err(|_| Error::Closed)?;
                            }
                        }
                        let _: Value = session
                            .0
                            .agent
                            .0
                            .connection
                            .request("session/close", json!({"sessionId":session.id()}))
                            .await?;
                        Ok::<_, Error>(())
                    }
                    .await;
                    let mut c = session.0.control.lock().unwrap();
                    c.closed = result.is_ok();
                    if c.closed && session.0.claimed.load(Ordering::Acquire) {
                        session.0.agent.notify(|| LifecycleEvent::SessionClosed {
                            session_id: session.id().clone(),
                        });
                    }
                    c.closing = None;
                    tx.send_replace(Some(result));
                });
                rx
            }
        };
        loop {
            if let Some(result) = completion.borrow().clone() {
                return result;
            }
            completion.changed().await.map_err(|_| Error::Closed)?;
        }
    }
    async fn configure(&self, method: &'static str, params: Value) -> Result<Value> {
        self.configure_confirmed(method, params, None).await
    }
    fn selection_matches(&self, expected: &(Option<String>, String)) -> bool {
        let (id, value) = expected;
        match id {
            Some(id)=>self.config().unwrap_or_default().iter().any(|o|o.id.0.as_ref()==id && matches!(&o.kind,SessionConfigKind::Select(s) if s.current_value.0.as_ref()==value)),
            None=>self.modes().is_some_and(|m|m.current_mode_id.0.as_ref()==value),
        }
    }
    // Some agents acknowledge a control request before publishing its effective selection.
    // Keep the session unavailable to new prompts until that notification is observed.
    async fn configure_confirmed(
        &self,
        method: &'static str,
        params: Value,
        expected: Option<(Option<String>, String)>,
    ) -> Result<Value> {
        // The result waiter can resume before the prompt task advances the queue.
        advance(self);
        {
            let mut c = self.0.control.lock().unwrap();
            if c.closed {
                return Err(Error::Closed);
            }
            if c.current.is_some() || c.pending_controls > 0 || c.closing.is_some() {
                return Err(Error::Busy);
            }
            c.pending_controls += 1;
        }
        let mut events = self.events();
        let revision = self.0.config_revision.load(Ordering::Acquire);
        let session = self.clone();
        tokio::spawn(async move {
            let mut response = session
                .0
                .agent
                .0
                .connection
                .request::<_, Value>(method, params)
                .await;
            // An async selection event can arrive before a stale RPC snapshot.
            let confirmed_event = session.0.config_revision.load(Ordering::Acquire) > revision
                && expected
                    .as_ref()
                    .is_some_and(|e| session.selection_matches(e));
            if !confirmed_event
                && let Ok(value) = &response
                && let Some(config) = value.get("configOptions")
            {
                *session.0.config.lock().unwrap() = serde_json::from_value(config.clone()).ok();
            }
            if !confirmed_event
                && let Ok(value) = &response
                && let Some(modes) = value.get("modes")
            {
                *session.0.modes.lock().unwrap() = serde_json::from_value(modes.clone()).ok();
            }
            if response.is_ok()
                && let Some((id, value)) = expected
            {
                let confirms = || session.selection_matches(&(id.clone(), value.clone()));
                if !confirms() {
                    let wait = async {
                        while !confirms() {
                            events.next().await?;
                        }
                        Ok::<_, Error>(())
                    };
                    match tokio::time::timeout(Duration::from_secs(5), wait).await {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => response = Err(error),
                        Err(_) => {
                            response = Err(Error::Unsupported(format!(
                                "agent did not confirm {}={value}",
                                id.as_deref().unwrap_or("mode")
                            )))
                        }
                    }
                }
                if let Ok(value) = &mut response
                    && id.is_some()
                {
                    value["configOptions"] = json!(session.config());
                }
            }
            session.0.control.lock().unwrap().pending_controls -= 1;
            response
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))?
    }
    pub async fn set_config(
        &self,
        id: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Value> {
        self.configure(
            "session/set_config_option",
            json!({"sessionId":self.id(),"configId":id.into(),"value":value.into()}),
        )
        .await
    }
    pub async fn set_mode(&self, id: impl Into<String>) -> Result<Value> {
        self.select_mode(id.into()).await
    }
    /// Run an Agent-advertised slash command. No synthetic prompt summary.
    pub async fn command(&self, name: &str, args: &str) -> Result<Turn> {
        let commands = self
            .commands()
            .ok_or_else(|| Error::Unsupported("agent has not advertised slash commands".into()))?;
        if !commands.iter().any(|c| c.name == name) {
            return Err(Error::Unsupported(format!("slash command {name}")));
        }
        self.begin_turn(
            vec![ContentBlock::Text(TextContent::new(format!(
                "/{name}{}{}",
                if args.is_empty() { "" } else { " " },
                args
            )))],
            false,
            name == "compact",
            false,
        )
        .await
    }
    pub async fn compact(&self) -> Result<Turn> {
        self.command("compact", "").await
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SessionStatus {
    Idle,
    Running {
        turn_id: u64,
    },
    Waiting {
        turn_id: Option<u64>,
        interactions: usize,
    },
    Compacting {
        turn_id: u64,
    },
    Cancelling {
        turn_id: u64,
    },
    Updating,
    Closing,
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TurnStatus {
    Queued,
    Submitted,
    Waiting { interactions: usize },
    Compacting,
    Cancelling,
    Disconnected,
    Finished,
}
/// A clone shares input controls and completion, and subscribes to future events.
/// It does not replay the original handle's unread events.
impl Clone for Turn {
    fn clone(&self) -> Self {
        Self {
            session: self.session.clone(),
            state: self.state.clone(),
            events: self.state.events.subscribe(),
            // finish() marks the turn before broadcasting Finished, then publishes
            // the result. A subscriber between those last two steps missed the event.
            finished_event: self.state.status.load(Ordering::Acquire) == TURN_FINISHED,
        }
    }
}
impl Turn {
    async fn consume(mut self, mut on_event: impl FnMut(Event)) -> Result<PromptResponse> {
        loop {
            match self.next_event().await {
                Ok(Some(event)) => on_event(event),
                Ok(None) => return self.result().await?.into_response(),
                Err(error) => {
                    let _ = self.cancel().await;
                    let _ = self.result().await;
                    return Err(error);
                }
            }
        }
    }

    /// Obtain controls without retaining any unread event payloads.
    pub fn control(&self) -> TurnControl {
        TurnControl {
            session: self.session.clone(),
            state: self.state.clone(),
        }
    }
    pub fn state(&self) -> TurnStatus {
        self.control().state()
    }
    pub fn id(&self) -> u64 {
        self.state.id
    }
    pub fn is_finished(&self) -> bool {
        self.state.completion.borrow().is_some()
    }
    pub async fn result(&self) -> Result<TurnOutcome> {
        self.control().result().await
    }
    pub async fn cancel(&self) -> Result<()> {
        self.control().cancel().await
    }
    pub async fn steer(&self, input: impl Into<String>) -> Result<Value> {
        self.control().steer(input).await
    }
}
impl TurnControl {
    /// Snapshot of tool observer issues. Await result() for final counts.
    pub fn hook_stats(&self) -> HookStats {
        self.state
            .tools
            .as_ref()
            .map(|t| t.stats())
            .unwrap_or_default()
    }
    pub fn tool_calls(&self) -> Vec<ToolRecord> {
        self.state
            .tools
            .as_ref()
            .map(|t| t.records())
            .unwrap_or_default()
    }
    pub fn state(&self) -> TurnStatus {
        if self.is_finished() {
            return TurnStatus::Finished;
        }
        if self.session.0.agent.is_closed() {
            return TurnStatus::Disconnected;
        }
        if self.state.status.load(Ordering::Acquire) == TURN_QUEUED {
            return TurnStatus::Queued;
        }
        if self.state.cancel_requested.load(Ordering::Acquire) {
            return TurnStatus::Cancelling;
        }
        let waiting = self
            .session
            .pending_interactions()
            .iter()
            .filter(|i| i.blocking && i.turn_id == Some(self.id()))
            .count();
        if waiting > 0 {
            return TurnStatus::Waiting {
                interactions: waiting,
            };
        }
        if self.state.is_compacting() {
            TurnStatus::Compacting
        } else {
            TurnStatus::Submitted
        }
    }
    pub fn id(&self) -> u64 {
        self.state.id
    }
    pub fn is_finished(&self) -> bool {
        self.state.completion.borrow().is_some()
    }
    pub async fn result(&self) -> Result<TurnOutcome> {
        let mut completion = self.state.completion.subscribe();
        loop {
            let result = completion.borrow().clone();
            if let Some(result) = result {
                if let Some(tools) = &self.state.tools {
                    tools.drain().await;
                }
                return result;
            }
            completion.changed().await.map_err(|_| Error::Closed)?;
        }
    }
}
impl Turn {
    pub async fn next_event(&mut self) -> Result<Option<Event>> {
        if self.finished_event {
            return Ok(None);
        }
        match self.events.recv().await {
            Ok(event) => {
                if matches!(event.kind, EventKind::Finished(_)) {
                    self.finished_event = true;
                }
                Ok(Some(event))
            }
            Err(broadcast::error::RecvError::Lagged(n)) => Err(Error::Lagged(n)),
            Err(_) => Err(Error::Closed),
        }
    }
    /// Read an already queued event without waiting. `None` means empty or ended;
    /// use `next_event` to wait for more. Overflow remains an explicit error.
    pub fn try_next_event(&mut self) -> Result<Option<Event>> {
        if self.finished_event {
            return Ok(None);
        }
        match self.events.try_recv() {
            Ok(event) => {
                if matches!(event.kind, EventKind::Finished(_)) {
                    self.finished_event = true;
                }
                Ok(Some(event))
            }
            Err(broadcast::error::TryRecvError::Empty) => Ok(None),
            Err(broadcast::error::TryRecvError::Lagged(n)) => Err(Error::Lagged(n)),
            Err(broadcast::error::TryRecvError::Closed) => Err(Error::Closed),
        }
    }
}
impl TurnControl {
    pub async fn cancel(&self) -> Result<()> {
        cancel_turn(&self.session, self.state.clone()).await
    }
    fn check_steer(&self, control: &Control) -> Result<()> {
        if control.pending_controls > 0 || control.closing.is_some() {
            return Err(Error::Busy);
        }
        if control.current.as_ref().map(|s| s.id) != Some(self.id()) || self.is_finished() {
            return Err(Error::NoActiveTurn);
        }
        Ok(())
    }
    pub async fn steer(&self, input: impl Into<String>) -> Result<Value> {
        if !self.session.0.agent.capabilities().steer {
            return Err(Error::Unsupported("steer".into()));
        }
        let state = self.state.clone();
        let session = self.session.clone();
        // Never hold a control slot while awaiting user code. Recheck the turn
        // under the lock afterwards, as the queue may have advanced meanwhile.
        if session.0.agent.0.prompt_handler.is_some() {
            self.check_steer(&session.0.control.lock().unwrap())?;
        }
        let input = session
            .0
            .agent
            .filter_prompt(vec![ContentBlock::Text(TextContent::new(input.into()))])
            .await?;
        {
            let mut c = session.0.control.lock().unwrap();
            self.check_steer(&c)?;
            c.pending_controls += 1;
        }
        // This owned operation survives a caller dropping its waiter, so the
        // queue cannot advance before an outstanding steering response settles.
        tokio::spawn(async move {
            if !await_submission(&state).await {
                session.0.control.lock().unwrap().pending_controls -= 1;
                advance(&session);
                return Err(Error::NoActiveTurn);
            }
            let response = session.0.agent.0.connection.request::<_, Value>(
                "_session/steering",
                json!({"sessionId":session.id(),"prompt":input,"_meta":{"steering":{"idleBehavior":"promptRequired"}}}),
            ).await;
            if let Ok(value) = &response
                && value.get("outcome").and_then(Value::as_str) == Some("injected")
            {
                session.0.emit(&state, EventKind::SteerAccepted(value.clone()));
            }
            {
                let mut c = session.0.control.lock().unwrap();
                c.pending_controls -= 1;
                if response.as_ref().ok().and_then(|v| v.get("outcome")).and_then(Value::as_str) == Some("startedNewTurn") {
                    c.closed = true;
                    abort_queue(&session, &mut c, "agent violated promptRequired steering contract");
                }
            }
            advance(&session);
            match response {
                Ok(v) if v.get("outcome").and_then(Value::as_str) == Some("injected") => Ok(v),
                Ok(v) if v.get("outcome").and_then(Value::as_str) == Some("promptRequired") => Err(Error::NoActiveTurn),
                Ok(v) => Err(Error::Rpc { code: -32000, message: format!("steer was not applied: {v}"), data: Some(v) }),
                Err(e) => Err(e),
            }
        }).await.map_err(|e| Error::Io(e.to_string()))?
    }
}
fn abort_queue(session: &Session, c: &mut Control, reason: &str) {
    for state in c.queue.drain(..) {
        finish(session, &state, Ok(TurnOutcome::NotStarted(reason.into())));
    }
}
impl TurnState {
    fn is_compacting(&self) -> bool {
        self.requested_compaction
            || self
                .compactions
                .lock()
                .unwrap()
                .values()
                .any(|s| *s == CompactionStatus::InProgress)
    }
}
fn finish(session: &Session, state: &TurnState, result: Result<TurnOutcome>) {
    if state.completion.borrow().is_some() {
        return;
    }
    let interactions = &session.0.agent.0.connection.interactions;
    if state.cancel_requested.load(Ordering::Acquire)
        || matches!(&result,Ok(TurnOutcome::Agent(r)) if r.stop_reason==StopReason::Cancelled)
    {
        interactions.cancel_session(session.id(), Some(state.id));
    } else {
        interactions.expire_turn(session.id(), state.id);
    }
    if let Some(tools) = &state.tools {
        tools.close();
    }
    state.status.store(TURN_FINISHED, Ordering::Release);
    session.0.agent.notify(|| {
        let session_id = session.id().clone();
        let turn_id = state.id.to_string();
        match &result {
            Ok(TurnOutcome::Agent(response)) => LifecycleEvent::TurnFinished {
                session_id,
                turn_id,
                stop_reason: response.stop_reason.clone(),
            },
            Ok(TurnOutcome::NotStarted(reason)) => LifecycleEvent::TurnSkipped {
                session_id,
                turn_id,
                reason: reason.clone(),
            },
            Err(error) => LifecycleEvent::TurnError {
                session_id,
                turn_id,
                error: error.clone(),
            },
        }
    });
    session.0.emit(state, EventKind::Finished(result.clone()));
    state.completion.send_replace(Some(result));
}
fn launch(session: Session, state: Arc<TurnState>) {
    state.status.store(TURN_SUBMITTED, Ordering::Release);
    session.0.agent.notify(|| LifecycleEvent::TurnStarted {
        session_id: session.id().clone(),
        turn_id: state.id.to_string(),
    });
    session.0.emit(&state, EventKind::Submitted);
    tokio::spawn(async move {
        let input = state.input.lock().unwrap().take().unwrap();
        let mut params = json!({"sessionId":session.id(),"prompt":input});
        if session.0.agent.0.tool_controls.enabled() {
            params["_meta"] = json!({"toolTurnId":state.id.to_string()});
        }
        let response = session
            .0
            .agent
            .0
            .connection
            .request_started::<_, PromptResponse>(
                "session/prompt",
                params,
                Some(state.submitted.clone()),
            )
            .await
            .map(TurnOutcome::Agent);
        finish(&session, &state, response);
        advance(&session);
    });
}
fn advance(session: &Session) {
    let mut c = session.0.control.lock().unwrap();
    if c.pending_controls > 0 {
        return;
    }
    let Some(current) = c.current.as_ref() else {
        return;
    };
    let completed_normally = {
        let completion = current.completion.borrow();
        let Some(result) = completion.as_ref() else {
            return;
        };
        matches!(result, Ok(TurnOutcome::Agent(response)) if response.stop_reason == StopReason::EndTurn)
            && !current.cancel_requested.load(Ordering::Acquire)
    };
    c.current = None;
    if c.closed || c.closing.is_some() || !completed_normally {
        abort_queue(session, &mut c, "preceding turn did not complete normally");
        return;
    }
    if let Some(next) = c.queue.pop_front() {
        c.current = Some(next.clone());
        drop(c);
        launch(session.clone(), next);
    }
}
async fn await_submission(state: &TurnState) -> bool {
    let mut sent = state.submitted.subscribe();
    let mut done = state.completion.subscribe();
    loop {
        if done.borrow().is_some() {
            return false;
        }
        if *sent.borrow() {
            return true;
        }
        tokio::select! {r=sent.changed()=>{if r.is_err(){return false;}},r=done.changed()=>{if r.is_err(){return false;}}}
    }
}
async fn cancel_turn(session: &Session, state: Arc<TurnState>) -> Result<()> {
    {
        let mut c = session.0.control.lock().unwrap();
        if let Some(position) = c.queue.iter().position(|t| t.id == state.id) {
            c.queue.remove(position);
            finish(
                session,
                &state,
                Ok(TurnOutcome::NotStarted(
                    "cancelled before submission".into(),
                )),
            );
            return Ok(());
        }
        if c.current.as_ref().map(|t| t.id) != Some(state.id) || state.completion.borrow().is_some()
        {
            return Ok(());
        }
        state.cancel_requested.store(true, Ordering::Release);
        c.pending_controls += 1;
    }
    let session = session.clone();
    tokio::spawn(async move {
        if !await_submission(&state).await {
            session.0.control.lock().unwrap().pending_controls -= 1;
            advance(&session);
            return Ok(());
        }
        let result = session
            .0
            .agent
            .0
            .connection
            .notify("session/cancel", json!({"sessionId":session.id()}))
            .await;
        session.0.agent.0.connection.cancel_inputs(session.id());
        {
            let mut c = session.0.control.lock().unwrap();
            c.pending_controls -= 1;
        }
        advance(&session);
        result
    })
    .await
    .map_err(|e| Error::Io(e.to_string()))?
}
/// Native session notifications for callers that want the standard ACP types.
pub struct Events {
    receiver: broadcast::Receiver<Arc<SessionNotification>>,
    connection: Arc<Connection>,
}
impl Events {
    pub async fn next(&mut self) -> Result<SessionNotification> {
        let mut closed = self.connection.closed.subscribe();
        if *closed.borrow() {
            return Err(Error::Closed);
        }
        tokio::select! {
            biased;
            result = self.receiver.recv() => match result {
                Ok(notification) => Ok(Arc::unwrap_or_clone(notification)),
                Err(broadcast::error::RecvError::Lagged(count)) => Err(Error::Lagged(count)),
                Err(broadcast::error::RecvError::Closed) => Err(Error::Closed),
            },
            _ = closed.changed() => Err(Error::Closed),
        }
    }
}

#[cfg(test)]
mod turn_control_tests {
    use super::*;

    fn fixture() -> AgentBuilder {
        Agent::command("python3").arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/agent.py"
        ))
    }

    #[tokio::test]
    async fn configuration_advances_a_completed_turn() -> Result<()> {
        let agent = fixture().env("ACP_TEST_SETTINGS", "1").spawn().await?;
        let session = agent.session(".").await?;
        let turn = session.start("hello").await?;
        turn.result().await?;
        // Reproduce the state just after completion publication, before advance().
        session.0.control.lock().unwrap().current = Some(turn.state.clone());
        session.set_config("different-model-id", "two").await?;
        assert!(matches!(session.state(), SessionStatus::Idle));
        agent.shutdown().await
    }

    #[tokio::test]
    async fn response_only_prompt_releases_its_event_receiver() -> Result<()> {
        let agent = fixture().spawn().await?;
        let session = agent.session(".").await?;
        let mut events = session.events();
        let prompt = session.prompt_blocks(vec![ContentBlock::Text(TextContent::new("wait"))]);
        tokio::pin!(prompt);
        tokio::select! {
            result = &mut prompt => panic!("prompt finished before cancellation: {result:?}"),
            update = events.next() => { update?; }
        }
        let state = session.0.control.lock().unwrap().current.clone().unwrap();
        assert_eq!(state.events.receiver_count(), 0);
        session.cancel().await?;
        assert_eq!(prompt.await?.stop_reason, StopReason::Cancelled);
        agent.shutdown().await
    }

    #[tokio::test]
    async fn late_clone_does_not_wait_for_an_already_sent_finish() -> Result<()> {
        let agent = fixture().spawn().await?;
        let session = agent.session(".").await?;
        let turn = session.start("burst").await?;
        turn.result().await?;
        let mut late = {
            // Recreate the interval after Finished was sent but before result publication.
            let _control = session.0.control.lock().unwrap();
            let result = turn.state.completion.send_replace(None);
            let late = turn.clone();
            turn.state.completion.send_replace(result);
            late
        };
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), late.next_event())
            .await
            .expect("late subscriber waited for a second Finished event")?;
        assert!(event.is_none());
        late.result().await?;
        agent.shutdown().await
    }

    #[tokio::test]
    async fn controls_do_not_retain_consumed_output() -> Result<()> {
        let agent = fixture().spawn().await?;
        let session = agent.session(".").await?;
        let mut turn = session.start("burst").await?;
        let control = turn.control();
        let other = control.clone();
        assert_eq!(turn.state.events.receiver_count(), 1);
        control.result().await?;
        while turn.next_event().await?.is_some() {}
        assert_eq!(turn.state.events.len(), 0);
        drop(turn);
        assert_eq!(other.state.events.receiver_count(), 0);
        assert!(other.is_finished());
        agent.shutdown().await
    }
}
