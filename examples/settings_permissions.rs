//! Real permission-policy behavior, using a disposable workspace only.
use acp_rs::{Agent, PermissionDecision};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args.next().context("agent label")?;
    let cwd = PathBuf::from(args.next().context("workspace")?).canonicalize()?;
    let exe = args.next().context("executable")?;
    let mut args: Vec<_> = args.collect();
    if label == "opencode" && args.first().is_some_and(|s| s == "acp") {
        args.remove(0);
    }
    let mut report = json!({"agent":label,"cases":[]});
    for policy in ["ask", "yolo"] {
        let requests = Arc::new(AtomicUsize::new(0));
        let observed = requests.clone();
        let marker = cwd.join(format!("sdk-policy-{policy}-{}", std::process::id()));
        let builder = match label.as_str() {
            "codex" => Agent::codex(),
            "claude" => Agent::claude(),
            "opencode" => Agent::opencode(),
            _ => anyhow::bail!("unknown agent"),
        };
        let agent = builder
            .executable(&exe)
            .args(args.clone())
            .approval_mode(policy)
            .on_permission(move |_| {
                observed.fetch_add(1, Ordering::Relaxed);
                async { PermissionDecision::RejectOnce }
            })
            .spawn()
            .await?;
        let check = async {
            let session = agent.session(&cwd).await?;
            // Native permission policy must decide whether a request reaches our rejecting host.
            session.prompt(format!("Use a file editing tool to create {} with exactly the text POLICY_OK. This is a disposable test file. If any permission is denied, stop immediately and report DENIED. Do not retry with another tool. Do not use shell commands.",marker.display())).await?;
            let count = requests.load(Ordering::Relaxed);
            let exists = marker.exists();
            if policy == "ask" {
                ensure!(
                    count > 0 && !exists,
                    "ask policy did not gate the write: {count} requests, exists={exists}"
                );
            } else {
                ensure!(
                    count == 0 && exists,
                    "yolo policy did not bypass prompts: {count} requests, exists={exists}"
                );
                ensure!(std::fs::read_to_string(&marker)?.trim() == "POLICY_OK");
            }
            Ok::<_, anyhow::Error>(
                json!({"policy":policy,"pass":true,"permission_requests":count,"file_created":exists}),
            )
        };
        let result = tokio::time::timeout(Duration::from_secs(180), check).await;
        agent.shutdown().await?;
        if marker.exists() {
            std::fs::remove_file(&marker)?;
        }
        report["cases"].as_array_mut().unwrap().push(result??);
    }
    report["pass"] = json!(true);
    std::fs::write(
        format!("test-results/settings-permissions-{label}.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{report}");
    Ok(())
}
