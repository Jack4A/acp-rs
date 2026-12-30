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
mod connect;
mod cursor;
mod desktop;
mod workbuddy;
pub use connect::{ConnectOptions, ConnectionRoute, Transport};
pub use workbuddy::WorkBuddyCommand;
mod discovery;
pub use discovery::{
    DesktopService, Discovery, DiscoveryIssue, Preference, Runtime, Search, Source,
};
mod native;
mod presets;
mod probe;
pub use probe::{ProbeLevel, ProbeOptions, ProbeReport};
mod setup;
pub use setup::{AgentKind, Installation};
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
        Arc, Mutex,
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
    route: Option<ConnectionRoute>,
    desktop_launch: Option<Arc<Command>>,
    command: Command,
    permission: Permission,
    elicitation: Option<Elicitation>,
    interaction: Option<interaction::InteractionHandler>,
    url_elicitation: bool,
    runtime: Option<Arc<Runtime>>,
    package: Option<&'static str>,
    offline: bool,
    models: models::Settings,
    defaults: settings::Defaults,
}
impl AgentBuilder {
    fn new(command: Command) -> Self {
        Self {
            route: None,
            desktop_launch: None,
            command,
            elicitation: None,
            interaction: None,
            url_elicitation: false,
            package: None,
            runtime: None,
            offline: false,
            models: models::Settings::default(),
            defaults: settings::Defaults::default(),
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
        let mut configured = self;
        configured.prepare_models()?;
        let prepared = configured.prepare().await?;
        // Do not allow a discovered local service credential to be redirected
        // to another process, preload script or HTTP destination.
        if let Some(expected) = &prepared.desktop_launch
            && (prepared.command.executable != expected.executable
                || prepared.command.args != expected.args
                || prepared.command.env != expected.env)
        {
            return Err(Error::InvalidConfig(
                "automatic desktop launch cannot be overridden".into(),
            ));
        }
        // Only our own adapters can attest native login. Never trust this
        // extension when it comes from an arbitrary stdio agent.
        let native_status = if prepared.command.backend == native::Backend::Codex {
            Some(("nativeAuth", "codex-account"))
        } else if prepared.desktop_launch.is_some() {
            match prepared.route.as_ref().map(|route| route.protocol.as_str()) {
                Some("wbipc") => Some(("desktop", "workbuddy-desktop")),
                Some("doubao-desktop") => Some(("desktop", "doubao-desktop")),
                _ => None,
            }
        } else {
            None
        };
        let mut agent = Agent::spawn_inner(
            desktop::launch(prepared.command)?,
            prepared.permission,
            prepared.elicitation,
            prepared.interaction,
            prepared.url_elicitation,
            prepared.models,
            prepared.defaults,
        )
        .await?;
        if let Some((key, method)) = native_status
            && agent
                .info()
                .meta
                .as_ref()
                .and_then(|m| m.get(key))
                .is_some_and(|value| value["signedIn"] == true)
        {
            agent.0.connection.authentication.send_if_modified(|state| {
                if !matches!(state, AuthenticationStatus::Unverified) {
                    return false;
                }
                *state = AuthenticationStatus::Authenticated {
                    method_id: method.into(),
                };
                true
            });
        }
        if native_status == Some(("desktop", "doubao-desktop"))
            && agent
                .info()
                .meta
                .as_ref()
                .and_then(|m| m.get("desktop"))
                .is_some_and(|v| v["signedIn"] == false)
        {
            agent
                .0
                .connection
                .authentication
                .send_replace(AuthenticationStatus::Required);
        }
        agent.1 = prepared.route.map(Arc::new);
        Ok(agent)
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
    connection: Arc<Connection>,
    info: InitializeResponse,
    models: models::Settings,
    defaults: settings::Defaults,
}
impl Drop for AgentInner {
    fn drop(&mut self) {
        self.connection.stop();
    }
}
#[derive(Clone)]
pub struct Agent(Arc<AgentInner>, Option<Arc<ConnectionRoute>>);
#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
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
        Self::spawn_inner(
            command,
            Arc::new(move |r| Box::pin(handler(r))),
            None,
            None,
            false,
            models::Settings::default(),
            settings::Defaults::default(),
        )
        .await
    }
    async fn spawn_inner(
        command: Command,
        permission: Permission,
        elicitation: Option<Elicitation>,
        interaction: Option<interaction::InteractionHandler>,
        url_elicitation: bool,
        models: models::Settings,
        defaults: settings::Defaults,
    ) -> Result<Self> {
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
        let params = json!({
            "protocolVersion":1,
            "clientInfo":{"name":"agent-acp","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities":capabilities,
        });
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
        Ok(Self(
            Arc::new(AgentInner {
                connection,
                info,
                models,
                defaults,
            }),
            None,
        ))
    }
    pub fn info(&self) -> &InitializeResponse {
        &self.0.info
    }
    pub fn capabilities(&self) -> Capabilities {
        let c = &self.info().agent_capabilities;
        Capabilities {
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
        Ok(pending.0.take().unwrap())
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
                session.initial_model(model).await?;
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
            agent: self.clone(),
            id: id.clone(),
            cwd,
            events: broadcast::channel(256).0,
            history: std::sync::OnceLock::new(),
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
        Ok(pending.0.take().unwrap())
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
    /// Load an ACP session and retain its initial replay in `Session::history`.
    /// For larger histories use `resume_with` to consume events sequentially.
    pub async fn load_session(
        &self,
        id: impl Into<SessionId>,
        cwd: impl Into<PathBuf>,
    ) -> Result<Session> {
        let mut history = Vec::new();
        let mut remaining = Some(16 * 1024 * 1024usize);
        let session = self
            .resume_with(id, cwd, |event| {
                remaining = remaining.and_then(|limit| {
                    if history.len() >= 16384 {
                        return None;
                    }
                    limit.checked_sub(serde_json::to_vec(&event).ok()?.len())
                });
                if remaining.is_some() {
                    history.push(event);
                }
            })
            .await?;
        if remaining.is_none() {
            let _ = session.close().await;
            return Err(Error::Unsupported(
                "session history exceeds snapshot limit".into(),
            ));
        }
        let _ = session.0.history.set(history);
        Ok(session)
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
        let session = self.attach(id.into(), absolute(cwd.into())?, 32)?;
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
        Ok(pending.0.take().unwrap())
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
pub(crate) struct SessionState {
    agent: Agent,
    id: SessionId,
    cwd: PathBuf,
    events: broadcast::Sender<Arc<SessionNotification>>,
    history: std::sync::OnceLock<Vec<SessionNotification>>,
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
            *self.usage.lock().unwrap() = Some(update.clone());
        }
        if let SessionUpdate::Plan(update) = &notification.update {
            *self.plan.lock().unwrap() = Some(update.clone());
        }
        let _ = self.events.send(notification.clone());
        let turn = self.control.lock().unwrap().current.clone();
        if let Some(turn) = turn {
            match &notification.update {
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
struct TurnState {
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
    /// Ordered ACP notifications received by `Agent::load_session`. Subsequent
    /// prompts do not mutate this snapshot. Other constructors leave it empty.
    pub fn history(&self) -> &[SessionNotification] {
        self.0.history.get().map_or(&[], Vec::as_slice)
    }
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
        self.begin(input, false, false)
    }
    pub async fn enqueue_blocks(&self, input: Vec<ContentBlock>) -> Result<Turn> {
        self.begin(input, true, false)
    }
    pub async fn start(&self, input: impl Into<String>) -> Result<Turn> {
        self.begin(
            vec![ContentBlock::Text(TextContent::new(input.into()))],
            false,
            false,
        )
    }
    pub async fn enqueue(&self, input: impl Into<String>) -> Result<Turn> {
        self.begin(
            vec![ContentBlock::Text(TextContent::new(input.into()))],
            true,
            false,
        )
    }
    fn begin(&self, input: Vec<ContentBlock>, queue: bool, compacting: bool) -> Result<Turn> {
        if *self.0.agent.0.connection.closed.borrow() {
            return Err(Error::Closed);
        }
        advance(self);
        let state = Arc::new(TurnState {
            id: self.0.next.fetch_add(1, Ordering::Relaxed),
            input: Mutex::new(Some(input)),
            events: broadcast::channel(256).0,
            completion: watch::channel(None).0,
            submitted: watch::channel(false).0,
            cancel_requested: AtomicBool::new(false),
            requested_compaction: compacting,
            compactions: Default::default(),
            status: AtomicU8::new(0),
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
        let mut turn = self.start(input).await?;
        let mut text = String::new();
        loop {
            match turn.next_event().await {
                Ok(Some(event)) => {
                    if let Some(chunk) = event.text() {
                        text.push_str(chunk);
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = turn.cancel().await;
                    let _ = turn.result().await;
                    return Err(error);
                }
            }
        }
        let outcome = turn.result().await?;
        match outcome {
            TurnOutcome::Agent(response) => Ok(Reply { text, response }),
            TurnOutcome::NotStarted(reason) => Err(Error::NotStarted(reason)),
        }
    }
    pub async fn prompt_blocks(&self, input: Vec<ContentBlock>) -> Result<PromptResponse> {
        let turn = self.begin(input, false, false)?;
        match turn.result().await? {
            TurnOutcome::Agent(r) => Ok(r),
            TurnOutcome::NotStarted(r) => Err(Error::NotStarted(r)),
        }
    }
    pub async fn prompt_with<F>(
        &self,
        input: impl Into<String>,
        mut callback: F,
    ) -> Result<PromptResponse>
    where
        F: FnMut(SessionNotification),
    {
        let mut turn = self.start(input).await?;
        loop {
            match turn.next_event().await {
                Ok(Some(event)) => {
                    if let EventKind::Acp(n) = event.kind {
                        callback((*n).clone());
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = turn.cancel().await;
                    let _ = turn.result().await;
                    return Err(error);
                }
            }
        }
        match turn.result().await? {
            TurnOutcome::Agent(r) => Ok(r),
            TurnOutcome::NotStarted(r) => Err(Error::NotStarted(r)),
        }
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
                        // A foreign-language handle may stay alive long after close.
                        // Release its route only after the peer acknowledged the close.
                        session.0.agent.0.connection.unregister(&session.0);
                        Ok::<_, Error>(())
                    }
                    .await;
                    let mut c = session.0.control.lock().unwrap();
                    c.closed = result.is_ok();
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
        self.begin(
            vec![ContentBlock::Text(TextContent::new(format!(
                "/{name}{}{}",
                if args.is_empty() { "" } else { " " },
                args
            )))],
            false,
            name == "compact",
        )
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
            finished_event: self.is_finished(),
        }
    }
}
impl Turn {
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
    pub fn state(&self) -> TurnStatus {
        if self.is_finished() {
            return TurnStatus::Finished;
        }
        if self.session.0.agent.is_closed() {
            return TurnStatus::Disconnected;
        }
        if self.state.status.load(Ordering::Acquire) == 0 {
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
            if let Some(r) = completion.borrow().clone() {
                return r;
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
    pub async fn steer(&self, input: impl Into<String>) -> Result<Value> {
        if !self.session.0.agent.capabilities().steer {
            return Err(Error::Unsupported("steer".into()));
        }
        let state = self.state.clone();
        let session = self.session.clone();
        let input = input.into();
        {
            let mut c = session.0.control.lock().unwrap();
            if c.pending_controls > 0 || c.closing.is_some() {
                return Err(Error::Busy);
            }
            if c.current.as_ref().map(|s| s.id) != Some(state.id)
                || state.completion.borrow().is_some()
            {
                return Err(Error::NoActiveTurn);
            }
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
                json!({"sessionId":session.id(),"prompt":[{"type":"text","text":input}],"_meta":{"steering":{"idleBehavior":"promptRequired"}}}),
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
    state.status.store(2, Ordering::Release);
    session.0.emit(state, EventKind::Finished(result.clone()));
    state.completion.send_replace(Some(result));
}
fn launch(session: Session, state: Arc<TurnState>) {
    state.status.store(1, Ordering::Release);
    session.0.emit(&state, EventKind::Submitted);
    tokio::spawn(async move {
        let input = state.input.lock().unwrap().take().unwrap();
        let response = session
            .0
            .agent
            .0
            .connection
            .request_started::<_, PromptResponse>(
                "session/prompt",
                json!({"sessionId":session.id(),"prompt":input}),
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
    let Some(current) = c.current.clone() else {
        return;
    };
    let Some(result) = current.completion.borrow().clone() else {
        return;
    };
    c.current = None;
    if c.closed
        || c.closing.is_some()
        || current.cancel_requested.load(Ordering::Acquire)
        || !matches!(result,Ok(TurnOutcome::Agent(r)) if r.stop_reason==StopReason::EndTurn)
    {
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
        tokio::select! {biased;
            r=self.receiver.recv()=>match r{Ok(n)=>Ok((*n).clone()),Err(broadcast::error::RecvError::Lagged(n))=>Err(Error::Lagged(n)),Err(_)=>Err(Error::Closed)},
            _=closed.changed()=>Err(Error::Closed),
        }
    }
}

#[cfg(test)]
mod turn_control_tests {
    use super::*;
    #[tokio::test]
    async fn controls_do_not_retain_consumed_output() -> Result<()> {
        let agent = Agent::command("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/support/agent.py"
            ))
            .spawn()
            .await?;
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
