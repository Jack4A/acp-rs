//! Minimal stdio ACP connection: one reader, one writer, direct ID/session routing.
use crate::{
    Command, Error, Interaction, InteractionKind, InteractionResolution, InteractionResponse,
    Result, SessionState,
    interaction::{InteractionHandler, Interactions},
    schema::*,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot, watch},
};

pub(crate) type Permission = Arc<
    dyn Fn(
            RequestPermissionRequest,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = RequestPermissionResponse> + Send>>
        + Send
        + Sync,
>;
pub(crate) type Elicitation = Arc<
    dyn Fn(
            CreateElicitationRequest,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = CreateElicitationResponse> + Send>>
        + Send
        + Sync,
>;
#[derive(Clone)]
pub(crate) struct Handlers {
    pub permission: Permission,
    pub elicitation: Option<Elicitation>,
    pub interaction: Option<InteractionHandler>,
    pub url_elicitation: bool,
}
type Response = Result<Box<RawValue>>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Response>>>>;
struct Write {
    bytes: Vec<u8>,
    sent: oneshot::Sender<Result<()>>,
}
pub(crate) struct Connection {
    native_cleanup: bool,
    single_session: Option<AtomicBool>,
    writer: mpsc::Sender<Write>,
    pending: Pending,
    routes: Mutex<HashMap<SessionId, Weak<SessionState>>>,
    pub interactions: Interactions,
    pub authentication: watch::Sender<crate::AuthenticationStatus>,
    early: Mutex<VecDeque<Arc<SessionNotification>>>,
    pub closed: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<()>>>>,
    next: AtomicU64,
    accepting: AtomicBool,
    pub stderr: Arc<Mutex<Vec<u8>>>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

#[derive(Deserialize)]
struct Frame<'a> {
    #[serde(borrow)]
    jsonrpc: &'a str,
    id: Option<Value>,
    #[serde(borrow)]
    method: Option<&'a str>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error: Option<RpcError>,
}
#[derive(Deserialize)]
struct RpcError {
    code: i64,
    message: String,
    data: Option<Value>,
}

impl Connection {
    pub fn spawn(command: Command, handlers: Handlers) -> Result<Arc<Self>> {
        let mut cmd = tokio::process::Command::new(&command.executable);
        cmd.args(&command.args)
            .envs(&command.env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.as_std_mut().process_group(0);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::Io(format!("{}: {e}", command.executable.display())))?;
        let pid = child.id().expect("newly spawned process has a PID");
        let child_input = child.stdin.take().unwrap();
        let child_output = child.stdout.take().unwrap();
        let (mut input, output): (
            Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
            Box<dyn tokio::io::AsyncRead + Unpin + Send>,
        ) = if command.backend == crate::native::Backend::Codex {
            let (client, server) = tokio::io::duplex(65536);
            let (r, w) = tokio::io::split(server);
            tokio::spawn(crate::native::codex::run(r, w, child_input, child_output));
            let (r, w) = tokio::io::split(client);
            (Box::new(w), Box::new(r))
        } else {
            (Box::new(child_input), Box::new(child_output))
        };
        let mut errors = child.stderr.take().unwrap();
        let (writer, mut outgoing) = mpsc::channel::<Write>(64);
        let (stop, mut stopping) = watch::channel(false);
        let (closed, _) = watch::channel(false);
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let connection = Arc::new(Self {
            single_session: (command.backend == crate::native::Backend::SingleAcp)
                .then(|| AtomicBool::new(false)),
            native_cleanup: command.backend == crate::native::Backend::ClaudeSdk,
            writer,
            pending: Default::default(),
            routes: Default::default(),
            interactions: Default::default(),
            authentication: watch::channel(crate::AuthenticationStatus::Unverified).0,
            early: Default::default(),
            closed,
            stop,
            task: Default::default(),
            next: AtomicU64::new(1),
            accepting: AtomicBool::new(true),
            stderr: stderr.clone(),
        });
        let weak = Arc::downgrade(&connection);
        let workbuddy = command.backend == crate::native::Backend::WorkBuddy;
        let mut reader =
            tokio::spawn(async move { read_loop(output, weak, handlers, workbuddy).await });
        let writer = tokio::spawn(async move {
            while let Some(write) = outgoing.recv().await {
                let result = async {
                    input.write_all(&write.bytes).await?;
                    input.flush().await
                }
                .await;
                let failed = result.is_err();
                let _ = write
                    .sent
                    .send(result.map_err(|e| Error::Io(e.to_string())));
                if failed {
                    break;
                }
            }
        });
        let logs = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut bytes = [0u8; 8192];
            while let Ok(n) = errors.read(&mut bytes).await {
                if n == 0 {
                    break;
                }
                let mut log = stderr.lock().unwrap();
                if log.len() + n > 65536 {
                    let drain = (log.len() + n - 65536).min(log.len());
                    log.drain(..drain);
                }
                log.extend_from_slice(&bytes[..n]);
            }
        });
        let weak = Arc::downgrade(&connection);
        let task = tokio::spawn(async move {
            let _group = ProcessGroup(pid);
            let mut requested = false;
            let mut reader_done = false;
            let mut status = None;
            let reader_result = tokio::select! {
                r=&mut reader => {reader_done=true;match r { Ok(r)=>r, Err(e)=>Err(Error::Io(e.to_string())) }},
                _=stopping.changed()=>{requested=true;Ok(())},
                s=child.wait()=>{status=Some(s);Ok(())},
            };
            if let Some(conn) = weak.upgrade() {
                conn.fail_all(
                    reader_result
                        .as_ref()
                        .err()
                        .cloned()
                        .unwrap_or(Error::Closed),
                );
            }
            writer.abort();
            reader.abort();
            let _ = writer.await;
            if !reader_done {
                let _ = reader.await;
            }
            if status.is_none() {
                match tokio::time::timeout(Duration::from_secs(1), child.wait()).await {
                    Ok(s) => status = Some(s),
                    Err(_) => {
                        kill_group(pid, 15);
                        match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
                            Ok(s) => status = Some(s),
                            Err(_) => {
                                kill_group(pid, 9);
                                let _ = child.start_kill();
                                status = Some(child.wait().await);
                            }
                        }
                    }
                }
            }
            // A launcher can exit before its service child; terminate the whole group too.
            kill_group(pid, 15);
            logs.abort();
            let _ = logs.await;
            if !requested
                && let Some(Ok(s)) = status
                && !s.success()
            {
                return Err(Error::AgentExited(s.to_string()));
            }
            reader_result
        });
        *connection.task.try_lock().unwrap() = Some(task);
        Ok(connection)
    }
    pub fn cancel_inputs(&self, id: &SessionId) {
        self.interactions.cancel_session(id, None);
    }
    pub fn stop(&self) {
        self.stop.send_replace(true);
    }
    pub fn register(&self, state: &Arc<SessionState>) -> Result<()> {
        let mut routes = self.routes.lock().unwrap();
        routes.retain(|_, weak| weak.strong_count() > 0);
        if routes.get(&state.id).and_then(Weak::upgrade).is_some() {
            return Err(Error::Busy);
        }
        routes.insert(state.id.clone(), Arc::downgrade(state));
        self.early.lock().unwrap().retain(|event| {
            if event.session_id == state.id {
                state.publish(event.clone());
                false
            } else {
                true
            }
        });
        Ok(())
    }
    pub fn unregister(&self, state: &Arc<SessionState>) {
        let mut routes = self.routes.lock().unwrap();
        if routes
            .get(&state.id)
            .is_some_and(|route| std::ptr::eq(route.as_ptr(), Arc::as_ptr(state)))
        {
            routes.remove(&state.id);
        }
    }
    pub fn fail_all(&self, error: Error) {
        self.accepting.store(false, Ordering::Release);
        self.authentication
            .send_replace(crate::AuthenticationStatus::Closed);
        self.interactions.close();
        self.closed.send_replace(true);
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(error.clone()));
        }
    }
    pub async fn send(&self, value: impl Serialize) -> Result<()> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(Error::Closed);
        }
        let mut bytes = serde_json::to_vec(&value).map_err(|e| Error::Json(e.to_string()))?;
        bytes.push(b'\n');
        let (sent, rx) = oneshot::channel();
        self.writer
            .send(Write { bytes, sent })
            .await
            .map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }
    pub async fn request<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: P,
    ) -> Result<R> {
        self.request_started(method, params, None).await
    }
    pub async fn request_started<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: P,
        submitted: Option<watch::Sender<bool>>,
    ) -> Result<R> {
        // Doubao binds the subprocess to exactly one native session. Never
        // reuse it after cancellation or an ambiguous response.
        let reservation = self
            .single_session
            .as_ref()
            .filter(|_| matches!(method, "session/new" | "session/resume" | "session/load"));
        if reservation.is_some_and(|used| used.swap(true, Ordering::AcqRel)) {
            return Err(Error::Busy);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            if !self.accepting.load(Ordering::Acquire) {
                return Err(Error::Closed);
            }
            pending.insert(id, tx);
        }
        struct Remove(Pending, u64);
        impl Drop for Remove {
            fn drop(&mut self) {
                self.0.lock().unwrap().remove(&self.1);
            }
        }
        let _remove = Remove(self.pending.clone(), id);
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        if let Some(sent) = submitted {
            sent.send_replace(true);
        }
        let response = rx.await.map_err(|_| Error::Closed)?;
        if matches!(&response, Err(Error::Rpc { code: -32000, .. })) {
            if let Some(used) = reservation {
                used.store(false, Ordering::Release);
            }
            self.authentication.send_if_modified(|state| {
                if matches!(
                    state,
                    crate::AuthenticationStatus::Closed
                        | crate::AuthenticationStatus::Authenticating { .. }
                ) {
                    return false;
                }
                *state = crate::AuthenticationStatus::Required;
                true
            });
        }
        let raw = response?;
        serde_json::from_str(raw.get()).map_err(|e| Error::Json(e.to_string()))
    }
    pub async fn notify<P: Serialize>(&self, method: &str, params: P) -> Result<()> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }
    pub async fn shutdown(&self) -> Result<()> {
        let cleanup = if self.native_cleanup && !*self.closed.borrow() {
            tokio::time::timeout(
                Duration::from_secs(5),
                self.request::<_, Value>("_agent/close", serde_json::json!({})),
            )
            .await
            .map_err(|_| Error::ShutdownTimeout)
            .and_then(|r| r)
            .map(|_| ())
        } else {
            Ok(())
        };
        let _ = self.stop.send(true);
        let mut task = self.task.lock().await;
        if let Some(mut task) = task.take() {
            match tokio::time::timeout(Duration::from_secs(10), &mut task).await {
                Ok(r) => {
                    r.map_err(|e| Error::Io(e.to_string()))??;
                    cleanup
                }
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                    Err(Error::ShutdownTimeout)
                }
            }
        } else {
            Ok(())
        }
    }
}
pub(crate) struct ProcessGroup(pub(crate) u32);
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        kill_group(self.0, 9);
    }
}
fn kill_group(pid: u32, signal: i32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, signal);
    }
}
async fn read_loop<R: tokio::io::AsyncRead + Unpin>(
    output: R,
    connection: Weak<Connection>,
    handlers: Handlers,
    mut workbuddy_banner: bool,
) -> Result<()> {
    let mut banner_bytes = 0;
    let mut reader = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        line.clear();
        loop {
            let part = reader
                .fill_buf()
                .await
                .map_err(|e| Error::Io(e.to_string()))?;
            if part.is_empty() {
                if line.is_empty() {
                    return Ok(());
                } else {
                    break;
                }
            }
            let n = part
                .iter()
                .position(|&x| x == b'\n')
                .map(|n| n + 1)
                .unwrap_or(part.len());
            if line.len() + n > 16 * 1024 * 1024 {
                return Err(Error::FrameTooLarge);
            }
            let done = part[n - 1] == b'\n';
            line.extend_from_slice(&part[..n]);
            reader.consume(n);
            if done {
                break;
            }
        }
        // WorkBuddy Lite 2.185 prints its startup banner on stdout. Accept
        // only a bounded prefix of non-JSON lines, never a malformed RPC frame.
        if workbuddy_banner {
            if line.trim_ascii_start().first() != Some(&b'{') {
                banner_bytes += line.len();
                if banner_bytes > 65536 {
                    return Err(Error::Json("WorkBuddy startup banner too long".into()));
                }
                continue;
            }
            workbuddy_banner = false;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let frame: Frame = serde_json::from_slice(&line).map_err(|e| Error::Json(e.to_string()))?;
        if frame.jsonrpc != "2.0" {
            return Err(Error::Json("expected JSON-RPC 2.0".into()));
        }
        let Some(conn) = connection.upgrade() else {
            return Ok(());
        };
        if let Some(method) = frame.method {
            if let Some(id) = frame.id {
                let params = frame.params.map(|p| p.get()).unwrap_or("{}");
                let kind: Result<InteractionKind> = match method {
                    "session/request_permission" => serde_json::from_str(params)
                        .map(|r| InteractionKind::Permission(Arc::new(r)))
                        .map_err(|e| Error::Json(e.to_string())),
                    "elicitation/create" => serde_json::from_str(params)
                        .map(|r| InteractionKind::Elicitation(Arc::new(r)))
                        .map_err(|e| Error::Json(e.to_string())),
                    _ => Err(Error::Unsupported(method.into())),
                };
                match kind {
                    Ok(kind) => {
                        let session = kind.session_id().and_then(|id| {
                            conn.routes.lock().unwrap().get(id).and_then(Weak::upgrade)
                        });
                        let key = id.to_string();
                        let (request, cancelled) =
                            conn.interactions.begin(key, kind, session.as_ref())?;
                        tokio::spawn(handle_interaction(
                            conn.clone(),
                            id,
                            request,
                            cancelled,
                            handlers.clone(),
                        ));
                    }
                    Err(error) => {
                        tokio::spawn(async move {
                            let _ = conn.send(error_reply(id, error)).await;
                        });
                    }
                }
            } else if method == "$/cancel_request" {
                let params: Value =
                    serde_json::from_str(frame.params.map(|p| p.get()).unwrap_or("{}"))
                        .map_err(|e| Error::Json(e.to_string()))?;
                if let Some(id) = params.get("requestId") {
                    conn.interactions.cancel_request(&id.to_string());
                }
            } else if method == "elicitation/complete" {
                let complete = serde_json::from_str(frame.params.map(|p| p.get()).unwrap_or("{}"))
                    .map_err(|e| Error::Json(e.to_string()))?;
                conn.interactions.completed(complete);
            } else if method == "session/update" {
                let event: SessionNotification =
                    serde_json::from_str(frame.params.map(|p| p.get()).unwrap_or("{}"))
                        .map_err(|e| Error::Json(e.to_string()))?;
                let routes = conn.routes.lock().unwrap();
                let event = Arc::new(event);
                if let Some(state) = routes.get(&event.session_id).and_then(Weak::upgrade) {
                    state.publish(event);
                } else {
                    let mut early = conn.early.lock().unwrap();
                    if early.len() == 256 {
                        early.pop_front();
                    }
                    early.push_back(event);
                }
            }
        } else if let Some(id) = frame.id.and_then(|id| id.as_u64()) {
            let response = if let Some(e) = frame.error {
                Err(if e.code == -32601 {
                    Error::Unsupported(e.message)
                } else {
                    Error::Rpc {
                        code: e.code,
                        message: e.message,
                        data: e.data,
                    }
                })
            } else if let Some(result) = frame.result {
                Ok(result.to_owned())
            } else {
                Err(Error::Json("response has neither result nor error".into()))
            };
            if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(response);
            }
        }
    }
}

fn error_reply(id: Value, error: Error) -> Value {
    let (code, message, data) = match error {
        Error::Rpc {
            code,
            message,
            data,
        } => (code, message, data),
        Error::Unsupported(reason) => (-32601, reason, None),
        Error::Json(reason) => (-32602, reason, None),
        error => (-32603, error.to_string(), None),
    };
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":data}})
}
struct AbortHandler<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for AbortHandler<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}
async fn handle_interaction(
    conn: Arc<Connection>,
    id: Value,
    request: Arc<Interaction>,
    mut cancelled: watch::Receiver<bool>,
    handlers: Handlers,
) {
    let Handlers {
        permission,
        elicitation,
        interaction: handler,
        url_elicitation,
    } = handlers;
    let key = id.to_string();
    struct Guard {
        connection: Weak<Connection>,
        key: String,
        id: crate::InteractionId,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(c) = self.connection.upgrade() {
                c.interactions.resolve(
                    &self.key,
                    self.id,
                    InteractionResolution::Failed(Error::Io(
                        "interaction handler terminated".into(),
                    )),
                );
            }
        }
    }
    let _guard = Guard {
        connection: Arc::downgrade(&conn),
        key: key.clone(),
        id: request.id,
    };
    let input = request.clone();
    let operation = async move {
        if let InteractionKind::Elicitation(r) = &input.kind {
            match &r.mode {
                ElicitationMode::Form(_) => {}
                ElicitationMode::Url(_) if url_elicitation => {}
                _ => {
                    return Err(Error::Unsupported(
                        "elicitation mode was not advertised".into(),
                    ));
                }
            }
        }
        if let Some(handler) = handler {
            return match (handler(input.clone()).await, &input.kind) {
                (InteractionResponse::Error(error), _) => Err(error),
                (InteractionResponse::Permission(decision), InteractionKind::Permission(r)) => {
                    Ok(json!(decision.response(r)))
                }
                (InteractionResponse::Elicitation(response), InteractionKind::Elicitation(_)) => {
                    Ok(json!(response))
                }
                _ => Err(Error::Json(
                    "interaction response does not match request kind".into(),
                )),
            };
        }
        match &input.kind {
            InteractionKind::Permission(r) => Ok(json!(permission((**r).clone()).await)),
            InteractionKind::Elicitation(r) => {
                let handler =
                    elicitation.ok_or_else(|| Error::Unsupported("elicitation handler".into()))?;
                Ok(json!(handler((**r).clone()).await))
            }
        }
    };
    let mut handler = AbortHandler(tokio::spawn(operation));
    let mut closed = conn.closed.subscribe();
    let response: Result<Value> = if *closed.borrow() {
        Err(Error::Closed)
    } else {
        tokio::select! {biased;
            _=closed.changed()=>Err(Error::Closed),
            _=async{if !*cancelled.borrow(){let _=cancelled.changed().await;}}=>match &request.kind {
                InteractionKind::Permission(_)=>Ok(json!(RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled))),
                InteractionKind::Elicitation(_)=>Ok(json!(CreateElicitationResponse::new(ElicitationAction::Cancel))),
            },
            r=&mut handler.0=>r.unwrap_or_else(|_|Err(Error::Io("interaction callback panicked or was cancelled".into()))),
        }
    };
    // Drop the user callback promptly on cancellation; never detach a pending UI future.
    drop(handler);
    let resolution = match &response {
        Ok(value) => InteractionResolution::Answered(value.clone()),
        Err(error) => InteractionResolution::Failed(error.clone()),
    };
    // A reply resolves the user's interaction before writing it, so a fast native
    // prompt completion cannot mislabel an answered card as cancelled. This is a
    // host decision, not a delivery receipt; transport failure belongs to the turn.
    let current = conn.interactions.resolve(&key, request.id, resolution);
    let response = if current {
        response
    } else {
        match &request.kind {
            InteractionKind::Permission(_) => Ok(json!(RequestPermissionResponse::new(
                RequestPermissionOutcome::Cancelled
            ))),
            InteractionKind::Elicitation(_) => Ok(json!(CreateElicitationResponse::new(
                ElicitationAction::Cancel
            ))),
        }
    };
    let frame = match response {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(error) => error_reply(id, error),
    };
    let _ = conn.send(frame).await;
}
