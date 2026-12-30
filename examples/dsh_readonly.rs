//! Exercise the running DSH plugin. No auto-start, session creation or prompt.
use acp_rs::Agent;
use anyhow::{Result, ensure};
#[tokio::main]
async fn main() -> Result<()> {
    let a = Agent::connect("dsh").await?;
    let result = async {
        let route = a.route().unwrap();
        ensure!(route.source == "desktop" && route.protocol == "dsh-bridge");
        let _ = a
            .list_sessions(Some(std::env::current_dir()?), None)
            .await?;
        println!("Rust dsh-bridge list OK");
        Ok::<(), anyhow::Error>(())
    }
    .await;
    a.shutdown().await?;
    result
}
