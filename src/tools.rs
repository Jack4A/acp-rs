//! Per-turn observations of agent-reported ACP tool calls.
use crate::{AgentBuilder, schema::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, timeout_at},
};

const HOOK_TIMEOUT: Duration = Duration::from_secs(5);
const HOOK_CAPACITY: usize = 256;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolRecord {
    pub session_id: SessionId,
    pub turn_id: String,
    pub tool_call_id: ToolCallId,
    /// Agent-reported tool name, falling back to the latest display title.
    pub name: Option<String>,
    pub title: Option<String>,
    pub kind: Option<ToolKind>,
    pub status: Option<ToolCallStatus>,
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub content: Vec<Value>,
    /// One or more fields were omitted by the configured byte budget.
    pub truncated: bool,
    /// Elapsed time between observed start and terminal notifications.
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "phase", content = "tool", rename_all = "snake_case")]
pub enum ToolEvent {
    Started(ToolRecord),
    Finished(ToolRecord),
}

pub(crate) type Handler =
    Arc<dyn Fn(ToolEvent) -> Pin<Box<dyn Future<Output = Result<(), ()>> + Send>> + Send + Sync>;

struct Entry {
    has_name: bool,
    record: ToolRecord,
    started: Option<Instant>,
    finished: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub timeout: Duration,
    pub capacity: usize,
    pub max_calls: usize,
    pub max_bytes: usize,
    pub redact: bool,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: HOOK_TIMEOUT,
            capacity: HOOK_CAPACITY,
            max_calls: 1024,
            max_bytes: 4 * 1024 * 1024,
            redact: false,
        }
    }
}
impl Limits {
    pub fn with_queue(mut self, timeout_ms: u32, capacity: u32) -> crate::Result<Self> {
        if timeout_ms == 0
            || capacity == 0
            || capacity as usize > tokio::sync::Semaphore::MAX_PERMITS
        {
            return Err(crate::Error::InvalidConfig(
                "hookTimeoutMs and hookCapacity must be positive and fit the runtime limits".into(),
            ));
        }
        self.timeout = Duration::from_millis(timeout_ms.into());
        self.capacity = capacity as usize;
        Ok(self)
    }
}

/// Per-turn counts of tool event delivery problems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HookStats {
    /// Events never dispatched due to queue overflow or drain expiry.
    pub dropped: usize,
    /// Dispatched callbacks that exceeded the time budget.
    pub timed_out: usize,
    /// Callbacks reporting an error.
    pub failed: usize,
    /// Notifications for IDs beyond the distinct-call limit.
    pub skipped_updates: usize,
}

#[derive(Default)]
struct Progress {
    stats: HookStats,
    queued: usize,
    running: bool,
}
impl Progress {
    // The result waiter and worker can wake at the same deadline.
    fn expire(&mut self) {
        self.stats.dropped += std::mem::take(&mut self.queued);
        self.stats.timed_out += usize::from(std::mem::take(&mut self.running));
    }
}

struct Observer {
    events: mpsc::Sender<ToolEvent>,
    deadline: watch::Sender<Option<Instant>>,
    progress: Arc<Mutex<Progress>>,
}

impl Observer {
    fn start(handler: Handler, limits: Limits) -> Self {
        let (events, mut queue) = mpsc::channel(limits.capacity);
        let (deadline, closing) = watch::channel(None);
        let progress = Arc::new(Mutex::new(Progress::default()));
        let worker = progress.clone();
        tokio::spawn(async move {
            while let Some(event) = queue.recv().await {
                let now = Instant::now();
                let end = closing.borrow().unwrap_or(now + limits.timeout);
                {
                    let mut state = worker.lock().unwrap();
                    if end <= now || state.queued == 0 {
                        state.expire();
                        break;
                    }
                    state.queued -= 1;
                    state.running = true;
                }
                let result = timeout_at(end, handler(event)).await;
                let mut state = worker.lock().unwrap();
                if !std::mem::take(&mut state.running) {
                    break;
                }
                match result {
                    Ok(Ok(())) => (),
                    Ok(Err(())) => state.stats.failed += 1,
                    Err(_) => state.stats.timed_out += 1,
                }
            }
        });
        Self {
            events,
            deadline,
            progress,
        }
    }

    fn emit(&mut self, event: impl FnOnce() -> ToolEvent) {
        match self.events.try_reserve() {
            Ok(permit) => {
                self.progress.lock().unwrap().queued += 1;
                permit.send(event());
            }
            Err(_) => self.progress.lock().unwrap().stats.dropped += 1,
        }
    }
}

type Drain = (watch::Sender<Option<Instant>>, Arc<Mutex<Progress>>);

#[derive(Default)]
struct History {
    indices: HashMap<ToolCallId, usize>,
    skipped: usize,
    remaining: Budget,
    entries: Vec<Option<Entry>>,
    handler: Option<Handler>,
    observer: Option<Observer>,
    closed: bool,
    drain: Option<Drain>,
}

// Count compact JSON bytes without allocating a second copy of the payload.
// A cumulative budget also bounds repeated replacements retained in the queue.
#[derive(Default, Clone, Copy)]
struct Budget(usize);
impl std::io::Write for Budget {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(buf.len())
            .ok_or(std::io::ErrorKind::WriteZero)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Budget {
    fn accept(&mut self, value: &impl Serialize, truncated: &mut bool) -> bool {
        let mut trial = *self;
        if serde_json::to_writer(&mut trial, value).is_err() {
            *truncated = true;
            return false;
        }
        *self = trial;
        true
    }
}

pub(crate) struct Tracker {
    limits: Limits,
    collect: bool,
    history: Mutex<History>,
}

impl Tracker {
    pub fn new(handler: Option<&Handler>, collect: bool, limits: Limits) -> Option<Box<Self>> {
        if !collect && handler.is_none() {
            return None;
        }
        Some(Box::new(Self {
            limits,
            collect,
            history: Mutex::new(History {
                handler: handler.cloned(),
                remaining: Budget(limits.max_bytes),
                ..History::default()
            }),
        }))
    }

    pub fn observe(&self, turn: u64, notification: &SessionNotification) {
        let (id, title, kind, status, content, extra) = match &notification.update {
            SessionUpdate::ToolCall(call) => (
                &call.tool_call_id,
                Some(&call.title),
                call.kind.clone(),
                &call.status,
                Some(&call.content),
                &call.extra,
            ),
            SessionUpdate::ToolCallUpdate(update) => (
                &update.tool_call_id,
                update.title.as_ref(),
                update
                    .extra
                    .get("kind")
                    .and_then(|value| ToolKind::deserialize(value).ok()),
                &update.status,
                update.content.as_ref(),
                &update.extra,
            ),
            _ => return,
        };
        let now = Instant::now();
        let mut history = self.history.lock().unwrap();
        if history.closed {
            return;
        }
        if history.indices.len() >= self.limits.max_calls && !history.indices.contains_key(id) {
            history.skipped += 1;
            return;
        }
        // Text-only and never-submitted turns need no task or callback queue.
        if let Some(handler) = history.handler.take() {
            history.observer = Some(Observer::start(handler, self.limits));
        }
        let History {
            indices,
            entries,
            remaining,
            observer,
            ..
        } = &mut *history;
        let index = *indices.entry(id.clone()).or_insert_with(|| {
            entries.push(Some(Entry {
                has_name: false,
                started: None,
                finished: false,
                record: ToolRecord {
                    session_id: notification.session_id.clone(),
                    turn_id: turn.to_string(),
                    tool_call_id: id.clone(),
                    name: None,
                    title: None,
                    kind: None,
                    status: None,
                    input: None,
                    output: None,
                    content: Vec::new(),
                    truncated: false,
                    duration_ms: None,
                },
            }));
            entries.len() - 1
        });
        // A hooks-only turn keeps just an ID tombstone after the final callback.
        let Some(entry) = &mut entries[index] else {
            return;
        };
        if entry.finished {
            return;
        }
        let record = &mut entry.record;
        if !self.limits.redact
            && let Some(title) = title
        {
            record.title = remaining
                .accept(title, &mut record.truncated)
                .then(|| title.clone());
        }
        if let Some(name) = extra.get("name").and_then(Value::as_str) {
            entry.has_name = true;
            record.name = remaining
                .accept(&name, &mut record.truncated)
                .then(|| name.to_owned());
        } else if !entry.has_name && title.is_some() {
            record.name.clone_from(&record.title);
        }
        if kind.is_some() {
            record.kind = kind;
        }
        if !self.limits.redact {
            for (key, field) in [
                ("rawInput", &mut record.input),
                ("rawOutput", &mut record.output),
            ] {
                if let Some(value) = extra.get(key).filter(|value| !value.is_null()) {
                    *field = remaining
                        .accept(value, &mut record.truncated)
                        .then(|| value.clone());
                }
            }
            if let Some(content) = content {
                record.content =
                    if !content.is_empty() && remaining.accept(content, &mut record.truncated) {
                        content.clone()
                    } else {
                        Vec::new()
                    };
            }
        }
        if status.is_some() {
            record.status.clone_from(status);
        }
        let terminal = matches!(
            status,
            Some(ToolCallStatus::Completed | ToolCallStatus::Failed)
        );
        if entry.started.is_none()
            && (!terminal || matches!(notification.update, SessionUpdate::ToolCall(_)))
        {
            entry.started = Some(now);
            if let Some(observer) = observer {
                observer.emit(|| ToolEvent::Started(record.clone()));
            }
        }
        if terminal {
            entry.finished = true;
            record.duration_ms = entry
                .started
                .map(|start| now.duration_since(start).as_millis() as u64);
            if let Some(observer) = observer {
                if self.collect {
                    observer.emit(|| ToolEvent::Finished(record.clone()));
                } else if let Some(finished) = entries[index].take() {
                    observer.emit(|| ToolEvent::Finished(finished.record));
                }
            }
        }
    }

    pub fn close(&self) {
        let mut history = self.history.lock().unwrap();
        history.closed = true;
        history.handler = None;
        history.indices = HashMap::new();
        if !self.collect {
            history.entries = Vec::new();
        }
        if let Some(observer) = history.observer.take() {
            observer
                .deadline
                .send_replace(Some(Instant::now() + self.limits.timeout));
            history.drain = Some((observer.deadline, observer.progress));
        }
    }

    pub async fn drain(&self) {
        let drain = self.history.lock().unwrap().drain.clone();
        if let Some((done, progress)) = drain {
            let deadline = *done.borrow();
            if let Some(end) = deadline {
                let expired = timeout_at(end, done.closed()).await.is_err();
                let mut state = progress.lock().unwrap();
                // A callback panic closes the worker before the deadline.
                if !expired && std::mem::take(&mut state.running) {
                    state.stats.failed += 1;
                }
                state.expire();
            }
        }
    }

    pub fn stats(&self) -> HookStats {
        let history = self.history.lock().unwrap();
        let mut stats = history
            .observer
            .as_ref()
            .map(|o| &o.progress)
            .or_else(|| history.drain.as_ref().map(|(_, p)| p))
            .map(|p| p.lock().unwrap().stats)
            .unwrap_or_default();
        stats.skipped_updates = history.skipped;
        stats
    }

    pub fn records(&self) -> Vec<ToolRecord> {
        self.history
            .lock()
            .unwrap()
            .entries
            .iter()
            .flatten()
            .map(|entry| entry.record.clone())
            .collect()
    }
}

/// Which observation to subscribe to. These callbacks never gate execution.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolPhase {
    Started,
    Finished,
}

type RecordHandler =
    Box<dyn Fn(ToolRecord) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;
struct Subscription {
    phase: ToolPhase,
    name: Option<String>,
    handler: RecordHandler,
}

/// Shared, ordered subscriptions. Each event takes a snapshot before dispatch.
#[derive(Clone, Default)]
pub struct ToolHooks(Arc<Mutex<Vec<Arc<Subscription>>>>);

impl ToolHooks {
    /// Match an exact tool name or all names (None). Call the returned function
    /// to unsubscribe. Dropping the function leaves the subscription active.
    pub fn on<F, Fut>(
        &self,
        phase: ToolPhase,
        name: Option<&str>,
        handler: F,
    ) -> impl FnOnce() + Send + use<F, Fut>
    where
        F: Fn(ToolRecord) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let entry = Arc::new(Subscription {
            phase,
            name: name.map(str::to_owned),
            handler: Box::new(move |record| Box::pin(handler(record))),
        });
        self.0.lock().unwrap().push(entry.clone());
        let hooks = Arc::downgrade(&self.0);
        move || {
            if let Some(hooks) = hooks.upgrade() {
                hooks
                    .lock()
                    .unwrap()
                    .retain(|item| !Arc::ptr_eq(item, &entry));
            }
        }
    }

    async fn dispatch(&self, event: ToolEvent) {
        let (phase, record) = match &event {
            ToolEvent::Started(tool) => (ToolPhase::Started, tool),
            ToolEvent::Finished(tool) => (ToolPhase::Finished, tool),
        };
        let observers = self.0.lock().unwrap().clone();
        for observer in observers {
            if observer.phase == phase && (observer.name.is_none() || observer.name == record.name)
            {
                (observer.handler)(record.clone()).await;
            }
        }
    }
}
impl AgentBuilder {
    /// Attach a registry whose subscriptions may be changed while the agent runs.
    pub fn tool_hooks(self, hooks: ToolHooks) -> Self {
        self.on_tool(move |event| {
            let hooks = hooks.clone();
            async move { hooks.dispatch(event).await }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(status: &str) -> SessionNotification {
        serde_json::from_value(json!({
            "sessionId": "one",
            "update": {
                "sessionUpdate": "tool_call_update", "toolCallId": "id",
                "status": status, "rawOutput": 42
            }
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn hooks_only_release_completed_payloads_and_ignore_duplicates() {
        let handler: Handler = Arc::new(|_| Box::pin(async { Ok(()) }));
        let tracker = Tracker::new(Some(&handler), false, Limits::default()).unwrap();
        tracker.observe(1, &update("in_progress"));
        tracker.observe(1, &update("completed"));
        tracker.observe(1, &update("completed"));
        assert!(tracker.history.lock().unwrap().entries[0].is_none());
        tracker.close();
        tracker.drain().await;
    }

    #[test]
    fn content_patch_roundtrip_distinguishes_omission_from_clear() {
        for patch in [json!({}), json!({"content": null}), json!({"content": []})] {
            let mut wire = patch.clone();
            wire["toolCallId"] = json!("id");
            let update: ToolCallUpdate = serde_json::from_value(wire).unwrap();
            let encoded = serde_json::to_value(update).unwrap();
            assert_eq!(
                encoded.get("content"),
                patch.get("content").filter(|v| !v.is_null())
            );
        }
    }

    #[test]
    fn sparse_updates_preserve_values_until_explicit_replacement() {
        let tracker = Tracker::new(None, true, Limits::default()).unwrap();
        let observe = |fields: Value| {
            let mut update = json!({"sessionUpdate":"tool_call_update","toolCallId":"id"});
            update
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            let notice: SessionNotification = serde_json::from_value(json!({
                "sessionId":"one", "update":update
            }))
            .unwrap();
            tracker.observe(1, &notice);
        };
        observe(
            json!({"name":"old", "kind":"read", "rawInput":0, "rawOutput":false,
                       "content":[{"type":"terminal","terminalId":"t"}]}),
        );
        observe(json!({"name":"write_file","kind":"edit","title":"Writing file"}));
        assert_eq!(tracker.records()[0].content.len(), 1);
        observe(
            json!({"name":null,"rawInput":null,"rawOutput":null,"content":[],
                       "title":"Done","status":"completed"}),
        );
        let record = &tracker.records()[0];
        assert_eq!(record.name.as_deref(), Some("write_file"));
        assert_eq!(record.kind, Some(ToolKind::Edit));
        assert_eq!(record.input, Some(json!(0)));
        assert_eq!(record.output, Some(json!(false)));
        assert!(record.content.is_empty());
    }

    #[test]
    fn duplicate_terminal_messages_cannot_change_the_reported_result() {
        let tracker = Tracker::new(None, true, Limits::default()).unwrap();
        tracker.observe(1, &update("completed"));
        let mut stale = update("failed");
        if let SessionUpdate::ToolCallUpdate(call) = &mut stale.update {
            call.extra.insert("rawOutput".into(), json!("stale"));
        }
        tracker.observe(1, &stale);
        let calls = tracker.records();
        assert_eq!(calls[0].status, Some(ToolCallStatus::Completed));
        assert_eq!(calls[0].output, Some(json!(42)));
    }

    #[tokio::test]
    async fn observer_overflow_preserves_collected_history() {
        let handler: Handler = Arc::new(|_| Box::pin(async { Ok(()) }));
        let tracker = Tracker::new(Some(&handler), true, Limits::default()).unwrap();
        assert!(tracker.history.lock().unwrap().observer.is_none());
        // The current-thread runtime cannot run the worker until the first await.
        for index in 0..=HOOK_CAPACITY {
            let mut notice = update("completed");
            if let SessionUpdate::ToolCallUpdate(call) = &mut notice.update {
                call.tool_call_id = ToolCallId::new(index.to_string());
            }
            tracker.observe(1, &notice);
        }
        assert_eq!(tracker.stats().dropped, 1);
        tracker.close();
        tracker.drain().await;
        assert_eq!(tracker.records().len(), HOOK_CAPACITY + 1);
    }

    #[tokio::test(start_paused = true)]
    async fn custom_capacity_and_timeout_account_for_all_events() {
        let handler: Handler = Arc::new(|_| Box::pin(std::future::pending()));
        let tracker = Tracker::new(
            Some(&handler),
            true,
            Limits::default().with_queue(23, 1).unwrap(),
        )
        .unwrap();
        tracker.observe(1, &update("in_progress"));
        tracker.observe(1, &update("completed"));
        tracker.close();
        let start = Instant::now();
        tracker.drain().await;
        assert_eq!(start.elapsed(), Duration::from_millis(23));
        assert_eq!(
            tracker.stats(),
            HookStats {
                dropped: 1,
                timed_out: 1,
                ..Default::default()
            }
        );
        assert_eq!(tracker.records()[0].status, Some(ToolCallStatus::Completed));
    }

    #[test]
    fn late_updates_cannot_rewrite_closed_history() {
        let tracker = Tracker::new(None, true, Limits::default()).unwrap();
        tracker.observe(1, &update("in_progress"));
        tracker.close();
        tracker.observe(1, &update("completed"));
        assert_eq!(
            tracker.records()[0].status,
            Some(ToolCallStatus::InProgress)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_observers_share_one_deadline_after_close() {
        let (started, mut calls) = mpsc::unbounded_channel();
        let handler: Handler = Arc::new(move |_| {
            started.send(()).unwrap();
            Box::pin(std::future::pending())
        });
        let tracker = Tracker::new(Some(&handler), true, Limits::default()).unwrap();
        // Only the worker should own the callback's notification sender.
        drop(handler);
        tracker.observe(1, &update("in_progress"));
        tracker.observe(1, &update("completed"));
        tracker.close();
        let start = Instant::now();
        tokio::join!(tracker.drain(), tracker.drain());
        assert_eq!(start.elapsed(), HOOK_TIMEOUT);
        assert_eq!(
            tracker.stats(),
            HookStats {
                timed_out: 1,
                dropped: 1,
                ..Default::default()
            }
        );
        tokio::time::timeout(Duration::from_millis(500), tracker.drain())
            .await
            .expect("a second result waiter must not restart the timeout");
        assert_eq!(calls.try_recv(), Ok(()));
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(500), calls.recv()).await,
            Ok(None),
            "the worker must exit without starting another callback"
        );
        assert_eq!(tracker.records()[0].status, Some(ToolCallStatus::Completed));
    }

    #[tokio::test(start_paused = true)]
    async fn partial_updates_preserve_input_and_measure_from_first_event() {
        let tracker = Tracker::new(None, true, Limits::default()).unwrap();
        let observe = |fields: Value| {
            let notification = serde_json::from_value(json!({
                "sessionId": "s", "update": fields
            }))
            .unwrap();
            tracker.observe(7, &notification);
        };
        observe(json!({
            "sessionUpdate": "tool_call", "toolCallId": "a", "title": "Read",
            "kind": "read", "status": "pending", "rawInput": {"path": "示例.rs"}
        }));
        tokio::time::advance(Duration::from_millis(17)).await;
        observe(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "a",
            "title": "Read 示例.rs", "status": "in_progress"
        }));
        tokio::time::advance(Duration::from_millis(23)).await;
        observe(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "a",
            "content": [{"type":"content","content":{"type":"text","text":"结果"}}]
        }));
        observe(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "a",
            "status": "completed", "rawOutput": false
        }));
        tracker.close();
        let calls = tracker.records();
        assert_eq!(calls.len(), 1);
        let call = &calls[0];
        assert_eq!(call.name.as_deref(), Some("Read 示例.rs"));
        assert_eq!(call.kind, Some(ToolKind::Read));
        assert_eq!(call.input, Some(json!({"path": "示例.rs"})));
        assert_eq!(call.output, Some(json!(false)));
        assert_eq!(call.content[0]["content"]["text"], "结果");
        assert_eq!(call.duration_ms, Some(40));
    }

    #[tokio::test]
    async fn terminal_only_update_emits_only_finish() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let handler: Handler = Arc::new(move |event| {
            tx.send(event).unwrap();
            Box::pin(async { Ok(()) })
        });
        let tracker = Tracker::new(Some(&handler), false, Limits::default()).unwrap();
        tracker.observe(9, &update("failed"));
        tracker.observe(9, &update("failed"));
        tracker.close();
        tracker.drain().await;
        let ToolEvent::Finished(call) = rx.try_recv().unwrap() else {
            panic!("terminal-only update must not synthesize a start");
        };
        assert_eq!(call.turn_id, "9");
        assert_eq!(call.duration_ms, None);
        assert_eq!(call.status, Some(ToolCallStatus::Failed));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn terminal_update_alone_has_no_invented_duration() {
        assert!(Tracker::new(None, false, Limits::default()).is_none());
        let tracker = Tracker::new(None, true, Limits::default()).unwrap();
        tracker.observe(1, &update("failed"));
        let records = tracker.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].duration_ms, None);
        assert_eq!(records[0].output, Some(json!(42)));
    }
}
