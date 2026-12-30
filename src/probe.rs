//! Explicit checks only. Never submit a prompt or attempt authentication.
use crate::{Capabilities, Error, Result, Runtime, connection::ProcessGroup};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex, Weak},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::AsyncReadExt,
    sync::{Semaphore, watch},
    time::timeout,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Hash, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProbeLevel {
    Version,
    Initialize,
    Session,
}

#[derive(Clone, Debug, Deserialize, Hash, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeOptions {
    pub level: ProbeLevel,
    pub cwd: Option<PathBuf>,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}
fn default_timeout() -> u64 {
    30_000
}
impl ProbeOptions {
    pub fn new(level: ProbeLevel) -> Self {
        Self {
            level,
            cwd: None,
            timeout_ms: default_timeout(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReport {
    pub runtime_id: String,
    pub level: ProbeLevel,
    pub checked_at_ms: u64,
    pub status: &'static str,
    pub version: Option<String>,
    pub protocol_version: Option<u64>,
    pub capabilities: Option<Capabilities>,
    pub authentication: &'static str,
    pub session: &'static str,
    pub rpc_code: Option<i64>,
    pub execution: &'static str,
    pub desktop_sync: &'static str,
}

impl ProbeReport {
    fn fail(&mut self, error: Error) {
        self.status = match error {
            Error::Rpc { code, .. } => {
                self.rpc_code = Some(code);
                match code {
                    -32000 => {
                        self.authentication = "required";
                        "authRequired"
                    }
                    -32601 => "unsupported",
                    _ => "rpcError",
                }
            }
            Error::Busy => "busy",
            Error::InitializeTimeout | Error::ShutdownTimeout => "timeout",
            Error::Json(_) => "incompatible",
            Error::Unsupported(_) => "unsupported",
            Error::Closed | Error::AgentExited(_) => "exited",
            Error::InvalidConfig(_) => "invalidConfig",
            _ => "failed",
        };
    }
}

// A cancelled session/new may still hold a clone of Agent. A probe owns the
// entire connection, so stop it even if that request outlives its last waiter.
struct ProbeAgent {
    live: crate::Agent,
}
impl Drop for ProbeAgent {
    fn drop(&mut self) {
        self.live.0.connection.stop();
    }
}

type Key = (tokio::runtime::Id, Runtime, ProbeOptions);
struct Flight {
    result: watch::Receiver<Option<ProbeReport>>,
    worker: tokio::task::AbortHandle,
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
static RUNNING: LazyLock<Mutex<HashMap<Key, Weak<Flight>>>> = LazyLock::new(Default::default);
static LIMIT: Semaphore = Semaphore::const_new(4);

impl Runtime {
    /// Concurrent checks with identical scope share a worker, never a cached result.
    pub async fn probe(&self, options: ProbeOptions) -> Result<ProbeReport> {
        if !(1..=300_000).contains(&options.timeout_ms) {
            return Err(Error::InvalidConfig("timeoutMs must be 1..300000".into()));
        }
        if options.level == ProbeLevel::Session
            && !options
                .cwd
                .as_ref()
                .is_some_and(|dir| dir.is_absolute() && dir.is_dir())
        {
            return Err(Error::InvalidConfig(
                "session probe requires an absolute workspace directory".into(),
            ));
        }
        self.validate().await?;
        let key = (
            tokio::runtime::Handle::current().id(),
            self.clone(),
            options.clone(),
        );
        let flight = {
            let mut running = RUNNING.lock().unwrap();
            running.retain(|_, v| v.strong_count() > 0);
            if let Some(job) = running
                .get(&key)
                .and_then(Weak::upgrade)
                .filter(|job| job.result.borrow().is_none())
            {
                job
            } else {
                let (sender, result) = watch::channel(None);
                let runtime = self.clone();
                let worker = tokio::spawn(async move {
                    let _permit = LIMIT.acquire().await.expect("probe semaphore stays open");
                    let report = runtime.check(options).await;
                    sender.send_replace(Some(report));
                })
                .abort_handle();
                let job = Arc::new(Flight { result, worker });
                running.insert(key, Arc::downgrade(&job));
                job
            }
        };
        let mut rx = flight.result.clone();
        let report = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Error::Closed)?
            .clone();
        report.ok_or(Error::Closed)
    }

    async fn check(&self, options: ProbeOptions) -> ProbeReport {
        let mut report = ProbeReport {
            runtime_id: self.id.clone(),
            level: options.level,
            checked_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            status: "ok",
            version: None,
            protocol_version: None,
            capabilities: None,
            authentication: "unverified",
            session: "unknown",
            rpc_code: None,
            execution: "unknown",
            desktop_sync: "unknown",
        };
        let mut agent = None;
        let work = async {
            let doubao = matches!(self.agent.as_str(), "doubao" | "doubao-work");
            if doubao || options.level == ProbeLevel::Version {
                self.validate().await?;
                let version = self.version().await?;
                let mut numbers = version.split('.').map(|s| s.parse::<u32>().unwrap_or(0));
                let pair = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
                report.version = Some(version);
                if doubao && pair < (2, 38) {
                    return Err(Error::Json("Doubao CLI requires 2.38 or later".into()));
                }
                if options.level == ProbeLevel::Version {
                    return Ok(());
                }
            }
            let live = &agent
                .insert(ProbeAgent {
                    live: self
                        .builder()?
                        .env("NO_OPEN_BROWSER", "1")
                        .offline(true)
                        .spawn()
                        .await?,
                })
                .live;
            report.protocol_version = Some(live.info().protocol_version);
            if live.info().protocol_version != 1 {
                return Err(Error::Json("incompatible protocol version".into()));
            }
            report.capabilities = Some(live.capabilities());
            if matches!(
                live.authentication(),
                crate::AuthenticationStatus::Authenticated { .. }
            ) {
                report.authentication = "authenticated";
            } else if options.level == ProbeLevel::Initialize
                && matches!(self.agent.as_str(), "qoder" | "qoder-work")
                && self.bundle.is_some()
            {
                // Both bundled qodercli variants publish a structured account
                // status. Never start a login or parse human-readable output.
                self.validate().await?;
                if let Ok(Ok(bytes)) = timeout(
                    Duration::from_secs(3),
                    self.diagnostic_output(&["status", "--output", "json"]),
                )
                .await
                    && let Ok(status) = serde_json::from_slice::<serde_json::Value>(&bytes)
                    && let Some(signed_in) = status["logged_in"].as_bool()
                {
                    report.authentication = if signed_in {
                        "authenticated"
                    } else {
                        "required"
                    };
                }
            }
            if options.level == ProbeLevel::Session {
                report.session = "pending";
                let session = live.session(options.cwd.unwrap()).await?;
                report.session = "created";
                if live.capabilities().close {
                    session.close().await?;
                }
            }
            Ok(())
        };
        match timeout(Duration::from_millis(options.timeout_ms), work).await {
            Ok(Ok(())) => (),
            Ok(Err(e)) => report.fail(e),
            Err(_) => report.status = "timeout",
        }
        if report.session == "pending" {
            report.session = if report.status == "timeout" {
                "unknown"
            } else {
                "failed"
            };
        }
        if let Some(guard) = agent
            && let Err(error) = guard.live.shutdown().await
            && report.status == "ok"
        {
            report.fail(error);
        }
        report
    }

    async fn diagnostic_output(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut command = tokio::process::Command::new(self.program());
        if matches!(self.agent.as_str(), "doubao" | "doubao-work") {
            command.env("DOUBAO_CLI_NO_UPDATE_CHECK", "1");
        }
        if self.interpreter.is_some() {
            command.arg(&self.executable);
        }
        if self.variant.as_deref() == Some("lite") {
            command.env("CODEBUDDY_FORCE_LITE_WB_BUNDLE", "1");
        }
        if let Some(path) = self.wrapper_path() {
            command.env("PATH", path);
        }
        command
            .env("NO_OPEN_BROWSER", "1")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|e| Error::Io(e.to_string()))?;
        let _group = ProcessGroup(child.id().expect("new child has a PID"));
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(4097)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| Error::Io(e.to_string()))?;
        if bytes.len() > 4096 {
            return Err(Error::FrameTooLarge);
        }
        if !child
            .wait()
            .await
            .map_err(|e| Error::Io(e.to_string()))?
            .success()
        {
            return Err(Error::Closed);
        }
        Ok(bytes)
    }
    async fn version(&self) -> Result<String> {
        let bytes = self.diagnostic_output(&["--version"]).await?;
        // Only return the version token. Do not echo banners, diagnostics or stderr.
        String::from_utf8_lossy(&bytes)
            .split_ascii_whitespace()
            .map(|s| s.trim_start_matches('v'))
            .find(|s| {
                s.len() <= 96
                    && s.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    && s.contains('.')
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
            })
            .map(str::to_owned)
            .ok_or_else(|| Error::Json("unrecognized version".into()))
    }
}
