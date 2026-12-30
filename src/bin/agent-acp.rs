//! Setup is explicit and belongs to the CLI, never a dependency's build script.
use acp_rs::AgentKind;
use std::io::{self, IsTerminal, Write};

fn select(input: &str) -> Result<Vec<AgentKind>, String> {
    let mut selected = vec![];
    for token in input.split([',', ' ', '\t']).filter(|s| !s.is_empty()) {
        let kinds = if token.eq_ignore_ascii_case("all") || token == "全部" {
            AgentKind::ALL.to_vec()
        } else if let Ok(number) = token.parse::<usize>() {
            vec![
                *number
                    .checked_sub(1)
                    .and_then(|index| AgentKind::ALL.get(index))
                    .ok_or_else(|| {
                        format!("无效编号 {number}，请选择 1–{}。", AgentKind::ALL.len())
                    })?,
            ]
        } else {
            vec![
                token
                    .parse()
                    .map_err(|error: acp_rs::Error| error.to_string())?,
            ]
        };
        for kind in kinds {
            if !selected.contains(&kind) {
                selected.push(kind);
            }
        }
    }
    if selected.is_empty() {
        return Err("请选择至少一个 Agent，或输入 q 退出。".into());
    }
    Ok(selected)
}
fn usage() {
    println!(
        "agent-acp discover [--json]\nagent-acp probe ID version|initialize|session [ABSOLUTE_CWD]\nagent-acp setup [AGENT ... | all] [--offline]\n\n不带参数：打开 Agent 多选菜单。\n示例：agent-acp setup codex claude\n安装原生 CLI 到缓存，不修改全局配置；已有 CLI 优先复用。"
    );
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("错误：{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
async fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return Ok(());
    }
    if args == ["--version"] {
        println!("agent-acp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "probe") {
        use acp_rs::{Agent, ProbeLevel, ProbeOptions};
        let mut options = match args.get(2).map(String::as_str) {
            Some("version") if args.len() == 3 => ProbeOptions::new(ProbeLevel::Version),
            Some("initialize") if args.len() == 3 => ProbeOptions::new(ProbeLevel::Initialize),
            Some("session") if args.len() == 4 => ProbeOptions::new(ProbeLevel::Session),
            _ => {
                return Err(
                    "usage: agent-acp probe ID version|initialize|session [ABSOLUTE_CWD]".into(),
                );
            }
        };
        options.cwd = args.get(3).map(Into::into);
        let found = Agent::discover().await.map_err(|e| e.to_string())?;
        let runtime = found
            .runtimes
            .iter()
            .find(|r| r.id == args[1])
            .ok_or("runtime changed or missing; discover again")?;
        let report = runtime.probe(options).await.map_err(|e| e.to_string())?;
        println!(
            "{}",
            serde_json::to_string(&report).map_err(|e| e.to_string())?
        );
        if report.status != "ok" {
            return Err(report.status.into());
        }
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "discover") {
        if args.len() > 1 && args[1..] != ["--json"] {
            return Err("usage: agent-acp discover [--json]".into());
        }
        let found = acp_rs::Agent::discover().await.map_err(|e| e.to_string())?;
        if args.len() == 2 {
            println!(
                "{}",
                serde_json::to_string(&found).map_err(|e| e.to_string())?
            );
        } else {
            for r in &found.runtimes {
                println!(
                    "{}  {}  {:?}  {}  {}",
                    r.id,
                    r.edition,
                    r.source,
                    r.protocol,
                    r.executable.display()
                );
            }
            for service in &found.desktop_services {
                println!(
                    "desktop  {}  {}  {}",
                    service.edition,
                    service.protocol,
                    service.bundle.display()
                );
            }
            for issue in &found.issues {
                println!(
                    "! {}  {}  {}",
                    issue.edition,
                    issue.reason,
                    issue.path.display()
                );
            }
            println!("{} 个可选入口，尚未验证授权", found.runtimes.len());
        }
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "setup") {
        args.remove(0);
    }
    let offline = args.iter().any(|arg| arg == "--offline");
    args.retain(|arg| arg != "--offline");
    let selected = if args.is_empty() {
        if !io::stdin().is_terminal() {
            return Err(
                "非交互环境请指定 Agent，例如 agent-acp setup codex claude；不会等待输入。".into(),
            );
        }
        println!("\n选择要准备的 Agent（支持多选）\n");
        for (index, agent) in AgentKind::ALL.iter().enumerate() {
            println!("  {}  {}", index + 1, agent.name());
        }
        println!(
            "\n输入编号或名称，用空格/逗号分隔；all 全选，q 退出。\n已有 CLI 会复用，缺少的准备到 SDK/npm 缓存；不替换全局命令。"
        );
        loop {
            print!("选择 > ");
            io::stdout().flush().map_err(|e| e.to_string())?;
            let mut input = String::new();
            if io::stdin()
                .read_line(&mut input)
                .map_err(|e| e.to_string())?
                == 0
            {
                return Ok(());
            }
            if input.trim().eq_ignore_ascii_case("q") {
                return Ok(());
            }
            match select(input.trim()) {
                Ok(selection) => break selection,
                Err(error) => eprintln!("{error}"),
            }
        }
    } else {
        select(&args.join(" "))?
    };
    let mut failed = false;
    for kind in selected {
        println!(
            "\n正在准备 {}（缺少时使用 {}）…",
            kind.name(),
            kind.package()
        );
        let result = if offline {
            kind.install_offline().await
        } else {
            kind.install().await
        };
        match result {
            Ok(info) => println!(
                "✓ {} 已就绪 · {} · {}",
                kind.name(),
                info.version,
                if info.cached {
                    "SDK/npm 缓存"
                } else {
                    "已有 CLI"
                }
            ),
            Err(error) => {
                failed = true;
                eprintln!("✗ {}：{error}", kind.name());
            }
        }
    }
    if failed {
        return Err(
            "部分 Agent 准备失败；已完成的仍可使用，修复上述问题后可重新运行 setup。".into(),
        );
    }
    println!(
        "\n准备完成。SDK 使用 AgentKind::builder() 或 Agent::gemini()/qwen()/kimi()/copilot()/cursor() 等预设启动。\n新安装的 Agent 仍需原生账号登录或配置 Provider；本步骤不发起模型请求。"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_handles_mixed_names_duplicates_and_invalid_values() {
        assert_eq!(
            select("1, claude 1 OpenCode").unwrap(),
            [AgentKind::Codex, AgentKind::Claude, AgentKind::OpenCode]
        );
        assert_eq!(
            select("4,5 6 copilot 8").unwrap(),
            [
                AgentKind::Gemini,
                AgentKind::Qwen,
                AgentKind::Kimi,
                AgentKind::Copilot,
                AgentKind::Cursor
            ]
        );
        assert!(select("0").is_err());
        assert!(select("9").is_err());
        assert_eq!(select("all").unwrap(), AgentKind::ALL);
        assert!(select(" ").is_err());
        assert!(select("codex;touch /tmp/no").is_err());
    }
}
