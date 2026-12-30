//! Read-only parity driver. Prints no account details, titles or IDs.
use acp_rs::{Agent, AuthenticationStatus, Error};
use anyhow::Result;
#[tokio::main]
async fn main() -> Result<()> {
    let edition = std::env::args()
        .nth(1)
        .expect("expected an installed edition");
    let a = Agent::connect(&edition).await?;
    let route = a.route().unwrap();
    let mut list = "unsupported";
    if a.capabilities().list {
        list = match a.list_sessions(Some(std::env::current_dir()?), None).await {
            Ok(_) => "ok",
            Err(Error::Rpc { code: -32000, .. }) => "login-required",
            Err(_) => "error",
        };
    }
    let status = match a.authentication() {
        AuthenticationStatus::Authenticated { .. } => "authenticated",
        AuthenticationStatus::Required => "required",
        AuthenticationStatus::Unverified => "unverified",
        _ => "unknown",
    };
    let signed = a
        .info()
        .meta
        .as_ref()
        .and_then(|m| m.get("nativeAuth")?.get("signedIn")?.as_bool())
        .map(|b| b.to_string())
        .unwrap_or_else(|| "unknown".into());
    println!(
        "{} {} {status} {signed} {list}",
        route.source, route.protocol
    );
    a.shutdown().await?;
    Ok(())
}
