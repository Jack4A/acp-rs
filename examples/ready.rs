//! Prepare a preset, initialize an actual agent, create a native session, then exit.
use acp_rs::AgentKind;
use std::time::{Duration, Instant};
#[tokio::main]
async fn main() -> acp_rs::Result<()> {
    let name = std::env::args().nth(1).unwrap_or_else(|| "codex".into());
    let kind: AgentKind = name.parse()?;
    let offline = std::env::args().any(|arg| arg == "--offline");
    let start = Instant::now();
    let agent = kind.builder().offline(offline).spawn().await?;
    let initialize_ms = start.elapsed().as_millis();
    let session = tokio::time::timeout(
        Duration::from_secs(30),
        agent.session(std::env::current_dir().unwrap()),
    )
    .await;
    let (result, error) = match session {
        Ok(Ok(session)) => (
            serde_json::json!({"session_id":session.id(),"models":session.models()}),
            None,
        ),
        Ok(Err(error)) => (
            serde_json::json!({"error":error.to_string(),"native_error":error}),
            Some(error),
        ),
        Err(_) => (
            serde_json::json!({"error":"session/new timed out after 30s"}),
            Some(acp_rs::Error::Io("session/new timed out after 30s".into())),
        ),
    };
    println!(
        "{}",
        serde_json::json!({"preset":name,"capabilities":agent.capabilities(),"authentication":agent.authentication(),"auth_methods":agent.auth_methods(),"initialize_ms":initialize_ms,"total_ms":start.elapsed().as_millis(),"session":result})
    );
    agent.shutdown().await?;
    error.map_or(Ok(()), Err)
}
