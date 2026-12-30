//! Small preset resolver. No global installations or agent credential management.
use crate::{AgentBuilder, Command, Error, Result};
use std::path::{Path, PathBuf};
pub(crate) fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}
pub(crate) fn which(name: &Path) -> Option<PathBuf> {
    if name.components().count() > 1 {
        return executable(name).then(|| name.to_path_buf());
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|p| p.join(name))
        .find(|p| executable(p))
}
pub(crate) fn cache_root() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("AGENT_ACP_CACHE_DIR") {
        return Ok(root.into());
    }
    if let Some(root) = std::env::var_os("XDG_CACHE_HOME") {
        return Ok(PathBuf::from(root).join("agent-acp"));
    }
    Ok(PathBuf::from(
        std::env::var_os("HOME")
            .ok_or_else(|| Error::Unsupported("HOME or AGENT_ACP_CACHE_DIR required".into()))?,
    )
    .join(".cache/agent-acp"))
}
impl AgentBuilder {
    pub(crate) fn preset(mut self, package: &'static str) -> Self {
        self.package = Some(package);
        self
    }
    /// Require a local executable or an already cached pinned npm package.
    pub fn offline(mut self, value: bool) -> Self {
        self.offline = value;
        self
    }
    /// Prepare a preset without starting an agent session. Local commands are unchanged.
    /// If absent on PATH, the pinned native CLI is cached by npm, never globally installed.
    pub async fn prepare(self) -> Result<Self> {
        let mut prepared = self.prepare_cli().await?;
        if prepared.command.backend == crate::native::Backend::Claude {
            prepared.command =
                crate::claude_sdk::prepare(prepared.command, prepared.offline).await?;
        }
        Ok(prepared)
    }
    pub(crate) async fn prepare_cli(mut self) -> Result<Self> {
        if let Some(runtime) = &self.runtime {
            if self.command.executable != runtime.program()
                && self.command.backend != crate::native::Backend::ClaudeSdk
            {
                return Err(Error::InvalidConfig(
                    "cannot override a selected runtime".into(),
                ));
            }
            if self.command.backend != crate::native::Backend::ClaudeSdk {
                let protocol = runtime.protocol_args()?;
                if self
                    .command
                    .args
                    .iter()
                    .skip(protocol.len() + usize::from(runtime.interpreter.is_some()))
                    .any(|arg| protocol.contains(&arg.as_str()))
                {
                    return Err(Error::InvalidConfig(
                        "runtime already includes protocol arguments".into(),
                    ));
                }
            }
            runtime.validate().await?;
        }
        let Some(package) = self.package.take() else {
            return Ok(self);
        };
        if let Some(path) = which(&self.command.executable) {
            self.command.executable = path;
            return Ok(self);
        }
        if package == crate::cursor::PACKAGE {
            self.command.executable = crate::cursor::prepare(self.offline).await?;
            return Ok(self);
        }
        let npm = which(Path::new("npm")).ok_or_else(|| {
            Error::Unsupported("preset needs Node.js/npm or an explicit local executable".into())
        })?;
        // Reuse an exact cached version before allowing npm to access its registry.
        let mut ready = false;
        for offline in [true, false] {
            if !offline && self.offline {
                break;
            }
            let mut prepare = tokio::process::Command::new(&npm);
            prepare.args(["exec", "--yes", "--package", package]);
            if offline {
                prepare.arg("--offline");
            }
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(300),
                prepare
                    .args(["--", "node", "-e", ""])
                    .envs(&self.command.env)
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .map_err(|_| Error::Io(format!("preparing {package} timed out")))?
            .map_err(|e| Error::Io(e.to_string()))?;
            if output.status.success() {
                ready = true;
                break;
            }
            if !offline {
                return Err(Error::Io(format!(
                    "could not prepare {package}: {}\n{}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                        .chars()
                        .take(2048)
                        .collect::<String>()
                )));
            }
        }
        if !ready {
            return Err(Error::Unsupported(format!(
                "{package} is not available locally or in npm's cache; run agent-acp setup without --offline"
            )));
        }
        let binary = self.command.executable.to_string_lossy().into_owned();
        let original = self.command;
        let mut command = Command::new(npm)
            .args([
                "exec",
                "--yes",
                "--offline",
                "--package",
                package,
                "--",
                &binary,
            ])
            .args(original.args);
        command.env = original.env;
        command.backend = original.backend;
        self.command = command;
        Ok(self)
    }
}
