use acp_rs::{Agent, Error, Model, Provider};
fn builder() -> acp_rs::AgentBuilder {
    Agent::command("python3").arg(format!(
        "{}/tests/support/agent.py",
        env!("CARGO_MANIFEST_DIR")
    ))
}
#[tokio::test]
async fn failed_session_configuration_closes_the_native_session() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("lifecycle");
    for (model, effort) in [("missing", "low"), ("one", "invalid")] {
        let agent = builder()
            .env("ACP_TEST_SETTINGS", "1")
            .env("ACP_TEST_LIFECYCLE_FILE", log.display().to_string())
            .model(model)
            .thinking_effort(effort)
            .spawn()
            .await?;
        for _ in 0..3 {
            assert!(matches!(
                agent.session(".").await,
                Err(Error::UnknownModel(_)) | Err(Error::Unsupported(_))
            ));
        }
        agent.shutdown().await?;
    }
    let entries = std::fs::read_to_string(log)?;
    assert_eq!(
        entries
            .lines()
            .filter(|line| line.starts_with("new:"))
            .count(),
        6
    );
    assert_eq!(
        entries
            .lines()
            .filter(|line| line.starts_with("close:"))
            .count(),
        6
    );
    Ok(())
}

#[tokio::test]
async fn failed_resume_configuration_closes_without_deleting_history() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let log = temp.path().join("lifecycle");
    let agent = builder()
        .env("ACP_TEST_SETTINGS", "1")
        .env("ACP_TEST_LIFECYCLE_FILE", log.display().to_string())
        .spawn()
        .await?;
    let session = agent.session(".").await?;
    session.prompt("remember retained history").await?;
    let id = session.id().clone();
    drop(session);
    assert!(matches!(
        agent
            .resume_with_options(
                id.clone(),
                acp_rs::SessionOptions::new(".").model("missing")
            )
            .await,
        Err(Error::UnknownModel(_))
    ));
    let session = agent.resume(id, ".").await?;
    assert_eq!(session.prompt("recall").await?.text, "retained history");
    assert_eq!(
        std::fs::read_to_string(log)?
            .lines()
            .filter(|line| line.starts_with("close:"))
            .count(),
        1
    );
    agent.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn live_selectors_defaults_aliases_and_busy() -> anyhow::Result<()> {
    let agent = builder()
        .env("ACP_TEST_SETTINGS", "grouped")
        .model("two")
        .thinking_effort("high")
        .approval_mode("auto")
        .mode("plan")
        .spawn()
        .await?;
    let s = agent.session(".").await?;
    assert_eq!(s.model()?, "two");
    assert_eq!(s.models()?.models[0].group.as_deref(), Some("Provider"));
    assert_eq!(s.settings().thinking_effort.unwrap().current, "high");
    assert_eq!(s.settings().approval_mode.unwrap().current, "agent");
    assert_eq!(s.settings().mode.unwrap().current, "plan");
    s.set_mode("build").await?;
    assert_eq!(s.settings().mode.unwrap().current, "default");
    s.set_approval_mode("yolo").await?;
    assert_eq!(
        s.settings().approval_mode.unwrap().current,
        "agent-full-access"
    );
    s.set_approval_mode("ask").await?;
    s.set_model("one").await?;
    assert_eq!(s.model()?, "one");
    assert!(matches!(
        s.set_model("missing").await,
        Err(Error::UnknownModel(_))
    ));
    assert!(matches!(
        s.set_thinking_effort("ultra").await,
        Err(Error::Unsupported(_))
    ));
    assert_eq!(s.settings().thinking_effort.unwrap().current, "high");
    let t = s.start("wait").await?;
    assert!(matches!(s.set_model("two").await, Err(Error::Busy)));
    assert!(matches!(s.set_mode("plan").await, Err(Error::Busy)));
    assert!(matches!(
        s.set_approval_mode("yolo").await,
        Err(Error::Busy)
    ));
    t.cancel().await?;
    t.result().await?;
    assert_eq!(s.model()?, "one");
    agent.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn absence_and_refusal_are_errors() -> anyhow::Result<()> {
    let a = builder().spawn().await?;
    let s = a.session(".").await?;
    assert!(matches!(s.models(), Err(Error::Unsupported(_))));
    assert!(matches!(
        s.set_approval_mode("yolo").await,
        Err(Error::Unsupported(_))
    ));
    a.shutdown().await?;
    let a = builder()
        .env("ACP_TEST_SETTINGS", "1")
        .env("ACP_TEST_REFUSE_MODEL", "1")
        .spawn()
        .await?;
    let s = a.session(".").await?;
    assert!(matches!(
        s.set_model("two").await,
        Err(Error::Unsupported(_))
    ));
    assert_eq!(s.model()?, "one");
    a.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn unsupported_registration_and_protocol_fail_before_spawn() {
    assert!(matches!(
        builder().add_model(Model::new("custom")).spawn().await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        Agent::codex()
            .executable("never-run-this")
            .provider(Provider::chat_completions("https://example.com/v1"))
            .spawn()
            .await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        Agent::opencode()
            .executable("never-run-this")
            .add_model(Model::new("a"))
            .add_model(Model::new("a"))
            .spawn()
            .await,
        Err(Error::InvalidConfig(_))
    ));
    let secret = "DO_NOT_EXPOSE_THIS_KEY";
    assert!(
        !format!(
            "{:?}",
            Provider::responses("https://example.com").api_key(secret)
        )
        .contains(secret)
    );
}
#[tokio::test]
async fn asynchronous_selection_confirmation_preserves_order_and_busy() -> anyhow::Result<()> {
    for timing in ["before", "after"] {
        let agent = builder()
            .env("ACP_TEST_SETTINGS", "1")
            .env("ACP_TEST_CONFIG_NOTIFY", timing)
            .spawn()
            .await?;
        let session = agent.session(".").await?;
        let change = {
            let session = session.clone();
            tokio::spawn(async move { session.set_model("two").await })
        };
        if timing == "after" {
            tokio::time::timeout(std::time::Duration::from_secs(1), async {
                while session.state() != acp_rs::SessionStatus::Updating {
                    tokio::task::yield_now().await;
                }
            })
            .await?;
            assert!(matches!(
                session.start("must wait for selection").await,
                Err(Error::Busy)
            ));
        }
        change.await??;
        assert_eq!(session.model()?, "two");
        session.set_thinking_effort("high").await?;
        assert_eq!(session.settings().thinking_effort.unwrap().current, "high");
        assert_eq!(session.prompt("ready").await?.text, "ready");
        agent.shutdown().await?;
    }
    Ok(())
}
#[tokio::test]
async fn session_model_override_is_explicit_and_defaults_do_not_override_resume()
-> anyhow::Result<()> {
    let a = builder()
        .env("ACP_TEST_SETTINGS", "1")
        .model("two")
        .spawn()
        .await?;
    let s = a
        .session_with(acp_rs::SessionOptions::new(".").model("one"))
        .await?;
    let id = s.id().clone();
    assert_eq!(s.model()?, "one");
    drop(s);
    let s = a.resume(id.clone(), ".").await?;
    assert_eq!(s.model()?, "one");
    drop(s);
    let s = a
        .resume_with_options(id, acp_rs::SessionOptions::new(".").model("two"))
        .await?;
    assert_eq!(s.model()?, "two");
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn build_does_not_clear_an_existing_approval_mode() -> anyhow::Result<()> {
    let a = builder().env("ACP_TEST_SETTINGS", "claude").spawn().await?;
    let s = a.session(".").await?;
    s.set_approval_mode("yolo").await?;
    s.set_mode("build").await?;
    assert_eq!(
        s.settings().approval_mode.unwrap().current,
        "bypassPermissions"
    );
    s.set_mode("plan").await?;
    s.set_mode("build").await?;
    assert_eq!(s.settings().approval_mode.unwrap().current, "default");
    a.shutdown().await?;
    assert!(matches!(
        Agent::claude()
            .mode("plan")
            .approval_mode("yolo")
            .spawn()
            .await,
        Err(Error::InvalidConfig(_))
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn new_opencode_session_waits_for_the_selected_provider() -> anyhow::Result<()> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("opencode");
    fs::write(
        &file,
        format!(
            "#!/bin/sh\nexec python3 \"{}/tests/support/agent.py\"\n",
            env!("CARGO_MANIFEST_DIR")
        ),
    )?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
    let agent = Agent::opencode()
        .executable(file)
        .env("HOME", tmp.path().to_string_lossy())
        .env("ACP_TEST_SETTINGS", "late-provider")
        .add_model(Model::new("small"))
        .provider(Provider::chat_completions("http://127.0.0.1:1/v1").api_key("fixture"))
        .model("small")
        .offline(true)
        .spawn()
        .await?;
    let session = agent.session(tmp.path()).await?;
    assert_eq!(session.model()?, "sdk/small");
    agent.shutdown().await?;
    Ok(())
}
