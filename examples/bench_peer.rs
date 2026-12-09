//! Deterministic ACP peer used ONLY to isolate client overhead from LLM latency.
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
fn main() -> anyhow::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut sessions = 0;
    for line in io::stdin().lock().lines() {
        let r: Value = serde_json::from_str(&line?)?;
        let id = &r["id"];
        let result = match r["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":1,"agentCapabilities":{},"authMethods":[]})
            }
            Some("session/new") => {
                sessions += 1;
                json!({"sessionId":format!("bench-{sessions}")})
            }
            Some("session/prompt") => {
                let p = r["params"]["prompt"][0]["text"].as_str().unwrap_or("1");
                let count = p.parse::<usize>().unwrap_or(1);
                let sid = &r["params"]["sessionId"];
                for _ in 0..count {
                    serde_json::to_writer(
                        &mut out,
                        &json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}}}}),
                    )?;
                    out.write_all(b"\n")?;
                }
                json!({"stopReason":"end_turn"})
            }
            _ => continue,
        };
        serde_json::to_writer(&mut out, &json!({"jsonrpc":"2.0","id":id,"result":result}))?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}
