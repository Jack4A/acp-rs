//! One deterministic, native connection. Discovery is passive. Login, remote
//! services and sending prompts are never side effects of trying another route.
use crate::{Agent, AgentBuilder, Error, Preference, Result, Search, Source};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    #[default]
    Auto,
    /// Require a desktop session service. Never fall back to a bundled CLI.
    Desktop,
    Native,
    Kap,
    Wbipc,
    CodexWs,
    OpencodeServer,
    CodebuddyIde,
    DshBridge,
    StreamJson,
    WorkbuddyAssistant,
    DoubaoWork,
    DoubaoDesktop,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectOptions {
    pub edition: String,
    #[serde(default)]
    pub search: Search,
    pub preference: Option<Preference>,
    #[serde(default)]
    pub transport: Transport,
    pub cwd: Option<PathBuf>,
    pub model_id: Option<String>,
    /// On macOS, launch a supported desktop service when it is missing.
    #[serde(default)]
    pub auto_start: bool,
    /// Explicit loopback endpoint for an already running, user-selected server.
    pub server_port: Option<u16>,
}

/// No secrets or user identifiers. This describes routing, not login success.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionRoute {
    pub edition: String,
    pub source: &'static str,
    pub protocol: String,
    pub runtime_id: Option<String>,
    pub login: &'static str,
}

impl Agent {
    pub async fn connect(edition: &str) -> Result<Self> {
        ConnectOptions::new(edition).builder().await?.spawn().await
    }
    pub fn route(&self) -> Option<&ConnectionRoute> {
        self.1.as_deref()
    }
}

impl ConnectOptions {
    pub fn new(edition: &str) -> Self {
        Self {
            edition: edition.into(),
            ..Self::default()
        }
    }

    pub async fn builder(mut self) -> Result<AgentBuilder> {
        use Transport::*;
        let pref = self.preference.unwrap_or(Preference::PreferDesktop);
        let cli_only = matches!(pref, Preference::CliOnly);
        let edition = self.edition.as_str();
        if self.transport == Desktop {
            self.transport = match edition {
                "workbuddy" | "workbuddy-ai" => Wbipc,
                "kimi" | "kimi-preview" | "kimi-canary" => Kap,
                "dsh" => DshBridge,
                "doubao-work" => DoubaoDesktop,
                _ => {
                    return Err(Error::Unsupported(format!(
                        "{edition} has no verified desktop session service"
                    )));
                }
            };
        }
        if self.model_id.is_some() && self.transport != DoubaoWork {
            return Err(Error::InvalidConfig(
                "modelId is only for Doubao Work OpenAPI".into(),
            ));
        }
        if self.auto_start
            && (cli_only
                || self.search.application_dirs.is_some()
                || !matches!(
                    (edition, self.transport),
                    ("workbuddy" | "workbuddy-ai", Auto | Wbipc)
                        | ("kimi" | "kimi-preview" | "kimi-canary", Auto | Kap)
                        | ("dsh", Auto | DshBridge)
                        | ("doubao-work", Auto | DoubaoDesktop)
                ))
        {
            return Err(Error::InvalidConfig(
                "autoStart requires a supported desktop route with default application roots"
                    .into(),
            ));
        }
        if matches!(self.transport, CodexWs) != self.server_port.is_some()
            || self.server_port == Some(0)
        {
            return Err(Error::InvalidConfig(
                "serverPort is required only for codex-ws".into(),
            ));
        }
        let mut route = ConnectionRoute {
            edition: self.edition.clone(),
            source: "service",
            protocol: String::new(),
            runtime_id: None,
            login: "oauth",
        };
        let mut builder = match (edition, self.transport) {
            ("chatgpt" | "codex", CodexWs) if !cli_only => {
                route.protocol = "codex-ws".into();
                route.login = "native";
                crate::desktop::codex_ws(self.server_port.unwrap())?
            }
            ("opencode", OpencodeServer) if !cli_only => {
                route.protocol = "opencode-server".into();
                route.login = "native";
                let found = self.search.discover().await?;
                let runtime = found.select(edition, pref)?;
                runtime.validate().await?;
                route.runtime_id = Some(runtime.id.clone());
                crate::desktop::opencode_server(runtime, self.cwd)?
            }
            ("workbuddy", WorkbuddyAssistant) if !cli_only => {
                route.protocol = "workbuddy-assistant".into();
                Agent::workbuddy_assistant()?
            }
            ("doubao-work", DoubaoWork) if !cli_only => {
                route.protocol = "doubao-work".into();
                Agent::doubao_work(self.model_id.unwrap_or_default())?
            }
            ("doubao-work", DoubaoDesktop)
            | (_, Auto | Native | Kap | Wbipc | DshBridge | StreamJson)
            | ("codebuddy", CodebuddyIde) => {
                let default_apps = self.search.application_dirs.is_none();
                let found = self.search.discover().await?;
                if edition == "doubao-work" && matches!(self.transport, Auto | DoubaoDesktop) {
                    if !cli_only
                        && default_apps
                        && let Some(service) = found.desktop_services.first()
                    {
                        if found.desktop_services.len() != 1 {
                            return Err(Error::Unsupported(
                                "multiple Doubao Work bundles in standard folders".into(),
                            ));
                        }
                        route.protocol = service.protocol.into();
                        route.source = "desktop";
                        route.login = "desktop";
                        let mut bridge = crate::desktop::doubao_desktop(
                            &service.bundle,
                            self.cwd,
                            self.auto_start,
                        )
                        .await?;
                        bridge.route = Some(route);
                        return Ok(bridge.offline(true));
                    }
                    if self.auto_start || self.transport == DoubaoDesktop {
                        return Err(Error::Unsupported(
                            "Doubao Work requires the installed macOS app in a default folder"
                                .into(),
                        ));
                    }
                } else if self.auto_start {
                    activate(edition, &found).await?;
                }
                if edition == "dsh"
                    && !cli_only
                    && default_apps
                    && matches!(self.transport, Auto | DshBridge)
                    && found
                        .runtimes
                        .iter()
                        .any(|r| r.edition == edition && r.source == Source::Desktop)
                    && let Some(command) = dsh_bridge()?
                {
                    route.source = "desktop";
                    route.protocol = "dsh-bridge".into();
                    route.login = "desktop";
                    let mut bridge = AgentBuilder::new(command);
                    bridge.desktop_launch = Some(std::sync::Arc::new(bridge.command.clone()));
                    bridge.route = Some(route);
                    return Ok(bridge.offline(true));
                }
                if self.transport == DshBridge || (self.auto_start && edition == "dsh") {
                    return Err(Error::Unsupported(
                        "no running DSH Agent Bridge registration".into(),
                    ));
                }
                if matches!(edition, "workbuddy" | "workbuddy-ai")
                    && !cli_only
                    && matches!(self.transport, Auto | Wbipc)
                    && default_apps
                    && (found
                        .runtimes
                        .iter()
                        .any(|r| r.edition == edition && r.source == Source::Desktop)
                        || found.issues.iter().any(|i| i.edition == edition))
                    && let Some(dir) = workbuddy_dir(edition)?
                {
                    let cwd = match self.cwd {
                        Some(cwd) => cwd,
                        None => std::env::current_dir().map_err(|e| Error::Io(e.to_string()))?,
                    };
                    let mut bridge = crate::desktop::workbuddy(edition, &dir, &cwd)?;
                    route.source = "desktop";
                    route.protocol = "wbipc".into();
                    route.login = "desktop";
                    bridge.route = Some(route);
                    return Ok(bridge.offline(true));
                }
                if self.transport == Wbipc
                    || (self.auto_start && matches!(edition, "workbuddy" | "workbuddy-ai"))
                {
                    return Err(Error::Unsupported(
                        "no matching WorkBuddy desktop service".into(),
                    ));
                }
                let desktop = if matches!(edition, "kimi" | "kimi-preview" | "kimi-canary")
                    && !cli_only
                    && matches!(self.transport, Auto | Kap)
                {
                    let bundles: Vec<_> = found
                        .issues
                        .iter()
                        .filter(|i| i.edition == edition && i.reason == "kapEndpointRequired")
                        .map(|i| i.path.clone())
                        .chain(
                            found
                                .runtimes
                                .iter()
                                .filter(|r| r.edition == edition)
                                .filter_map(|r| r.bundle.clone()),
                        )
                        .collect();
                    kimi::active(bundles).await?
                } else {
                    None
                };
                if let Some((port, bearer)) = desktop {
                    route.source = "desktop";
                    route.protocol = "kap".into();
                    route.login = "desktop";
                    let cwd = match self.cwd {
                        Some(p) => p,
                        None => std::env::current_dir().map_err(|e| Error::Io(e.to_string()))?,
                    };
                    let mut bridge = Agent::kimi_desktop(port, cwd)?
                        .env("ACP_KAP_BEARER", bearer)
                        .env("ACP_KAP_REGISTRY", "1")
                        .env("NODE_OPTIONS", "");
                    bridge.desktop_launch = Some(std::sync::Arc::new(bridge.command.clone()));
                    bridge
                } else {
                    if self.transport == Kap || self.auto_start {
                        return Err(Error::Unsupported(
                            "no matching running Kimi Code Desktop service".into(),
                        ));
                    }
                    let runtime = found.select(edition, pref).map_err(|error| {
                        if !cli_only
                            && !found
                                .runtimes
                                .iter()
                                .any(|r| r.edition == edition && r.source == Source::Desktop)
                            && let Some(issue) = found.issues.iter().find(|i| i.edition == edition)
                        {
                            return Error::Unsupported(format!("{edition}: {}", issue.reason));
                        }
                        error
                    })?;
                    route.source = match runtime.source {
                        Source::Desktop => "bundled",
                        Source::Path => "cli",
                    };
                    route.login = "native";
                    route.runtime_id = Some(runtime.id.clone());
                    if self.transport == CodebuddyIde {
                        route.protocol = "codebuddy-ide".into();
                        runtime.builder()?.arg("--ide")
                    } else if self.transport == StreamJson {
                        route.protocol = "stream-json".into();
                        runtime.stream_json_builder()?
                    } else {
                        route.protocol = runtime.protocol.clone();
                        runtime.builder()?
                    }
                }
            }
            _ => {
                return Err(Error::Unsupported(
                    "transport is not available for this edition or preference".into(),
                ));
            }
        };
        builder.route = Some(route);
        Ok(builder.offline(true))
    }
}

// Launch only an exact, installed product from the default application roots.
// Scanning and checking auth never call this function. Concurrent callers share
// the wait for a ready registration rather than racing several launches.
#[cfg(target_os = "macos")]
async fn activate(edition: &str, found: &crate::Discovery) -> Result<()> {
    use std::{os::unix::fs::MetadataExt, time::Duration};
    use tokio::time::{sleep, timeout};
    static LAUNCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _lock = LAUNCH.lock().await;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| Error::Unsupported("desktop home unavailable".into()))?;
    let name = match edition {
        "workbuddy" => "WorkBuddy.app",
        "workbuddy-ai" => "WorkBuddy AI.app",
        "kimi" => "Kimi Code.app",
        "kimi-preview" => "Kimi Code Preview.app",
        "kimi-canary" => "Kimi Code Canary.app",
        "dsh"
            if home
                .join(".agents-anywhere/dsh-agent-bridge/bin/dsh-agent-bridge")
                .is_file() =>
        {
            "DeepSeek Harness.app"
        }
        _ => {
            return Err(Error::Unsupported(
                "desktop startup requires a supported installed service or DSH plugin".into(),
            ));
        }
    };
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let valid = |p: &std::path::Path| {
        p.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && (m.uid() == uid || m.uid() == 0) && m.mode() & 0o002 == 0)
    };
    let app = [PathBuf::from("/Applications"), home.join("Applications")]
        .into_iter()
        .filter(|root| valid(root))
        .map(|root| root.join(name))
        .find(|p| {
            valid(p)
                && p.canonicalize().as_ref().ok() == Some(p)
                && (found
                    .runtimes
                    .iter()
                    .any(|r| r.edition == edition && r.bundle.as_ref() == Some(p))
                    || found
                        .issues
                        .iter()
                        .any(|i| i.edition == edition && i.path == *p))
        })
        .ok_or_else(|| {
            Error::Unsupported("no matching desktop application in a default directory".into())
        })?;
    let ready = || async {
        match edition {
            "workbuddy" | "workbuddy-ai" => Ok::<bool, Error>(workbuddy_dir(edition)?.is_some()),
            "dsh" => Ok(dsh_bridge()?.is_some()),
            _ => Ok(kimi::active(vec![app.clone()]).await?.is_some()),
        }
    };
    if ready().await? {
        return Ok(());
    }
    timeout(Duration::from_secs(15), async {
        let status = tokio::process::Command::new("/usr/bin/open")
            .args(["-g", "-j"])
            .arg(&app)
            .kill_on_drop(true)
            .status()
            .await
            .map_err(|e| Error::Io(e.to_string()))?;
        if !status.success() {
            return Err(Error::Io("desktop application did not launch".into()));
        }
        loop {
            if ready().await? {
                return Ok(());
            }
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .map_err(|_| Error::Unsupported("desktop service did not become ready".into()))?
}
#[cfg(not(target_os = "macos"))]
async fn activate(_: &str, _: &crate::Discovery) -> Result<()> {
    Err(Error::Unsupported("desktop startup requires macOS".into()))
}

// The plugin owns registration parsing, authentication and the lifetime of
// the shared instance. Look at names and ownership only, never parse tokens.
#[cfg(target_os = "macos")]
fn dsh_bridge() -> Result<Option<crate::Command>> {
    let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Ok(None);
    };
    dsh_registration(&home)
}
#[cfg(not(target_os = "macos"))]
fn dsh_bridge() -> Result<Option<crate::Command>> {
    Ok(None)
}

#[cfg(target_os = "macos")]
fn dsh_registration(home: &std::path::Path) -> Result<Option<crate::Command>> {
    use std::os::unix::fs::MetadataExt;
    let parent = home.join(".agents-anywhere");
    let dir = parent.join("dsh-agent-bridge");
    let bin = dir.join("bin");
    let launcher = bin.join("dsh-agent-bridge");
    let endpoints = dir.join("endpoints");
    if !launcher.exists() || !endpoints.exists() {
        return Ok(None);
    }
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let invalid = || Error::InvalidConfig("untrusted DSH Agent Bridge registration".into());
    let verify = |path: &std::path::Path, directory: bool, mask: u32| {
        let meta = path.symlink_metadata().map_err(|_| invalid())?;
        if meta.uid() != uid
            || meta.mode() & mask != 0
            || !(if directory {
                meta.is_dir()
            } else {
                meta.is_file()
            })
        {
            return Err(invalid());
        }
        Ok(meta)
    };
    for path in [&parent, &dir, &bin, &endpoints] {
        verify(path, true, 0o022)?;
    }
    if verify(&launcher, false, 0o077)?.mode() & 0o100 == 0 {
        return Err(invalid());
    }
    let mut instance = None;
    for entry in std::fs::read_dir(&endpoints).map_err(|_| invalid())? {
        let file = entry.map_err(|_| invalid())?.path();
        if file.extension().is_none_or(|s| s != "json") {
            continue;
        }
        let Some(id) = file.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_hexdigit(),
            })
        {
            continue;
        }
        verify(&file, false, 0o077)?;
        if instance.replace(id.to_owned()).is_some() {
            return Err(Error::InvalidConfig(
                "multiple DSH instances, select one in the desktop plugin".into(),
            ));
        }
    }
    Ok(instance.map(|id| {
        crate::Command::new(launcher)
            .args(["--no-start", "--protocol", "acp", "--instance", &id])
            .env("NODE_OPTIONS", "")
    }))
}

// Keep the two desktop editions isolated. Only the upstream IPC client reads
// discovery records. A passive scan never touches the account or starts a GUI.
#[cfg(target_os = "macos")]
fn workbuddy_dir(edition: &str) -> Result<Option<PathBuf>> {
    use std::os::unix::fs::MetadataExt;
    let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Ok(None);
    };
    let config = home.join(format!(".{edition}"));
    let ipc = config.join("wbipc");
    let record = ipc.join("endpoint.json");
    if !record.exists() {
        return Ok(None);
    }
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    for (p, dir, mask) in [
        (&config, true, 0o022),
        (&ipc, true, 0o077),
        (&record, false, 0o077),
    ] {
        if !p.symlink_metadata().is_ok_and(|m| {
            m.uid() == uid
                && m.mode() & mask == 0
                && (if dir {
                    m.is_dir()
                } else {
                    m.is_file() && m.len() <= 16384
                })
        }) {
            return Err(Error::InvalidConfig(
                "untrusted WorkBuddy IPC registration".into(),
            ));
        }
    }
    Ok(Some(config))
}
#[cfg(not(target_os = "macos"))]
fn workbuddy_dir(_: &str) -> Result<Option<PathBuf>> {
    Ok(None)
}

// The KAP runtime guide publishes a per-user instance registry. Only active
// connect, never discover(), may load its dedicated local service credential.
// Match the actual desktop process to the chosen bundle, not a guessed port.
#[cfg(target_os = "macos")]
mod kimi {
    use crate::{Error, Result};
    use serde::Deserialize;
    use std::{
        fs,
        io::Read,
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };
    #[derive(Deserialize)]
    struct Instance {
        product: String,
        host: String,
        pid: i32,
        port: u16,
        started_at: u64,
    }
    fn trusted(meta: &fs::Metadata) -> bool {
        // SAFETY: geteuid has no preconditions.
        meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o022 == 0
    }
    fn read(path: &Path, private: bool) -> Option<String> {
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let meta = f.metadata().ok()?;
        if !meta.is_file() || !trusted(&meta) || private && meta.mode() & 0o077 != 0 {
            return None;
        }
        let mut data = String::new();
        f.take(16385).read_to_string(&mut data).ok()?;
        (data.len() <= 16384).then_some(data)
    }
    fn running(pid: i32, apps: &[PathBuf]) -> bool {
        if pid <= 0 {
            return false;
        }
        let mut buf = [0u8; 4096];
        // SAFETY: the buffer is valid for the entire supplied size.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if n <= 0 {
            return false;
        }
        let program = Path::new(std::ffi::OsStr::from_bytes(&buf[..n as usize]));
        apps.iter()
            .any(|a| program.parent().as_ref() == Some(&a.join("Contents/MacOS").as_path()))
    }
    pub(super) async fn active(apps: Vec<PathBuf>) -> Result<Option<(u16, String)>> {
        if apps.is_empty() {
            return Ok(None);
        }
        tokio::task::spawn_blocking(move || {
            let Some(home) = std::env::var_os("KIMI_CODE_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".kimi-code")))
                .filter(|p| p.is_absolute())
            else {
                return Ok(None);
            };
            let instances = home.join("server/instances");
            if !instances.exists() {
                return Ok(None);
            }
            for dir in [&home, &home.join("server"), &instances] {
                if !dir
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && trusted(&m))
                {
                    return Err(Error::InvalidConfig(
                        "untrusted KAP instance directory".into(),
                    ));
                }
            }
            let mut list = Vec::new();
            for file in fs::read_dir(instances)
                .map_err(|e| Error::Io(e.to_string()))?
                .flatten()
            {
                let path = file.path();
                if !path.extension().is_some_and(|s| s == "json") {
                    continue;
                }
                let Some(info) =
                    read(&path, false).and_then(|x| serde_json::from_str::<Instance>(&x).ok())
                else {
                    continue;
                };
                if info.product == "kimi-code-desktop"
                    && info.port > 0
                    && matches!(info.host.as_str(), "127.0.0.1" | "localhost" | "0.0.0.0")
                    && running(info.pid, &apps)
                {
                    list.push(info);
                }
            }
            let Some(server) = list.into_iter().max_by_key(|s| s.started_at) else {
                return Ok(None);
            };
            let bearer = read(&home.join("server.token"), true)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_whitespace))
                .ok_or_else(|| {
                    Error::InvalidConfig("Kimi desktop authorization unavailable".into())
                })?;
            Ok(Some((server.port, bearer)))
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))?
    }
}
#[cfg(not(target_os = "macos"))]
mod kimi {
    pub(super) async fn active(_: Vec<std::path::PathBuf>) -> crate::Result<Option<(u16, String)>> {
        Ok(None)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod desktop_tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    #[test]
    fn dsh_only_uses_a_single_private_registration() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let dir = root.join(".agents-anywhere/dsh-agent-bridge");
        fs::create_dir_all(dir.join("bin"))?;
        fs::create_dir_all(dir.join("endpoints"))?;
        let launcher = dir.join("bin/dsh-agent-bridge");
        fs::write(&launcher, "test launcher")?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;
        assert!(dsh_registration(root)?.is_none());
        let id = "12345678-0000-0000-0000-111111111111";
        let file = dir.join(format!("endpoints/{id}.json"));
        fs::write(&file, "must not parse")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        let cmd = dsh_registration(root)?.unwrap();
        assert_eq!(
            cmd.arguments(),
            ["--no-start", "--protocol", "acp", "--instance", id]
        );
        let other = dir.join("endpoints/12345678-0000-0000-0000-111111111112.json");
        fs::hard_link(&file, &other)?;
        assert!(dsh_registration(root).is_err());
        fs::remove_file(other)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        assert!(dsh_registration(root).is_err());
        fs::remove_file(&file)?;
        symlink(&launcher, &file)?;
        assert!(dsh_registration(root).is_err());
        Ok(())
    }
}
