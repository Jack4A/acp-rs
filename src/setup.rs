//! Built-in native CLI catalog and explicit setup. Never runs during Cargo builds.
use crate::{Agent, AgentBuilder, Command, Error, Result, models, native};
use std::{path::PathBuf, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Codex,
    Claude,
    OpenCode,
    Gemini,
    Qwen,
    Kimi,
    Copilot,
    Cursor,
}
impl AgentKind {
    pub const ALL: [Self; 8] = [
        Self::Codex,
        Self::Claude,
        Self::OpenCode,
        Self::Gemini,
        Self::Qwen,
        Self::Kimi,
        Self::Copilot,
        Self::Cursor,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::OpenCode => "opencode",
            Self::Gemini => "gemini",
            Self::Qwen => "qwen",
            Self::Kimi => "kimi",
            Self::Copilot => "copilot",
            Self::Cursor => "cursor",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Gemini => "Gemini CLI",
            Self::Qwen => "Qwen Code",
            Self::Kimi => "Kimi Code",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Cursor => "Cursor CLI",
        }
    }
    /// Pinned fallback runtime identifier. Cursor uses an archive, not an npm package.
    pub fn package(self) -> &'static str {
        match self {
            Self::Codex => "@openai/codex@0.166.0",
            Self::Claude => "@anthropic-ai/claude-code@2.1.100",
            Self::OpenCode => "opencode-ai@1.19.5",
            Self::Gemini => "@google/gemini-cli@0.68.0",
            Self::Qwen => "@qwen-code/qwen-code@0.27.2",
            Self::Kimi => "@moonshot-ai/kimi-code@2.5.3",
            Self::Copilot => "@github/copilot@1.0.109",
            Self::Cursor => crate::cursor::PACKAGE,
        }
    }
    pub fn executable(self) -> &'static str {
        match self {
            Self::Cursor => "cursor-agent",
            _ => self.id(),
        }
    }
    pub fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["app-server"],
            Self::Claude => &[],
            Self::OpenCode | Self::Kimi | Self::Cursor => &["acp"],
            Self::Gemini | Self::Qwen => &["--acp"],
            Self::Copilot => &["--acp", "--stdio"],
        }
    }
    pub fn builder(self) -> AgentBuilder {
        let (adapter, backend) = match self {
            Self::Codex => (models::Adapter::Codex, native::Backend::Codex),
            Self::Claude => (models::Adapter::Claude, native::Backend::Claude),
            Self::OpenCode => (models::Adapter::OpenCode, native::Backend::Acp),
            _ => (models::Adapter::Acp, native::Backend::Acp),
        };
        let mut builder = Agent::command(self.executable())
            .args(self.arguments().iter().copied())
            .preset(self.package())
            .model_adapter(adapter, self);
        builder.command.backend = backend;
        builder
    }
    /// Use an existing CLI, or prepare the pinned native CLI in a private cache.
    /// Checks --version; never creates a model session or changes authentication.
    pub async fn install(self) -> Result<Installation> {
        self.install_inner(false).await
    }
    /// Same check without permitting network downloads.
    pub async fn install_offline(self) -> Result<Installation> {
        self.install_inner(true).await
    }
    async fn install_inner(self, offline: bool) -> Result<Installation> {
        let prepared = self.builder().offline(offline).prepare_cli().await?;
        let mut command = prepared.command;
        // The launcher may be npm exec; remove only the native protocol arguments.
        command
            .args
            .truncate(command.args.len().saturating_sub(self.arguments().len()));
        command.args.push("--version".into());
        let mut version = check_version(&command).await?;
        if self == Self::Claude {
            crate::claude_sdk::ensure(offline).await?;
            version.push_str(&format!(
                "; Claude Agent SDK {}",
                crate::claude_sdk::VERSION
            ));
        }
        let cached = command.args.first().is_some_and(|arg| arg == "exec")
            || (self == Self::Cursor
                && crate::presets::cache_root()
                    .is_ok_and(|root| command.executable.starts_with(root)));
        Ok(Installation {
            agent: self,
            version,
            launcher: command.executable,
            cached,
        })
    }
}
impl std::str::FromStr for AgentKind {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.id().eq_ignore_ascii_case(value))
            .ok_or_else(|| {
                Error::InvalidConfig(format!(
                    "unknown agent {value:?}; choose one of {}",
                    Self::ALL
                        .iter()
                        .map(|agent| agent.id())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })
    }
}
#[derive(Debug, Clone)]
pub struct Installation {
    pub agent: AgentKind,
    pub version: String,
    /// Native executable, or npm when using its pinned offline cache.
    pub launcher: PathBuf,
    pub cached: bool,
}
async fn check_version(command: &Command) -> Result<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(60),
        tokio::process::Command::new(&command.executable)
            .args(&command.args)
            .envs(&command.env)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| Error::Io("agent version check timed out".into()))?
    .map_err(|e| Error::Io(e.to_string()))?;
    if !output.status.success() {
        return Err(Error::Io(format!(
            "CLI check failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(1024)
                .collect::<String>()
        )));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if version.is_empty() {
        return Err(Error::Io("CLI --version returned no version".into()));
    }
    Ok(version)
}
