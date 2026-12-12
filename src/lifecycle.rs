//! Independent observers of session and turn transitions on one connection.
use crate::{Agent, Error, Result, SessionId, StopReason, UsageUpdate};
use serde::Serialize;
use tokio::sync::{broadcast, watch};

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum LifecycleEvent {
    AgentReady,
    SessionStarted {
        session_id: SessionId,
        resumed: bool,
    },
    TurnQueued {
        session_id: SessionId,
        turn_id: String,
    },
    TurnStarted {
        session_id: SessionId,
        turn_id: String,
    },
    UsageUpdated {
        session_id: SessionId,
        turn_id: String,
        usage: UsageUpdate,
    },
    TurnFinished {
        session_id: SessionId,
        turn_id: String,
        stop_reason: StopReason,
    },
    TurnSkipped {
        session_id: SessionId,
        turn_id: String,
        reason: String,
    },
    TurnError {
        session_id: SessionId,
        turn_id: String,
        error: Error,
    },
    SessionClosed {
        session_id: SessionId,
    },
    AgentClosed,
}

pub struct LifecycleEvents {
    events: broadcast::Receiver<LifecycleEvent>,
    closed: watch::Receiver<bool>,
    ready: bool,
    ended: bool,
}

impl Agent {
    /// Observe future transitions without consuming a turn's text or tool stream.
    pub fn lifecycle(&self) -> LifecycleEvents {
        let events = self
            .0
            .lifecycle
            .get_or_init(|| broadcast::channel(256).0)
            .subscribe();
        LifecycleEvents {
            events,
            closed: self.0.connection.closed.subscribe(),
            ready: !self.is_closed(),
            ended: false,
        }
    }

    pub(crate) fn notify(&self, event: impl FnOnce() -> LifecycleEvent) {
        if let Some(tx) = self.0.lifecycle.get()
            && tx.receiver_count() > 0
        {
            let _ = tx.send(event());
        }
    }
}

impl LifecycleEvents {
    /// A lagged reader gets Error::Lagged and may resume at the oldest retained event.
    pub async fn next(&mut self) -> Result<Option<LifecycleEvent>> {
        if self.ended {
            return Ok(None);
        }
        if std::mem::take(&mut self.ready) {
            return Ok(Some(LifecycleEvent::AgentReady));
        }
        tokio::select! {
            biased;
            item = self.events.recv() => match item {
                Ok(event) => return Ok(Some(event)),
                Err(broadcast::error::RecvError::Lagged(n)) => return Err(Error::Lagged(n)),
                Err(broadcast::error::RecvError::Closed) => (),
            },
            _ = self.closed.wait_for(|closed| *closed) => (),
        }
        self.ended = true;
        Ok(Some(LifecycleEvent::AgentClosed))
    }
}
