//! cargo run --example chat -- /absolute/path/to/agent acp
use acp_rs::{Agent, Command, schema::*};
use std::io::{self, Write};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let executable = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("usage: chat EXECUTABLE [ARG ...]"))?;
    let agent = Agent::spawn(Command::new(executable).args(args), |request| async move {
        tokio::task::spawn_blocking(move || {
            eprintln!("Permission: {:?}", request.tool_call);
            eprint!("Allow once? [y/N] ");
            let _ = io::stderr().flush();
            let mut answer = String::new();
            let _ = io::stdin().read_line(&mut answer);
            let kind = if answer.trim().eq_ignore_ascii_case("y") {
                PermissionOptionKind::AllowOnce
            } else {
                PermissionOptionKind::RejectOnce
            };
            let outcome = request
                .options
                .iter()
                .find(|o| o.kind == kind)
                .map(|o| {
                    RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                        o.option_id.clone(),
                    ))
                })
                .unwrap_or(RequestPermissionOutcome::Cancelled);
            RequestPermissionResponse::new(outcome)
        })
        .await
        .unwrap_or_else(|_| RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled))
    })
    .await?;
    let run = async {
        let session = agent.session(std::env::current_dir()?).await?;
        loop {
            let text = tokio::task::spawn_blocking(|| {
                print!("\nYou (/quit to exit): ");
                io::stdout().flush()?;
                let mut input = String::new();
                io::stdin().read_line(&mut input)?;
                Ok::<_, io::Error>(input)
            })
            .await??;
            if text.trim().is_empty() || text.trim() == "/quit" {
                break;
            }
            let response = session
                .prompt_with(text, |event| match event.update {
                    SessionUpdate::AgentMessageChunk(chunk) => {
                        if let ContentBlock::Text(text) = chunk.content {
                            print!("{}", text.text);
                            let _ = io::stdout().flush();
                        }
                    }
                    SessionUpdate::ToolCall(tool) => {
                        eprintln!("\nTool: {} ({:?})", tool.title, tool.status)
                    }
                    SessionUpdate::ToolCallUpdate(tool) => eprintln!("\nTool update: {:?}", tool),
                    _ => {}
                })
                .await?;
            eprintln!("\nFinished: {:?}", response.stop_reason);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let shutdown = agent.shutdown().await;
    run?;
    shutdown?;
    Ok(())
}
