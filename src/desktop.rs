//! Optional desktop transports. The embedded script uses only Node built-ins.
//! The normal ACP transport remains responsible for routing and permissions.
use crate::{
    Agent, AgentBuilder, Command, Error, Result, Runtime, native::Backend, presets::which,
};
use std::path::{Path, PathBuf};

fn bridge(protocol: &str) -> Result<Command> {
    let node = which(Path::new(if cfg!(windows) { "node.exe" } else { "node" }))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| Error::Unsupported("desktop bridge requires Node.js 22+ on PATH".into()))?;
    let script = if protocol == "wbipc" {
        concat!(
            include_str!("../bridge/workbuddy-lib.mjs"),
            "\n",
            include_str!("../bridge/workbuddy.mjs"),
            "\n",
            include_str!("../bridge/desktop.mjs")
        )
    } else if protocol == "doubao-desktop" {
        concat!(
            include_str!("../bridge/doubao-mac.js"),
            "\n",
            include_str!("../bridge/doubao-desktop.mjs"),
            "\n",
            include_str!("../bridge/desktop.mjs")
        )
    } else if protocol == "codex-ws" {
        include_str!("../bridge/codex-ws.mjs")
    } else if protocol == "opencode-server" {
        concat!(
            include_str!("../bridge/opencode-server.mjs"),
            "\n",
            include_str!("../bridge/desktop.mjs")
        )
    } else {
        include_str!("../bridge/desktop.mjs")
    };
    Ok(Command::new(node)
        .args(["--input-type=module", "--eval", script])
        .env("ACP_DESKTOP_PROTOCOL", protocol))
}

fn fixed_bridge(command: Command) -> AgentBuilder {
    let mut builder = AgentBuilder::new(command.env("NODE_OPTIONS", ""));
    builder.desktop_launch = Some(std::sync::Arc::new(builder.command.clone()));
    builder
}

pub(crate) fn codex_ws(port: u16) -> Result<AgentBuilder> {
    let mut command = bridge("codex-ws")?.env("ACP_CODEX_WS_PORT", port.to_string());
    command.backend = Backend::Codex;
    Ok(fixed_bridge(command))
}

pub(crate) fn opencode_server(runtime: &Runtime, cwd: Option<PathBuf>) -> Result<AgentBuilder> {
    let cwd = match cwd {
        Some(path) => path,
        None => std::env::current_dir().map_err(|e| Error::Io(e.to_string()))?,
    };
    if !cwd.is_absolute()
        || !cwd.is_dir()
        || cwd.to_str().is_none()
        || runtime.interpreter.is_some()
        || runtime.executable.to_str().is_none()
    {
        return Err(Error::InvalidConfig(
            "OpenCode service requires a native CLI and absolute workspace".into(),
        ));
    }
    Ok(fixed_bridge(
        bridge("opencode-server")?
            .env("ACP_OPENCODE_CLI", runtime.executable.to_string_lossy())
            .env("ACP_OPENCODE_CWD", cwd.to_string_lossy()),
    ))
}

pub(crate) async fn doubao_desktop(
    bundle: &Path,
    cwd: Option<PathBuf>,
    auto_start: bool,
) -> Result<AgentBuilder> {
    let root = match cwd {
        Some(p) => p,
        None => std::env::current_dir().map_err(|e| Error::Io(e.to_string()))?,
    };
    if !cfg!(target_os = "macos")
        || !root.is_absolute()
        || root.to_str().is_none()
        || !root.is_dir()
        || !bundle.is_absolute()
        || bundle.to_str().is_none()
        || bundle.canonicalize().ok().as_deref() != Some(bundle)
    {
        return Err(Error::InvalidConfig(
            "Doubao Work requires a local macOS bundle and absolute workspace".into(),
        ));
    }
    // Verify the publisher before asking Launch Services to open anything.
    let signature=tokio::time::timeout(std::time::Duration::from_secs(12),
        tokio::process::Command::new("/usr/bin/codesign")
        .args(["--verify",r#"-R=anchor apple generic and identifier "com.work.pc.doubao" and certificate leaf[subject.OU] = "96L78H6LMH""#])
        .arg(bundle).kill_on_drop(true).output()).await;
    if !matches!(signature,Ok(Ok(out)) if out.status.success()) {
        return Err(Error::Unsupported(
            "cannot verify the installed Doubao Work publisher".into(),
        ));
    }
    Ok(fixed_bridge(
        bridge("doubao-desktop")?
            .env("ACP_DB_BUNDLE", bundle.to_string_lossy())
            .env("ACP_DB_CWD", root.to_string_lossy())
            .env("ACP_DB_START", if auto_start { "1" } else { "0" }),
    ))
}

pub(crate) fn workbuddy(edition: &str, dir: &Path, cwd: &Path) -> Result<AgentBuilder> {
    if !cwd.is_absolute() || cwd.to_str().is_none() || dir.to_str().is_none() {
        return Err(Error::InvalidConfig(
            "WorkBuddy requires an absolute workspace".into(),
        ));
    }
    let mut builder = AgentBuilder::new(
        bridge("wbipc")?
            .env("ACP_WB_EDITION", edition)
            .env("ACP_WB_CONFIG", dir.to_string_lossy())
            .env("ACP_WB_CWD", cwd.to_string_lossy())
            .env("NODE_OPTIONS", ""),
    );
    builder.desktop_launch = Some(std::sync::Arc::new(builder.command.clone()));
    Ok(builder)
}

impl Agent {
    /// Attach to the signed macOS Doubao Work application. The app retains its login.
    pub async fn doubao_desktop(cwd: impl Into<PathBuf>, auto_start: bool) -> Result<AgentBuilder> {
        let mut opts = crate::ConnectOptions::new("doubao-work");
        opts.transport = crate::Transport::DoubaoDesktop;
        opts.cwd = Some(cwd.into());
        opts.auto_start = auto_start;
        opts.builder().await
    }

    /// WorkBuddy's official Local Assistant service, scoped to a single PC assistant.
    /// A host-supplied OAuth user token is required. This never enables remote access.
    pub fn workbuddy_assistant() -> Result<AgentBuilder> {
        Ok(AgentBuilder::new(
            bridge("workbuddy-assistant")?.env("ACP_WORKBUDDY_USER_ACCESS_TOKEN", ""),
        ))
    }

    /// Server-side Doubao Work OpenAPI. Supply the authorized user's access
    /// token only in this builder's environment (ACP_DOUBAO_USER_ACCESS_TOKEN).
    pub fn doubao_work(model_id: impl Into<String>) -> Result<AgentBuilder> {
        let model = model_id.into();
        if model.trim().is_empty() {
            return Err(Error::InvalidConfig(
                "Doubao Work requires a model ID".into(),
            ));
        }
        Ok(AgentBuilder::new(
            bridge("doubao-work")?
                .env("ACP_DOUBAO_USER_ACCESS_TOKEN", "")
                .env("ACP_DOUBAO_MODEL", model),
        ))
    }

    /// Attach to an explicitly authorized local Kimi Code KAP endpoint.
    /// The caller supplies the port and workspace. No server or secrets are discovered.
    pub fn kimi_desktop(port: u16, cwd: impl Into<PathBuf>) -> Result<AgentBuilder> {
        let cwd = cwd.into();
        if port == 0 || !cwd.is_absolute() || cwd.to_str().is_none() {
            return Err(Error::InvalidConfig(
                "KAP requires a local port and absolute workspace".into(),
            ));
        }
        let command = bridge("kap")?
            .env("ACP_KAP_ORIGIN", format!("http://127.0.0.1:{port}"))
            .env("ACP_KAP_CWD", cwd.to_string_lossy())
            .env("ACP_KAP_BEARER", "");
        Ok(AgentBuilder::new(command))
    }
}

impl Runtime {
    /// Explicit alternative for QwenWork CN accounts that cannot use ACP.
    /// No session or prompt is automatically replayed across transports.
    pub fn stream_json_builder(&self) -> Result<AgentBuilder> {
        if self.agent != "qwenwork-cn" || self.bundle.is_none() {
            return Err(Error::Unsupported(
                "stream-json requires QwenWork CN".into(),
            ));
        }
        let mut builder = self.builder()?;
        builder.command.args.clear();
        builder.command.backend = Backend::QwenWork;
        Ok(builder)
    }
}

pub(crate) fn launch(command: Command) -> Result<Command> {
    if command.backend != Backend::QwenWork {
        return Ok(command);
    }
    if !command.args.is_empty() {
        return Err(Error::InvalidConfig(
            "QwenWork manages its own arguments".into(),
        ));
    }
    let mut wrapped = bridge("qwenwork")?;
    wrapped.env.extend(command.env);
    Ok(wrapped
        .env("ACP_DESKTOP_PROTOCOL", "qwenwork")
        .env("ACP_QWENWORK_CLI", command.executable.to_string_lossy()))
}
