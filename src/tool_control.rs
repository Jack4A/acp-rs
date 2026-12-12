//! Blocking, negotiated tool decisions. Observer queues and permission requests are independent.
use crate::{AgentBuilder, Connection, Error, Result, TURN_SUBMITTED, schema::*};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, Weak, atomic::Ordering},
    time::Duration,
};
use tokio::sync::oneshot;

/// Original, unredacted tool values supplied by a cooperating agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolRequest {
    pub session_id: SessionId,
    pub turn_id: String,
    pub tool_call_id: ToolCallId,
    pub name: String,
    pub input: Map<String, Value>,
    /// Null before execution. Successful tools may also return null.
    #[serde(default)]
    pub output: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BeforeToolDecision {
    /// Continue to the agent's usual permission checks.
    Continue,
    Deny {
        reason: String,
    },
    ReplaceInput {
        input: Map<String, Value>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum AfterToolDecision {
    Continue,
    /// Only affects what the model receives. Does not undo any side effects.
    ReplaceOutput {
        output: Value,
    },
}

type Handler<T> =
    Arc<dyn Fn(ToolRequest) -> Pin<Box<dyn Future<Output = Result<T>> + Send>> + Send + Sync>;

#[derive(Default, Clone)]
pub(crate) struct Controls {
    before: Option<Handler<BeforeToolDecision>>,
    after: Option<Handler<AfterToolDecision>>,
}

impl AgentBuilder {
    /// Require a cooperating agent to request a decision before each tool call.
    /// Replaces the previous before_tool handler. Errors deny execution.
    pub fn before_tool<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(ToolRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<BeforeToolDecision>> + Send + 'static,
    {
        self.tool_controls.before = Some(Arc::new(move |request| Box::pin(handler(request))));
        self
    }

    /// Require a decision on successful results before the agent returns them to the model.
    /// Replaces the previous after_tool handler.
    pub fn after_tool<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(ToolRequest) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<AfterToolDecision>> + Send + 'static,
    {
        self.tool_controls.after = Some(Arc::new(move |request| Box::pin(handler(request))));
        self
    }
}

pub(crate) fn supported(info: &InitializeResponse, phase: &str) -> bool {
    info.meta
        .as_ref()
        .and_then(|m| m.get("toolHooks"))
        .is_some_and(|h| h["version"] == 1 && h[phase] == true)
}

impl Controls {
    pub fn enabled(&self) -> bool {
        self.before.is_some() || self.after.is_some()
    }

    pub fn offer(&self, timeout: Duration) -> Value {
        json!({"version":1,"before":self.before.is_some(),"after":self.after.is_some(),
            "timeoutMs":timeout.as_millis()})
    }

    pub fn check(&self, info: &InitializeResponse) -> Result<()> {
        for (phase, requested) in [
            ("before", self.before.is_some()),
            ("after", self.after.is_some()),
        ] {
            if requested && !supported(info, phase) {
                return Err(Error::Unsupported(format!(
                    "{phase}_tool requires toolHooks v1 support"
                )));
            }
        }
        Ok(())
    }

    async fn decide(self, before: bool, request: ToolRequest) -> Result<Value> {
        let result = if before {
            let decision = self.before.ok_or(Error::NoActiveTurn)?(request).await?;
            serde_json::to_value(decision)
        } else {
            let decision = self.after.ok_or(Error::NoActiveTurn)?(request).await?;
            serde_json::to_value(decision)
        };
        result.map_err(|_| Error::Json("invalid tool decision".into()))
    }
}

struct Pending {
    session: SessionId,
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
pub(crate) struct Requests(Mutex<HashMap<String, Pending>>);

impl Requests {
    pub fn cancel(&self, key: &str) {
        if let Some(tx) = self
            .0
            .lock()
            .unwrap()
            .get_mut(key)
            .and_then(|p| p.cancel.take())
        {
            let _ = tx.send(());
        }
    }

    pub fn cancel_session(&self, id: &SessionId) {
        for pending in self
            .0
            .lock()
            .unwrap()
            .values_mut()
            .filter(|p| p.session == *id)
        {
            if let Some(tx) = pending.cancel.take() {
                let _ = tx.send(());
            }
        }
    }
}

pub(crate) fn dispatch(
    conn: &Arc<Connection>,
    id: &Value,
    before: bool,
    params: &str,
) -> Result<()> {
    let invalid = || Error::Json("invalid tool request".into());
    let mut raw: Value = serde_json::from_str(params).map_err(|_| invalid())?;
    if before {
        raw.as_object_mut().ok_or_else(invalid)?.remove("output");
    } else if raw.get("output").is_none() {
        return Err(invalid());
    }
    let request: ToolRequest = serde_json::from_value(raw).map_err(|_| invalid())?;
    if request.name.is_empty() || request.tool_call_id.0.is_empty() {
        return Err(invalid());
    }
    let session = conn
        .routes
        .lock()
        .unwrap()
        .get(&request.session_id)
        .and_then(Weak::upgrade)
        .ok_or(Error::NoActiveTurn)?;
    let agent = &session.agent.0;
    let controls = agent.tool_controls.clone();
    let limits = agent.hook_limits;
    let key = id.to_string();
    let (cancel, cancelled) = oneshot::channel();
    let turn = {
        let state = session.control.lock().unwrap();
        let turn = state
            .current
            .as_ref()
            .filter(|turn| {
                !state.closed
                    && turn.id.to_string() == request.turn_id
                    && turn.status.load(Ordering::Acquire) == TURN_SUBMITTED
                    && !turn.cancel_requested.load(Ordering::Acquire)
            })
            .ok_or(Error::NoActiveTurn)?;
        let mut pending = conn.tool_requests.0.lock().unwrap();
        if pending.len() >= limits.capacity || pending.contains_key(&key) {
            return Err(Error::Busy);
        }
        pending.insert(
            key.clone(),
            Pending {
                session: request.session_id.clone(),
                cancel: Some(cancel),
            },
        );
        turn.clone()
    };
    let id = id.clone();
    let conn = conn.clone();
    let mut closed = conn.closed.subscribe();
    let mut completed = turn.completion.subscribe();
    tokio::spawn(async move {
        // A separate task isolates callback panics. Dropping its JoinHandle alone
        // would detach it and leave a pending callback running on cancellation.
        let mut task = tokio::spawn(controls.decide(before, request));
        let decision = tokio::select! {
            biased;
            _ = cancelled => None,
            _ = closed.wait_for(|v| *v) => None,
            _ = completed.wait_for(Option::is_some) => None,
            _ = tokio::time::sleep(limits.timeout) => None,
            result = &mut task => result.ok().and_then(Result::ok),
        };
        task.abort();
        let current = conn
            .tool_requests
            .0
            .lock()
            .unwrap()
            .remove(&key)
            .is_some_and(|p| p.cancel.is_some())
            && turn.status.load(Ordering::Acquire) == TURN_SUBMITTED
            && !turn.cancel_requested.load(Ordering::Acquire);
        // Never echo raw tool data or host exception messages in a failure.
        let frame = match decision.filter(|_| current) {
            Some(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
            None if before => {
                json!({"jsonrpc":"2.0","id":id,"result":{"action":"deny","reason":"Tool hook failed or was cancelled"}})
            }
            None => crate::connection::error_reply(
                id,
                Error::Io("Tool hook failed or was cancelled".into()),
            ),
        };
        let _ = conn.send(frame).await;
    });
    Ok(())
}
