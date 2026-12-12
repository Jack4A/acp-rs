//! Prepares the official Claude Agent SDK and our small JS host adapter.
use crate::{Command, Error, Result, native::Backend};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
pub(crate) const VERSION: &str = "0.3.322";
const MANIFEST: &str = include_str!("../bridge/package.json");
const LOCK: &str = include_str!("../bridge/package-lock.json");
const BRIDGE: &str = include_str!("../bridge/claude.mjs");
pub(crate) async fn ensure(offline: bool) -> Result<PathBuf> {
    let root = crate::presets::cache_root()?;
    std::fs::create_dir_all(&root).map_err(io)?;
    let destination = root.join(format!("claude-sdk-{VERSION}"));
    if !ready(&destination) {
        let npm = crate::presets::which(Path::new("npm")).ok_or_else(|| {
            Error::Unsupported("Claude Agent SDK preparation requires Node.js/npm".into())
        })?;
        let staging = tempfile::tempdir_in(&root).map_err(io)?;
        std::fs::write(staging.path().join("package.json"), MANIFEST).map_err(io)?;
        std::fs::write(staging.path().join("package-lock.json"), LOCK).map_err(io)?;
        let mut install = tokio::process::Command::new(npm);
        install
            .args(["ci", "--omit=dev", "--no-audit", "--no-fund"])
            .arg("--prefix")
            .arg(staging.path())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        if offline {
            install.arg("--offline");
        }
        let output = tokio::time::timeout(Duration::from_secs(300), install.output())
            .await
            .map_err(|_| Error::Io("Claude Agent SDK installation timed out".into()))?
            .map_err(io)?;
        if !output.status.success() {
            return Err(Error::Io(format!(
                "Claude Agent SDK installation failed: {}",
                String::from_utf8_lossy(&output.stderr)
                    .chars()
                    .take(2048)
                    .collect::<String>()
            )));
        }
        match std::fs::rename(staging.path(), &destination) {
            Ok(()) => {}
            Err(_) if ready(&destination) => {}
            Err(e) => return Err(io(e)),
        }
    }
    // Hashed bridge files are immutable, so concurrent Agents can share one SDK cache.
    let hash = BRIDGE.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let path = destination.join(format!("bridge-{hash:016x}.mjs"));
    if !path.exists() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(&destination).map_err(io)?;
        file.write_all(BRIDGE.as_bytes()).map_err(io)?;
        match file.persist_noclobber(&path) {
            Ok(_) => {}
            Err(_) if path.exists() => {}
            Err(e) => return Err(io(e.error)),
        }
    }
    Ok(path)
}
fn ready(root: &Path) -> bool {
    std::fs::read(root.join("node_modules/@anthropic-ai/claude-agent-sdk/package.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|value| value["version"] == VERSION)
}
fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}
pub(crate) async fn prepare(mut native: Command, offline: bool, bundled: bool) -> Result<Command> {
    // Resolve cached npm launchers once, so each SDK Session starts the actual
    // CLI directly instead of keeping an extra npm process alive per Session.
    if native.args.first().is_some_and(|arg| arg == "exec")
        && let Some(split) = native.args.iter().position(|arg| arg == "--")
    {
        let script = "const fs=require('fs'),p=require('path');for(const d of process.env.PATH.split(p.delimiter)){const f=p.join(d,'claude');if(fs.existsSync(f)){console.log(fs.realpathSync(f));break}}";
        let output = tokio::time::timeout(
            Duration::from_secs(60),
            tokio::process::Command::new(&native.executable)
                .args(&native.args[..=split])
                .args(["node", "-e", script])
                .envs(&native.env)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await;
        if let Ok(Ok(output)) = output {
            let resolved = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if output.status.success()
                && Path::new(&resolved).is_absolute()
                && Path::new(&resolved).is_file()
            {
                native.executable = PathBuf::from(resolved);
                native.args.clear();
            }
        }
    }
    let bridge = ensure(offline).await?;
    let node = crate::presets::which(Path::new("node"))
        .ok_or_else(|| Error::Unsupported("Claude Agent SDK bridge requires Node.js".into()))?;
    let spec = if bundled {
        serde_json::Value::Null
    } else {
        serde_json::json!({"executable":native.executable,"args":native.args})
    };
    let mut command = Command::new(node).arg(bridge.to_string_lossy());
    native
        .env
        .insert("AGENT_ACP_CLAUDE_COMMAND".into(), spec.to_string());
    command.env = native.env;
    command.backend = Backend::ClaudeSdk;
    Ok(command)
}
