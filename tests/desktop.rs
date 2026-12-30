#![cfg(unix)]
use acp_rs::{
    Agent, Error, Preference::*, ProbeLevel, ProbeOptions, Search, Source, schema::StopReason,
};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{sleep, timeout};

const WORK: &str = "QoderWork.app/Contents/Resources/bin/qodercli";
const CHAT: &str = "ChatGPT.app/Contents/Resources/codex-cli";
const CODEX: &str = "CodexCLI.app/Contents/MacOS/codex";

fn search(dir: &Path) -> Search {
    Search {
        application_dirs: Some(vec![dir.to_owned()]),
        path_dirs: Some(vec![]),
    }
}
fn executable(path: &Path, script: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
fn peer(path: &Path, before: &str) {
    executable(
        path,
        &format!(
            r#"
test "$*" = "--acp"
{before}
exec python3 "{}/tests/support/agent.py"
"#,
            env!("CARGO_MANIFEST_DIR")
        ),
    );
}
fn qoder(dir: &Path) -> PathBuf {
    dir.join(format!(
        "Qoder.app/Contents/Resources/app/resources/bin/{}_darwin/qodercli",
        std::env::consts::ARCH
    ))
}

#[tokio::test]
async fn passive_layouts_aliases_and_no_cross_product_fallback() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("应用 软件");
    let bin = dir.join("commands");
    let options = Search {
        application_dirs: Some(vec![dir.clone()]),
        path_dirs: Some(vec![bin.clone(), bin.clone()]),
    };
    assert!(options.clone().discover().await?.runtimes.is_empty());
    let log = dir.join("unexpected");
    let script = format!("echo launched >> '{}'", log.display());
    for name in ["codex", "qodercli", "cursor", "agent"] {
        executable(&bin.join(name), &script);
    }
    let cli = options.clone().discover().await?;
    assert_eq!(cli.runtimes.len(), 2);
    assert!(cli.select("chatgpt", DesktopOnly).is_err());
    assert_eq!(cli.select("chatgpt", PreferDesktop)?.source, Source::Path);
    assert!(cli.select("qoder-work", PreferDesktop).is_err());
    let wrapper = dir.join(CHAT).join("bin/codex");
    executable(&wrapper, &script);
    let broken = options.clone().discover().await?;
    assert_eq!(broken.issues[0].reason, "incompleteBundle");
    assert!(broken.select("chatgpt", DesktopOnly).is_err());
    let nested = dir.join(CHAT).join(CODEX);
    executable(&nested, &script);
    executable(&qoder(&dir), &script);
    executable(&dir.join(WORK), &script);
    let combined = options.clone().discover().await?;
    let selected = combined.select("chatgpt", PreferDesktop)?;
    assert!(selected.executable.ends_with("bin/codex"));
    assert_eq!(selected.protocol, "app-server");
    assert_eq!(
        combined
            .runtimes
            .iter()
            .map(|r| r.edition.as_str())
            .collect::<Vec<_>>(),
        ["chatgpt", "qoder", "qoder-work", "codex", "qoder"]
    );
    let aliases = dir.join("aliases");
    fs::create_dir(&aliases)?;
    symlink(dir.join(WORK), aliases.join("qodercli"))?;
    symlink(&nested, aliases.join("codex"))?;
    symlink(dir.join("Qoder.app"), aliases.join("Qoder.app"))?;
    let both = Search {
        application_dirs: Some(vec![dir.clone(), aliases.clone()]),
        path_dirs: Some(vec![aliases.clone()]),
    }
    .discover()
    .await?;
    assert_eq!(both.runtimes.len(), 3);
    let only_alias = Search {
        application_dirs: Some(vec![]),
        path_dirs: Some(vec![aliases.clone()]),
    }
    .discover()
    .await?;
    assert_eq!(
        only_alias.select("qoder-work", DesktopOnly)?.agent,
        "qoder-work"
    );
    assert!(only_alias.select("qoder", PreferDesktop).is_err());
    executable(&aliases.join(WORK), &script);
    let many = Search {
        application_dirs: Some(vec![dir.clone(), aliases]),
        path_dirs: Some(vec![]),
    }
    .discover()
    .await?;
    assert!(many.select("qoder-work", DesktopOnly).is_err());
    let prepared = selected.builder()?.prepare().await?;
    executable(&nested, "echo changed");
    assert!(matches!(
        prepared.spawn().await,
        Err(Error::InvalidConfig(_))
    ));
    assert!(matches!(
        selected.probe(ProbeOptions::new(ProbeLevel::Version)).await,
        Err(Error::InvalidConfig(_))
    ));
    fs::remove_file(&nested)?;
    assert!(
        options
            .discover()
            .await?
            .select("chatgpt", DesktopOnly)
            .is_err()
    );
    assert!(!log.exists());
    assert!(search(Path::new(".")).discover().await.is_err());
    Ok(())
}

#[tokio::test]
async fn codex_keeps_native_protocol_and_rejects_overrides() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let nested = dir.path().join(CHAT).join(CODEX);
    executable(
        &nested,
        &format!(
            r#"test "$*" = "app-server"
export NATIVE_FIXTURE=codex
exec python3 "{}/tests/support/native.py""#,
            env!("CARGO_MANIFEST_DIR")
        ),
    );
    let found = search(dir.path()).discover().await?;
    let r = found.select("chatgpt", DesktopOnly)?;
    assert!(matches!(
        r.builder()?.executable("codex").spawn().await,
        Err(Error::InvalidConfig(_))
    ));
    assert!(matches!(
        r.builder()?.arg("app-server").spawn().await,
        Err(Error::InvalidConfig(_))
    ));
    let live = r.builder()?.offline(true).spawn().await?;
    let session = live.session(dir.path()).await?;
    assert_eq!(session.prompt("native").await?.text, "native");
    live.shutdown().await?;
    assert!(
        Agent::codex()
            .executable(dir.path().join("missing"))
            .offline(true)
            .spawn()
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn distinct_qoder_launchers_auth_permission_cancel_and_resume() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    peer(&qoder(dir), "export ACP_TEST_REQUIRE_AUTH=1");
    peer(&dir.join(WORK), "");
    let found = search(dir).discover().await?;
    let qoder = found.select("qoder", DesktopOnly)?;
    let init = qoder
        .probe(ProbeOptions::new(ProbeLevel::Initialize))
        .await?;
    assert_eq!(
        (init.status, init.authentication, init.session),
        ("ok", "unverified", "unknown")
    );
    let mut options = ProbeOptions::new(ProbeLevel::Session);
    assert!(qoder.probe(options.clone()).await.is_err());
    options.cwd = Some(dir.to_owned());
    let failed = qoder.probe(options.clone()).await?;
    assert_eq!(
        (failed.status, failed.rpc_code, failed.authentication),
        ("authRequired", Some(-32000), "required")
    );
    let mut connect = acp_rs::ConnectOptions::new("qoder");
    connect.search = search(dir);
    let live = connect.builder().await?.spawn().await?;
    assert!(matches!(
        live.session(dir).await,
        Err(Error::Rpc { code: -32000, .. })
    ));
    live.authenticate("agent-login").await?;
    for _ in 0..2 {
        live.session(dir).await?.close().await?;
    }
    live.shutdown().await?;
    let work = found.select("qoder-work", DesktopOnly)?;
    assert_eq!(work.probe(options).await?.session, "created");
    let live = work.builder()?.spawn().await?;
    let session = live.session(dir).await?;
    assert_eq!(session.prompt("permission").await?.text, "denied");
    let mut turn = session.start("wait").await?;
    while !turn
        .next_event()
        .await?
        .is_some_and(|e| e.tool_call().is_some())
    {}
    turn.cancel().await?;
    assert_eq!(
        turn.result().await?.stop_reason(),
        Some(&StopReason::Cancelled)
    );
    drop(turn);
    session.prompt("remember retained").await?;
    let id = session.id().clone();
    drop(session);
    let restored = live.resume(id, dir).await?;
    assert_eq!(restored.prompt("recall").await?.text, "retained");
    live.shutdown().await?;
    Ok(())
}

async fn wait_file(path: &Path) -> anyhow::Result<()> {
    timeout(Duration::from_secs(5), async {
        while !path.exists() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}
async fn assert_reaped(path: &Path) -> anyhow::Result<()> {
    let pid: i32 = fs::read_to_string(path)?.trim().parse()?;
    timeout(Duration::from_secs(6), async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn probes_share_in_flight_only_and_reap_after_last_waiter() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let program = dir.path().join(WORK);
    let log = dir.path().join("invocations");
    executable(
        &program,
        &format!(
            r#"test "$*" = "--version"
echo $$ >> '{}'
/bin/sleep 0.3
echo 'fixture 1.2.3'"#,
            log.display()
        ),
    );
    let found = search(dir.path()).discover().await?;
    let r = found.select("qoder-work", DesktopOnly)?.clone();
    let version = ProbeOptions::new(ProbeLevel::Version);
    let first = tokio::spawn({
        let r = r.clone();
        let opts = version.clone();
        async move { r.probe(opts).await }
    });
    wait_file(&log).await?;
    let second = tokio::spawn({
        let r = r.clone();
        let opts = version.clone();
        async move { r.probe(opts).await }
    });
    sleep(Duration::from_millis(70)).await;
    first.abort();
    assert_eq!(second.await??.version.as_deref(), Some("1.2.3"));
    assert_eq!(fs::read_to_string(&log)?.lines().count(), 1);
    r.probe(version.clone()).await?;
    assert_eq!(fs::read_to_string(&log)?.lines().count(), 2);
    for (i, level) in [
        ProbeLevel::Version,
        ProbeLevel::Initialize,
        ProbeLevel::Session,
    ]
    .into_iter()
    .enumerate()
    {
        let pid = dir.path().join(format!("pid-{i}"));
        if level == ProbeLevel::Session {
            peer(
                &program,
                &format!(
                    "export ACP_TEST_SESSION_DELAY=60 ACP_TEST_PID_FILE='{}'",
                    pid.display()
                ),
            );
        } else {
            executable(
                &program,
                &format!("echo $$ > '{}'\nexec /bin/sleep 60", pid.display()),
            );
        }
        let runtime = search(dir.path())
            .discover()
            .await?
            .select("qoder-work", DesktopOnly)?
            .clone();
        let mut opts = ProbeOptions::new(level);
        if level == ProbeLevel::Session {
            opts.cwd = Some(dir.path().to_owned());
            let waiter = tokio::spawn(async move { runtime.probe(opts).await });
            wait_file(&pid).await?;
            sleep(Duration::from_millis(80)).await;
            waiter.abort();
            let _ = waiter.await;
        } else {
            opts.timeout_ms = 250;
            assert_eq!(runtime.probe(opts).await?.status, "timeout");
        }
        assert_reaped(&pid).await?;
    }
    Ok(())
}

#[tokio::test]
async fn replaced_bundle_alias_and_wrong_architecture_are_rejected() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let alias = dir.join("QoderWork.app");
    for slot in ["old", "new"] {
        executable(&dir.join(slot).join(WORK), "exit 0");
    }
    symlink(dir.join("old/QoderWork.app"), &alias)?;
    let initial = search(dir).discover().await?;
    let runtime = initial.select("qoder-work", DesktopOnly)?;
    assert_eq!(runtime.executable, dir.join(WORK));
    fs::remove_file(&alias)?;
    symlink(dir.join("new/QoderWork.app"), &alias)?;
    assert!(matches!(
        runtime.builder()?.prepare().await,
        Err(Error::InvalidConfig(_))
    ));
    let incompatible = if cfg!(target_arch = "aarch64") { 7 } else { 12 };
    fs::write(
        dir.join(WORK),
        [0xcf, 0xfa, 0xed, 0xfe, incompatible, 0, 0, 1],
    )?;
    let broken = search(dir).discover().await?;
    assert!(broken.runtimes.is_empty());
    assert_eq!(broken.issues.len(), 1);
    Ok(())
}

#[tokio::test]
async fn qoder_probe_reads_login_without_account_data_or_session() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    for (name, path, signed_in) in [
        ("qoder", qoder(tmp.path()), false),
        ("qoder-work", tmp.path().join(WORK), true),
    ] {
        executable(
            &path,
            &format!(
                r#"
if test "$*" = "status --output json"; then
  echo '{{"logged_in":{signed_in},"email":"never-exposed"}}'
  exit
fi
test "$*" = "--acp"
exec python3 "{}/tests/support/agent.py"
"#,
                env!("CARGO_MANIFEST_DIR")
            ),
        );
        let report = search(tmp.path())
            .discover()
            .await?
            .select(name, DesktopOnly)?
            .probe(ProbeOptions::new(ProbeLevel::Initialize))
            .await?;
        assert_eq!(report.status, "ok");
        assert_eq!(report.session, "unknown");
        assert_eq!(
            report.authentication,
            if signed_in {
                "authenticated"
            } else {
                "required"
            }
        );
        assert!(!serde_json::to_string(&report)?.contains("never-exposed"));
    }
    Ok(())
}
