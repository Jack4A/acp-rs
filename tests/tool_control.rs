use acp_rs::{
    AfterToolDecision, Agent, AgentBuilder, BeforeToolDecision, Error, ToolHooks, ToolPhase,
};
use serde_json::json;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn peer() -> AgentBuilder {
    Agent::command("python3").arg(format!(
        "{}/tests/support/tool_agent.py",
        env!("CARGO_MANIFEST_DIR")
    ))
}

#[tokio::test]
async fn decisions_run_in_order_and_denied_calls_have_no_side_effects() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("executed");
    let agent = peer()
        .env("TOOL_LOG", log.to_string_lossy())
        .redact_tools(true)
        .before_tool(|mut t| async move {
            assert_eq!(t.name, "echo");
            assert!(t.output.is_null());
            match t.input["text"].as_str().unwrap() {
                "deny" => Ok(BeforeToolDecision::Deny {
                    reason: "blocked".into(),
                }),
                "replace" => {
                    t.input.insert("text".into(), json!("changed"));
                    Ok(BeforeToolDecision::ReplaceInput { input: t.input })
                }
                _ => Ok(BeforeToolDecision::Continue),
            }
        })
        .after_tool(|t| async move {
            if t.input["text"] == "changed" {
                assert_eq!(t.output, "echo:changed");
                Ok(AfterToolDecision::ReplaceOutput {
                    output: json!("filtered"),
                })
            } else {
                Ok(AfterToolDecision::Continue)
            }
        })
        .spawn()
        .await?;
    assert!(agent.capabilities().tool_interception && agent.capabilities().tool_output_replacement);
    let session = agent.session(".").await?;
    assert_eq!(session.prompt("deny").await?.text, "denied:blocked");
    assert!(!log.exists());
    assert_eq!(session.prompt("replace").await?.text, "filtered");
    assert_eq!(session.prompt("plain").await?.text, "echo:plain");
    assert_eq!(std::fs::read_to_string(log)?, "echo:changed\necho:plain\n");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn unsupported_phase_rejected_at_startup() {
    let result = peer()
        .env("BEFORE_ONLY", "1")
        .after_tool(|_| async { Ok(AfterToolDecision::Continue) })
        .spawn()
        .await;
    assert!(matches!(result, Err(Error::Unsupported(s)) if s.contains("after_tool")));
}

#[tokio::test]
async fn errors_timeout_stale_and_cancelled_requests_never_run_the_tool() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("executed");
    let agent = peer()
        .env("TOOL_LOG", log.to_string_lossy())
        .tool_hook_limits(80, 1)?
        .before_tool(|t| async move {
            match t.input["text"].as_str().unwrap() {
                "panic" => panic!("test callback panic"),
                "error" => Err(Error::Io("private error".into())),
                "timeout" | "remote-cancel" => std::future::pending().await,
                _ => Ok(BeforeToolDecision::Continue),
            }
        })
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    for text in ["panic", "error", "timeout", "stale", "remote-cancel"] {
        let reply = tokio::time::timeout(Duration::from_secs(2), session.prompt(text)).await??;
        assert!(reply.text.starts_with("denied:") && !reply.text.contains("private"));
    }
    assert!(!log.exists());
    assert_eq!(session.prompt("next").await?.text, "echo:next");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn cancellation_releases_callback_without_blocking_other_sessions() -> anyhow::Result<()> {
    let entered = Arc::new(tokio::sync::Notify::new());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
    let agent = peer()
        .before_tool({
            let entered = entered.clone();
            move |t| {
                let entered = entered.clone();
                let tx = tx.clone();
                async move {
                    if t.input["text"] == "hold" {
                        let _guard = tx.reserve().await.unwrap();
                        entered.notify_one();
                        std::future::pending::<()>().await;
                    }
                    Ok(BeforeToolDecision::Continue)
                }
            }
        })
        .spawn()
        .await?;
    let a = agent.session(".").await?;
    let b = agent.session(".").await?;
    let turn = a.start("hold").await?;
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    assert_eq!(b.prompt("parallel").await?.text, "echo:parallel");
    turn.cancel().await?;
    turn.result().await?;
    rx.close();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await?
            .is_none()
    );
    assert_eq!(a.prompt("next").await?.text, "echo:next");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn named_subscription_can_be_removed_between_turns() -> anyhow::Result<()> {
    let hooks = ToolHooks::default();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let unsubscribe = hooks.on(ToolPhase::Finished, Some("read_file"), {
        let calls = calls.clone();
        move |record| {
            let calls = calls.clone();
            async move {
                calls.lock().unwrap().push(record.tool_call_id.to_string());
            }
        }
    });
    let agent = Agent::command("python3")
        .arg(format!(
            "{}/tests/support/agent.py",
            env!("CARGO_MANIFEST_DIR")
        ))
        .tool_hooks(hooks)
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    session.prompt("tools").await?;
    unsubscribe();
    session.prompt("tools").await?;
    assert_eq!(*calls.lock().unwrap(), ["a"]);
    agent.shutdown().await?;
    Ok(())
}
