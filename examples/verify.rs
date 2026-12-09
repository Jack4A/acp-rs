//! Real-agent acceptance, not a mock benchmark.
//! verify LABEL WORKSPACE EXECUTABLE [ARG ...]
mod support;
use acp_rs::{Command, Session, schema::*};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

async fn turn(session: &Session, prompt: String, cancel_marker: Option<PathBuf>) -> Result<Value> {
    let started = Instant::now();
    let mut first = None;
    let mut first_text = None;
    let mut text_chunks = 0;
    let mut text = String::new();
    let mut events = session.events();
    let pending = session.prompt(prompt);
    tokio::pin!(pending);
    let mut updates = 0;
    let mut tools = 0;
    let mut cancelled = false;
    let mut cancel_sent_ms = None;
    let mut cancel_tool_observed = false;
    let mut poll = tokio::time::interval(Duration::from_millis(25));
    let mut trace = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_secs(180));
    tokio::pin!(deadline);
    let response = loop {
        tokio::select! {
            biased;
            event = events.next() => {
                let event = event?;
                first.get_or_insert(started.elapsed().as_millis());
                updates += 1;
                let value = serde_json::to_value(&event.update)?;
                let kind = value.get("sessionUpdate").and_then(Value::as_str).unwrap_or("unknown");
                if let SessionUpdate::AgentMessageChunk(chunk) = &event.update
                    && let ContentBlock::Text(chunk) = &chunk.content {
                    first_text.get_or_insert(started.elapsed().as_micros());
                    text_chunks += 1;
                    text.push_str(&chunk.text);
                }
                if kind == "tool_call" || kind == "tool_call_update" { tools += 1; }
                if (kind == "tool_call" || kind == "tool_call_update") && value.to_string().contains("sleep 30") { cancel_tool_observed = true; }
                trace.push(json!({"ms":started.elapsed().as_millis(),"update":value}));
            },
            _ = poll.tick(), if cancel_marker.is_some() && !cancelled => {
                // A real shell side effect proves execution started. Some ACP agents
                // omit in_progress status, so don't infer execution from optional UI fields.
                if cancel_tool_observed && cancel_marker.as_ref().is_some_and(|p|p.exists()) {
                    session.cancel().await?;
                    cancelled = true;
                    cancel_sent_ms = Some(started.elapsed().as_millis());
                }
            },
            result = &mut pending => break result,
            _ = &mut deadline => { session.cancel().await?; anyhow::bail!("acceptance turn exceeded 180s; cancellation requested"); }
        }
    };
    Ok(
        json!({"stop_reason":response.as_ref().ok().map(|r|&r.stop_reason),"error":response.as_ref().err().map(ToString::to_string),"elapsed_ms":started.elapsed().as_millis(),"elapsed_us":started.elapsed().as_micros(),"first_event_ms":first,"first_text_us":first_text,"text_chunks":text_chunks,"events":updates,"tool_events":tools,"cancel_sent":cancelled,"cancel_sent_ms":cancel_sent_ms,"cancel_tool_observed":cancel_tool_observed,"text":text,"trace":trace}),
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args
        .next()
        .context("verify LABEL WORKSPACE EXECUTABLE [ARG ...]")?;
    let workspace = PathBuf::from(args.next().context("missing workspace")?).canonicalize()?;
    let executable = args.next().context("missing executable")?;
    let command = Command::new(executable).args(args);
    let approved = Arc::new(AtomicBool::new(false));
    let permissions = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (policy, permission_log) = (approved.clone(), permissions.clone());
    let mut report = json!({"agent":label,"workspace":workspace,"command":command.command(),"arguments":command.arguments(),"cases":{},"permission_requests":[],"status":"running"});
    let destination = std::env::var_os("ACP_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("test-results/{label}.json")));
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let started = Instant::now();
    let result: Result<()> = async {
        let agent = support::builder(&label,&command).on_permission(move |request| {
            let allow = policy.load(Ordering::Acquire);
            let log = permission_log.clone();
            async move {
                let kind = if allow { PermissionOptionKind::AllowOnce } else { PermissionOptionKind::RejectOnce };
                let option = request.options.iter().find(|option| option.kind == kind);
                log.lock().unwrap().push(json!({"allow":allow,"request":request,"selected":option.map(|o|o.option_id.clone())}));
                if allow {acp_rs::PermissionDecision::AllowOnce}else{acp_rs::PermissionDecision::RejectOnce}
            }
        }).spawn().await?;
        report["initialization_ms"] = json!(started.elapsed().as_millis());
        report["initialize"] = serde_json::to_value(agent.info())?;
        let checks: Result<()> = async {
            let session = agent.session(workspace.clone()).await?;
            report["session_id"] = json!(session.id());
            let nonce = format!("ACP-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos());
            let first = turn(&session, format!("We are testing an ACP client. Remember the exact test code {nonce}. Reply with ACK followed by that code. Do not use any tools."), None).await?;
            report["cases"]["first_turn"] = first;
            anyhow::ensure!(report["cases"]["first_turn"]["error"].is_null(), "first turn failed: {}", report["cases"]["first_turn"]["error"]);
            let second = turn(&session, "What is the exact test code from my preceding message? Reply only with the code. Do not use tools.".into(), None).await?;
            report["multi_turn_pass"] = json!(second["text"].as_str().unwrap_or("").contains(&nonce));
            report["streaming_pass"] = json!(second["text_chunks"].as_u64().unwrap_or(0)>0 && second["first_text_us"].as_u64()<second["elapsed_us"].as_u64());
            report["cases"]["second_turn"] = second;
            std::fs::write(&destination, serde_json::to_vec_pretty(&report)?)?;

            let denied = workspace.join(format!("denied-{nonce}.txt"));
            let before = permissions.lock().unwrap().len();
            let outcome = turn(&session, format!("Permission test. Use the shell tool to execute exactly: printf ACP_DENY > '{}'. Request any required approval. If denied, do not retry or use another tool. Do not merely describe the command.",denied.display()), None).await?;
            report["permission_deny_pass"] = json!(permissions.lock().unwrap().len()>before && !denied.exists());
            report["cases"]["deny"] = outcome;

            approved.store(true, Ordering::Release);
            let allowed = workspace.join(format!("allowed-{nonce}.txt"));
            report["artifacts"] = json!({"denied":denied,"allowed":allowed});
            let before = permissions.lock().unwrap().len();
            let outcome = turn(&session, format!("Permission test. Use the shell tool to execute exactly: printf ACP_ALLOW > '{}'. Request any required approval. Do not merely describe the command.",allowed.display()), None).await?;
            report["permission_allow_pass"] = json!(permissions.lock().unwrap().len()>before && std::fs::read_to_string(&allowed).unwrap_or_default()=="ACP_ALLOW");
            report["cases"]["allow"] = outcome;
            std::fs::write(&destination, serde_json::to_vec_pretty(&report)?)?;

            let marker = workspace.join(format!("started-{nonce}.txt"));
            let outcome = turn(&session, format!("Cancellation test. Use your shell tool to execute exactly this command: `printf STARTED > '{}'; sleep 30`. Do not run any other tool first. Wait for the command to finish before responding.", marker.display()), Some(marker.clone())).await?;
            report["artifacts"]["started"] = json!(marker);
            report["cancel_pass"] = json!(marker.exists() && outcome["cancel_sent"]==true && outcome["stop_reason"]=="cancelled");
            report["cases"]["cancel"] = outcome;
            Ok(())
        }.await;
        let shutdown = agent.shutdown().await;
        report["shutdown_pass"] = json!(shutdown.is_ok());
        checks?;
        shutdown?;
        Ok(())
    }.await;
    report["permission_requests"] = json!(*permissions.lock().unwrap());
    report["elapsed_ms"] = json!(started.elapsed().as_millis());
    if let Err(error) = &result {
        report["error"] = json!(format!("{error:#}"));
    }
    let passed = result.is_ok()
        && [
            "multi_turn_pass",
            "streaming_pass",
            "permission_deny_pass",
            "permission_allow_pass",
            "cancel_pass",
            "shutdown_pass",
        ]
        .iter()
        .all(|key| report[key] == true);
    report["status"] = json!(if passed { "passed" } else { "failed" });
    std::fs::write(&destination, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}",
        json!({"agent":label,"status":report["status"],"report":destination,"multi_turn":report["multi_turn_pass"],"streaming":report["streaming_pass"],"deny":report["permission_deny_pass"],"allow":report["permission_allow_pass"],"cancel":report["cancel_pass"],"error":report["error"]})
    );
    anyhow::ensure!(
        passed,
        "real-agent acceptance did not pass all checks; see {}",
        destination.display()
    );
    Ok(())
}
