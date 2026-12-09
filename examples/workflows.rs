//! Real-agent queue, steering, compaction and process-restart resume acceptance.
//! workflows LABEL WORKSPACE EXECUTABLE [ARG ...]
mod support;
use acp_rs::{Agent, Command, Turn};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
async fn collect(mut turn: Turn) -> Result<Value> {
    let clock = Instant::now();
    let mut text = String::new();
    let mut first = None;
    let mut events = Vec::new();
    let deadline = tokio::time::sleep(Duration::from_secs(180));
    tokio::pin!(deadline);
    loop {
        let next = tokio::select! {
            e=turn.next_event()=>e?,
            _=&mut deadline=>{let _=turn.cancel().await;let _=tokio::time::timeout(Duration::from_secs(15),turn.result()).await;anyhow::bail!("native turn did not return a completion response within 180s");}
        };
        let Some(event) = next else {
            break;
        };
        if let Some(chunk) = event.text() {
            first.get_or_insert(clock.elapsed().as_micros());
            text.push_str(chunk);
        }
        events.push(json!({"us":clock.elapsed().as_micros(),"event":event}));
    }
    let outcome = turn.result().await?;
    Ok(
        json!({"turn_id":turn.id(),"text":text,"outcome":outcome,"elapsed_us":clock.elapsed().as_micros(),"first_text_us":first,"events":events}),
    )
}
async fn spawn(label: &str, command: &Command) -> Result<Agent> {
    let builder = support::builder(label, command);
    let builder = if label == "codex" || label == "claude" {
        builder.approval_mode("accept-edits")
    } else {
        builder
    };
    Ok(builder
        .on_permission(|_| async { acp_rs::PermissionDecision::AllowOnce })
        .spawn()
        .await?)
}
#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args.next().context("LABEL")?;
    let cwd = PathBuf::from(args.next().context("WORKSPACE")?).canonicalize()?;
    let command = Command::new(args.next().context("EXECUTABLE")?).args(args);
    let destination = PathBuf::from(format!("test-results/{label}-workflows.json"));
    let mut report = json!({"agent":label,"status":"running","cases":{}});
    let run:Result<()>=async {
        let agent=spawn(&label,&command).await?;report["capabilities"]=json!(agent.capabilities());report["initialize"]=json!(agent.info());
        let session=agent.session(&cwd).await?;
        let id=session.id().clone();report["session_id"]=json!(id);
        let nonce=format!("FLOW{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis());
        let reply=session.prompt(format!("Remember the exact code {nonce} for this conversation. Reply ACK {nonce}. No tools.")).await?;
        anyhow::ensure!(reply.text.contains(&nonce),"seed missing");report["memory_seed_pass"]=json!(true);
        let marker=cwd.join(format!("queue-{nonce}"));
        let first=session.start(format!("Use the shell tool once to execute `printf STARTED > '{}'; sleep 6`. After the command completes, reply QUEUE_FIRST unless I give you a newer instruction. Do not run any other tools.",marker.display())).await?;
        // Enqueue before the first turn completes; it must not be sent yet.
        let queued=session.enqueue("What is the exact code I asked you to remember? Reply only with that code. Do not use tools.").await?;
        report["queue_accepted_before_first_done"]=json!(!first.is_finished() && session.queue().contains(&queued.id()));
        let marker_deadline=Instant::now()+Duration::from_secs(90);
        while !marker.exists()&&!first.is_finished()&&Instant::now()<marker_deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        report["real_shell_marker"]=json!(marker.exists());
        let steer_text=format!("STEER_{nonce}");
        if agent.capabilities().steer && std::env::var_os("ACP_SKIP_STEER").is_none() && marker.exists() && !first.is_finished(){
            let response=first.steer(format!("New instruction for this running turn: final reply must contain exactly {steer_text}. This overrides QUEUE_FIRST. Do not use more tools.")).await;
            report["steer_response"]=json!(response.as_ref().ok());
            report["steer_error"]=json!(response.as_ref().err().map(ToString::to_string));
        }else{report["steer_status"]=json!(if agent.capabilities().steer{"not_exercised"}else{"unsupported"});}
        report["stage"]=json!("awaiting_native_completion");
        std::fs::write(&destination,serde_json::to_vec_pretty(&report)?)?;
        let a=collect(first).await?;let b=collect(queued).await?;
        report["queue_pass"]=json!(report["queue_accepted_before_first_done"]==true && b["text"].as_str().unwrap_or("").contains(&nonce));
        report["streaming_pass"]=json!(b["first_text_us"].as_u64().is_some_and(|n|n < b["elapsed_us"].as_u64().unwrap()));
        if agent.capabilities().steer && std::env::var_os("ACP_SKIP_STEER").is_none() {
            report["steer_pass"]=json!(report["steer_response"]["outcome"]=="injected" && a["text"].as_str().unwrap_or("").contains(&steer_text));
        }else{report["steer_pass"]=Value::Null;}
        report["cases"]["running_turn"]=a;report["cases"]["queued_turn"]=b;
        report["commands"]=json!(session.commands());
        std::fs::write(&destination,serde_json::to_vec_pretty(&report)?)?;
        match session.compact().await {
            Ok(turn)=>{
                let compact=collect(turn).await?;
                report["compact_completed"]=json!(compact["outcome"]["Agent"]["stopReason"]=="end_turn");
                let updates:Vec<_>=compact["events"].as_array().unwrap().iter().filter_map(|e|e.get("event")?.get("kind")?.get("Acp")?.get("update")).collect();
                report["compact_native_completed"]=json!(updates.iter().any(|u|
                    (u["sessionUpdate"]=="compaction_update" && u["status"]=="completed") ||
                    (u["sessionUpdate"]=="tool_call_update" && u["status"]=="completed") ||
                    u["_meta"]["opencode/compaction"]["status"]=="completed"));
                report["cases"]["compact"]=compact;
                let reply=session.prompt("What exact test code did I originally ask you to remember? Reply only with that code, no tools.").await?;
                report["compact_memory_pass"]=json!(reply.text.contains(&nonce));
            },
            Err(e)=>{report["compact_error"]=json!(e.to_string());report["compact_completed"]=json!(false);}
        }
        agent.shutdown().await?;drop(session);drop(agent);
        let agent=spawn(&label,&command).await?;
        let resumed=agent.resume(id,&cwd).await?;
        let reply=resumed.prompt("What exact test code did I originally ask you to remember? Reply only with that code, no tools.").await?;
        report["resume_pass"]=json!(reply.text.contains(&nonce));report["resume_text"]=json!(reply.text);
        agent.shutdown().await?;
        anyhow::ensure!(report["queue_pass"]==true && report["resume_pass"]==true && report["streaming_pass"]==true,"queue/resume/streaming failed");
        anyhow::ensure!(report["compact_completed"]==true && report["compact_native_completed"]==true && report["compact_memory_pass"]==true,"native compact lifecycle/memory check failed");
        if report["capabilities"]["steer"]==true && std::env::var_os("ACP_SKIP_STEER").is_none(){anyhow::ensure!(report["steer_pass"]==true,"steer failed");}
        Ok(())
    }.await;
    report["stage"] = json!(if run.is_ok() { "done" } else { "failed" });
    report["status"] = json!(if run.is_ok() { "passed" } else { "failed" });
    report["error"] = json!(run.as_ref().err().map(ToString::to_string));
    std::fs::write(&destination, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}",
        json!({"agent":label,"status":report["status"],"queue":report["queue_pass"],"resume":report["resume_pass"],"steer":report["steer_pass"],"steer_status":report["steer_status"],"compact_completed":report["compact_completed"],"compact_memory":report["compact_memory_pass"],"error":report["error"],"report":destination})
    );
    run
}
