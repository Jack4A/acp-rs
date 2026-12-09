//! Real model acceptance: models LABEL WORKSPACE EXECUTABLE [ARG ...].
//! Only tiny text turns; no tools or account configuration writes.
use acp_rs::{Agent, Model, Provider, SessionOptions};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args.next().context("missing agent label")?;
    let cwd = PathBuf::from(args.next().context("missing workspace")?).canonicalize()?;
    let executable = args.next().context("missing executable")?;
    let mut extra: Vec<_> = args.collect();
    if label == "opencode" && extra.first().is_some_and(|a| a == "acp") {
        extra.remove(0);
    }
    let mut builder = match label.as_str() {
        "codex" => Agent::codex(),
        "claude" => Agent::claude(),
        "opencode" => Agent::opencode(),
        _ => anyhow::bail!("unknown label"),
    }
    .executable(executable)
    .args(extra);
    let first = std::env::var("MODEL_TEST_FIRST")
        .context("set MODEL_TEST_FIRST to an available model ID")?;
    let second = std::env::var("MODEL_TEST_SECOND")
        .context("set MODEL_TEST_SECOND to another available model ID")?;
    if let Ok(url) = std::env::var("MODEL_TEST_BASE_URL") {
        let provider = match label.as_str() {
            "codex" => Provider::responses(url),
            "claude" => Provider::messages(url),
            _ => Provider::chat_completions(url),
        }
        .api_key_env("MODEL_TEST_API_KEY");
        builder = builder.provider(provider);
    }
    let builder = builder
        .add_model(Model::new(&first).name("Acceptance First"))
        .add_model(Model::new(&second).name("Acceptance Second"))
        .model(&first)
        .approval_mode("ask")
        .mode("build");
    let agent = builder.clone().spawn().await?;
    let mut saved = None;
    let check = async {
        let session = agent.session(&cwd).await?;
        let id = session.id().clone();
        let initial = session.models()?;
        if std::env::var_os("MODEL_TEST_CATALOG_ONLY").is_some() {
            ensure!(
                initial.models.iter().any(|m| m.id == second),
                "custom ID absent from native model catalog"
            );
            println!("native custom catalog verified");
            return Ok(());
        }
        let mut controls = json!({});
        if let Some(effort) = session.settings().thinking_effort {
            let selected = if effort.options.iter().any(|o| o.id == "high") {
                "high"
            } else {
                &effort.current
            };
            match session.set_thinking_effort(selected).await {
                Ok(()) => {
                    ensure!(session.settings().thinking_effort.unwrap().current == selected);
                    controls["thinking_effort"] = json!("pass");
                }
                Err(acp_rs::Error::Unsupported(e)) => {
                    controls["thinking_effort"] =
                        json!({"status":"unsupported_explicit","reason":e});
                }
                Err(e) => return Err(e.into()),
            }
            session.set_thinking_effort(&effort.current).await?;
        } else {
            controls["thinking_effort"] = json!("unsupported");
        }
        if let Some(mode) = session.settings().mode {
            session.set_mode("plan").await?;
            ensure!(session.settings().mode.unwrap().current == "plan");
            session.set_mode("build").await?;
            controls["plan_build"] = json!("pass");
            session.set_mode(mode.current).await?;
        }
        if let Some(approval) = session.settings().approval_mode {
            session.set_approval_mode("yolo").await?;
            ensure!(matches!(
                session.settings().approval_mode.unwrap().current.as_str(),
                "agent-full-access" | "bypassPermissions"
            ));
            // Restore before sending any prompt: this test never executes tools in YOLO mode.
            session.set_approval_mode(&approval.current).await?;
            controls["yolo_restore"] = json!("pass");
            let auto = session.set_approval_mode("auto").await;
            controls["auto"] = json!(match auto {
                Ok(()) => "pass",
                Err(acp_rs::Error::Unsupported(_)) => "model_or_agent_unsupported",
                Err(e) => return Err(e.into()),
            });
            session.set_approval_mode(&approval.current).await?;
        } else {
            ensure!(matches!(
                session.set_approval_mode("yolo").await,
                Err(acp_rs::Error::Unsupported(_))
            ));
            controls["approval_runtime"] = json!("unsupported_explicit");
        }
        ensure!(
            initial.models.iter().any(|m| m.name == "Acceptance Second"),
            "registered second model not advertised"
        );
        let started = Instant::now();
        let nonce = format!("MODEL_CONTEXT_{}", std::process::id());
        let reply = session.prompt(format!("Remember this exact marker for my next message: {nonce}. Reply only READY. Do not use tools.")).await?;
        ensure!(!reply.text.is_empty(), "first model produced no response");
        session.set_model(&second).await?;
        ensure!(session.id() == &id, "model switch replaced session");
        let selected = session.model()?;
        ensure!(
            selected == second || selected == format!("sdk/{second}"),
            "model mismatch: {selected}"
        );
        let reply = session.prompt("What exact marker did I ask you to remember? Reply with that marker only. Do not use tools.").await?;
        ensure!(
            reply.text.contains(&nonce),
            "context not retained: {}",
            reply.text
        );
        let bad = session.set_model("nonexistent-model-for-acceptance").await;
        ensure!(matches!(bad, Err(acp_rs::Error::UnknownModel(_))));
        ensure!(
            session.model()? == selected,
            "invalid switch changed current model"
        );
        // Builder default must not silently overwrite a resumed session's model.
        drop(session);
        let resumed = agent.resume(id.clone(), &cwd).await?;
        ensure!(resumed.model()? == selected, "resume reset selected model");
        drop(resumed);
        saved = Some((id, nonce, selected.clone()));
        let report = json!({"agent":label,"pass":true,"adapter_info":agent.info().agent_info,"initial_model":initial.current,
            "selected_model":selected,"same_session":true,"context_retained":true,
            "unknown_rejected":true,"resume_model_preserved":true,"elapsed_ms":started.elapsed().as_millis(),
            "registered_models_advertised":true,"models_count":initial.models.len(),
            "custom_provider":std::env::var_os("MODEL_TEST_BASE_URL").is_some(),"controls":controls});
        let path = std::env::var_os("MODEL_TEST_REPORT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("test-results")
                    .join(format!("models-{label}.json"))
            });
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
        println!("model switch/context/same-process resume verified; checking process restart");
        Ok::<_, anyhow::Error>(())
    };
    let result = tokio::time::timeout(Duration::from_secs(240), check).await;
    agent.shutdown().await?;
    drop(agent);
    result??;
    if let Some((id, nonce, selected)) = saved {
        // The first process and its temporary model configuration have now been dropped.
        let agent = builder.spawn().await?;
        let check = async {
            let session = if label == "codex" || label == "claude" {
                agent
                    .resume_with_options(id, SessionOptions::new(&cwd).model(&selected))
                    .await?
            } else {
                agent.resume(id, &cwd).await?
            };
            ensure!(
                session.model()? == selected,
                "process restart model mismatch: expected {selected}, reported {}",
                session.model()?
            );
            let reply=session.prompt("Repeat the exact MODEL_CONTEXT marker from this conversation. Reply with that marker only; no tools.").await?;
            ensure!(
                reply.text.contains(&nonce),
                "process restart lost conversation context"
            );
            Ok::<_, anyhow::Error>(())
        };
        let result = tokio::time::timeout(Duration::from_secs(120), check).await;
        agent.shutdown().await?;
        result??;
        let path = std::env::var_os("MODEL_TEST_REPORT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(format!("test-results/models-{label}.json")));
        let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        report["process_restart_resume"] = json!(true);
        report["process_restart_context_retained"] = json!(true);
        report["process_restart_model_selection"] =
            json!(if label == "codex" || label == "claude" {
                "explicit_session_option"
            } else {
                "native_saved_model"
            });
        println!("{report}");
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
        println!("process restart resume/context verified");
    }
    Ok(())
}
