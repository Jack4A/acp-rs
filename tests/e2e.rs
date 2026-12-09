use acp_rs::{Agent, Command, Error, schema::*};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn fixture() -> Command {
    Command::new("python3").arg(format!(
        "{}/tests/support/agent.py",
        env!("CARGO_MANIFEST_DIR")
    ))
}
fn decision(request: RequestPermissionRequest, allow: bool) -> RequestPermissionResponse {
    let kind = if allow {
        PermissionOptionKind::AllowOnce
    } else {
        PermissionOptionKind::RejectOnce
    };
    RequestPermissionResponse::new(
        request
            .options
            .iter()
            .find(|o| o.kind == kind)
            .map(|o| {
                RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                    o.option_id.clone(),
                ))
            })
            .unwrap_or(RequestPermissionOutcome::Cancelled),
    )
}
fn text(event: SessionNotification) -> String {
    if let SessionUpdate::AgentMessageChunk(chunk) = event.update
        && let ContentBlock::Text(chunk) = chunk.content
    {
        return chunk.text;
    }
    String::new()
}

#[tokio::test]
async fn multi_turn_sessions_are_isolated() -> anyhow::Result<()> {
    let agent = Agent::spawn(fixture(), |r| async { decision(r, false) }).await?;
    let cwd = std::env::current_dir()?;
    let first = agent.session(cwd.clone()).await?;
    let second = agent.session(cwd).await?;
    first.prompt("remember alpha").await?;
    second.prompt("remember beta").await?;
    let (mut a, mut b) = (String::new(), String::new());
    let (one, two) = tokio::join!(
        first.prompt_with("recall", |e| a.push_str(&text(e))),
        second.prompt_with("recall", |e| b.push_str(&text(e)))
    );
    one?;
    two?;
    assert_eq!(a, "alpha");
    assert_eq!(b, "beta");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn permissions_reach_the_original_request() -> anyhow::Result<()> {
    let policy = Arc::new(AtomicBool::new(false));
    let handler = policy.clone();
    let agent = Agent::spawn(fixture(), move |r| {
        let allow = handler.load(Ordering::Acquire);
        async move { decision(r, allow) }
    })
    .await?;
    let session = agent.session(std::env::current_dir()?).await?;
    let mut output = String::new();
    session
        .prompt_with("permission", |e| output.push_str(&text(e)))
        .await?;
    assert_eq!(output, "denied");
    output.clear();
    policy.store(true, Ordering::Release);
    session
        .prompt_with("permission", |e| output.push_str(&text(e)))
        .await?;
    assert_eq!(output, "allowed");
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn busy_and_cancellation_do_not_block_dispatch() -> anyhow::Result<()> {
    let agent = Agent::spawn(fixture(), |r| async { decision(r, false) }).await?;
    let session = agent.session(std::env::current_dir()?).await?;
    let mut events = session.events();
    let runner = session.clone();
    let task = tokio::spawn(async move { runner.prompt("wait").await });
    tokio::time::timeout(Duration::from_secs(3), events.next()).await??;
    assert!(matches!(session.prompt("other").await, Err(Error::Busy)));
    session.cancel().await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), task)
            .await???
            .stop_reason,
        StopReason::Cancelled
    );
    session.prompt("works after cancellation").await?;
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn dropped_waiter_does_not_release_busy_early() -> anyhow::Result<()> {
    let agent = Agent::spawn(fixture(), |r| async { decision(r, false) }).await?;
    let session = agent.session(std::env::current_dir()?).await?;
    let mut events = session.events();
    let runner = session.clone();
    let task = tokio::spawn(async move { runner.prompt("wait").await });
    tokio::time::timeout(Duration::from_secs(3), events.next()).await??;
    task.abort();
    let _ = task.await;
    assert!(matches!(session.prompt("other").await, Err(Error::Busy)));
    session.cancel().await?;
    // Wait for the separately-owned protocol request to settle.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match session.prompt("next").await {
                Err(Error::Busy) => tokio::task::yield_now().await,
                result => {
                    result?;
                    return Ok::<_, Error>(());
                }
            }
        }
    })
    .await??;
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn overflow_is_reported_and_unicode_stderr_is_safe() -> anyhow::Result<()> {
    let agent = Agent::spawn(fixture(), |r| async { decision(r, false) }).await?;
    let session = agent.session(std::env::current_dir()?).await?;
    let mut events = session.events();
    session.start("flood").await?.result().await?;
    assert!(matches!(events.next().await, Err(Error::Lagged(_))));
    session.prompt("stderr").await?;
    agent.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn process_crash_fails_pending_prompt() -> anyhow::Result<()> {
    let agent = Agent::spawn(fixture(), |r| async { decision(r, false) }).await?;
    let session = agent.session(std::env::current_dir()?).await?;
    assert!(
        tokio::time::timeout(Duration::from_secs(3), session.prompt("crash"))
            .await?
            .is_err()
    );
    let _ = agent.shutdown().await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_initialization_does_not_leak_a_subprocess() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let pid_file = dir.path().join("starting.pid");
    let command = fixture()
        .env("ACP_TEST_PID_FILE", pid_file.to_str().unwrap())
        .env("ACP_TEST_STALL_INITIALIZE", "1");
    let startup = tokio::spawn(Agent::spawn(command, |r| async { decision(r, false) }));
    tokio::time::timeout(Duration::from_secs(3), async {
        while !pid_file.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let pid = std::fs::read_to_string(pid_file)?;
    startup.abort();
    let _ = startup.await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn shutdown_reaps_agent_and_terminates_its_process_group() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let pid_file = dir.path().join("agent.pid");
    let agent = Agent::spawn(
        fixture().env("ACP_TEST_PID_FILE", pid_file.to_str().unwrap()),
        |r| async { decision(r, false) },
    )
    .await?;
    let pid = std::fs::read_to_string(&pid_file)?;
    let session = agent.session(dir.path().to_path_buf()).await?;
    let mut child = String::new();
    session
        .prompt_with("child", |e| child.push_str(&text(e)))
        .await?;
    agent.shutdown().await?;
    let alive = |pid: &str| {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
    };
    tokio::time::timeout(Duration::from_secs(3), async {
        while alive(&pid) || alive(&child) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(1), session.events().next()).await?,
        Err(Error::Closed)
    ));
    Ok(())
}
