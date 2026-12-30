//! Opt-in macOS smoke test. Run from a temporary directory. --prompt EDITION creates
//! sessions and may consume model quota. No prompt is sent without that flag.
use acp_rs::{Error, Preference, ProbeLevel, ProbeOptions, Search, schema::StopReason};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

fn reason(error: &Error) -> Value {
    match error {
        Error::Rpc { code, .. } => json!({"rpcCode":code, "authRequired":*code == -32000}),
        Error::Closed | Error::AgentExited(_) => json!("exited"),
        Error::Io(_) => json!("io"),
        Error::Json(_) => json!("invalidData"),
        Error::InitializeTimeout => json!("timeout"),
        _ => json!("failed"),
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let target = match args.as_slice() {
        [] => None,
        [flag, edition]
            if flag == "--prompt"
                && matches!(edition.as_str(), "chatgpt" | "qoder" | "qoder-work") =>
        {
            Some(edition.as_str())
        }
        _ => anyhow::bail!("usage: desktop_smoke [--prompt EDITION]"),
    };
    let model = std::env::var("ACP_SMOKE_MODEL").unwrap_or_default();
    let effort = std::env::var("ACP_SMOKE_EFFORT").unwrap_or_else(|_| "low".into());
    if target == Some("chatgpt")
        && (model.trim().is_empty() || !matches!(effort.as_str(), "none" | "minimal" | "low"))
    {
        anyhow::bail!(
            "set ACP_SMOKE_MODEL to a low-cost model ID and ACP_SMOKE_EFFORT to none, minimal or low"
        );
    }
    let submit = target.is_some();
    let search = Search {
        application_dirs: Some(vec!["/Applications".into()]),
        path_dirs: Some(vec![]),
    };
    let found = search.discover().await?;
    let mut failed = false;
    for edition in ["chatgpt", "qoder", "qoder-work"] {
        if target.is_some_and(|name| name != edition) {
            continue;
        }
        let Ok(runtime) = found.select(edition, Preference::DesktopOnly) else {
            println!("{}", json!({"edition":edition,"error":"missing"}));
            failed = true;
            continue;
        };
        let version = runtime
            .probe(ProbeOptions::new(ProbeLevel::Version))
            .await?;
        let mut report = json!({"edition":edition, "version":version.version,"versionStatus":version.status,
            "protocol":runtime.protocol,"initialize":false,"session":false,"prompt":"notSent"});
        let workspace = tempfile::tempdir()?;
        let mut agent = None;
        let run = async {
            let mut builder = runtime.builder()?.offline(true).env("NO_OPEN_BROWSER", "1");
            if target == Some("chatgpt") {
                builder = builder.model(&model).thinking_effort(&effort);
            }
            let live = agent.insert(builder.spawn().await?);
            report["initialize"] = json!(true);
            report["capabilities"] = json!(live.capabilities());
            if submit {
                let session = live.session(workspace.path()).await?;
                report["session"] = json!(true);
                report["prompt"] = json!("sent");
                let result=session.prompt("Reply with exactly ACP_OK. Do not use tools, inspect the system, or read or modify any files.").await?;
                report["prompt"] = json!(if result.text.trim() == "ACP_OK"
                    && result.stop_reason == StopReason::EndTurn
                {
                    "passed"
                } else {
                    "unexpectedReply"
                });
                if live.capabilities().close {
                    session.close().await?;
                }
            }
            Ok::<_, Error>(())
        };
        match timeout(Duration::from_secs(75), run).await {
            Err(_) => report["error"] = json!("timeout"),
            Ok(Err(e)) => report["error"] = reason(&e),
            Ok(Ok(())) => (),
        }
        if let Some(live) = agent {
            report["shutdown"] = json!(live.shutdown().await.is_ok());
        }
        failed |= report.get("error").is_some()
            || report["shutdown"] != true
            || (submit && report["prompt"] != "passed")
            || version.status != "ok";
        println!("{report}");
    }
    if failed {
        anyhow::bail!("one or more desktop checks did not pass");
    }
    Ok(())
}
