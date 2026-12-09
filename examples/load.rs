//! Resource probe: load MODE COUNT OUTPUT_DIRECTORY EXECUTABLE [ARG ...]
//! MODE is independent (one process/session) or shared (one process/many sessions).
use acp_rs::{Agent, Command, Session, schema::*};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Instant};
use tokio::{sync::Barrier, task::JoinSet, time::Duration};

fn phase(path: &Path, name: &str) -> Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, name)?;
    std::fs::rename(temporary, path)?;
    Ok(())
}

async fn prompt(
    session: Session,
    index: usize,
    round: usize,
    gate: Arc<Barrier>,
    round_start: Instant,
) -> Result<Value> {
    let nonce = format!("RESOURCE-SESSION-{index}-42");
    let input = if round == 1 {
        format!(
            "Remember this exact private code for our conversation: {nonce}. Reply only ACK and the code. Do not use any tools."
        )
    } else {
        "First write the exact code I asked you to remember. Then explain connection pooling and backpressure in approximately 250 English words. Do not use any tools.".to_owned()
    };
    gate.wait().await;
    let start = Instant::now();
    let mut first_text_ms = None;
    let mut chunks = 0;
    let mut text = String::new();
    let mut pending = Box::pin(session.prompt_with(input, |event| {
        if let SessionUpdate::AgentMessageChunk(chunk) = event.update
            && let ContentBlock::Text(content) = chunk.content
        {
            if !content.text.is_empty() {
                first_text_ms.get_or_insert(start.elapsed().as_millis());
            }
            chunks += 1;
            text.push_str(&content.text);
        }
    }));
    let timeout_seconds = std::env::var("LOAD_TIMEOUT_SECONDS")
        .unwrap_or_else(|_| "180".to_owned())
        .parse()?;
    let response =
        match tokio::time::timeout(Duration::from_secs(timeout_seconds), &mut pending).await {
            Ok(result) => result,
            Err(_) => {
                let _ = session.cancel().await;
                let _ = tokio::time::timeout(Duration::from_secs(10), &mut pending).await;
                drop(pending);
                return Ok(
                    json!({"index":index,"round":round,"session_id":session.id(),
                "elapsed_ms":start.elapsed().as_millis(),"first_text_ms":first_text_ms,
                "text_chunks":chunks,"output_bytes":text.len(),"passed":false,
                "error":format!("prompt exceeded {timeout_seconds}s; cancellation requested")}),
                );
            }
        };
    // Release the callback's mutable borrows before constructing the report.
    drop(pending);
    let remembered = text.contains(&nonce);
    let stop_reason = response.as_ref().ok().map(|r| &r.stop_reason);
    Ok(json!({
        "index":index,"round":round,"session_id":session.id(),
        "elapsed_ms":start.elapsed().as_millis(),"first_text_ms":first_text_ms,
        "text_chunks":chunks,"output_bytes":text.len(),"remembered":remembered,
        "started_at_round_ms":start.duration_since(round_start).as_millis(),
        "finished_at_round_ms":round_start.elapsed().as_millis(),
        "stop_reason":stop_reason,"error":response.as_ref().err().map(ToString::to_string),
        "passed":remembered && stop_reason == Some(&StopReason::EndTurn)
    }))
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().context("missing mode")?;
    anyhow::ensure!(mode == "independent" || mode == "shared", "invalid mode");
    let count: usize = args.next().context("missing session count")?.parse()?;
    anyhow::ensure!(count > 0, "session count must be positive");
    let output = std::path::PathBuf::from(args.next().context("missing output directory")?);
    std::fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    let phase_path = output.join("phase.txt");
    let command = Command::new(args.next().context("missing executable")?).args(args);
    phase(&phase_path, "startup")?;
    let started = Instant::now();
    let mut agents = Vec::new();
    let mut sessions = Vec::new();
    let mut records = Vec::new();
    let mut startups = Vec::new();
    let mut round_timings = Vec::new();
    let rounds: usize = std::env::var("LOAD_ROUNDS")
        .unwrap_or_else(|_| "2".to_owned())
        .parse()?;
    let idle: u64 = std::env::var("LOAD_IDLE_SECONDS")
        .unwrap_or_else(|_| "10".to_owned())
        .parse()?;
    let inter_round_idle: u64 = std::env::var("LOAD_INTER_ROUND_IDLE_SECONDS")
        .unwrap_or_else(|_| "0".to_owned())
        .parse()?;
    let run: Result<()> = async {
        let mut jobs = JoinSet::new();
        for index in 0..if mode == "shared" { 1 } else { count } {
            let command = command.clone();
            let workspace = output.join(format!("workspace-{index}"));
            std::fs::create_dir_all(&workspace)?;
            jobs.spawn(async move {
                let start = Instant::now();
                let agent = Agent::spawn(command, |_request| async {
                    RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
                })
                .await?;
                let session = agent.session(workspace).await?;
                Ok::<_, anyhow::Error>((agent, session, start.elapsed().as_millis()))
            });
        }
        while let Some(result) = jobs.join_next().await {
            let (agent, session, elapsed) = result??;
            startups.push(elapsed);
            agents.push(agent);
            sessions.push(session);
        }
        if mode == "shared" {
            let workspace = output.join("workspace-0");
            let mut jobs = JoinSet::new();
            for _ in 1..count {
                let agent = agents[0].clone();
                let workspace = workspace.clone();
                jobs.spawn(async move { agent.session(workspace).await });
            }
            while let Some(result) = jobs.join_next().await {
                sessions.push(result??);
            }
        }
        phase(&phase_path, "idle_before")?;
        let ready_ms = started.elapsed().as_millis();
        std::fs::write(
            output.join("progress.json"),
            serde_json::to_vec_pretty(
                &json!({"ready_ms":ready_ms,"session_count":sessions.len()}),
            )?,
        )?;
        tokio::time::sleep(Duration::from_secs(idle)).await;
        for round in 1..=rounds {
            phase(&phase_path, &format!("round_{round}"))?;
            let round_start = Instant::now();
            let gate = Arc::new(Barrier::new(sessions.len() + 1));
            let mut jobs = JoinSet::new();
            for (index, session) in sessions.iter().enumerate() {
                jobs.spawn(prompt(
                    session.clone(),
                    index,
                    round,
                    gate.clone(),
                    round_start,
                ));
            }
            gate.wait().await;
            while let Some(result) = jobs.join_next().await {
                records.push(result??);
                std::fs::write(
                    output.join("progress.json"),
                    serde_json::to_vec_pretty(
                        &json!({"ready_ms":ready_ms,"turns":records,"round_timings":round_timings}),
                    )?,
                )?;
            }
            round_timings.push(json!({"round":round,"wall_ms":round_start.elapsed().as_millis()}));
            if records.iter().any(|r| r["passed"] != true) {
                break;
            }
            if round < rounds && inter_round_idle > 0 {
                phase(&phase_path, "cooldown_between_rounds")?;
                tokio::time::sleep(Duration::from_secs(inter_round_idle)).await;
            }
        }
        phase(&phase_path, "idle_after")?;
        tokio::time::sleep(Duration::from_secs(idle)).await;
        anyhow::ensure!(
            records.iter().all(|r| r["passed"] == true),
            "a turn failed its memory/end_turn check"
        );
        Ok(())
    }
    .await;
    phase(&phase_path, "shutdown")?;
    sessions.clear();
    let mut shutdowns = Vec::new();
    let mut jobs = JoinSet::new();
    for agent in agents {
        jobs.spawn(async move { agent.shutdown().await });
    }
    while let Some(result) = jobs.join_next().await {
        shutdowns.push(format!("{:?}", result));
    }
    let report = json!({"mode":mode,"sessions":count,"processes_requested":if mode == "shared" {1}else{count},
        "elapsed_ms":started.elapsed().as_millis(),"startup_ms":startups,"turns":records,"round_timings":round_timings,
        "passed":run.is_ok(),"error":run.as_ref().err().map(|e|format!("{e:#}")),"shutdown_results":shutdowns});
    std::fs::write(
        output.join("agent.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    phase(&phase_path, "done")?;
    println!("{}", report);
    run
}
