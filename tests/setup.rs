#![cfg(unix)]
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output, Stdio},
};
fn script(path: &Path, content: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{content}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agent-acp"))
        .args(args)
        .env("PATH", dir)
        .env("HOME", dir)
        .env("SETUP_LOG", dir.join("calls"))
        .env("SETUP_CACHE", dir.join("cache"))
        .env("AGENT_ACP_CACHE_DIR", dir.join("runtime"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}
#[test]
fn existing_clis_are_reused_without_package_installation_or_model_sessions() {
    let temp = tempfile::tempdir().unwrap();
    for agent in [
        "codex",
        "opencode",
        "gemini",
        "qwen",
        "kimi",
        "copilot",
        "cursor-agent",
    ] {
        script(
            &temp.path().join(agent),
            "test \"$*\" = --version || exit 90\necho local-1.0",
        );
    }
    script(&temp.path().join("npm"), "exit 99");
    let output = run(
        temp.path(),
        &[
            "setup",
            "codex",
            "opencode",
            "gemini",
            "qwen",
            "kimi",
            "copilot",
            "cursor",
            "--offline",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .matches("local-1.0")
            .count(),
        7
    );
}
#[test]
fn copilot_cached_version_check_removes_both_protocol_flags() {
    let temp = tempfile::tempdir().unwrap();
    script(
        &temp.path().join("npm"),
        r#"
printf '%s\n' "$*" >> "$SETUP_LOG"
case "$*" in
  *--acp*|*--stdio*) exit 91 ;;
  *--version*) echo copilot-cached ;;
esac
"#,
    );
    let output = run(temp.path(), &["setup", "copilot", "--offline"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let calls = std::fs::read_to_string(temp.path().join("calls")).unwrap();
    assert!(calls.contains("@github/copilot@1.0.109"));
    assert!(calls.lines().last().unwrap().ends_with("copilot --version"));
}
#[test]
#[cfg(all(
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
fn cursor_private_archive_cache_is_reused_offline_and_missing_cache_is_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let absent = run(temp.path(), &["setup", "cursor", "--offline"]);
    assert!(!absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stderr).contains("not cached"));
    let os = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let cache = temp
        .path()
        .join(format!("runtime/cursor-2026.11.11-b912975-{os}-{arch}"));
    std::fs::create_dir_all(&cache).unwrap();
    script(
        &cache.join("cursor-agent"),
        "test \"$*\" = --version || exit 90\necho cursor-cached",
    );
    let cached = run(temp.path(), &["setup", "cursor", "--offline"]);
    assert!(
        cached.status.success(),
        "{}",
        String::from_utf8_lossy(&cached.stderr)
    );
    assert!(String::from_utf8_lossy(&cached.stdout).contains("cursor-cached"));
}
#[test]
fn cache_miss_installs_pinned_native_package_once_and_reuses_it_offline() {
    let temp = tempfile::tempdir().unwrap();
    script(
        &temp.path().join("npm"),
        r#"
printf '%s\n' "$*" >> "$SETUP_LOG"
case "$*" in
  *--version*) echo cached-1.0 ;;
  *--offline*) test -f "$SETUP_CACHE" || exit 1 ;;
  *) : > "$SETUP_CACHE" ;;
esac
"#,
    );
    let missed = run(temp.path(), &["setup", "codex", "--offline"]);
    assert!(!missed.status.success());
    assert!(!temp.path().join("cache").exists());
    let installed = run(temp.path(), &["setup", "codex"]);
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let again = run(temp.path(), &["setup", "codex", "--offline"]);
    assert!(again.status.success());
    let calls = std::fs::read_to_string(temp.path().join("calls")).unwrap();
    let lines = calls.lines().collect::<Vec<_>>();
    assert_eq!(lines.iter().filter(|s| !s.contains("--offline")).count(), 1);
    assert!(lines.iter().all(|s| s.contains("@openai/codex@0.166.0")));
    assert!(!calls.contains("agentclientprotocol"));
    assert_eq!(
        lines
            .iter()
            .filter(|s| s.ends_with("codex --version"))
            .count(),
        2
    );
}
#[test]
fn noninteractive_and_invalid_inputs_never_download_or_wait_for_input() {
    let temp = tempfile::tempdir().unwrap();
    script(&temp.path().join("npm"), ": > \"$SETUP_LOG\"\nexit 1");
    for args in [
        vec!["setup"],
        vec!["setup", "unknown"],
        vec!["setup", "codex", "invalid"],
    ] {
        let output = run(temp.path(), &args);
        assert!(!output.status.success());
        assert!(!temp.path().join("calls").exists());
    }
}

#[test]
fn desktop_discovery_is_separate_from_the_setup_catalog() {
    use acp_rs::AgentKind;
    assert_eq!(
        AgentKind::ALL.map(AgentKind::id),
        [
            "codex", "claude", "opencode", "gemini", "qwen", "kimi", "copilot", "cursor"
        ]
    );
    assert!("qoder".parse::<AgentKind>().is_err());
    let temp = tempfile::tempdir().unwrap();
    for name in ["codex", "cursor", "qodercli", "npm"] {
        script(&temp.path().join(name), "echo launched >> \"$SETUP_LOG\"");
    }
    let result = run(temp.path(), &["discover", "--json"]);
    assert!(result.status.success());
    let data: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let ids: Vec<_> = data["runtimes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["source"] == "path")
        .map(|r| r["agent"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["codex", "qoder"]);
    #[cfg(target_os = "macos")]
    {
        let path = temp
            .path()
            .join("Library/Application Support/doubao_cli/app/current/doubao");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, "echo launched >> \"$SETUP_LOG\"");
        let result = run(temp.path(), &["discover", "--json"]);
        let data: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(
            data["runtimes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["source"] == "path"
                    && r["agent"] == "doubao"
                    && r["executable"] == path.to_str().unwrap())
        );
    }
    assert!(!temp.path().join("calls").exists());
    assert!(!temp.path().join("runtime").exists());
}
