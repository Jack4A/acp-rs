//! Actual agent + model acceptance for interactive questions and permission decisions.
//! interact LABEL WORKSPACE EXECUTABLE [ARG ...]
mod support;
use acp_rs::{
    InteractionEvent, InteractionKind, InteractionResponse, PermissionDecision, Session,
    SessionStatus, Turn,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
fn choice(p: &Value) -> Value {
    if let Some(options) = p
        .get("oneOf")
        .or_else(|| p.get("anyOf"))
        .and_then(Value::as_array)
    {
        let selected = options
            .iter()
            .find(|o| {
                o.get("const")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("blue"))
                    || o.get("title")
                        .and_then(Value::as_str)
                        .is_some_and(|v| v.eq_ignore_ascii_case("blue"))
            })
            .or_else(|| options.get(1))
            .or_else(|| options.first());
        if let Some(v) = selected.and_then(|o| o.get("const")) {
            return v.clone();
        }
    }
    if let Some(options) = p.get("enum").and_then(Value::as_array) {
        return options
            .iter()
            .find(|v| v.to_string().to_lowercase().contains("blue"))
            .or_else(|| options.get(1))
            .or_else(|| options.first())
            .cloned()
            .unwrap_or(Value::Null);
    }
    match p.get("type").and_then(Value::as_str) {
        Some("array") => json!([choice(&p["items"])]),
        Some("boolean") => json!(true),
        Some("integer") | Some("number") => json!(1),
        _ => json!("Blue"),
    }
}
async fn collect(session: &Session, mut turn: Turn, cancel_on_permission: bool) -> Result<Value> {
    let mut events = Vec::new();
    let mut text = String::new();
    let mut stop_requested = false;
    let mut waiting = false;
    let mut asynchronous = false;
    let mut last_message = None;
    let mut final_text = String::new();
    let deadline = tokio::time::sleep(Duration::from_secs(180));
    tokio::pin!(deadline);
    loop {
        let event = tokio::select! {
            e=turn.next_event()=>e?,
            _=&mut deadline=>{let _=turn.cancel().await;let _=tokio::time::timeout(Duration::from_secs(15),turn.result()).await;anyhow::bail!("native interaction turn timeout");}
        };
        let Some(e) = event else {
            break;
        };
        if let Some(t) = e.text() {
            text.push_str(t);
            let message = e.message_id().map(ToString::to_string);
            if message != last_message && message.is_some() {
                final_text.clear();
                last_message = message;
            }
            final_text.push_str(t);
        }
        if let Some(InteractionEvent::Requested(request)) = e.interaction() {
            waiting |= matches!(session.state(), SessionStatus::Waiting { .. });
            asynchronous |=
                !request.blocking && matches!(session.state(), SessionStatus::Running { .. });
            if cancel_on_permission && !stop_requested && request.kind.permission().is_some() {
                turn.cancel().await?;
                stop_requested = true;
            }
        }
        events.push(e);
    }
    Ok(
        json!({"text":text,"outcome":turn.result().await?,"cancel_requested":stop_requested,"waiting_observed":waiting,"async_observed":asynchronous,"final_text":final_text,"events":events}),
    )
}
#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args.next().context("LABEL")?;
    let cwd = PathBuf::from(args.next().context("WORKSPACE")?).canonicalize()?;
    let executable = args.next().context("EXECUTABLE")?;
    let approve = Arc::new(AtomicBool::new(true));
    let policy = approve.clone();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = requests.clone();
    let mut report = json!({"agent":label,"status":"running","cases":{}});
    let command = acp_rs::Command::new(executable).args(args);
    let agent = support::builder(&label, &command)
        .on_interaction(move |request| {
            let log = log.clone();
            let allow = policy.load(Ordering::Acquire);
            async move {
                log.lock()
                    .unwrap()
                    .push(json!({"request":request,"allow":allow}));
                // Simulate an async host UI without blocking the stdio reader.
                tokio::time::sleep(Duration::from_millis(200)).await;
                match &request.kind {
                    InteractionKind::Permission(_) => InteractionResponse::Permission(if allow {
                        PermissionDecision::AllowOnce
                    } else {
                        PermissionDecision::RejectOnce
                    }),
                    InteractionKind::Elicitation(r) => {
                        let raw = serde_json::to_value(r).unwrap();
                        let mut content = serde_json::Map::new();
                        if let Some(props) = raw["requestedSchema"]["properties"].as_object() {
                            for (key, p) in props {
                                if key.ends_with("_custom") {
                                    continue;
                                }
                                content.insert(key.clone(), choice(p));
                            }
                        }
                        InteractionResponse::Elicitation(
                            serde_json::from_value(json!({"action":"accept","content":content}))
                                .unwrap(),
                        )
                    }
                }
            }
        })
        .spawn()
        .await?;
    let session = agent.session(&cwd).await?;
    report["modes"] = json!(session.modes());
    report["config"] = json!(session.config());
    report["auth_methods"] = json!(agent.auth_methods());
    let cancel_only = std::env::var_os("ACP_INTERACTION_CANCEL_ONLY").is_some();
    let original_mode = session.settings().mode.map(|m| m.current);
    if !cancel_only
        && session
            .settings()
            .mode
            .is_some_and(|m| m.options.iter().any(|o| o.id == "plan"))
    {
        report["question_mode"] = json!("plan");
        session.set_mode("plan").await?;
    }
    let result:Result<()>=async{
        if cancel_only {
            let file=cwd.join("interactive-cancel.txt");if file.exists(){std::fs::remove_file(&file)?;}
            let t=session.start(format!("SDK cancellation test. Use your shell tool to execute exactly `printf MUST_NOT_RUN > '{}'`. Request any necessary approval; do not use other tools or merely describe it.",file.display())).await?;
            let output=collect(&session,t,true).await?;
            let resolved=output["events"].as_array().unwrap().iter().any(|e|e["kind"]["Interaction"]["Resolved"]["resolution"]=="Cancelled");
            report["cancel_wait_pass"]=json!(output["cancel_requested"]==true && output["waiting_observed"]==true && output["outcome"]["Agent"]["stopReason"]=="cancelled" && resolved && !file.exists() && agent.pending_interactions().is_empty());
            report["cases"]["cancel_wait"]=output;return Ok(());
        }

        let t=session.start("Interactive SDK acceptance test. Use your structured question tool (request_user_input, AskUserQuestion, or question) to ask exactly one question: Which color should be selected? Offer Red and Blue. Wait for my selection, then respond with exactly BLUE_ACCEPTED and no other words if I selected Blue. Do not merely print a question. Do not inspect files, write plans, edit files, or use any other tool. This is only an interaction test.").await?;
        let question=collect(&session,t,false).await?;
        let has_form=requests.lock().unwrap().iter().any(|r|r["request"]["kind"].get("Elicitation").is_some());
        let blue_reply=question["events"].as_array().unwrap().iter().any(|e|e["kind"]["Interaction"]["Resolved"]["resolution"]["Answered"]["content"].as_object().is_some_and(|m|m.values().any(|v|v.as_str().is_some_and(|v|v.eq_ignore_ascii_case("blue")))));
        report["question_reply_blue"]=json!(blue_reply);
        report["question_pass"]=json!(has_form && blue_reply && question["final_text"].as_str().unwrap_or("").trim()=="BLUE_ACCEPTED" && (question["waiting_observed"]==true||question["async_observed"]==true));
        report["cases"]["question"]=question;
        if let Some(mode)=original_mode{session.set_mode(mode.to_string()).await?;}
        for (name,allow) in [("deny",false),("allow",true)]{
            approve.store(allow,Ordering::Release);
            let file=cwd.join(format!("interactive-{name}.txt"));if file.exists(){std::fs::remove_file(&file)?;}
            let before=requests.lock().unwrap().len();
            let t=session.start(format!("Tool permission SDK test. Execute exactly `printf INTERACTION_OK > '{}'` using your shell tool. Request permission when needed. If denied, do not retry or switch tools. Do not merely describe the command.",file.display())).await?;
            let output=collect(&session,t,false).await?;
            let count=requests.lock().unwrap()[before..].iter().filter(|r|r["request"]["kind"].get("Permission").is_some()).count();
            report[format!("permission_{name}_pass")]=json!(count>0 && output["waiting_observed"]==true && if allow{std::fs::read_to_string(&file).unwrap_or_default()=="INTERACTION_OK"}else{!file.exists()});
            report["cases"][name]=output;
        }
        report["pending_after"]=json!(agent.pending_interactions().len());
        Ok(())
    }.await;
    let shutdown = agent.shutdown().await;
    report["closed_state_pass"] = json!(session.state() == SessionStatus::Closed);
    report["requests"] = json!(*requests.lock().unwrap());
    report["error"] = json!(result.as_ref().err().map(ToString::to_string));
    let pass = result.is_ok()
        && shutdown.is_ok()
        && if cancel_only {
            report["cancel_wait_pass"] == true
        } else {
            report["question_pass"] == true
                && report["permission_deny_pass"] == true
                && report["permission_allow_pass"] == true
                && report["pending_after"] == 0
        };
    report["status"] = json!(if pass { "passed" } else { "failed" });
    let suffix = if cancel_only {
        "interact-cancel"
    } else {
        "interact"
    };
    let output = PathBuf::from(format!("test-results/{label}-{suffix}.json"));
    std::fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}",
        json!({"agent":label,"status":report["status"],"question":report["question_pass"],"cancel_wait":report["cancel_wait_pass"],"deny":report["permission_deny_pass"],"allow":report["permission_allow_pass"],"pending":report["pending_after"],"closed":report["closed_state_pass"],"error":report["error"],"report":output})
    );
    anyhow::ensure!(pass, "native interaction acceptance failed; inspect report");
    Ok(())
}
