#![cfg(unix)]
use acp_rs::{Agent, Error, Preference::*, ProbeLevel, ProbeOptions, Search};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::Duration,
};
const BUDDY: &str = "Contents/Resources/app.asar.unpacked/cli/bin/codebuddy";
const QW: &str = "QwenWorkCN.app/Contents/Resources/bin/qoderclicn";
fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/support")
        .join(name)
}
fn peer(path: &Path, args: &str) {
    script(
        path,
        &format!(
            r#"#!/bin/sh
if [ "$*" = --version ]; then echo 'tool 2.38.1'; exit; fi
test "$*" = "{args}" || exit 91
exec python3 "{}"
"#,
            fixture("agent.py").display()
        ),
    );
}
fn search(root: &Path) -> Search {
    Search {
        application_dirs: Some(vec![root.into()]),
        path_dirs: Some(vec![root.join("bin")]),
    }
}

#[tokio::test]
async fn product_routes_and_declared_cli_fallbacks() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let d = tmp.path();
    for (file, args) in [
        (
            "DeepSeek Harness.app/Contents/Resources/runtime/cli/bin/dsh",
            "--profile acp",
        ),
        ("Qoder CN.app/Contents/Resources/bin/qoderclicn", "--acp"),
        (QW, "--acp"),
        ("bin/doubao", "acp serve"),
        ("bin/codebuddy", "--acp"),
        ("bin/kimi", "acp"),
        ("bin/qwen", "--acp"),
        ("bin/cursor-agent", "acp"),
        ("bin/qoderclicn", "--acp"),
        ("bin/dsh", "--profile acp"),
    ] {
        peer(&d.join(file), args);
    }
    for gui in [
        "Cursor.app",
        "Kimi Code.app",
        "豆包工作.app",
        "DoubaoWork.app",
    ] {
        script(
            &d.join(gui).join("Contents/Resources/app/bin/cursor"),
            "#!/bin/sh\nexit 99",
        );
    }
    script(
        &d.join("Qoder CN IDE.app/Contents/Resources/app/resources/bin/aarch64_darwin/QoderCN"),
        "#!/bin/sh\nexit 99",
    );
    symlink(d.join("bin/codebuddy"), d.join("bin/cbc"))?;
    let all = search(d).discover().await?;
    assert_eq!(all.issues.len(), 5);
    assert!(
        all.issues
            .iter()
            .any(|i| i.edition == "qoder-cn" && i.reason == "agentCliRequired")
    );
    assert!(all.issues.iter().any(|i| i.path.ends_with("DoubaoWork.app") && i.reason == "doubaoCliOrOpenApiRequired"));
    assert_eq!(all.runtimes.len(), 10);
    for edition in ["cursor", "kimi", "doubao-work", "workbuddy", "workbuddy-ai"] {
        assert!(all.select(edition, DesktopOnly).is_err());
    }
    assert!(all.select("doubao-work", PreferDesktop).is_err());
    assert!(all.select("qwenwork-cn", CliOnly).is_err());
    for edition in [
        "dsh",
        "qoder-cn",
        "qwenwork-cn",
        "codebuddy",
        "cursor",
        "kimi",
        "qwen",
        "doubao",
    ] {
        let r = all.select(edition, PreferDesktop)?;
        let report = r.probe(ProbeOptions::new(ProbeLevel::Initialize)).await?;
        assert_eq!(report.status, "ok", "{edition}");
        let a = r.builder()?.spawn().await?;
        let s = a.session(d).await?;
        assert_eq!(s.prompt("fixture").await?.text, "fixture");
        if edition == "doubao" {
            assert!(matches!(a.session(d).await, Err(Error::Busy)));
        }
        a.shutdown().await?;
    }
    assert_ne!(
        all.select("dsh", CliOnly)?.id,
        all.select("dsh", DesktopOnly)?.id
    );
    script(
        &d.join("bin/kimi"),
        "#!/bin/sh\n# from kimi_cli.cli import main\nexit 99",
    );
    script(
        &d.join("bin/doubao"),
        "#!/bin/sh\ntest \"$*\" = --version || exit 99\necho '2.37.9'",
    );
    let old = search(d).discover().await?;
    assert_eq!(
        old.select("kimi", CliOnly)?.variant.as_deref(),
        Some("legacy-python")
    );
    assert_eq!(
        old.select("doubao", CliOnly)?
            .probe(ProbeOptions::new(ProbeLevel::Initialize))
            .await?
            .status,
        "incompatible"
    );
    Ok(())
}

#[tokio::test]
async fn buddy_node_pair_is_pinned_and_cannot_shadow_codebuddy() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let d = tmp.path();
    peer(&d.join("bin/codebuddy"), "--acp");
    for app in ["WorkBuddy.app", "WorkBuddy AI.app"] {
        let entry = d.join(app).join(BUDDY);
        script(
            &entry,
            r#"#!/usr/bin/env node
const lite=!!process.env.CODEBUDDY_FORCE_LITE_WB_BUNDLE;
if(process.argv[2]==='--version') { console.log('CodeBuddy 1.9.0'); process.exit(); }
if(process.argv.slice(2).join(' ')!==(lite?'--acp --serve --host 127.0.0.1 --port 0 --auth password':'--acp'))process.exit(9);
console.log('WorkBuddy startup banner');
const peer=require('node:child_process').spawn('python3',[process.env.PEER],{stdio:'inherit'});
peer.on('exit',()=>process.exit());
"#,
        );
        if app == "WorkBuddy.app" {
            script(
                &entry
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("dist/codebuddy-lite-wb.mjs"),
                "dummy",
            );
        }
    }
    let missing = search(d).discover().await?;
    assert!(missing.select("workbuddy", PreferDesktop).is_err());
    assert_eq!(
        missing
            .issues
            .iter()
            .filter(|i| i.reason == "missingNode")
            .count(),
        2
    );
    let node = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("node"))
        .find(|p| p.is_file())
        .unwrap();
    symlink(node, d.join("bin/node"))?;
    let all = search(d).discover().await?;
    for (name, kind) in [("workbuddy", "lite"), ("workbuddy-ai", "standard")] {
        let r = all.select(name, DesktopOnly)?;
        assert_eq!(r.variant.as_deref(), Some(kind));
        assert_eq!(
            r.probe(ProbeOptions::new(ProbeLevel::Version))
                .await?
                .version
                .as_deref(),
            Some("1.9.0")
        );
        let a = r
            .builder()?
            .env("PEER", fixture("agent.py").to_string_lossy())
            .spawn()
            .await?;
        a.shutdown().await?;
    }
    fs::remove_file(d.join("bin/node"))?;
    assert!(
        all.select("workbuddy", DesktopOnly)?
            .builder()?
            .prepare()
            .await
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn qwenwork_checks_identity_before_sending_and_reaps_per_turn() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let d = tmp.path().canonicalize()?;
    script(&d.join(QW), &fs::read_to_string(fixture("qwenwork.py"))?);
    let r = search(&d)
        .discover()
        .await?
        .select("qwenwork-cn", DesktopOnly)?
        .clone();
    let unauth = r
        .stream_json_builder()?
        .env("FIXTURE_REQUIRE_AUTH", "1")
        .spawn()
        .await?;
    assert!(matches!(
        unauth.session(&d).await,
        Err(Error::Rpc { code: -32000, .. })
    ));
    unauth.shutdown().await?;
    let a = r.stream_json_builder()?.spawn().await?;
    let s = a.session(&d).await?;
    assert_eq!(s.id().to_string(), "native-1");
    assert_eq!(s.prompt("one").await?.text, "one");
    assert_eq!(s.prompt("permission").await?.text, "deny");
    let mut turn = s.start("wait").await?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !turn.next_event().await?.is_some_and(|v| v.text().is_some()) {}
        anyhow::Ok(())
    })
    .await??;
    turn.cancel().await?;
    assert_eq!(
        turn.result().await?.stop_reason(),
        Some(&acp_rs::schema::StopReason::Cancelled)
    );
    s.close().await?;
    assert!(a.resume("unknown", &d).await.is_err());
    assert_eq!(fs::read_to_string(d.join("calls"))?.lines().count(), 3);
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn kap_is_scoped_to_one_workspace_and_does_not_stop_the_host() -> anyhow::Result<()> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};
    let tmp = tempfile::tempdir()?;
    let d = tmp.path().canonicalize()?;
    let mut host = tokio::process::Command::new("python3")
        .arg(fixture("kap.py"))
        .arg(&d)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let port = BufReader::new(host.stdout.take().unwrap())
        .lines()
        .next_line()
        .await?
        .ok_or_else(|| anyhow::anyhow!("KAP fixture failed"))?
        .parse()?;
    let a = Agent::kimi_desktop(port, &d)?.spawn().await?;
    let list = a.list_sessions(Some(d.clone()), None).await?;
    assert_eq!(list.sessions.len(), 1);
    for id in ["busy", "other", "readonly", "question", "unverified"] {
        assert!(a.resume(id, &d).await.is_err(), "unexpected access to {id}");
    }
    let s = a.resume("existing", &d).await?;
    assert_eq!(s.prompt("hello").await?.text, "fixture answer");
    assert!(matches!(a.resume("existing", &d).await, Err(Error::Busy)));
    s.close().await?;
    let again = a.resume("existing", &d).await?;
    assert!(s.prompt("stale").await.is_err());
    s.close().await?;
    assert!(matches!(a.resume("existing", &d).await, Err(Error::Busy)));
    assert_eq!(again.prompt("resumed").await?.text, "fixture answer");
    again.close().await?;
    let legacy = a.resume("legacy", &d).await?;
    assert_eq!(legacy.prompt("hello").await?.text, "fixture answer");
    assert!(legacy.prompt("mixed").await.is_err());
    legacy.close().await?;
    let new = a.session(&d).await?;
    assert_eq!(new.id().to_string(), "new");
    a.shutdown().await?;
    assert!(host.try_wait()?.is_none());
    host.kill().await?;
    Ok(())
}

#[tokio::test]
async fn doubao_work_uses_matching_messages_and_interrupts_only_its_own_reply() -> anyhow::Result<()>
{
    let tmp = tempfile::tempdir()?;
    assert!(Agent::doubao_work("").is_err());
    assert!(matches!(
        Agent::doubao_work("fixture")?.spawn().await,
        Err(Error::Rpc { code: -32000, .. })
    ));
    let a = Agent::doubao_work("fixture")?
        .env("ACP_DOUBAO_USER_ACCESS_TOKEN", "fixture-only")
        .env(
            "NODE_OPTIONS",
            format!("--import=\"{}\"", fixture("doubao.mjs").display()),
        )
        .spawn()
        .await?;
    let s = a.session(tmp.path()).await?;
    assert_eq!(s.prompt("offline").await?.text, "fixture answer");
    let turn = s.start("wait").await?;
    tokio::time::sleep(Duration::from_millis(160)).await;
    turn.cancel().await?;
    let result = tokio::time::timeout(Duration::from_secs(5), turn.result()).await??;
    assert_eq!(
        result.stop_reason(),
        Some(&acp_rs::schema::StopReason::Cancelled)
    );
    assert!(s.prompt("invalid").await.is_err());
    assert!(s.prompt("never resend").await.is_err());
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn auto_connect_selects_one_native_route_and_respects_authorization() -> anyhow::Result<()> {
    use acp_rs::{ConnectOptions, Transport};
    let tmp = tempfile::tempdir()?;
    let d = tmp.path().canonicalize()?;
    peer(&d.join("bin/qoderclicn"), "--acp");
    script(&d.join(QW), &fs::read_to_string(fixture("qwenwork.py"))?);
    let mut opts = ConnectOptions::new("qwenwork-cn");
    opts.search = search(&d);
    opts.transport = Transport::StreamJson;
    let a = opts.clone().builder().await?.spawn().await?;
    assert_eq!(a.route().unwrap().source, "bundled");
    assert_eq!(a.route().unwrap().protocol, "stream-json");
    let s = a.session(&d).await?;
    assert_eq!(s.prompt("fixture").await?.text, "fixture");
    s.close().await?;
    a.shutdown().await?;
    opts.preference = Some(CliOnly);
    assert!(opts.builder().await.is_err());
    let mut opts = ConnectOptions::new("qoder-cn");
    opts.search = search(&d);
    let a = opts.clone().builder().await?.spawn().await?;
    assert_eq!(a.route().unwrap().source, "cli");
    a.shutdown().await?;
    opts.transport = Transport::Kap;
    assert!(opts.builder().await.is_err());
    Ok(())
}

#[tokio::test]
async fn workbuddy_assistant_requires_oauth_and_refuses_interleaved_replies() -> anyhow::Result<()>
{
    use acp_rs::{ConnectOptions, Transport};
    let mut opts = ConnectOptions::new("workbuddy");
    opts.transport = Transport::WorkbuddyAssistant;
    assert!(matches!(
        opts.clone().builder().await?.spawn().await,
        Err(Error::Rpc { code: -32000, .. })
    ));
    let a = opts
        .builder()
        .await?
        .env("ACP_WORKBUDDY_USER_ACCESS_TOKEN", "local-fixture")
        .env(
            "NODE_OPTIONS",
            format!("--import=\"{}\"", fixture("workbuddy.mjs").display()),
        )
        .spawn()
        .await?;
    assert_eq!(a.route().unwrap().source, "service");
    assert!(!a.capabilities().resume);
    let tmp = tempfile::tempdir()?;
    let s = a.session(tmp.path()).await?;
    assert!(a.session(tmp.path()).await.is_err());
    assert_eq!(s.prompt("check").await?.text, "fixture answer");
    assert!(s.prompt("mixed").await.is_err());
    assert!(s.prompt("no retry").await.is_err());
    s.close().await?;
    a.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn direct_only_never_falls_back_or_auto_launches_custom_apps() {
    use acp_rs::{ConnectOptions, Transport};
    for edition in [
        "qoder",
        "qoder-work",
        "qoder-cn",
        "qwenwork-cn",
        "chatgpt",
        "cursor",
        "codebuddy",
        "doubao",
        "opencode",
    ] {
        let mut opts = ConnectOptions::new(edition);
        opts.transport = Transport::Desktop;
        assert!(matches!(opts.builder().await, Err(Error::Unsupported(_))));
    }
    for edition in ["workbuddy", "workbuddy-ai", "dsh", "kimi", "doubao-work"] {
        let mut opts = ConnectOptions::new(edition);
        opts.transport = Transport::Desktop;
        opts.search = Search {
            application_dirs: Some(vec![]),
            path_dirs: Some(vec![]),
        };
        assert!(matches!(
            opts.clone().builder().await,
            Err(Error::Unsupported(_))
        ));
        opts.auto_start = true;
        assert!(matches!(opts.builder().await, Err(Error::InvalidConfig(_))));
    }
    let mut opts = ConnectOptions::new("chatgpt");
    opts.transport = Transport::CodexWs;
    for port in [None, Some(0)] {
        opts.server_port = port;
        assert!(matches!(
            opts.clone().builder().await,
            Err(Error::InvalidConfig(_))
        ));
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn doubao_work_service_discovery_is_passive_and_separate_from_cli() -> anyhow::Result<()> {
    use acp_rs::{ConnectOptions, Transport};
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let app = dir.join("DoubaoWork.app");
    script(
        &app.join("Contents/MacOS/DoubaoWork"),
        "#!/bin/sh\nexit 99\n",
    );
    fs::write(app.join("Contents/Info.plist"), b"fixture")?;
    script(&dir.join("bin/doubao"), "#!/bin/sh\nexit 98\n");
    let result = search(&dir).discover().await?;
    assert_eq!(result.desktop_services.len(), 1);
    assert_eq!(result.desktop_services[0].protocol, "doubao-desktop");
    assert_eq!(result.desktop_services[0].bundle, app);
    assert!(result.select("doubao-work", PreferDesktop).is_err());
    assert!(result.select("doubao", CliOnly).is_ok());
    assert!(!result.issues.iter().any(|i| i.edition == "doubao-work"));
    let mut opts = ConnectOptions::new("doubao-work");
    opts.search = search(&dir);
    opts.transport = Transport::DoubaoDesktop;
    assert!(matches!(opts.builder().await, Err(Error::Unsupported(_))));
    let mut wrong = ConnectOptions::new("doubao");
    wrong.transport = Transport::DoubaoDesktop;
    assert!(matches!(wrong.builder().await, Err(Error::Unsupported(_))));
    let mut only = ConnectOptions::new("doubao-work");
    only.transport = Transport::DoubaoDesktop;
    only.preference = Some(CliOnly);
    assert!(matches!(only.builder().await, Err(Error::Unsupported(_))));
    Ok(())
}
