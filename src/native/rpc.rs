//! Small native line transport with request correlation and bounded event delivery.
use super::{Output, input, output};
use crate::{Error, Result};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::{
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, oneshot},
};
type Pending = Mutex<HashMap<String, oneshot::Sender<Result<Value>>>>;
pub(super) struct Rpc {
    pub out: Output,
    pending: Pending,
    next: AtomicU64,
}
impl Rpc {
    pub fn attach(
        stdin: ChildStdin,
        stdout: ChildStdout,
    ) -> (Arc<Self>, mpsc::Receiver<Result<Value>>) {
        Self::attach_inner(stdin, stdout)
    }
    fn attach_inner(
        stdin: ChildStdin,
        stdout: ChildStdout,
    ) -> (Arc<Self>, mpsc::Receiver<Result<Value>>) {
        let rpc = Arc::new(Self {
            out: output(stdin),
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        });
        let weak = Arc::downgrade(&rpc);
        let (mut frames, (tx, rx)) = (input(stdout), mpsc::channel(256));
        tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                match frame {
                    Ok(v) => {
                        let Some(r) = weak.upgrade() else { break };
                        let response_id = v
                            .get("id")
                            .filter(|_| v.get("method").is_none())
                            .map(Value::to_string);
                        if let Some(id) = response_id {
                            if let Some(waiter) = r.pending.lock().unwrap().remove(&id) {
                                let value = if v.get("error").is_some() {
                                    Err(Error::Rpc {
                                        code: v["error"]["code"].as_i64().unwrap_or(-32603),
                                        message: v["error"]["message"]
                                            .as_str()
                                            .unwrap_or("native request failed")
                                            .into(),
                                        data: v["error"].get("data").cloned(),
                                    })
                                } else {
                                    Ok(v["result"].clone())
                                };
                                let _ = waiter.send(value);
                            }
                        } else if tx.send(Ok(v)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        break;
                    }
                }
            }
            if let Some(r) = weak.upgrade() {
                r.pending.lock().unwrap().clear();
            }
        });
        (rpc, rx)
    }
    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let key = id.to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(key.clone(), tx);
        let v = json!({"id":id,"method":method,"params":params});
        self.out.send(v).await.map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }
    pub async fn send(&self, v: Value) -> Result<()> {
        self.out.send(v).await.map_err(|_| Error::Closed)
    }
}
