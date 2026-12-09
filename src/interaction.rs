//! Observable host interactions; no UI, persistence or separate workflow engine.
use crate::{
    Agent, Error, EventKind, PermissionDecision, Result, Session, SessionState, TurnState,
    connection::Connection, schema::*,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{broadcast, watch};

/// Local, connection-scoped identifier. Never reuse it as an ACP request ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct InteractionId(pub u64);
#[derive(Debug, Clone, Serialize)]
pub enum InteractionKind {
    Permission(Arc<RequestPermissionRequest>),
    Elicitation(Arc<CreateElicitationRequest>),
}
impl InteractionKind {
    pub fn session_id(&self) -> Option<&SessionId> {
        match self {
            Self::Permission(r) => Some(&r.session_id),
            Self::Elicitation(r) => r.session_id.as_ref(),
        }
    }
    pub fn permission(&self) -> Option<&RequestPermissionRequest> {
        if let Self::Permission(r) = self {
            Some(r)
        } else {
            None
        }
    }
    pub fn elicitation(&self) -> Option<&CreateElicitationRequest> {
        if let Self::Elicitation(r) = self {
            Some(r)
        } else {
            None
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct Interaction {
    pub id: InteractionId,
    pub session_id: Option<SessionId>,
    pub turn_id: Option<u64>,
    /// False when the adapter explicitly advertises asynchronous delivery.
    /// A blocking request does not imply that every concurrent tool has stopped.
    pub blocking: bool,
    pub kind: InteractionKind,
}
/// The handler replies once; the SDK keeps native request/response correlation.
#[derive(Debug, Clone)]
pub enum InteractionResponse {
    Permission(PermissionDecision),
    Elicitation(CreateElicitationResponse),
    /// An application callback failed; report the error instead of implying consent.
    Error(Error),
}
#[derive(Debug, Clone, Serialize)]
pub enum InteractionResolution {
    /// The handler supplied this native reply. Delivery and execution are not acknowledged here.
    Answered(Value),
    Cancelled,
    /// The owning turn ended before an answer could be used.
    Expired,
    Disconnected,
    Failed(Error),
}
#[derive(Debug, Clone, Serialize)]
pub enum InteractionEvent {
    Requested(Arc<Interaction>),
    Resolved {
        interaction: Arc<Interaction>,
        resolution: InteractionResolution,
    },
    /// URL workflow completion reported by the Agent; accepting a URL is separate.
    ElicitationComplete(CompleteElicitationNotification),
}
impl InteractionEvent {
    pub fn interaction(&self) -> Option<&Interaction> {
        match self {
            Self::Requested(r) | Self::Resolved { interaction: r, .. } => Some(r),
            _ => None,
        }
    }
}
pub(crate) type InteractionHandler = Arc<
    dyn Fn(Arc<Interaction>) -> Pin<Box<dyn Future<Output = InteractionResponse> + Send>>
        + Send
        + Sync,
>;
struct Entry {
    interaction: Arc<Interaction>,
    cancel: watch::Sender<bool>,
    target: Option<(Weak<SessionState>, Weak<TurnState>)>,
}
struct Pending {
    next: u64,
    closed: bool,
    entries: HashMap<String, Entry>,
}
pub(crate) struct Interactions {
    pending: Mutex<Pending>,
    events: broadcast::Sender<InteractionEvent>,
}
impl Default for Interactions {
    fn default() -> Self {
        Self {
            pending: Mutex::new(Pending {
                next: 1,
                closed: false,
                entries: HashMap::new(),
            }),
            events: broadcast::channel(256).0,
        }
    }
}
impl Interactions {
    pub fn begin(
        &self,
        key: String,
        kind: InteractionKind,
        session: Option<&Arc<SessionState>>,
    ) -> Result<(Arc<Interaction>, watch::Receiver<bool>)> {
        // Never acquire the session controller while holding the pending lock.
        let turn = session.and_then(|s| s.control.lock().unwrap().current.clone());
        let target = session
            .zip(turn.as_ref())
            .map(|(s, t)| (Arc::downgrade(s), Arc::downgrade(t)));
        let mut pending = self.pending.lock().unwrap();
        if pending.closed {
            return Err(Error::Closed);
        }
        if pending.entries.contains_key(&key) {
            return Err(Error::Json("duplicate outstanding agent request ID".into()));
        }
        let interaction = Arc::new(Interaction {
            id: InteractionId(pending.next),
            session_id: kind.session_id().cloned(),
            turn_id: turn.as_ref().map(|t| t.id),
            blocking: !matches!(&kind,InteractionKind::Elicitation(r) if r.meta.as_ref().and_then(|m|m.get("codex")).and_then(|m|m.get("delivery")).and_then(Value::as_str)==Some("async")),
            kind,
        });
        pending.next += 1;
        let (cancel, receiver) = watch::channel(false);
        let entry = Entry {
            interaction: interaction.clone(),
            cancel,
            target,
        };
        self.publish(&entry, InteractionEvent::Requested(interaction.clone()));
        pending.entries.insert(key, entry);
        Ok((interaction, receiver))
    }
    fn publish(&self, entry: &Entry, event: InteractionEvent) {
        let _ = self.events.send(event.clone());
        if let Some((session, turn)) = &entry.target
            && let (Some(session), Some(turn)) = (session.upgrade(), turn.upgrade())
        {
            session.emit(&turn, EventKind::Interaction(event));
        }
    }
    pub fn resolve(&self, key: &str, id: InteractionId, resolution: InteractionResolution) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if pending
            .entries
            .get(key)
            .is_none_or(|e| e.interaction.id != id)
        {
            return false;
        }
        let entry = pending.entries.remove(key).unwrap();
        self.end(entry, resolution);
        true
    }
    fn end(&self, entry: Entry, resolution: InteractionResolution) {
        if !matches!(resolution, InteractionResolution::Answered(_)) {
            entry.cancel.send_replace(true);
        }
        self.publish(
            &entry,
            InteractionEvent::Resolved {
                interaction: entry.interaction.clone(),
                resolution,
            },
        );
    }
    pub fn cancel_request(&self, key: &str) {
        let mut pending = self.pending.lock().unwrap();
        if let Some(entry) = pending.entries.remove(key) {
            self.end(entry, InteractionResolution::Cancelled);
        }
    }
    pub fn cancel_session(&self, id: &SessionId, turn: Option<u64>) {
        self.clear_session(id, turn, InteractionResolution::Cancelled);
    }
    pub fn expire_turn(&self, id: &SessionId, turn: u64) {
        self.clear_session(id, Some(turn), InteractionResolution::Expired);
    }
    fn clear_session(&self, id: &SessionId, turn: Option<u64>, resolution: InteractionResolution) {
        let mut pending = self.pending.lock().unwrap();
        let keys: Vec<_> = pending
            .entries
            .iter()
            .filter(|(_, e)| {
                e.interaction.session_id.as_ref() == Some(id)
                    && turn.is_none_or(|t| e.interaction.turn_id == Some(t))
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            self.end(pending.entries.remove(&key).unwrap(), resolution.clone());
        }
    }
    pub fn close(&self) {
        let mut pending = self.pending.lock().unwrap();
        pending.closed = true;
        for (_, entry) in pending.entries.drain() {
            self.end(entry, InteractionResolution::Disconnected);
        }
    }
    pub fn completed(&self, event: CompleteElicitationNotification) {
        let _ = self
            .events
            .send(InteractionEvent::ElicitationComplete(event));
    }
    pub fn snapshot(&self, session: Option<&SessionId>) -> Vec<Arc<Interaction>> {
        let pending = self.pending.lock().unwrap();
        let mut entries: Vec<_> = pending
            .entries
            .values()
            .filter(|e| session.is_none_or(|s| e.interaction.session_id.as_ref() == Some(s)))
            .map(|e| e.interaction.clone())
            .collect();
        entries.sort_by_key(|e| e.id.0);
        entries
    }
    fn subscribe(
        &self,
        connection: Arc<Connection>,
        session: Option<SessionId>,
    ) -> InteractionEvents {
        InteractionEvents {
            receiver: self.events.subscribe(),
            connection,
            session,
        }
    }
}
/// Subscribe first, then read pending_interactions; reconcile by ID after lag/reconnect.
/// Session subscriptions omit connection-scoped URL completion notifications.
pub struct InteractionEvents {
    receiver: broadcast::Receiver<InteractionEvent>,
    connection: Arc<Connection>,
    session: Option<SessionId>,
}
impl InteractionEvents {
    pub async fn next(&mut self) -> Result<InteractionEvent> {
        let mut closed = self.connection.closed.subscribe();
        loop {
            let event = match self.receiver.try_recv() {
                Ok(e) => e,
                Err(broadcast::error::TryRecvError::Lagged(n)) => return Err(Error::Lagged(n)),
                Err(broadcast::error::TryRecvError::Closed) => return Err(Error::Closed),
                Err(broadcast::error::TryRecvError::Empty) => {
                    if *closed.borrow() {
                        return Err(Error::Closed);
                    }
                    tokio::select! {biased;
                        r=self.receiver.recv()=>r.map_err(|e|match e{broadcast::error::RecvError::Lagged(n)=>Error::Lagged(n),_=>Error::Closed})?,
                        _=closed.changed()=>continue,
                    }
                }
            };
            if self.session.as_ref().is_none_or(|s| {
                event
                    .interaction()
                    .is_some_and(|i| i.session_id.as_ref() == Some(s))
            }) {
                return Ok(event);
            }
        }
    }
}
impl Agent {
    pub fn pending_interactions(&self) -> Vec<Arc<Interaction>> {
        self.0.connection.interactions.snapshot(None)
    }
    pub fn interactions(&self) -> InteractionEvents {
        self.0
            .connection
            .interactions
            .subscribe(self.0.connection.clone(), None)
    }
    pub fn is_closed(&self) -> bool {
        *self.0.connection.closed.borrow()
    }
}
impl Session {
    pub fn pending_interactions(&self) -> Vec<Arc<Interaction>> {
        self.0
            .agent
            .0
            .connection
            .interactions
            .snapshot(Some(self.id()))
    }
    pub fn interactions(&self) -> InteractionEvents {
        self.0
            .agent
            .0
            .connection
            .interactions
            .subscribe(self.0.agent.0.connection.clone(), Some(self.id().clone()))
    }
}
