//! Opt-in macOS smoke test. Uses the real provider. Check the app's quota
//! breakdown yourself before enabling either write; the trial label is not a bill.
use acp_rs::{Agent, TurnOutcome, schema::StopReason};
use anyhow::{Result, ensure};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let action = args.next().unwrap_or_default();
    ensure!(
        matches!(action.as_str(), "replay" | "send" | "stop"),
        "choose replay, send, or stop"
    );
    let id = std::env::var("DOUBAO_TEST_SESSION")?;
    ensure!(id.starts_with("doubao-work:"));
    let cwd = std::env::current_dir()?;
    let app = Agent::doubao_desktop(&cwd, false).await?.spawn().await?;
    let check = async {
        let desktop = &app.info().meta.as_ref().unwrap()["desktop"];
        ensure!(
            desktop["signedIn"] == true
                && desktop["ready"] == true
                && desktop["busy"] == false
                && desktop["hasDraft"] == false
        );
        let page = app.list_sessions(Some(cwd.clone()), None).await?;
        ensure!(
            page.sessions
                .iter()
                .any(|s| s.session_id.0.as_ref() == id && s.extra["_meta"]["active"] == true),
            "test chat must already be selected"
        );
        if action == "replay" {
            let loaded = app.load_session(id.clone(), &cwd).await?;
            let rows = loaded.history();
            ensure!(!rows.is_empty() && rows.iter().all(|row| row.session_id.0.as_ref() == id));
            let updates = serde_json::to_value(rows)?;
            let summary = updates
                .as_array()
                .unwrap()
                .iter()
                .map(|n| {
                    let u = &n["update"];
                    let text = u["content"]["text"].as_str().unwrap_or_default();
                    let who = if u["sessionUpdate"] == "user_message_chunk" {
                        "u"
                    } else {
                        "a"
                    };
                    format!("{who}{}:{}", text.split('\n').count(), text.len())
                })
                .collect::<Vec<_>>();
            println!("Rust replay {} {}", rows.len(), summary.join(" "));
            loaded.close().await?;
        } else {
            ensure!(
                args.next().as_deref() == Some("--checked-gift-quota")
                    && desktop["trialLabel"] == true
            );
            let session = app.resume(id, &cwd).await?;
            if action == "send" {
                let reply = session
                    .prompt("独立测试，不延续任何前文。仅回复 OKRS8PT，不使用任何工具。")
                    .await?;
                ensure!(
                    reply.text.trim() == "OKRS8PT"
                        && reply.response.stop_reason == StopReason::EndTurn
                );
                println!("Rust: matched native reply");
            } else {
                let turn = session
                    .start("ACP-RS7QF-STOP，纯文本逐行输出001到200，每行加上测试二字。不要用工具。")
                    .await?;
                tokio::time::sleep(Duration::from_millis(2400)).await;
                turn.cancel().await?;
                let TurnOutcome::Agent(response) = turn.result().await? else {
                    anyhow::bail!("not submitted")
                };
                ensure!(
                    response.stop_reason == StopReason::Cancelled
                        && response
                            .extra
                            .get("_meta")
                            .is_some_and(|m| m["desktop"]["interrupted"] == true)
                );
                println!("Rust: confirmed native stop");
            }
            session.close().await?;
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    app.shutdown().await?;
    check
}
