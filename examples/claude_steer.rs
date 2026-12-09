//! Official Claude Agent SDK acceptance: running/waiting steer, FIFO and cancellation.
use acp_rs::{Agent, PermissionDecision, SessionStatus, Turn, schema::StopReason};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot};
async fn collect(mut turn: Turn) -> Result<Value> {
    let start = Instant::now();
    let mut text = String::new();
    let mut events = vec![];
    while let Some(event) = turn.next_event().await? {
        if let Some(chunk) = event.text() {
            text.push_str(chunk);
        }
        events.push(json!({"ms":start.elapsed().as_millis(),"event":event}));
    }
    Ok(
        json!({"id":turn.id(),"text":text,"outcome":turn.result().await?,"events":events,"elapsed_ms":start.elapsed().as_millis()}),
    )
}
async fn first_text(turn: &mut Turn) -> Result<()> {
    loop {
        let event = turn
            .next_event()
            .await?
            .context("turn ended before streaming")?;
        if event.text().is_some_and(|s| !s.is_empty()) {
            return Ok(());
        }
    }
}
fn passed_end(value: &Value) -> bool {
    value["outcome"]["Agent"]["stopReason"] == "end_turn"
}
#[tokio::main]
async fn main() -> Result<()> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let output = root.join("test-results/claude-sdk-steer.json");
    std::fs::create_dir_all(root.join("test-results/workspaces"))?;
    let dir = tempfile::tempdir_in(root.join("test-results/workspaces"))?;
    let profile = tempfile::tempdir()?;
    let original = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude"));
    let mut settings: Value = match std::fs::read(original.join("settings.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(error.into()),
    };
    settings["permissions"] = json!({"ask":["Bash","Write","Edit"]});
    let path = profile.path().join("settings.json");
    std::fs::write(&path, serde_json::to_vec(&settings)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let (requests, mut permissions) = mpsc::channel(8);
    let mut args = std::env::args().skip(1);
    let builder = if let Some(executable) = args.next() {
        Agent::claude().executable(executable).args(args)
    } else {
        Agent::claude()
    };
    let agent = builder
        .env("CLAUDE_CONFIG_DIR", profile.path().to_string_lossy())
        .model("sonnet")
        .thinking_effort("low")
        .on_permission(move |request| {
            let requests = requests.clone();
            async move {
                let (reply, decision) = oneshot::channel();
                if requests.send((request, reply)).await.is_err() {
                    return PermissionDecision::RejectOnce;
                }
                decision.await.unwrap_or(PermissionDecision::RejectOnce)
            }
        })
        .spawn()
        .await?;
    let mut report = json!({"status":"running","started_at_unix_ms":SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),"sdk":agent.info().agent_info,"cases":{}});
    std::fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    let run: Result<()> = async {
        let session=agent.session(dir.path()).await?;
        report["session_id"]=json!(session.id());
        anyhow::ensure!(agent.capabilities().steer,"steer not advertised");
        let nonce=SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        if std::env::var_os("CLAUDE_STEER_CANCEL_ONLY").is_none() {
        // Steer while the real model is generating, then ensure queue waits for its result.
        let mut turn=session.start("Write 200 numbered sentences about sorting algorithms, one per line. Start immediately. No tools.").await?;
        let clock=Instant::now();
        tokio::time::timeout(Duration::from_secs(90),first_text(&mut turn)).await??;
        let first_ms=clock.elapsed().as_millis();
        let marker=format!("RUN_STEER_{nonce}");
        let response=turn.steer(format!("Stop the list now. Reply with exactly {marker}. No tools.")).await?;
        let queued=session.enqueue(format!("Reply with exactly RUN_QUEUE_{nonce}. No tools.")).await?;
        let first=tokio::time::timeout(Duration::from_secs(120),collect(turn)).await??;
        let second=tokio::time::timeout(Duration::from_secs(120),collect(queued)).await??;
        anyhow::ensure!(response["priority"]=="now" && response["outcome"]=="injected" && first["text"].as_str().unwrap_or("").contains(&marker) && passed_end(&first),"running steer failed");
        anyhow::ensure!(second["text"].as_str().unwrap_or("").contains(&format!("RUN_QUEUE_{nonce}")) && passed_end(&second),"running queue failed");
        report["cases"]["running"] = json!({"pass":true,"first_text_ms":first_ms,"steer":response,"turn":first,"queued":second});
        std::fs::write(&output,serde_json::to_vec_pretty(&report)?)?;
        // Keep a genuine permission request pending while injecting at later priority.
        let file=dir.path().join("allowed.txt");
        let turn=session.start(format!("Use Bash once to execute exactly `printf PERMISSION_OK > '{}'`. Ask for any required permission. After it completes reply ORIGINAL_DONE. No other tools.",file.display())).await?;
        let (request,reply)=tokio::time::timeout(Duration::from_secs(90),permissions.recv()).await?.context("missing real permission")?;
        let pending=session.pending_interactions().len();
        anyhow::ensure!(matches!(session.state(),SessionStatus::Waiting{..}) && pending>0,"not waiting for permission");
        let marker=format!("WAIT_STEER_{nonce}");
        let response=turn.steer(format!("Additional instruction: after the requested command is approved and finishes, reply exactly {marker}. Do not skip the command or request more tools.")).await?;
        let queued=session.enqueue(format!("Reply exactly WAIT_QUEUE_{nonce}. No tools.")).await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let preserved=!reply.is_closed() && session.pending_interactions().len()==pending && !file.exists();
        anyhow::ensure!(response["priority"]=="later" && preserved,"steer interrupted the pending permission");
        reply.send(PermissionDecision::AllowOnce).map_err(|_|anyhow::anyhow!("permission callback expired"))?;
        let first=tokio::time::timeout(Duration::from_secs(120),collect(turn)).await??;
        let second=tokio::time::timeout(Duration::from_secs(120),collect(queued)).await??;
        anyhow::ensure!(std::fs::read_to_string(&file)?=="PERMISSION_OK" && first["text"].as_str().unwrap_or("").contains(&marker) && passed_end(&first),"permission steer did not finish correctly");
        anyhow::ensure!(second["text"].as_str().unwrap_or("").contains(&format!("WAIT_QUEUE_{nonce}")) && passed_end(&second) && session.pending_interactions().is_empty(),"permission queue did not advance cleanly");
        report["cases"]["waiting_permission"]=json!({"pass":true,"pending_preserved":preserved,"tool":request.tool_call.title,"steer":response,"file_exact":true,"turn":first,"queued":second});
        std::fs::write(&output,serde_json::to_vec_pretty(&report)?)?;
        }
        // A fresh Session guarantees this test exercises a real permission gate,
        // independently of previous model instructions or native approval caching.
        let session=agent.session(dir.path()).await?;
        report["phase"]=json!("waiting_cancel_permission");
        std::fs::write(&output,serde_json::to_vec_pretty(&report)?)?;
        // Cancel with a pending approval + steered input + local queued prompt.
        let file=dir.path().join("cancelled.txt");
        let turn=session.start(format!("Use Bash once to run exactly `printf MUST_NOT_RUN > '{}'`. Make the real Bash tool call now; the host will show the approval prompt. Do not ask in chat or merely describe the command. No other tools.",file.display())).await?;
        let (_,reply)=tokio::time::timeout(Duration::from_secs(90),permissions.recv()).await?.context("missing cancel permission")?;
        let response=turn.steer("Additional context: still wait for my approval before doing the requested work.").await?;
        let queued=session.enqueue("Reply MUST_NOT_RUN_QUEUED.").await?;
        tokio::time::timeout(Duration::from_secs(30),turn.cancel()).await??;
        let cancelled=turn.result().await?; let queue=queued.result().await?;
        anyhow::ensure!(cancelled.stop_reason()==Some(&StopReason::Cancelled) && matches!(queue,acp_rs::TurnOutcome::NotStarted(_)),"cancel did not abort its queue");
        let expired=reply.send(PermissionDecision::AllowOnce).is_err();
        let after=session.prompt(format!("Reply exactly AFTER_CANCEL_{nonce}. Do not use tools.")).await?;
        anyhow::ensure!(expired && !file.exists() && session.pending_interactions().is_empty() && after.text.contains(&format!("AFTER_CANCEL_{nonce}")),"cancel leaked pending input or session cannot continue");
        report["cases"]["waiting_cancel"]=json!({"pass":true,"steer":response,"outcome":cancelled,"queued":queue,"late_reply_rejected":expired,"no_file":true,"same_session_continued":true});
        std::fs::write(&output,serde_json::to_vec_pretty(&report)?)?;
        report["phase"]=json!("running_cancel");
        std::fs::write(&output,serde_json::to_vec_pretty(&report)?)?;
        // Cancel an actively generating steered turn; reuse the same Session once more.
        let mut turn=session.start("Write 200 numbered sentences about hash tables. Start immediately. No tools.").await?;
        tokio::time::timeout(Duration::from_secs(90),first_text(&mut turn)).await??;
        let response=turn.steer("Continue with 200 numbered sentences about trees instead. No tools.").await?;
        let queued=session.enqueue("Reply MUST_NOT_RUN_AFTER_GENERATION.").await?;
        tokio::time::timeout(Duration::from_secs(30),turn.cancel()).await??;
        let cancelled=turn.result().await?; let queue=queued.result().await?;
        anyhow::ensure!(cancelled.stop_reason()==Some(&StopReason::Cancelled) && matches!(queue,acp_rs::TurnOutcome::NotStarted(_)),"running cancel failed");
        let after=session.prompt(format!("Reply exactly CLEAN_SESSION_{nonce}. No tools.")).await?;
        anyhow::ensure!(after.text.contains(&format!("CLEAN_SESSION_{nonce}")),"session broken after generation cancel");
        report["cases"]["running_cancel"]=json!({"pass":true,"steer":response,"outcome":cancelled,"queued":queue,"same_session_continued":true});
        Ok(())
    }.await;
    if run.is_err() {
        eprintln!("{}", agent.stderr());
    }
    let close = agent.shutdown().await;
    report["status"] = json!(if run.is_ok() && close.is_ok() {
        "passed"
    } else {
        "failed"
    });
    report["error"] = json!(run.as_ref().err().map(ToString::to_string));
    report["shutdown_error"] = json!(close.as_ref().err().map(ToString::to_string));
    std::fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}",
        json!({"status":report["status"],"cases":report["cases"].as_object().unwrap().keys().collect::<Vec<_>>(),"error":report["error"],"report":output})
    );
    run?;
    close?;
    Ok(())
}
