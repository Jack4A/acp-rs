use acp_rs::{Agent, Error, TurnOutcome, schema::StopReason};
use std::time::Duration;
fn builder() -> acp_rs::AgentBuilder {
    Agent::command("python3").arg(format!(
        "{}/tests/support/agent.py",
        env!("CARGO_MANIFEST_DIR")
    ))
}
async fn wait_lifecycle(path: &std::path::Path, action: &str) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(path)
                .unwrap_or_default()
                .lines()
                .any(|line| line.starts_with(action))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn cancelled_session_factory_closes_unclaimed_native_session() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("lifecycle");
    let agent = builder()
        .env("ACP_TEST_LIFECYCLE_FILE", log.display().to_string())
        .env("ACP_TEST_SESSION_DELAY", "0.1")
        .spawn()
        .await?;
    let factory = {
        let agent = agent.clone();
        tokio::spawn(async move { agent.session(".").await })
    };
    wait_lifecycle(&log, "new:").await?;
    factory.abort();
    assert!(matches!(factory.await, Err(error) if error.is_cancelled()));
    wait_lifecycle(&log, "close:").await?;
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn close_can_retry_and_concurrent_callers_share_cleanup() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("lifecycle");
    let agent = builder()
        .env("ACP_TEST_LIFECYCLE_FILE", log.display().to_string())
        .env("ACP_TEST_CLOSE_FAILURES", "1")
        .env("ACP_TEST_CLOSE_DELAY", "0.1")
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    assert!(matches!(session.close().await, Err(Error::Rpc { .. })));
    assert_eq!(session.state(), acp_rs::SessionStatus::Idle);
    assert_eq!(session.prompt("still open").await?.text, "still open");
    let close = {
        let session = session.clone();
        tokio::spawn(async move { session.close().await })
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while session.state() != acp_rs::SessionStatus::Closing {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert!(matches!(
        session.start("must not run").await,
        Err(Error::Busy)
    ));
    close.abort();
    assert!(close.await.unwrap_err().is_cancelled());
    session.close().await?;
    session.close().await?;
    assert_eq!(session.state(), acp_rs::SessionStatus::Closed);
    let entries = std::fs::read_to_string(log)?;
    assert_eq!(
        entries
            .lines()
            .filter(|line| line.starts_with("close:"))
            .count(),
        2
    );
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn closing_active_session_cancels_turn_and_queued_work_once() -> anyhow::Result<()> {
    let agent = builder().spawn().await?;
    let session = agent.session(".").await?;
    let mut turn = session.start("wait").await?;
    while !turn
        .next_event()
        .await?
        .is_some_and(|event| event.tool_call().is_some())
    {}
    let queued = session.enqueue("must not run").await?;
    let (first, second) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(session.close(), session.close())
    })
    .await?;
    first?;
    second?;
    assert_eq!(
        turn.result().await?.stop_reason(),
        Some(&StopReason::Cancelled)
    );
    assert!(matches!(queued.result().await?, TurnOutcome::NotStarted(_)));
    assert_eq!(session.state(), acp_rs::SessionStatus::Closed);
    agent.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn resume_by_id_across_process_and_replay_before_response() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let store = temp.path().join("sessions.json").display().to_string();
    let a = builder().env("ACP_TEST_STORE", &store).spawn().await?;
    let s = a.session(temp.path()).await?;
    s.prompt("remember durable-nonce").await?;
    let id = s.id().clone();
    a.shutdown().await?;
    drop(s);
    drop(a);
    let a = builder().env("ACP_TEST_STORE", &store).spawn().await?;
    let s = a.resume(id.clone(), temp.path()).await?;
    assert_eq!(s.prompt("recall").await?.text, "durable-nonce");
    assert!(matches!(
        a.resume(id.clone(), temp.path()).await,
        Err(Error::Busy)
    ));
    drop(s);
    let mut history = Vec::new();
    let s = a.resume_with(id, temp.path(), |n| history.push(n)).await?;
    assert!(
        history
            .iter()
            .any(|n| serde_json::to_string(n).unwrap().contains("durable-nonce"))
    );
    assert_eq!(s.prompt("recall").await?.text, "durable-nonce");
    assert!(a.resume("missing", temp.path()).await.is_err());
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn steering_filters_input_and_rechecks_the_target_after_await() -> anyhow::Result<()> {
    use acp_rs::schema::ContentBlock;
    use std::sync::Arc;
    use tokio::sync::Notify;
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let agent = builder()
        .before_prompt({
            let entered = entered.clone();
            let release = release.clone();
            move |mut blocks| {
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    let ContentBlock::Text(text) = &mut blocks[0] else {
                        unreachable!()
                    };
                    match text.text.as_str() {
                        "deny" => return Err(Error::PromptRejected),
                        "delayed" => {
                            entered.notify_one();
                            release.notified().await;
                        }
                        "rewrite" => text.text = "filtered".into(),
                        _ => {}
                    }
                    Ok(blocks)
                }
            }
        })
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    let mut turn = session.start("wait").await?;
    while !turn
        .next_event()
        .await?
        .is_some_and(|e| e.tool_call().is_some())
    {}
    let queued = session.enqueue("next").await?;
    assert!(matches!(
        queued.steer("deny").await,
        Err(Error::NoActiveTurn)
    ));
    assert!(matches!(
        turn.steer("deny").await,
        Err(Error::PromptRejected)
    ));
    let delayed = tokio::spawn({
        let control = turn.control();
        async move { control.steer("delayed").await }
    });
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    turn.steer("rewrite").await?;
    let mut text = String::new();
    while let Some(event) = turn.next_event().await? {
        if let Some(chunk) = event.text() {
            text.push_str(chunk);
        }
    }
    assert_eq!(text, "filtered");
    queued.result().await?;
    release.notify_one();
    assert!(matches!(delayed.await?, Err(Error::NoActiveTurn)));
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn fifo_steer_and_targeted_cancel() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut active = s.start("wait").await?;
    while !active
        .next_event()
        .await?
        .is_some_and(|e| e.native().is_some())
    {}
    let mut b = s.enqueue("second").await?;
    let c = s.enqueue("third").await?;
    assert_eq!(s.queue(), vec![b.id(), c.id()]);
    c.cancel().await?;
    assert!(matches!(c.result().await?, TurnOutcome::NotStarted(_)));
    active.steer("steered").await?;
    let mut text = String::new();
    while let Some(e) = active.next_event().await? {
        if let Some(t) = e.text() {
            text.push_str(t)
        }
    }
    assert_eq!(text, "steered");
    assert_eq!(
        active.result().await?.stop_reason(),
        Some(&StopReason::EndTurn)
    );
    assert!(matches!(
        active.steer("stale").await,
        Err(Error::NoActiveTurn)
    ));
    active.cancel().await?; // Must never cancel B.
    let mut text = String::new();
    while let Some(e) = b.next_event().await? {
        if let Some(t) = e.text() {
            text.push_str(t)
        }
    }
    assert_eq!(text, "second");
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn cancel_does_not_run_followups_and_result_does_not_need_event_consumer()
-> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut t = s.start("wait").await?;
    while !t.next_event().await?.is_some_and(|e| e.native().is_some()) {}
    let q = s.enqueue("must not run").await?;
    t.cancel().await?;
    assert_eq!(
        t.result().await?.stop_reason(),
        Some(&StopReason::Cancelled)
    );
    assert!(matches!(q.result().await?, TurnOutcome::NotStarted(_)));
    s.start("flood").await?.result().await?;
    assert_eq!(s.prompt("still works").await?.text, "still works");
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn native_compact_preserves_memory_and_commands_arriving_before_new() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    assert!(s.commands().unwrap().iter().any(|c| c.name == "compact"));
    s.prompt("remember keep-me").await?;
    let mut t = s.compact().await?;
    let mut text = String::new();
    while let Some(e) = t.next_event().await? {
        if let Some(t) = e.text() {
            text.push_str(t);
        }
    }
    assert_eq!(text, "NATIVE_COMPACT_DONE");
    assert_eq!(s.prompt("recall").await?.text, "keep-me");
    s.close().await?;
    assert!(matches!(s.start("closed").await, Err(Error::Closed)));
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn overflow_cannot_be_mistaken_for_complete_text() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut t = s.start("flood").await?;
    tokio::time::timeout(Duration::from_secs(3), t.result()).await??;
    assert!(matches!(t.next_event().await, Err(Error::Lagged(_))));
    assert!(t.result().await.is_ok());
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn ready_reads_preserve_order_and_finish_without_waiting_again() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut turn = s.start("burst").await?;
    turn.result().await?;
    let mut texts = Vec::new();
    let mut sequence = 0;
    while let Some(event) = turn.try_next_event()? {
        assert!(event.sequence > sequence);
        sequence = event.sequence;
        if let Some(text) = event.text() {
            texts.push(text.to_string());
        }
    }
    let mut expected: Vec<_> = (0..120).map(|i| i.to_string()).collect();
    expected.push("burst".into());
    assert_eq!(texts, expected);
    assert!(turn.next_event().await?.is_none());
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn immediate_cancellation_is_ordered_after_prompt_submission() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    for _ in 0..30 {
        let t = s.start("wait").await?;
        t.cancel().await?;
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), t.result())
                .await??
                .stop_reason(),
            Some(&StopReason::Cancelled)
        );
    }
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn asynchronous_question_callback_and_pending_permission_cancellation() -> anyhow::Result<()>
{
    use acp_rs::schema::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let a = builder()
        .on_elicitation(|_| async { CreateElicitationResponse::new(ElicitationAction::Cancel) })
        .spawn()
        .await?;
    assert_eq!(
        a.session(".").await?.prompt("question").await?.text,
        "denied"
    );
    a.shutdown().await?;
    let dropped = Arc::new(AtomicBool::new(false));
    let flag = dropped.clone();
    let entered = Arc::new(tokio::sync::Notify::new());
    let signal = entered.clone();
    let a = builder()
        .on_permission(move |_| {
            let flag = flag.clone();
            let signal = signal.clone();
            async move {
                struct Guard(Arc<AtomicBool>);
                impl Drop for Guard {
                    fn drop(&mut self) {
                        self.0.store(true, Ordering::Release);
                    }
                }
                let _guard = Guard(flag);
                signal.notify_one();
                std::future::pending().await
            }
        })
        .spawn()
        .await?;
    let s = a.session(".").await?;
    let t = s.start("permission").await?;
    tokio::time::timeout(Duration::from_secs(2), entered.notified()).await?;
    let q = s.enqueue("must not run after cancel").await?;
    t.cancel().await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), t.result())
            .await??
            .stop_reason(),
        Some(&StopReason::Cancelled)
    );
    assert!(matches!(q.result().await?, TurnOutcome::NotStarted(_)));
    tokio::time::timeout(Duration::from_secs(2), async {
        while !dropped.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert_eq!(s.prompt("usable").await?.text, "usable");
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn tool_history_and_observers_are_scoped_to_the_turn() -> anyhow::Result<()> {
    use acp_rs::{ToolEvent, schema::ToolCallStatus};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let agent = builder()
        .on_tool(move |event| {
            let tx = tx.clone();
            async move {
                let (phase, call) = match event {
                    ToolEvent::Started(call) => ("start", call),
                    ToolEvent::Finished(call) => ("finish", call),
                };
                tx.send((phase, call.tool_call_id.to_string())).unwrap();
            }
        })
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    let reply = session.prompt_with_tools("tools").await?;
    assert_eq!(reply.text, "done");
    assert_eq!(reply.tool_calls.len(), 2);
    let first = &reply.tool_calls[0];
    assert_eq!(first.name.as_deref(), Some("read_file"));
    assert_eq!(first.title.as_deref(), Some("Reading x"));
    assert!(first.content.is_empty());
    assert_eq!(first.input.as_ref().unwrap()["path"], "x");
    assert_eq!(first.output.as_ref().unwrap()["value"], 42);
    assert!(first.duration_ms.is_some());
    assert_eq!(reply.tool_calls[1].status, Some(ToolCallStatus::Failed));
    for (phase, id) in [
        ("start", "a"),
        ("start", "b"),
        ("finish", "b"),
        ("finish", "a"),
    ] {
        assert_eq!(rx.try_recv()?, (phase, id.to_owned()));
    }
    assert!(rx.try_recv().is_err());
    let turn = session.start("wait").await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await?,
        Some(("start", "wait".to_owned()))
    );
    turn.cancel().await?;
    turn.result().await?;
    assert!(rx.try_recv().is_err());
    assert!(session.prompt("tools").await?.tool_calls.is_empty());
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn hook_errors_are_per_turn_and_independent_of_history() -> anyhow::Result<()> {
    assert!(builder().tool_hook_limits(0, 1).is_err());
    assert!(builder().tool_hook_limits(1, 0).is_err());
    let agent = builder()
        .tool_hook_limits(500, 8)?
        .on_tool_fallible(|_| async { Err("observer failed") })
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    let reply = session.prompt("tools").await?;
    assert_eq!(reply.hook_stats.failed, 4);
    assert!(reply.tool_calls.is_empty());
    assert_eq!(
        session.prompt("next").await?.hook_stats,
        acp_rs::HookStats::default()
    );
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn blocked_tool_hook_does_not_stall_stream_or_another_session() -> anyhow::Result<()> {
    use acp_rs::ToolEvent;
    use std::sync::Arc;
    use tokio::sync::Notify;

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let agent = builder()
        .on_tool({
            let entered = entered.clone();
            let release = release.clone();
            move |event| {
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    if let ToolEvent::Started(tool) = event
                        && tool.tool_call_id.0.as_ref() == "a"
                    {
                        entered.notify_one();
                        release.notified().await;
                    }
                }
            }
        })
        .spawn()
        .await?;
    let first = agent.session(".").await?;
    let other = agent.session(".").await?;
    let mut turn = first.start("tools").await?;
    // Keep the observer blocked for the whole check, below its five-second timeout.
    tokio::time::timeout(Duration::from_secs(3), async {
        entered.notified().await;
        let mut text = String::new();
        while let Some(event) = turn.next_event().await? {
            if let Some(chunk) = event.text() {
                text.push_str(chunk);
            }
        }
        assert_eq!(text, "done");
        let reply = other.prompt_with_tools("metadata").await?;
        assert_eq!(reply.tool_calls.len(), 1);
        assert_eq!(reply.tool_calls[0].session_id, *other.id());
        assert_eq!(reply.tool_calls[0].content[0]["type"], "diff");
        Ok::<_, Error>(())
    })
    .await??;
    release.notify_one();
    assert_eq!(
        turn.result().await?.stop_reason(),
        Some(&StopReason::EndTurn)
    );
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn lifecycle_distinguishes_queued_and_skipped_turns() -> anyhow::Result<()> {
    use acp_rs::LifecycleEvent::*;
    let agent = builder().spawn().await?;
    let mut stream = agent.lifecycle();
    let session = agent.session(".").await?;
    let mut active = session.start_with_tools("wait").await?;
    while !active
        .next_event()
        .await?
        .is_some_and(|e| e.tool_call().is_some())
    {}
    let queued = session.enqueue_with_tools("tools").await?;
    let skipped = session.enqueue_with_tools("tools").await?;
    skipped.cancel().await?;
    active.steer("continue").await?;
    queued.result().await?;
    assert_eq!(active.control().tool_calls().len(), 1);
    assert_eq!(queued.control().tool_calls().len(), 2);
    assert!(skipped.control().tool_calls().is_empty());
    session.close().await?;
    agent.shutdown().await?;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await? {
        events.push(event);
    }
    assert!(
        matches!(events.as_slice(), [
        AgentReady, SessionStarted {resumed:false,..}, TurnStarted{..}, TurnQueued{..}, TurnQueued{..},
        TurnSkipped{turn_id,..}, TurnFinished{..}, TurnStarted{..}, TurnFinished{..}, SessionClosed{..}, AgentClosed
    ] if turn_id == &skipped.control().id().to_string()),
        "{events:?}"
    );
    Ok(())
}

#[tokio::test]
async fn lifecycle_readers_surface_rpc_errors_and_lag_independently() -> anyhow::Result<()> {
    use acp_rs::LifecycleEvent::*;
    let agent = builder().spawn().await?;
    let session = agent.session(".").await?;
    let mut slow = agent.lifecycle();
    let mut fast = agent.lifecycle();
    assert!(matches!(slow.next().await?, Some(AgentReady)));
    assert!(matches!(fast.next().await?, Some(AgentReady)));
    for _ in 0..129 {
        assert!(matches!(
            session.prompt("rpc_error").await,
            Err(Error::Rpc { .. })
        ));
        assert!(matches!(fast.next().await?, Some(TurnStarted { .. })));
        assert!(matches!(
            fast.next().await?,
            Some(TurnError {
                error: Error::Rpc { code: -32603, .. },
                ..
            })
        ));
    }
    assert!(matches!(slow.next().await, Err(Error::Lagged(2))));
    assert!(matches!(slow.next().await?, Some(TurnStarted { .. })));
    agent.shutdown().await?;
    assert!(matches!(fast.next().await?, Some(AgentClosed)));
    assert!(fast.next().await?.is_none());
    Ok(())
}
