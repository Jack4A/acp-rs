//! Codex app-server integration, directly over its native JSON-RPC stream.
use super::{rpc::Rpc, *};
use crate::{Error, Result};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{Mutex, oneshot},
};
#[derive(Clone)]
struct Session {
    cwd: String,
    model: String,
    effort: String,
    mode: String,
    work: String,
    turn: Option<String>,
    cancel: bool,
}
type Finish = oneshot::Sender<Result<Value>>;
type HostRequests = HashMap<String, (Value, bool, Vec<String>)>;
struct State {
    rpc: Arc<Rpc>,
    out: Output,
    sessions: Mutex<HashMap<String, Session>>,
    models: Mutex<Vec<Value>>,
    active: Mutex<HashMap<String, Finish>>,
    host: Mutex<HostRequests>,
}
impl State {
    async fn config(&self, sid: &str) -> Result<Value> {
        let s = self
            .sessions
            .lock()
            .await
            .get(sid)
            .cloned()
            .ok_or_else(|| Error::Unsupported("unknown Codex session".into()))?;
        let models = self.models.lock().await;
        let mut values = models
            .iter()
            .filter_map(|m| {
                Some((
                    m["id"].as_str()?.to_owned(),
                    m["displayName"]
                        .as_str()
                        .unwrap_or(m["id"].as_str()?)
                        .to_owned(),
                ))
            })
            .collect::<Vec<_>>();
        if !values.iter().any(|(id, _)| id == &s.model) {
            values.push((s.model.clone(), s.model.clone()));
        }
        let model = models.iter().find(|m| m["id"] == s.model);
        let efforts = model
            .and_then(|m| m["supportedReasoningEfforts"].as_array())
            .map(|v| {
                v.iter()
                    .filter_map(|e| {
                        e["reasoningEffort"]
                            .as_str()
                            .map(|s| (s.to_owned(), s.to_owned()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut options = vec![
            selection("model", &s.model, values),
            selection(
                "mode",
                &s.mode,
                choices(&["read-only", "workspace-write", "agent", "agent-full-access"]),
            ),
            selection("collaboration_mode", &s.work, choices(&["default", "plan"])),
        ];
        if !efforts.is_empty() {
            options.push(selection("reasoning_effort", &s.effort, efforts));
        }
        Ok(json!({"configOptions":options}))
    }
    async fn finish(&self, sid: &str, result: Result<Value>) {
        if let Some(tx) = self.active.lock().await.remove(sid) {
            let _ = tx.send(result);
        }
    }
    async fn handle(self: Arc<Self>, v: Value) -> Result<Value> {
        let p = &v["params"];
        let sid = p["sessionId"].as_str().unwrap_or("");
        match v["method"].as_str().unwrap_or("") {
            "initialize" => {
                self.rpc.request("initialize",json!({"clientInfo":{"name":"agent-acp-rs","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}})).await?;
                self.rpc.send(json!({"method":"initialized"})).await?;
                let m = self.rpc.request("model/list", json!({})).await?;
                *self.models.lock().await = m["data"].as_array().cloned().unwrap_or_default();
                Ok(
                    json!({"protocolVersion":1,"agentInfo":{"name":"codex-native","version":"app-server"},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{},"list":{},"close":{}}},"authMethods":[],"_meta":{"steering":{"supported":true}}}),
                )
            }
            "session/new" | "session/resume" | "session/load" => {
                if p.get("_meta")
                    .is_some_and(|m| !m.is_null() && !m.as_object().is_some_and(|m| m.is_empty()))
                {
                    return Err(Error::Unsupported("per-session ACP adapter _meta options are not supported by this native CLI integration".into()));
                }
                if p["mcpServers"].as_array().is_some_and(|a| !a.is_empty()) {
                    return Err(Error::Unsupported("per-session MCP injection is not exposed by native Codex; configure native MCP servers".into()));
                }
                let resume = v["method"] != "session/new";
                let method = if resume {
                    "thread/resume"
                } else {
                    "thread/start"
                };
                let mut args =
                    json!({"cwd":p["cwd"],"approvalPolicy":"on-request","sandbox":"read-only"});
                if resume {
                    args["threadId"] = json!(sid);
                    args["excludeTurns"] = json!(true);
                }
                let r = self.rpc.request(method, args).await?;
                let id = r["thread"]["id"].as_str().unwrap_or(sid).to_owned();
                let cached = self.sessions.lock().await.get(&id).cloned();
                let session = cached.unwrap_or(Session {
                    cwd: p["cwd"].as_str().unwrap_or(".").into(),
                    model: r["model"]
                        .as_str()
                        .ok_or_else(|| {
                            Error::Json("Codex did not return the selected model".into())
                        })?
                        .into(),
                    effort: r["reasoningEffort"].as_str().unwrap_or("low").into(),
                    mode: "read-only".into(),
                    work: r["collaborationMode"]["mode"]
                        .as_str()
                        .unwrap_or("default")
                        .into(),
                    turn: None,
                    cancel: false,
                });
                self.sessions.lock().await.insert(id.clone(), session);
                update(&self.out,&id,json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Native Codex context compaction"}]})).await;
                if v["method"] == "session/load" {
                    self.history(&id).await?;
                }
                let mut c = self.config(&id).await?;
                c["sessionId"] = json!(id);
                Ok(c)
            }
            "session/set_config_option" | "session/set_mode" => {
                let key = p["configId"].as_str().unwrap_or("mode");
                let val = p["value"]
                    .as_str()
                    .or(p["modeId"].as_str())
                    .ok_or_else(|| Error::InvalidConfig("selection must be a string".into()))?;
                let mut s = self
                    .sessions
                    .lock()
                    .await
                    .get(sid)
                    .cloned()
                    .ok_or(Error::Closed)?;
                let mut args = json!({"threadId":sid});
                match key {
                    "model" => {
                        args["model"] = json!(val);
                        s.model = val.into()
                    }
                    "reasoning_effort" => {
                        args["effort"] = json!(val);
                        s.effort = val.into()
                    }
                    "collaboration_mode" => {
                        args["collaborationMode"] = json!({"mode":val,"settings":{"model":s.model,"reasoning_effort":s.effort,"developer_instructions":null}});
                        s.work = val.into()
                    }
                    "mode" => {
                        let (sandbox, policy, reviewer) = match val {
                            "read-only" => (json!({"type":"readOnly"}), "on-request", "user"),
                            "workspace-write" => (
                                json!({"type":"workspaceWrite","writableRoots":[s.cwd],"networkAccess":false}),
                                "on-request",
                                "user",
                            ),
                            "agent" => (
                                json!({"type":"workspaceWrite","writableRoots":[s.cwd],"networkAccess":false}),
                                "on-request",
                                "auto_review",
                            ),
                            "agent-full-access" => {
                                (json!({"type":"dangerFullAccess"}), "never", "user")
                            }
                            _ => return Err(Error::Unsupported("unknown approval mode".into())),
                        };
                        args["sandboxPolicy"] = sandbox;
                        args["approvalPolicy"] = json!(policy);
                        args["approvalsReviewer"] = json!(reviewer);
                        s.mode = val.into()
                    }
                    _ => return Err(Error::Unsupported(key.into())),
                };
                self.rpc.request("thread/settings/update", args).await?;
                self.sessions.lock().await.insert(sid.into(), s);
                self.config(sid).await
            }
            "session/prompt" => {
                let (tx, rx) = oneshot::channel();
                {
                    let mut a = self.active.lock().await;
                    if a.contains_key(sid) {
                        return Err(Error::Busy);
                    }
                    a.insert(sid.into(), tx);
                }
                let input = p["prompt"].clone();
                let compact = input[0]["text"] == "/compact";
                let args = if compact {
                    json!({"threadId":sid})
                } else {
                    json!({"threadId":sid,"input":input})
                };
                let result = self
                    .rpc
                    .request(
                        if compact {
                            "thread/compact/start"
                        } else {
                            "turn/start"
                        },
                        args,
                    )
                    .await;
                if let Err(e) = result {
                    self.active.lock().await.remove(sid);
                    return Err(e);
                }
                if let Some(turn) = result.as_ref().ok().and_then(|r| r["turn"]["id"].as_str()) {
                    let mut sessions = self.sessions.lock().await;
                    if let Some(s) = sessions.get_mut(sid) {
                        s.turn = Some(turn.into());
                        if s.cancel {
                            let rpc = self.rpc.clone();
                            let thread = sid.to_owned();
                            let turn = turn.to_owned();
                            tokio::spawn(async move {
                                let _ = rpc
                                    .request(
                                        "turn/interrupt",
                                        json!({"threadId":thread,"turnId":turn}),
                                    )
                                    .await;
                            });
                        }
                    }
                }
                rx.await.map_err(|_| Error::Closed)?
            }
            "_session/steering" => {
                let turn = self
                    .sessions
                    .lock()
                    .await
                    .get(sid)
                    .and_then(|s| s.turn.clone())
                    .ok_or(Error::NoActiveTurn)?;
                self.rpc
                    .request(
                        "turn/steer",
                        json!({"threadId":sid,"expectedTurnId":turn,"input":p["prompt"]}),
                    )
                    .await?;
                Ok(json!({"outcome":"injected"}))
            }
            "session/cancel" => {
                let turn = {
                    let mut ss = self.sessions.lock().await;
                    ss.get_mut(sid).and_then(|s| {
                        s.cancel = true;
                        s.turn.clone()
                    })
                };
                if let Some(turn) = turn {
                    self.rpc
                        .request("turn/interrupt", json!({"threadId":sid,"turnId":turn}))
                        .await?;
                }
                Ok(json!({}))
            }
            "session/list" => {
                let r = self
                    .rpc
                    .request("thread/list", json!({"cursor":p["cursor"]}))
                    .await?;
                Ok(
                    json!({"sessions":r["data"].as_array().into_iter().flatten().map(|s|json!({"sessionId":s["id"],"cwd":s["cwd"],"title":s["name"]})).collect::<Vec<_>>(),"nextCursor":r["nextCursor"]}),
                )
            }
            "session/close" => {
                self.rpc
                    .request("thread/unsubscribe", json!({"threadId":sid}))
                    .await?;
                self.sessions.lock().await.remove(sid);
                Ok(json!({}))
            }
            _ => Err(Error::Unsupported("native Codex method".into())),
        }
    }
    async fn history(&self, sid: &str) -> Result<()> {
        let mut cursor = Value::Null;
        loop {
            let page = self
                .rpc
                .request(
                    "thread/items/list",
                    json!({"threadId":sid,"cursor":cursor,"limit":100,"sortDirection":"asc"}),
                )
                .await?;
            for entry in page["data"].as_array().into_iter().flatten() {
                let item = &entry["item"];
                match item["type"].as_str().unwrap_or("") {
                    "agentMessage"=>update(&self.out,sid,json!({"sessionUpdate":"agent_message_chunk","messageId":item["id"],"content":{"type":"text","text":item["text"]}})).await,
                    "userMessage"=>for content in item["content"].as_array().into_iter().flatten(){update(&self.out,sid,json!({"sessionUpdate":"user_message_chunk","messageId":item["id"],"content":content})).await;},
                    _=>self.event(json!({"method":"item/completed","params":{"threadId":sid,"turnId":entry["turnId"],"item":item}})).await?,
                }
            }
            let next = page["nextCursor"].clone();
            if next.is_null() {
                break;
            }
            if next == cursor {
                return Err(Error::Json("native history cursor did not advance".into()));
            }
            cursor = next;
        }
        Ok(())
    }
    async fn event(&self, v: Value) -> Result<()> {
        let p = &v["params"];
        let sid = p["threadId"].as_str().unwrap_or("");
        let method = v["method"].as_str().unwrap_or("");
        if v.get("id").is_some() {
            let id = v["id"].clone();
            let key = format!("native-{}", id);
            if matches!(
                method,
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
            ) {
                self.host
                    .lock()
                    .await
                    .insert(key.clone(), (id, false, vec![]));
                self.out.send(json!({"jsonrpc":"2.0","id":key,"method":"session/request_permission","params":{"sessionId":sid,"toolCall":{"toolCallId":p["itemId"],"title":p.get("command").or(p.get("reason")).and_then(Value::as_str).unwrap_or("Native Codex approval"),"kind":"execute","status":"pending","rawInput":p},"options":[{"optionId":"allow","name":"Allow once","kind":"allow_once"},{"optionId":"reject","name":"Reject once","kind":"reject_once"}]}})).await.map_err(|_|Error::Closed)?;
            } else if method == "item/tool/requestUserInput" {
                let mut properties = serde_json::Map::new();
                let mut keys = vec![];
                for q in p["questions"].as_array().into_iter().flatten() {
                    let key = q["id"].as_str().unwrap_or("answer").to_owned();
                    keys.push(key.clone());
                    let options = q["options"].as_array().map(|a| {
                        a.iter()
                            .filter_map(|v| v["label"].as_str())
                            .collect::<Vec<_>>()
                    });
                    let mut schema = if let Some(options) = options {
                        json!({"type":"string","enum":options})
                    } else {
                        json!({"type":"string"})
                    };
                    schema["description"] = q["question"].clone();
                    schema["title"] = q["header"].clone();
                    properties.insert(key, schema);
                }
                self.host.lock().await.insert(key.clone(), (id, true, keys));
                self.out.send(json!({"jsonrpc":"2.0","id":key,"method":"elicitation/create","params":{"sessionId":sid,"mode":"form","message":"Codex requests input","requestedSchema":{"type":"object","properties":properties},"_meta":{"codex":{"delivery":if p["isBlocking"]==false{"async"}else{"blocking"}}}}})).await.map_err(|_|Error::Closed)?;
            } else {
                self.rpc.send(json!({"id":id,"error":{"code":-32601,"message":"unsupported native host request"}})).await?;
            }
            return Ok(());
        }
        match method {
            "item/agentMessage/delta"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryTextDelta" => {
                update(&self.out,sid,json!({"sessionUpdate":if method=="item/agentMessage/delta"{"agent_message_chunk"}else{"agent_thought_chunk"},"messageId":p["itemId"],"content":{"type":"text","text":p["delta"]}})).await;
            }
            "turn/started" => {
                if let Some(s) = self.sessions.lock().await.get_mut(sid) {
                    s.turn = p["turn"]["id"].as_str().map(str::to_owned);
                }
            }
            "turn/completed" => {
                let status = p["turn"]["status"].as_str().unwrap_or("");
                let r = if status == "failed" {
                    Err(Error::Io(p["turn"]["error"].to_string()))
                } else {
                    Ok(json!({"stopReason":if status=="interrupted"{"cancelled"}else{"end_turn"}}))
                };
                self.finish(sid, r).await;
                if let Some(s) = self.sessions.lock().await.get_mut(sid) {
                    s.turn = None;
                    s.cancel = false;
                }
            }
            "thread/compacted" => {
                update(&self.out,sid,json!({"sessionUpdate":"compaction_update","compactionId":p["turnId"],"status":"completed","native":p})).await;
                self.finish(sid, Ok(json!({"stopReason":"end_turn"}))).await;
            }
            "item/started" | "item/completed" => {
                let item = &p["item"];
                let kind = item["type"].as_str().unwrap_or("");
                if kind == "contextCompaction" {
                    update(&self.out,sid,json!({"sessionUpdate":"compaction_update","compactionId":item["id"],"status":if method=="item/started"{"in_progress"}else{"completed"},"native":p})).await;
                }
                if matches!(
                    kind,
                    "commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall"
                ) {
                    let started = method == "item/started";
                    let mut event = json!({
                        "sessionUpdate": if started { "tool_call" } else { "tool_call_update" },
                        "toolCallId": item["id"],
                        "kind": if kind == "fileChange" { "edit" } else { "execute" },
                        "status": if started { "in_progress" } else if item["status"] == "failed" { "failed" } else { "completed" },
                    });
                    let tool = item["tool"].as_str();
                    if let Some(name) = tool {
                        event["name"] = json!(name);
                    }
                    if let Some(title) = item["command"].as_str().or(tool) {
                        event["title"] = json!(title);
                    } else if started {
                        event["title"] = json!(kind);
                    }
                    if started {
                        event["rawInput"] = item.get("arguments").unwrap_or(item).clone();
                    } else {
                        event["rawOutput"] = item.clone();
                    }
                    update(&self.out, sid, event).await;
                }
            }
            "turn/plan/updated" => {
                update(&self.out,sid,json!({"sessionUpdate":"plan","entries":p["plan"].as_array().into_iter().flatten().map(|s|json!({"content":s["step"],"priority":"medium","status":match s["status"].as_str(){Some("inProgress")=>"in_progress",Some("completed")=>"completed",_=>"pending"}})).collect::<Vec<_>>()})).await;
            }
            "thread/tokenUsage/updated" => {
                let used = p["tokenUsage"]["last"]["totalTokens"].as_u64();
                let size = p["tokenUsage"]["modelContextWindow"].as_u64();
                if let (Some(used), Some(size)) = (used, size) {
                    update(
                        &self.out,
                        sid,
                        json!({"sessionUpdate":"usage_update","used":used,"size":size,"native":p}),
                    )
                    .await;
                }
            }
            _ if !sid.is_empty() => {
                update(
                    &self.out,
                    sid,
                    json!({"sessionUpdate":"native_event","native":v}),
                )
                .await;
            }
            _ => {}
        }
        Ok(())
    }
    async fn response(&self, v: Value) -> Result<()> {
        let key = v["id"].as_str().unwrap_or("");
        if let Some((id, question, keys)) = self.host.lock().await.remove(key) {
            let r = &v["result"];
            let result = if question {
                let mut answers = serde_json::Map::new();
                for key in keys {
                    answers.insert(
                        key.clone(),
                        json!({"answers":[r["content"][&key].as_str().unwrap_or("")]}),
                    );
                }
                json!({"answers":answers})
            } else {
                json!({"decision":if r["outcome"]["optionId"]=="allow"{"accept"}else{"decline"}})
            };
            self.rpc.send(json!({"id":id,"result":result})).await?;
        }
        Ok(())
    }
}
pub(crate) async fn run<
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
>(
    client: R,
    writer: W,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
) -> Result<()> {
    let (rpc, mut events) = Rpc::attach(stdin, stdout);
    let state = Arc::new(State {
        rpc,
        out: output(writer),
        sessions: Mutex::new(HashMap::new()),
        models: Mutex::new(vec![]),
        active: Mutex::new(HashMap::new()),
        host: Mutex::new(HashMap::new()),
    });
    let mut frames = input(client);
    let mut jobs = tokio::task::JoinSet::new();
    loop {
        tokio::select! {frame=frames.recv()=>{let Some(frame)=frame else{break};let v=frame?;let state=state.clone();if v.get("method").is_none(){state.response(v).await?;}else{jobs.spawn(async move{let id=v.get("id").cloned();let r=state.clone().handle(v).await;if let Some(id)=id{reply(&state.out,id,r).await;}});}},event=events.recv()=>{let Some(event)=event else{return Err(Error::Closed)};state.event(event?).await?;},Some(result)=jobs.join_next()=>{result.map_err(|e|Error::Io(e.to_string()))?;}}
    }
    Ok(())
}
