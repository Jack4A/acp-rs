//! macOS only. No sends, drafts, user identifiers or chat content.
use acp_rs::{Agent, AuthenticationStatus};
use anyhow::{Result, ensure};

#[tokio::main]
async fn main() -> Result<()> {
    let found = Agent::discover().await?;
    ensure!(
        found
            .desktop_services
            .iter()
            .any(|s| s.edition == "doubao-work" && s.protocol == "doubao-desktop")
    );
    let cwd = std::env::current_dir()?;
    let agent = if std::env::args().any(|s| s == "explicit") {
        Agent::doubao_desktop(&cwd, false).await?.spawn().await?
    } else {
        Agent::connect("doubao-work").await?
    };
    let check = async {
        let r = agent.route().unwrap();
        ensure!(r.source == "desktop" && r.login == "desktop" && r.protocol == "doubao-desktop");
        ensure!(matches!(
            agent.authentication(),
            AuthenticationStatus::Authenticated { .. }
        ));
        let meta = agent.info().meta.as_ref().unwrap();
        let d = meta.get("desktop").unwrap();
        ensure!(d["signedIn"] == true && d["ready"] == true);
        let page = agent.list_sessions(Some(cwd.clone()), None).await?;
        ensure!(page.sessions.iter().all(|s| s.title.is_none()));
        println!("Rust discover / desktop / signed in / list OK");
        if d["blank"] == true && d["hasDraft"] == false && d["busy"] == false {
            agent.session(&cwd).await?.close().await?;
            println!("Rust empty handle + close OK");
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    agent.shutdown().await?;
    check
}
