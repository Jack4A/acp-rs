//! Driver for the workspace's isolated provider, Kimi and login fixtures.
//! Only run inside the disposable profiles created by those scripts.
use acp_rs::{ConnectOptions, Error, Preference, Search};
use anyhow::{Result, bail, ensure};
use std::{env, path::Path};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [name, cwd, selector] = args.as_slice() else {
        bail!("expected fixture name, workspace and model or fixture selector");
    };
    let cwd = Path::new(cwd);
    let home = std::fs::canonicalize(env::var_os("HOME").unwrap_or_default())?;
    ensure!(env::var("ACP_LOCAL_FIXTURE").as_deref() == Ok("1"));
    if name == "mock-workbuddy" {
        use acp_rs::{Transport, WorkBuddyCommand as W};
        ensure!(home == cwd && cwd.join("bin/node").is_file() && selector == "offline");
        let mut opts = ConnectOptions::new("workbuddy");
        opts.cwd = Some(home);
        opts.transport = Transport::Wbipc;
        let agent = opts.builder().await?.spawn().await?;
        let mut count = 0;
        let s = agent.resume_with("fixture", cwd, |_| count += 1).await?;
        ensure!(count == 2);
        ensure!(s.workbuddy(W::Status).await?["title"] == "offline-workbuddy-fixture");
        ensure!(
            s.workbuddy(W::History {
                before_request_id: None
            })
            .await?["nextCursor"]
                == "b"
        );
        s.workbuddy(W::Rename {
            title: "test".into(),
        })
        .await?;
        ensure!(s.workbuddy(W::Status).await?["title"] == "test");
        ensure!(s.workbuddy(W::Fork).await?["sessionId"] == "copy");
        ensure!(s.prompt("local").await?.text == "offline ok");
        s.workbuddy(W::Delete).await?;
        agent.shutdown().await?;
        println!("Rust WorkBuddy offline integration OK");
        return Ok(());
    }
    if name == "mock-login" {
        ensure!(home == cwd && env::var("ACP_TEST_REQUIRE_AUTH").as_deref() == Ok("1"));
        for edition in selector.split(',') {
            let mut opts = ConnectOptions::new(edition);
            opts.search = Search {
                application_dirs: Some(vec![cwd.to_owned()]),
                path_dirs: Some(vec![cwd.join("bin")]),
            };
            let agent = opts.builder().await?.spawn().await?;
            ensure!(agent.route().unwrap().edition == edition);
            ensure!(matches!(
                agent.session(cwd).await,
                Err(Error::Rpc { code: -32000, .. })
            ));
            agent.authenticate("agent-login").await?;
            let session = agent.session(cwd).await?;
            ensure!(session.prompt(edition).await?.text == edition);
            session.close().await?;
            agent.shutdown().await?;
            println!("Rust {edition} fixture OK");
        }
        return Ok(());
    }
    if name == "opencode-server" {
        ensure!(home == cwd && selector == "offline");
        let cfg: serde_json::Value = serde_json::from_str(&env::var("OPENCODE_CONFIG_CONTENT")?)?;
        ensure!(
            cfg["model"] == "sdk/fixture-small"
                && cfg["providers"]["sdk"]["settings"]["baseURL"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("http://127.0.0.1:"))
        );
        let mut opts = ConnectOptions::new("opencode");
        opts.transport = acp_rs::Transport::OpencodeServer;
        opts.cwd = Some(home);
        let agent = opts.builder().await?.spawn().await?;
        let session = agent.session(cwd).await?;
        ensure!(session.prompt("Reply OK only.").await?.text.trim() == "OK");
        let id = session.id().clone();
        session.close().await?;
        let mut events = 0;
        agent
            .resume_with(id, cwd, |_| events += 1)
            .await?
            .close()
            .await?;
        ensure!(events >= 2);
        agent.shutdown().await?;
        println!("Rust OpenCode shared service local reply and replay OK");
        return Ok(());
    }
    let builder = if name == "kap" {
        ensure!(cwd == home.join("workspace"));
        let mut opts = ConnectOptions::new("kimi");
        opts.cwd = Some(cwd.to_owned());
        opts.preference = Some(Preference::DesktopOnly);
        opts.builder().await?
    } else {
        ensure!(cwd == home && selector.starts_with("sandbox/"));
        let config = cwd.join(".config/opencode/opencode.json");
        let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&config)?)?;
        let opts = &settings["provider"]["sandbox"]["options"];
        ensure!(opts["apiKey"] == "{env:LOCAL_FIXTURE_KEY}");
        ensure!(
            opts["baseURL"]
                .as_str()
                .is_some_and(|url| url.starts_with("http://127.0.0.1:"))
        );
        let mut opts = ConnectOptions::new(name);
        opts.preference = Some(if matches!(name.as_str(), "dsh" | "chatgpt") {
            Preference::DesktopOnly
        } else {
            Preference::CliOnly
        });
        let builder = opts.builder().await?;
        builder
            .opencode_provider(selector)
            .opencode_config(config)
            .env("LOCAL_FIXTURE_KEY", "fixture-key")
    };
    let agent = builder.offline(true).spawn().await?;
    let result = async {
        let route = agent.route().unwrap();
        ensure!(
            route.source
                == match name.as_str() {
                    "kap" => "desktop",
                    "chatgpt" | "dsh" => "bundled",
                    _ => "cli",
                }
        );
        let session = if name == "kap" {
            let mut list = agent
                .list_sessions(Some(cwd.to_owned()), None)
                .await?
                .sessions;
            ensure!(list.len() == 1);
            let id = list.remove(0).session_id;
            let first = agent.resume(id.clone(), cwd).await?;
            first.close().await?;
            let resumed = agent.resume(id.clone(), cwd).await?;
            ensure!(*resumed.id() == id);
            resumed
        } else {
            agent.session(cwd).await?
        };
        ensure!(session.prompt("Return OK only.").await?.text.trim() == "OK");
        if agent.capabilities().close {
            session.close().await?;
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    agent.shutdown().await?;
    result
}
