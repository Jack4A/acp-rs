#![cfg(unix)]
use acp_rs::{Agent, PermissionDecision, schema::StopReason};
use std::{os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};
fn fixture(temp: &tempfile::TempDir) -> anyhow::Result<PathBuf> {
    let path = temp.path().join("native-fixture");
    std::fs::copy(
        format!("{}/tests/support/native.py", env!("CARGO_MANIFEST_DIR")),
        &path,
    )?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    Ok(path)
}
#[tokio::test]
async fn codex_mcp_failure_preserves_arguments_and_native_result() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let agent = Agent::codex()
        .executable(fixture(&temp)?)
        .env("NATIVE_FIXTURE", "codex")
        .spawn()
        .await?;
    let session = agent.session(temp.path()).await?;
    let reply =
        tokio::time::timeout(Duration::from_secs(5), session.prompt_with_tools("mcp")).await??;
    assert_eq!(reply.text, "file missing");
    assert_eq!(reply.tool_calls.len(), 1);
    let call = &reply.tool_calls[0];
    assert_eq!(call.tool_call_id.to_string(), "read-1");
    assert_eq!(call.name.as_deref(), Some("read_file"));
    assert_eq!(call.title.as_deref(), Some("read_file"));
    assert_eq!(call.input, Some(serde_json::json!({"path": "项目.md"})));
    assert_eq!(call.status, Some(acp_rs::schema::ToolCallStatus::Failed));
    assert_eq!(call.output.as_ref().unwrap()["error"]["message"], "missing");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn native_codex_routes_controls_history_and_permissions() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let program = fixture(&temp)?;
    let a = Agent::codex()
        .executable(program)
        .env("NATIVE_FIXTURE", "codex")
        .on_permission(|_| async { PermissionDecision::AllowOnce })
        .spawn()
        .await?;
    let s = a.session(temp.path()).await?;
    assert_eq!(s.prompt("hello").await?.text, "hello");
    s.set_thinking_effort("high").await?;
    assert_eq!(s.prompt("permission").await?.text, "allowed");
    let mut t = s.start("wait").await?;
    while !t
        .next_event()
        .await?
        .is_some_and(|e| e.tool_call().is_some())
    {}
    t.steer("steered").await?;
    assert_eq!(t.result().await?.stop_reason(), Some(&StopReason::EndTurn));
    let id = s.id().clone();
    drop(t);
    drop(s);
    let mut history = vec![];
    let s = a.resume_with(id, temp.path(), |e| history.push(e)).await?;
    assert!(
        history
            .iter()
            .any(|e| serde_json::to_string(e).unwrap().contains("HISTORY_MARKER"))
    );
    assert_eq!(s.prompt("continued").await?.text, "continued");
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
#[ignore = "requires Node and a cached official Claude Agent SDK; run with --include-ignored"]
async fn native_claude_independent_processes_cancel_and_reap() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let program = fixture(&temp)?;
    let pids = temp.path().join("pids");
    let a = Agent::claude()
        .executable(program)
        .env("CLAUDE_CONFIG_DIR", temp.path().to_string_lossy())
        .env("NATIVE_PID_FILE", pids.to_string_lossy())
        .env("NATIVE_FIXTURE", "claude")
        .on_permission(|_| async { PermissionDecision::RejectOnce })
        .spawn()
        .await?;
    let s = a.session(temp.path()).await?;
    let other = a.session(temp.path()).await?;
    assert_ne!(s.id(), other.id());
    assert_eq!(s.prompt("permission").await?.text, "denied");
    let mut active = s.start("wait").await?;
    while !active
        .next_event()
        .await?
        .is_some_and(|e| e.tool_call().is_some())
    {}
    assert_eq!(other.prompt("independent").await?.text, "independent");
    active.cancel().await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), active.result())
            .await??
            .stop_reason(),
        Some(&StopReason::Cancelled)
    );
    let reply = other.prompt("streamed").await?;
    assert_eq!(reply.text, "streamed");
    a.shutdown().await?;
    let values = std::fs::read_to_string(pids)?;
    assert_eq!(values.lines().count(), 2);
    for pid in values.lines() {
        let pid: i32 = pid.parse()?;
        assert_eq!(
            unsafe { libc::kill(pid, 0) },
            -1,
            "native process was not reaped"
        );
    }
    Ok(())
}
