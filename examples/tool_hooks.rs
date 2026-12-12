//! cargo run --example tool_hooks [-- codex]
use acp_rs::{Agent, AgentKind, ToolEvent};
use serde_json::{Value, json};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (builder, prompt) = match std::env::args().nth(1) {
        Some(name) => {
            let preset = AgentKind::ALL
                .into_iter()
                .find(|kind| kind.id() == name)
                .ok_or_else(|| anyhow::anyhow!("未知 Agent: {name}"))?;
            (
                preset.builder(),
                "请用文件读取工具读取当前目录的 README.md，用一句话概括项目。",
            )
        }
        None => {
            let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/agent.py");
            (Agent::command("python3").arg(fixture), "tools")
        }
    };
    let agent = builder
        .on_tool(|event| async move {
            match event {
                ToolEvent::Started(tool) => {
                    println!(
                        "[开始] {} {} 参数={}",
                        tool.tool_call_id,
                        tool.name.as_deref().unwrap_or("未知"),
                        json!(tool.input)
                    );
                }
                ToolEvent::Finished(tool) => {
                    let output = tool.output.unwrap_or(Value::Array(tool.content));
                    println!(
                        "[结束] {} {} 耗时(ms)={} 结果={output}",
                        tool.tool_call_id,
                        json!(tool.status),
                        json!(tool.duration_ms)
                    );
                }
            }
        })
        .spawn()
        .await?;
    let result = async {
        let session = agent.session(".").await?;
        session.prompt_with_tools(prompt).await
    }
    .await;
    agent.shutdown().await?;
    let reply = result?;
    println!("[回复] {}", reply.text);
    println!(
        "[历史] 共 {} 次调用，按首次出现顺序排列",
        reply.tool_calls.len()
    );
    for tool in reply.tool_calls {
        println!(
            "  {} {} {}",
            tool.tool_call_id,
            tool.name.as_deref().unwrap_or("未知"),
            json!(tool.status)
        );
    }
    Ok(())
}
