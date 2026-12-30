//! WorkBuddy operations beyond the portable ACP surface.
use crate::{Error, Result, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Explicit commands for an attached WorkBuddy session. Closing a handle
/// never deletes the native task. Queue IDs belong to the current connection.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkBuddyCommand {
    History { before_request_id: Option<String> },
    Status,
    Catalog { section: String },
    Document { section: String, id: String },
    Select { setting: String, value: String },
    Rename { title: String },
    Fork,
    Delete,
    Archive,
    Unarchive,
    Pin,
    Unpin,
    MarkRead,
    Queue,
    Enqueue { text: String },
    CancelQueued { queue_id: String },
    PromoteQueued { queue_id: String },
}
impl Session {
    /// WorkBuddy-specific operations use the same tracked connection and
    /// session ID. The caller cannot supply a raw channel method or target.
    pub async fn workbuddy(&self, command: WorkBuddyCommand) -> Result<Value> {
        if self
            .0
            .agent
            .route()
            .is_none_or(|r| r.protocol != "wbipc" || r.source != "desktop")
        {
            return Err(Error::Unsupported(
                "WorkBuddy desktop connection required".into(),
            ));
        }
        let live = matches!(
            &command,
            WorkBuddyCommand::Status
                | WorkBuddyCommand::Document { .. }
                | WorkBuddyCommand::Catalog { .. }
                | WorkBuddyCommand::Queue
                | WorkBuddyCommand::Enqueue { .. }
                | WorkBuddyCommand::PromoteQueued { .. }
                | WorkBuddyCommand::CancelQueued { .. }
                | WorkBuddyCommand::History { .. }
        );
        let params = json!({"sessionId":self.id(),"command":command});
        if !live {
            let result = self.configure("_session/workbuddy", params).await?;
            if matches!(command, WorkBuddyCommand::Delete) {
                self.close().await?;
            }
            return Ok(result);
        }
        {
            let mut c = self.0.control.lock().unwrap();
            if c.closed {
                return Err(Error::Closed);
            }
            if c.closing.is_some() || c.pending_controls != 0 {
                return Err(Error::Busy);
            }
            c.pending_controls += 1;
        }
        let session = self.clone();
        tokio::spawn(async move {
            let result = session
                .0
                .agent
                .0
                .connection
                .request("_session/workbuddy", params)
                .await;
            session.0.control.lock().unwrap().pending_controls -= 1;
            crate::advance(&session);
            result
        })
        .await
        .map_err(|_| Error::Closed)?
    }
}
