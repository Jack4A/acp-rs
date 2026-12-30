//! Native Codex integration and Claude Agent SDK launcher markers.
pub(crate) mod codex;
mod rpc;
use crate::{Error, Result};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Backend {
    #[default]
    Acp,
    SingleAcp,
    WorkBuddy,
    QwenWork,
    Codex,
    Claude,
    ClaudeSdk,
}
pub(crate) type Output = mpsc::Sender<Value>;
pub(crate) async fn reply(out: &Output, id: Value, result: Result<Value>) {
    let value = match result {
        Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
        Err(Error::Rpc {
            code,
            message,
            data,
        }) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message,"data":data}}),
        Err(Error::Unsupported(message)) => {
            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":message}})
        }
        Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32603,"message":e.to_string()}}),
    };
    let _ = out.send(value).await;
}
pub(crate) async fn update(out: &Output, sid: &str, update: Value) {
    let _=out.send(json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":update}})).await;
}
pub(crate) fn output<W: AsyncWrite + Unpin + Send + 'static>(mut writer: W) -> Output {
    let (tx, mut rx) = mpsc::channel::<Value>(64);
    tokio::spawn(async move {
        while let Some(value) = rx.recv().await {
            let Ok(mut bytes) = serde_json::to_vec(&value) else {
                break;
            };
            bytes.push(b'\n');
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });
    tx
}
pub(crate) fn input<R: AsyncRead + Unpin + Send + 'static>(
    reader: R,
) -> mpsc::Receiver<Result<Value>> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader);
        loop {
            let mut bytes = Vec::new();
            let frame = async {
                loop {
                    let part = reader
                        .fill_buf()
                        .await
                        .map_err(|e| Error::Io(e.to_string()))?;
                    if part.is_empty() {
                        return if bytes.is_empty() {
                            Err(Error::Closed)
                        } else {
                            serde_json::from_slice(&bytes).map_err(|e| Error::Json(e.to_string()))
                        };
                    }
                    let n = part
                        .iter()
                        .position(|b| *b == b'\n')
                        .map_or(part.len(), |i| i + 1);
                    if bytes.len() + n > 16 * 1024 * 1024 {
                        return Err(Error::FrameTooLarge);
                    }
                    let done = part[n - 1] == b'\n';
                    bytes.extend_from_slice(&part[..n]);
                    reader.consume(n);
                    if done {
                        return serde_json::from_slice(&bytes)
                            .map_err(|e| Error::Json(e.to_string()));
                    }
                }
            }
            .await;
            let failed = frame.is_err();
            if tx.send(frame).await.is_err() || failed {
                break;
            }
        }
    });
    rx
}
pub(crate) fn selection(id: &str, current: &str, values: Vec<(String, String)>) -> Value {
    json!({"id":id,"name":id,"category":if id=="model"{"model"}else if id=="effort" || id=="reasoning_effort"{"thought_level"}else{"mode"},"type":"select","currentValue":current,"options":values.into_iter().map(|(value,name)|json!({"value":value,"name":name})).collect::<Vec<_>>()})
}
pub(crate) fn choices(values: &[&str]) -> Vec<(String, String)> {
    values
        .iter()
        .map(|v| (v.to_string(), v.to_string()))
        .collect()
}
