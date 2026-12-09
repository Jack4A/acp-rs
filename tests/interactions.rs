use acp_rs::{
    Agent, AgentBuilder, AuthenticationStatus, Error, Interaction, InteractionEvent,
    InteractionKind, InteractionResolution, InteractionResponse, PermissionDecision, SessionStatus,
    TurnStatus, schema::*,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
fn builder() -> AgentBuilder {
    Agent::command("python3").arg(format!(
        "{}/tests/support/agent.py",
        env!("CARGO_MANIFEST_DIR")
    ))
}
type Card = (Arc<Interaction>, oneshot::Sender<InteractionResponse>);
fn ui() -> (AgentBuilder, mpsc::Receiver<Card>) {
    let (tx, rx) = mpsc::channel(8);
    let builder = builder().on_interaction(move |request| {
        let tx = tx.clone();
        async move {
            let (reply, answer) = oneshot::channel();
            tx.send((request, reply)).await.unwrap();
            answer.await.unwrap()
        }
    });
    (builder, rx)
}
async fn card(rx: &mut mpsc::Receiver<Card>) -> Card {
    tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap()
}
async fn event(events: &mut acp_rs::InteractionEvents) -> InteractionEvent {
    tokio::time::timeout(Duration::from_secs(3), events.next())
        .await
        .unwrap()
        .unwrap()
}
fn answer() -> InteractionResponse {
    InteractionResponse::Elicitation(
        serde_json::from_value(serde_json::json!({"action":"accept","content":{"color":"blue"}}))
            .unwrap(),
    )
}
#[tokio::test]
async fn question_has_correlated_id_waiting_state_and_exactly_one_resolution() -> anyhow::Result<()>
{
    let (b, mut ui) = ui();
    let a = b.spawn().await?;
    let s = a.session(".").await?;
    let mut changes = a.interactions();
    let mut scoped = s.interactions();
    let mut turn = s.start("question").await?;
    let (request, reply) = card(&mut ui).await;
    assert!(request.kind.elicitation().is_some());
    assert_eq!(request.session_id.as_ref(), Some(s.id()));
    assert_eq!(request.turn_id, Some(turn.id()));
    assert_eq!(
        s.state(),
        SessionStatus::Waiting {
            turn_id: Some(turn.id()),
            interactions: 1
        }
    );
    assert_eq!(turn.state(), TurnStatus::Waiting { interactions: 1 });
    assert!(Arc::ptr_eq(&request, &s.pending_interactions()[0]));
    assert_eq!(
        event(&mut changes).await.interaction().unwrap().id,
        request.id
    );
    assert_eq!(
        event(&mut scoped).await.interaction().unwrap().id,
        request.id
    );
    reply.send(answer()).unwrap();
    let resolved = event(&mut changes).await;
    assert!(
        matches!(resolved,InteractionEvent::Resolved{interaction,resolution:InteractionResolution::Answered(_)} if interaction.id==request.id)
    );
    let mut text = String::new();
    let mut turn_resolutions = 0;
    while let Some(e) = turn.next_event().await? {
        if let Some(t) = e.text() {
            text.push_str(t);
        }
        if matches!(e.interaction(), Some(InteractionEvent::Resolved { .. })) {
            turn_resolutions += 1;
        }
    }
    assert_eq!(text, "answered:blue");
    assert_eq!(turn_resolutions, 1);
    assert!(s.pending_interactions().is_empty());
    assert_eq!(s.state(), SessionStatus::Idle);
    a.shutdown().await?;
    assert_eq!(s.state(), SessionStatus::Closed);
    Ok(())
}
#[tokio::test]
async fn cancelling_one_session_does_not_clear_another_sessions_card() -> anyhow::Result<()> {
    let (b, mut ui) = ui();
    let a = b.spawn().await?;
    let s = a.session(".").await?;
    let other = a.session(".").await?;
    let mut changes = a.interactions();
    let t = s.start("permission").await?;
    let (first, _reply) = card(&mut ui).await;
    let u = other.start("question").await?;
    let (second, reply) = card(&mut ui).await;
    assert_ne!(first.id, second.id);
    assert_eq!(a.pending_interactions().len(), 2);
    t.cancel().await?;
    t.result().await?;
    let pending = a.pending_interactions();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, second.id);
    reply.send(answer()).unwrap();
    u.result().await?;
    let mut cancelled = 0;
    let mut answered = 0;
    for _ in 0..4 {
        match event(&mut changes).await {
            InteractionEvent::Resolved {
                interaction,
                resolution: InteractionResolution::Cancelled,
            } => {
                assert_eq!(interaction.id, first.id);
                cancelled += 1;
            }
            InteractionEvent::Resolved {
                interaction,
                resolution: InteractionResolution::Answered(_),
            } => {
                assert_eq!(interaction.id, second.id);
                answered += 1;
            }
            _ => {}
        }
    }
    assert_eq!((cancelled, answered), (1, 1));
    assert!(a.pending_interactions().is_empty());
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn shutdown_clears_cards_before_return_and_stream_drains_before_closed() -> anyhow::Result<()>
{
    let (b, mut ui) = ui();
    let a = b.spawn().await?;
    let s = a.session(".").await?;
    let mut changes = a.interactions();
    let t = s.start("permission").await?;
    let (request, _reply) = card(&mut ui).await;
    a.shutdown().await?;
    assert!(a.pending_interactions().is_empty());
    assert_eq!(s.state(), SessionStatus::Closed);
    assert!(t.result().await.is_err());
    assert!(matches!(
        event(&mut changes).await,
        InteractionEvent::Requested(_)
    ));
    assert!(
        matches!(event(&mut changes).await,InteractionEvent::Resolved{interaction,resolution:InteractionResolution::Disconnected} if interaction.id==request.id)
    );
    assert!(matches!(changes.next().await, Err(Error::Closed)));
    Ok(())
}
#[tokio::test]
async fn remote_cancellation_and_native_completion_expire_pending_cards() -> anyhow::Result<()> {
    let a = builder()
        .on_interaction(|_| async { std::future::pending().await })
        .spawn()
        .await?;
    let s = a.session(".").await?;
    for input in ["permission_remote_cancel", "question_finish"] {
        let mut changes = s.interactions();
        let t = s.start(input).await?;
        tokio::time::timeout(Duration::from_secs(3), t.result()).await??;
        assert!(matches!(
            event(&mut changes).await,
            InteractionEvent::Requested(_)
        ));
        let resolved = event(&mut changes).await;
        assert!(if input == "question_finish" {
            matches!(
                resolved,
                InteractionEvent::Resolved {
                    resolution: InteractionResolution::Expired,
                    ..
                }
            )
        } else {
            matches!(
                resolved,
                InteractionEvent::Resolved {
                    resolution: InteractionResolution::Cancelled,
                    ..
                }
            )
        });
        assert!(s.pending_interactions().is_empty());
        assert_eq!(s.state(), SessionStatus::Idle);
    }
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn callback_panic_and_wrong_response_are_visible_failures_not_stuck_waiters()
-> anyhow::Result<()> {
    for panic in [true, false] {
        let a = builder()
            .on_interaction(move |_| async move {
                assert!(!panic, "intentional callback failure");
                answer() // Wrong response kind for a permission request.
            })
            .spawn()
            .await?;
        let s = a.session(".").await?;
        let mut changes = a.interactions();
        tokio::time::timeout(Duration::from_secs(3), s.prompt("permission")).await??;
        event(&mut changes).await;
        assert!(matches!(
            event(&mut changes).await,
            InteractionEvent::Resolved {
                resolution: InteractionResolution::Failed(_),
                ..
            }
        ));
        assert!(a.pending_interactions().is_empty());
        assert_eq!(s.state(), SessionStatus::Idle);
        a.shutdown().await?;
    }
    Ok(())
}
#[tokio::test]
async fn failed_transport_reports_closed_for_previously_idle_session() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let crashing = a.session(".").await?;
    assert_eq!(s.state(), SessionStatus::Idle);
    assert!(crashing.prompt("crash").await.is_err());
    assert_eq!(s.state(), SessionStatus::Closed);
    assert!(a.is_closed());
    let _ = a.shutdown().await;
    Ok(())
}
#[tokio::test]
async fn event_helpers_keep_native_payload_and_optional_usage() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    assert!(s.usage().is_none());
    assert!(s.plan().is_none());
    let mut t = s.start("metadata").await?;
    let mut seen = [false; 6];
    while let Some(e) = t.next_event().await? {
        if let Some(tool) = e.tool_call() {
            assert_eq!(tool.title, "Inspect code");
            seen[0] = true;
        }
        if let Some(update) = e.tool_update() {
            assert!(serde_json::to_string(update)?.contains("after"));
            seen[1] = true;
        }
        if let Some(plan) = e.plan() {
            assert_eq!(plan.entries.len(), 1);
            seen[2] = true;
        }
        if let Some(usage) = e.usage() {
            assert_eq!(usage.used, 53);
            assert_eq!(usage.size, 200);
            assert!(usage.cost.is_none());
            seen[3] = true;
        }
        if e.thought() == Some("Thinking") {
            seen[4] = true;
        }
        if let Some(notice) = e.notice() {
            assert_eq!(notice.title, "Fixture notice");
            seen[5] = true;
        }
    }
    t.result().await?;
    assert!(seen.iter().all(|v| *v));
    assert_eq!(s.usage().unwrap().used, 53);
    assert!(s.usage().unwrap().cost.is_none());
    assert_eq!(s.plan().unwrap().entries.len(), 1);
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn native_auto_compaction_updates_actual_state() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut t = s.start("auto_compact").await?;
    while !t
        .next_event()
        .await?
        .is_some_and(|e| e.compaction().is_some())
    {}
    assert_eq!(s.state(), SessionStatus::Compacting { turn_id: t.id() });
    assert_eq!(t.state(), TurnStatus::Compacting);
    t.cancel().await?;
    t.result().await?;
    assert_eq!(s.state(), SessionStatus::Idle);
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn auth_required_and_method_validation_are_explicit() -> anyhow::Result<()> {
    let a = builder().env("ACP_TEST_REQUIRE_AUTH", "1").spawn().await?;
    assert!(matches!(
        a.authentication(),
        AuthenticationStatus::Unverified
    ));
    assert_eq!(a.auth_methods().len(), 3);
    assert!(matches!(
        a.session(".").await,
        Err(Error::Rpc { code: -32000, .. })
    ));
    assert!(matches!(a.authentication(), AuthenticationStatus::Required));
    assert!(matches!(
        a.authenticate("unknown").await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        a.authenticate("terminal-login").await,
        Err(Error::Unsupported(_))
    ));
    a.authenticate("agent-login").await?;
    assert!(matches!(
        a.authentication(),
        AuthenticationStatus::Authenticated { .. }
    ));
    let s = a.session(".").await?;
    a.shutdown().await?;
    assert!(matches!(a.authentication(), AuthenticationStatus::Closed));
    assert_eq!(s.state(), SessionStatus::Closed);
    Ok(())
}
#[tokio::test]
async fn url_consent_is_not_auth_completion_and_dropped_waiter_keeps_lifecycle()
-> anyhow::Result<()> {
    let (b, mut ui) = ui();
    let a = b
        .allow_url_elicitation(true)
        .env("ACP_TEST_REQUIRE_AUTH", "1")
        .spawn()
        .await?;
    let mut changes = a.interactions();
    let mut auth = a.watch_authentication();
    let cloned = a.clone();
    let task = tokio::spawn(async move { cloned.authenticate("url-login").await });
    let (request, reply) = card(&mut ui).await;
    assert!(request.session_id.is_none() && request.turn_id.is_none());
    assert!(
        matches!(&request.kind,InteractionKind::Elicitation(r) if matches!(r.mode,ElicitationMode::Url(_)))
    );
    assert!(matches!(
        a.authentication(),
        AuthenticationStatus::Authenticating { .. }
    ));
    assert!(matches!(
        a.authenticate("agent-login").await,
        Err(Error::Busy)
    ));
    task.abort();
    let _ = task.await;
    reply
        .send(InteractionResponse::Elicitation(serde_json::from_value(
            serde_json::json!({"action":"accept"}),
        )?))
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                *auth.borrow_and_update(),
                AuthenticationStatus::Authenticated { .. }
            ) {
                break;
            }
            auth.changed().await.unwrap();
        }
    })
    .await?;
    assert!(matches!(
        event(&mut changes).await,
        InteractionEvent::Requested(_)
    ));
    assert!(matches!(
        event(&mut changes).await,
        InteractionEvent::Resolved {
            resolution: InteractionResolution::Answered(_),
            ..
        }
    ));
    assert!(matches!(
        event(&mut changes).await,
        InteractionEvent::ElicitationComplete(_)
    ));
    assert!(a.pending_interactions().is_empty());
    a.session(".").await?;
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn url_not_opted_in_is_rejected_without_invoking_ui() -> anyhow::Result<()> {
    let a = builder()
        .on_interaction(|_| async { panic!("unadvertised URL must not reach the UI") })
        .spawn()
        .await?;
    let mut changes = a.interactions();
    assert!(a.authenticate("url-login").await.is_err());
    event(&mut changes).await;
    assert!(matches!(
        event(&mut changes).await,
        InteractionEvent::Resolved {
            resolution: InteractionResolution::Failed(Error::Unsupported(_)),
            ..
        }
    ));
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn slow_interaction_observer_can_resync_from_snapshot() -> anyhow::Result<()> {
    let a = builder()
        .on_permission(|_| async { PermissionDecision::AllowOnce })
        .spawn()
        .await?;
    let s = a.session(".").await?;
    let mut changes = a.interactions();
    for _ in 0..150 {
        assert_eq!(s.prompt("permission").await?.text, "allowed");
    }
    assert!(matches!(changes.next().await, Err(Error::Lagged(_))));
    assert!(a.pending_interactions().is_empty());
    assert_eq!(s.state(), SessionStatus::Idle);
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn explicitly_async_question_remains_visible_without_claiming_agent_is_paused()
-> anyhow::Result<()> {
    let (b, mut ui) = ui();
    let a = b.spawn().await?;
    let s = a.session(".").await?;
    let t = s.start("question_async").await?;
    let (request, reply) = card(&mut ui).await;
    assert!(!request.blocking);
    assert_eq!(s.pending_interactions().len(), 1);
    assert_eq!(s.state(), SessionStatus::Running { turn_id: t.id() });
    assert_eq!(t.state(), TurnStatus::Submitted);
    reply.send(answer()).unwrap();
    t.result().await?;
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn late_summary_chunk_does_not_restart_a_completed_compaction() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    let mut t = s.start("completed_compact").await?;
    while !t
        .next_event()
        .await?
        .is_some_and(|e| e.compaction_summary().is_some())
    {}
    assert_eq!(s.state(), SessionStatus::Running { turn_id: t.id() });
    t.cancel().await?;
    t.result().await?;
    a.shutdown().await?;
    Ok(())
}
