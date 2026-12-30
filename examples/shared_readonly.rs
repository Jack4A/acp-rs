//! Explicit shared service diagnostics. No prompts or writes.
use acp_rs::{ConnectOptions, Transport};
use anyhow::{Result, ensure};
#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let edition = args.next().unwrap();
    let mut config = ConnectOptions::new(&edition);
    config.transport = match edition.as_str() {
        "opencode" => Transport::OpencodeServer,
        "chatgpt" | "codex" => {
            config.server_port = Some(args.next().unwrap().parse()?);
            Transport::CodexWs
        }
        "codebuddy" => Transport::CodebuddyIde,
        _ => anyhow::bail!("unsupported service"),
    };
    let agent = config.builder().await?.spawn().await?;
    let r = async {
        let protocol = &agent.route().unwrap().protocol;
        println!("rust {edition} {protocol} connected");
        if agent.capabilities().list {
            let dir = std::env::current_dir()?;
            let page = agent.list_sessions(Some(dir.clone()), None).await?;
            if let Some(id) = args.next() {
                ensure!(page.sessions.iter().any(|s| s.session_id.0.as_ref() == id));
                agent.resume(id, dir).await?.close().await?;
            }
            println!("rust {edition} list OK");
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    agent.shutdown().await?;
    r
}
