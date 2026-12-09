//! Cursor's official standalone archive, installed privately without its global installer.
use crate::{Error, Result};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
pub(crate) const VERSION: &str = "2026.11.11-b912975";
pub(crate) const PACKAGE: &str = "cursor-agent@2026.11.11-b912975";
fn platform() -> Result<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        _ => return Err(Error::Unsupported(
            "Cursor cached archive installation currently supports macOS/Linux; use executable(...) for an existing CLI".into(),
        )),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err(Error::Unsupported("Cursor archive architecture".into())),
    };
    Ok((os, arch))
}
pub(crate) async fn prepare(offline: bool) -> Result<PathBuf> {
    let (os, arch) = platform()?;
    let root = crate::presets::cache_root()?;
    std::fs::create_dir_all(&root).map_err(io)?;
    let destination = root.join(format!("cursor-{VERSION}-{os}-{arch}"));
    let program = destination.join("cursor-agent");
    if program.is_file() {
        return Ok(program);
    }
    if offline {
        return Err(Error::Unsupported(format!(
            "Cursor {VERSION} is not cached; run agent-acp setup cursor without --offline"
        )));
    }
    let curl = crate::presets::which(Path::new("curl"))
        .ok_or_else(|| Error::Unsupported("Cursor archive preparation requires curl".into()))?;
    let tar = crate::presets::which(Path::new("tar"))
        .ok_or_else(|| Error::Unsupported("Cursor archive preparation requires tar".into()))?;
    let stage = tempfile::tempdir_in(&root).map_err(io)?;
    let archive = stage.path().join("cursor.tar.gz");
    let unpack = stage.path().join("unpacked");
    std::fs::create_dir(&unpack).map_err(io)?;
    let url =
        format!("https://downloads.cursor.com/lab/{VERSION}/{os}/{arch}/agent-cli-package.tar.gz");
    checked(
        tokio::process::Command::new(curl)
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--max-time",
                "900",
                "--connect-timeout",
                "30",
                "--output",
            ])
            .arg(&archive)
            .arg(&url),
    )
    .await?;
    checked(
        tokio::process::Command::new(tar)
            .args(["-xzf"])
            .arg(&archive)
            .args(["--strip-components=1", "-C"])
            .arg(&unpack),
    )
    .await?;
    if !unpack.join("cursor-agent").is_file() {
        return Err(Error::Io(
            "Cursor archive has no cursor-agent executable".into(),
        ));
    }
    std::fs::write(
        unpack.join("agent-acp-source.json"),
        serde_json::json!({"version":VERSION,"archive":url}).to_string(),
    )
    .map_err(io)?;
    match std::fs::rename(&unpack, &destination) {
        Ok(()) => {}
        Err(_) if program.is_file() => {}
        Err(e) => return Err(io(e)),
    }
    Ok(program)
}
async fn checked(command: &mut tokio::process::Command) -> Result<()> {
    let output = tokio::time::timeout(
        Duration::from_secs(930),
        command
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| Error::Io("Cursor archive preparation timed out".into()))?
    .map_err(io)?;
    if !output.status.success() {
        return Err(Error::Io(format!(
            "Cursor archive preparation failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(2048)
                .collect::<String>()
        )));
    }
    Ok(())
}
fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}
