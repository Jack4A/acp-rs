//! Read-only discovery. This module never runs launchers or package managers.
use crate::{Agent, AgentBuilder, AgentKind, Error, Result, presets::executable};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    env, fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

/// Omit directories to use the host defaults. Empty lists disable a source.
/// Explicit application directories use the macOS bundle layout (also for fixtures).
#[derive(Default, Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Search {
    pub application_dirs: Option<Vec<PathBuf>>,
    pub path_dirs: Option<Vec<PathBuf>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Desktop,
    Path,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preference {
    #[default]
    DesktopOnly,
    PreferDesktop,
    CliOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Runtime {
    pub id: String,
    pub agent: String,
    pub edition: String,
    pub source: Source,
    pub protocol: String,
    pub executable: PathBuf,
    pub real_path: PathBuf,
    /// Runtime paired with an app-owned JavaScript entry point.
    #[serde(default)]
    pub interpreter: Option<PathBuf>,
    #[serde(default)]
    pub variant: Option<String>,
    /// Canonical .app directory for bundled launchers.
    pub bundle: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryIssue {
    pub edition: String,
    pub path: PathBuf,
    pub reason: &'static str,
}

/// Installed desktop service candidates. These are not executable ACP launchers.
/// Only an active connection checks the app signature, login and UI readiness.
#[derive(Debug, Clone, Serialize)]
pub struct DesktopService {
    pub edition: &'static str,
    pub protocol: &'static str,
    pub bundle: PathBuf,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Discovery {
    #[serde(rename = "desktopServices")]
    pub desktop_services: Vec<DesktopService>,
    pub runtimes: Vec<Runtime>,
    pub issues: Vec<DiscoveryIssue>,
}

struct Bundle {
    name: &'static str,
    edition: &'static str,
    agent: &'static str,
    entries: &'static [&'static str],
}

const WRAPPER: &str = "codex-cli/bin/codex";
const NESTED: &str = "codex-cli/CodexCLI.app/Contents/MacOS/codex";
const BUDDY: &str = "app.asar.unpacked/cli/bin/codebuddy";
const QODER_CN: &[&str] = &[
    #[cfg(target_arch = "aarch64")]
    "app/resources/bin/aarch64_darwin/qoderclicn",
    #[cfg(target_arch = "x86_64")]
    "app/resources/bin/x86_64_darwin/qoderclicn",
    "bin/qoderclicn",
];
const fn bundle(
    name: &'static str,
    edition: &'static str,
    entries: &'static [&'static str],
) -> Bundle {
    Bundle {
        name,
        edition,
        agent: edition,
        entries,
    }
}
const BUNDLES: &[Bundle] = &[
    Bundle {
        name: "ChatGPT.app",
        edition: "chatgpt",
        agent: "codex",
        entries: &[WRAPPER, NESTED, "codex"],
    },
    Bundle {
        name: "Codex.app",
        edition: "codex",
        agent: "codex",
        entries: &["codex", WRAPPER, NESTED],
    },
    Bundle {
        name: "Qoder.app",
        edition: "qoder",
        agent: "qoder",
        entries: &[
            #[cfg(target_arch = "aarch64")]
            "app/resources/bin/aarch64_darwin/qodercli",
            #[cfg(target_arch = "x86_64")]
            "app/resources/bin/x86_64_darwin/qodercli",
        ],
    },
    Bundle {
        name: "QoderWork.app",
        edition: "qoder-work",
        agent: "qoder-work",
        entries: &["bin/qodercli"],
    },
    bundle("DeepSeek Harness.app", "dsh", &["runtime/cli/bin/dsh"]),
    bundle("Qoder CN.app", "qoder-cn", QODER_CN),
    bundle("Qoder CN IDE.app", "qoder-cn", QODER_CN),
    bundle("QoderCN.app", "qoder-cn", QODER_CN),
    bundle("QwenWorkCN.app", "qwenwork-cn", &["bin/qoderclicn"]),
    bundle("WorkBuddy.app", "workbuddy", &[BUDDY]),
    bundle("WorkBuddy AI.app", "workbuddy-ai", &[BUDDY]),
    // Never start an editor, renderer, or generic Electron binary as an agent.
    bundle(
        "Cursor.app",
        "cursor",
        &["app/bin/cursor-agent", "bin/cursor-agent"],
    ),
    bundle("Kimi Code.app", "kimi", &["bin/kimi"]),
    bundle("Kimi Code Preview.app", "kimi-preview", &["bin/kimi"]),
    bundle("Kimi Code Canary.app", "kimi-canary", &["bin/kimi"]),
    bundle("Qwen Code.app", "qwen", &["bin/qwen"]),
    bundle("OpenCode.app", "opencode", &["bin/opencode", "opencode"]),
    bundle("Claude.app", "claude", &["bin/claude", "claude"]),
    bundle("Gemini CLI.app", "gemini", &["bin/gemini"]),
    bundle("GitHub Copilot.app", "copilot", &["bin/copilot"]),
    bundle("Doubao.app", "doubao", &["bin/doubao"]),
    bundle("豆包.app", "doubao", &["bin/doubao"]),
    bundle("豆包工作.app", "doubao-work", &["bin/doubao"]),
    bundle("Doubao Work.app", "doubao-work", &["bin/doubao"]),
    bundle("DoubaoWork.app", "doubao-work", &["bin/doubao"]),
    bundle(
        "CodeBuddy.app",
        "codebuddy",
        &["bin/codebuddy", "app/bin/codebuddy"],
    ),
    bundle("WorkBuddy Code CN.app", "codebuddy", &["bin/codebuddy"]),
];

fn commands() -> impl Iterator<Item = (&'static str, &'static str)> {
    AgentKind::ALL
        .into_iter()
        .map(|k| (k.id(), k.executable()))
        .chain([
            ("qoder", "qodercli"),
            ("qoder-cn", "qoderclicn"),
            ("dsh", "dsh"),
            ("codebuddy", "codebuddy"),
            ("codebuddy", "codebuddy-code"),
            ("codebuddy", "cbc"),
            ("doubao", "doubao"),
        ])
}

fn binary(name: &str) -> String {
    format!("{name}{}", env::consts::EXE_SUFFIX)
}

fn stamp(path: &Path, state: &mut DefaultHasher) -> Option<PathBuf> {
    if !executable(path) || !path.is_absolute() || path.to_str().is_none() {
        return None;
    }
    let real = fs::canonicalize(path).ok()?;
    real.to_str()?;
    let metadata = real.metadata().ok()?;
    real.hash(state);
    metadata.len().hash(state);
    metadata.modified().ok()?.hash(state);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec(),
        )
            .hash(state);
    }
    Some(real)
}

fn inspect(
    agent: &str,
    edition: &str,
    path: PathBuf,
    bundle: Option<&Path>,
    host: Option<PathBuf>,
) -> Option<Runtime> {
    let mut hash = DefaultHasher::new();
    let real_path = stamp(&path, &mut hash)?;
    if let Some(root) = bundle {
        if !real_path.starts_with(root) || !compatible(&real_path) {
            return None;
        }
        if let Some(host) = host
            && (!stamp(&host, &mut hash)?.starts_with(root) || !compatible(&host))
        {
            return None;
        }
    } else if real_path
        .ancestors()
        .any(|p| p.extension().is_some_and(|e| e == "app"))
    {
        // A PATH alias into an app must be classified by its bundle.
        return None;
    }
    let variant = match agent {
        "kimi" if header(&real_path).windows(8).any(|s| s == b"kimi_cli") => {
            Some("legacy-python".into())
        }
        "workbuddy" | "workbuddy-ai" => {
            let dist = path.parent()?.parent()?.join("dist");
            let lite = dist.join("codebuddy-lite-wb.mjs").is_file()
                && !dist.join("codebuddy.js").is_file()
                && !dist.join("codebuddy-headless.js").is_file();
            Some(if lite { "lite" } else { "standard" }.into())
        }
        _ => None,
    };
    let protocol = match agent {
        "codex" => "app-server",
        "claude" => "claude-sdk",
        _ => "acp",
    };
    let mut runtime = Runtime {
        id: String::new(),
        agent: agent.into(),
        edition: edition.into(),
        source: if bundle.is_some() {
            Source::Desktop
        } else {
            Source::Path
        },
        protocol: protocol.into(),
        executable: path,
        real_path,
        variant,
        interpreter: None,
        bundle: bundle.map(Path::to_path_buf),
    };
    runtime.hash(&mut hash);
    runtime.id = format!("{:016x}", hash.finish());
    Some(runtime)
}

// Only inspect fixed-size launcher headers. Never load scripts or auth files.
fn header(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = Vec::new();
    if let Ok(f) = fs::File::open(path) {
        let _ = f.take(512).read_to_end(&mut bytes);
    }
    bytes
}

impl Runtime {
    fn needs_node(&self) -> bool {
        if !matches!(self.agent.as_str(), "workbuddy" | "workbuddy-ai") {
            return false;
        }
        let bytes = header(&self.real_path);
        let first = bytes.split(|c| *c == b'\n').next().unwrap_or_default();
        first.starts_with(b"#!") && first.windows(4).any(|chunk| chunk == b"node")
    }
    fn pair(mut self, node: Option<&Path>) -> Option<Self> {
        if !self.needs_node() {
            return Some(self);
        }
        let host = node?;
        if !host.ends_with(binary("node")) {
            return None;
        }
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        let real = stamp(host, &mut hash)?;
        if !compatible(&real) {
            return None;
        }
        self.interpreter = Some(host.into());
        host.hash(&mut hash);
        self.id = format!("{:016x}", hash.finish());
        Some(self)
    }

    pub(crate) fn program(&self) -> &Path {
        self.interpreter.as_deref().unwrap_or(&self.executable)
    }
}

// Validate the thin 64-bit Mach-O layout used by the bundled binaries.
// Scripts and universal binaries are selected by the platform loader.
fn compatible(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 8];
    if fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_err()
    {
        return false;
    }
    if header[..4] != [0xcf, 0xfa, 0xed, 0xfe] {
        return true;
    }
    let cpu = u32::from_le_bytes(header[4..].try_into().unwrap());
    match env::consts::ARCH {
        "aarch64" => cpu == 0x0100_000c,
        "x86_64" => cpu == 0x0100_0007,
        _ => false,
    }
}

impl Bundle {
    fn inspect(&self, app: &Path) -> Option<Runtime> {
        let root = app.canonicalize().ok()?;
        if BUNDLES
            .iter()
            .any(|spec| root.ends_with(spec.name) && spec.name != self.name)
        {
            return None;
        }
        let resources = app.join("Contents/Resources");
        self.entries.iter().find_map(|&entry| {
            let host = (entry == WRAPPER).then(|| resources.join(NESTED));
            inspect(
                self.agent,
                self.edition,
                resources.join(entry),
                Some(&root),
                host,
            )
        })
    }
}

impl Discovery {
    fn add(&mut self, runtime: Runtime) {
        if !self.runtimes.iter().any(|old| {
            old.real_path == runtime.real_path
                && old.agent == runtime.agent
                && old.bundle == runtime.bundle
        }) {
            self.runtimes.push(runtime);
        }
    }

    /// Select an edition. Only ChatGPT may fall back to standalone Codex.
    /// QoderWork has no compatible standalone fallback.
    pub fn select(&self, edition: &str, preference: Preference) -> Result<&Runtime> {
        let mut matches = self
            .runtimes
            .iter()
            .filter(|r| r.edition == edition && r.source == Source::Desktop);
        if !matches!(preference, Preference::CliOnly)
            && let Some(first) = matches.next()
        {
            if matches.next().is_some() {
                return Err(Error::InvalidConfig(
                    "multiple desktop installations; select a runtime explicitly".into(),
                ));
            }
            return Ok(first);
        }
        if !matches!(preference, Preference::DesktopOnly) {
            let agent = if edition == "chatgpt" {
                "codex"
            } else {
                edition
            };
            if let Some(found) = self
                .runtimes
                .iter()
                .find(|r| r.agent == agent && r.source == Source::Path)
            {
                return Ok(found);
            }
        }
        Err(Error::InvalidConfig(format!(
            "no matching runtime for {edition}"
        )))
    }
}

impl Search {
    pub async fn discover(self) -> Result<Discovery> {
        tokio::task::spawn_blocking(move || self.scan())
            .await
            .map_err(|e| Error::Io(e.to_string()))?
    }

    fn scan(self) -> Result<Discovery> {
        let apps = self.application_dirs.unwrap_or_else(|| {
            if !cfg!(target_os = "macos") {
                return vec![];
            }
            let mut dirs = vec![PathBuf::from("/Applications")];
            if let Some(home) = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                dirs.push(home.join("Applications"));
            }
            dirs
        });
        let use_default_paths = self.path_dirs.is_none();
        let mut paths: Vec<PathBuf> = match self.path_dirs {
            Some(dirs) => dirs,
            None => env::var_os("PATH")
                .map(|v| env::split_paths(&v).filter(|p| p.is_absolute()).collect())
                .unwrap_or_default(),
        };
        // GUI processes often inherit a minimal PATH. Preserve explicit search
        // boundaries and let the user's PATH take priority over conventional bins.
        if use_default_paths
            && cfg!(target_os = "macos")
            && let Some(home) = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        {
            paths.extend([".local/bin", ".opencode/bin", ".bun/bin"].map(|p| home.join(p)));
        }
        if apps.iter().chain(&paths).any(|p| !p.is_absolute()) {
            return Err(Error::InvalidConfig(
                "search directories must be absolute".into(),
            ));
        }
        let node = paths
            .iter()
            .map(|dir| dir.join(binary("node")))
            .find(|p| executable(p));
        let mut output = Discovery::default();
        let mut seen = HashSet::new();
        for dir in apps {
            for spec in BUNDLES {
                let app = dir.join(spec.name);
                if app.symlink_metadata().is_err() {
                    continue;
                }
                let root = app.canonicalize().unwrap_or_else(|_| app.clone());
                if !seen.insert((spec.edition, root.clone())) {
                    continue;
                }
                if cfg!(target_os = "macos")
                    && spec.edition == "doubao-work"
                    && root == app
                    && root.join("Contents/Info.plist").is_file()
                    && root
                        .join("Contents/MacOS/DoubaoWork")
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_file())
                    && executable(&root.join("Contents/MacOS/DoubaoWork"))
                {
                    output.desktop_services.push(DesktopService {
                        edition: "doubao-work",
                        protocol: "doubao-desktop",
                        bundle: root.clone(),
                    });
                    if spec.inspect(&app).is_none() {
                        continue;
                    }
                }
                if let Some(r) = spec.inspect(&app) {
                    if let Some(paired) = r.pair(node.as_deref()) {
                        output.add(paired);
                    } else {
                        output.issues.push(DiscoveryIssue {
                            edition: spec.edition.into(),
                            path: root,
                            reason: "missingNode",
                        });
                    }
                } else if root.to_str().is_some() {
                    output.issues.push(DiscoveryIssue {
                        edition: spec.edition.into(),
                        path: root,
                        reason: match spec.edition {
                            "cursor" | "codebuddy" | "qwen" | "qoder-cn" | "opencode"
                            | "claude" | "copilot" | "gemini" => "agentCliRequired",
                            "kimi" | "kimi-canary" | "kimi-preview" => "kapEndpointRequired",
                            "doubao" | "doubao-work" => "doubaoCliOrOpenApiRequired",
                            _ => "incompleteBundle",
                        },
                    });
                }
            }
        }
        let mut visited = HashSet::new();
        for dir in paths {
            if !visited.insert(dir.clone()) {
                continue;
            }
            for (agent, name) in commands() {
                let path = dir.join(binary(name));
                if path.symlink_metadata().is_err() {
                    continue;
                }
                if let Some(r) = inspect(agent, agent, path.clone(), None, None) {
                    output.add(r);
                    continue;
                }
                let mut classified = false;
                if let Ok(real) = path.canonicalize() {
                    for root in real.ancestors() {
                        if let Some(spec) = BUNDLES.iter().find(|s| root.ends_with(s.name))
                            && let Some(r) =
                                spec.inspect(root).and_then(|r| r.pair(node.as_deref()))
                            && (r.real_path == real
                                || real.ends_with(NESTED) && r.executable.ends_with(WRAPPER))
                        {
                            output.add(r);
                            classified = true;
                            break;
                        }
                    }
                }
                if !classified && path.to_str().is_some() {
                    output.issues.push(DiscoveryIssue {
                        edition: agent.into(),
                        path,
                        reason: "brokenLauncher",
                    });
                }
            }
        }
        // Only consider Qoder executables in Qoder's dedicated directory.
        // 'qoder' on PATH can also be the desktop editor command.
        if cfg!(target_os = "macos")
            && use_default_paths
            && let Some(home) = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        {
            for name in ["qodercli", "qoder"] {
                if let Some(cli) = inspect(
                    "qoder",
                    "qoder",
                    home.join(".qoder/entry").join(name),
                    None,
                    None,
                ) {
                    output.add(cli);
                }
            }
        }
        // The official macOS installer keeps its runtime here even when the
        // npm shim isn't on PATH. This is a standalone CLI, never a GUI route.
        if cfg!(target_os = "macos")
            && use_default_paths
            && !output
                .runtimes
                .iter()
                .any(|r| r.agent == "doubao" && r.source == Source::Path)
            && let Some(home) = env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            && let Some(cli) = inspect(
                "doubao",
                "doubao",
                home.join("Library/Application Support/doubao_cli/app/current/doubao"),
                None,
                None,
            )
        {
            output.add(cli);
        }
        Ok(output)
    }
}

impl Agent {
    /// Enumerate installed launchers without executing them.
    pub async fn discover() -> Result<Discovery> {
        Search::default().discover().await
    }
}

impl Runtime {
    // The ChatGPT shell launcher uses dirname and readlink. A GUI host can
    // start with an empty PATH. Supply system utilities only to this child.
    pub(crate) fn wrapper_path(&self) -> Option<String> {
        if self.source != Source::Desktop
            || !(self.executable.ends_with(WRAPPER) || self.agent == "dsh")
        {
            return None;
        }
        let path = env::var("PATH").ok()?;
        if env::split_paths(&path).any(|dir| dir == Path::new("/usr/bin")) {
            return None;
        }
        Some(if path.is_empty() {
            "/usr/bin:/bin".into()
        } else {
            format!("{path}:/usr/bin:/bin")
        })
    }

    pub(crate) fn protocol_args(&self) -> Result<&'static [&'static str]> {
        match self.agent.as_str() {
            "qoder" | "qoder-work" | "qoder-cn" | "qwenwork-cn" | "codebuddy" => Ok(&["--acp"]),
            "dsh" => Ok(&["--profile", "acp"]),
            "doubao" | "doubao-work" => Ok(&["acp", "serve"]),
            "kimi-preview" | "kimi-canary" => Ok(&["acp"]),
            "workbuddy" | "workbuddy-ai" if self.variant.as_deref() == Some("lite") => Ok(&[
                "--acp",
                "--serve",
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--auth",
                "password",
            ]),
            "workbuddy" | "workbuddy-ai" => Ok(&["--acp"]),
            other => Ok(other.parse::<AgentKind>()?.arguments()),
        }
    }

    /// Restore the native backend and its protocol arguments. No installer fallback.
    pub fn builder(&self) -> Result<AgentBuilder> {
        let mut builder = if let Ok(preset) = self.agent.parse::<AgentKind>() {
            preset.builder().executable(&self.executable)
        } else {
            let mut builder = Agent::command(self.program());
            if self.interpreter.is_some() {
                builder = builder.arg(self.executable.to_string_lossy());
            }
            builder.args(self.protocol_args()?.iter().copied())
        };
        if matches!(self.agent.as_str(), "workbuddy" | "workbuddy-ai") {
            builder.command.backend = crate::native::Backend::WorkBuddy;
        }
        if self.variant.as_deref() == Some("lite") {
            builder = builder.env("CODEBUDDY_FORCE_LITE_WB_BUNDLE", "1");
        }
        if matches!(self.agent.as_str(), "doubao" | "doubao-work") {
            builder = builder.env("DOUBAO_CLI_NO_UPDATE_CHECK", "1");
            builder.command.backend = crate::native::Backend::SingleAcp;
        }
        if let Some(path) = self.wrapper_path() {
            builder = builder.env("PATH", path);
        }
        builder.runtime = Some(std::sync::Arc::new(self.clone()));
        Ok(builder)
    }

    pub(crate) async fn validate(&self) -> Result<()> {
        let selected = self.clone();
        tokio::task::spawn_blocking(move || {
            let current = if selected.bundle.is_some() {
                BUNDLES
                    .iter()
                    .filter(|s| s.edition == selected.edition)
                    .find_map(|s| {
                        let app = selected
                            .executable
                            .ancestors()
                            .find(|p| p.ends_with(s.name))?;
                        s.inspect(app)
                    })
            } else {
                commands()
                    .find(|(agent, name)| {
                        *agent == selected.agent && selected.executable.ends_with(binary(name))
                    })
                    .and_then(|(agent, _)| {
                        inspect(agent, agent, selected.executable.clone(), None, None)
                    })
            };
            let current = current.and_then(|r| r.pair(selected.interpreter.as_deref()));
            if current.as_ref() != Some(&selected) {
                return Err(Error::InvalidConfig(
                    "runtime changed or missing; discover again".into(),
                ));
            }
            Ok(())
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))?
    }
}
