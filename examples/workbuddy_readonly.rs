//! Opt-in WorkBuddy Desktop diagnostic. No prompts, writes or conversation details.
//! An optional second argument "list" checks the sync channel for an empty test workspace.
use acp_rs::{ConnectOptions, Transport};
use anyhow::{Result, ensure};
#[tokio::main]
async fn main() -> Result<()> {
    let edition = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "workbuddy".into());
    ensure!(matches!(edition.as_str(), "workbuddy" | "workbuddy-ai"));
    let mut opts = ConnectOptions::new(&edition);
    opts.transport = Transport::Wbipc;
    opts.auto_start = std::env::args().any(|s| s == "--auto-start");
    let agent = opts.builder().await?.spawn().await?;
    let result = async {
        let route = agent.route().unwrap();
        ensure!(route.protocol == "wbipc" && route.source == "desktop");
        ensure!(agent.capabilities().history && agent.capabilities().steer);
        let status = &agent.info().meta.as_ref().unwrap()["desktop"];
        ensure!(status["signedIn"] == true);
        ensure!(matches!(
            agent.authentication(),
            acp_rs::AuthenticationStatus::Authenticated { .. }
        ));
        let sync = status["sync"].as_str().unwrap_or("unknown");
        println!("Rust {edition} wbipc signed-in sync={sync}");
        if std::env::args().nth(2).as_deref() == Some("list") {
            let cwd = std::env::current_dir()?;
            let reply = agent.list_sessions(Some(cwd), None).await;
            if sync == "enabled" {
                ensure!(reply?.sessions.is_empty(), "unexpected workspace");
                println!("Rust {edition} list OK");
            } else {
                ensure!(matches!(
                    reply,
                    Err(acp_rs::Error::Rpc { code: -32010, .. })
                ));
                println!("Rust {edition} sync closed");
            }
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    agent.shutdown().await?;
    result
}
