//! Shared workload and measurements for the isolated ACP SDK comparison.
use serde_json::{Value, json};
use std::{path::PathBuf, time::Instant};
pub fn resources() -> (f64, f64) {
    unsafe {
        let mut r: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut r);
        let cpu = r.ru_utime.tv_sec as f64
            + r.ru_utime.tv_usec as f64 / 1e6
            + r.ru_stime.tv_sec as f64
            + r.ru_stime.tv_usec as f64 / 1e6;
        let divisor = if cfg!(target_os = "macos") {
            1048576.
        } else {
            1024.
        };
        (cpu * 1000., r.ru_maxrss as f64 / divisor)
    }
}
#[derive(Clone)]
pub struct Config {
    pub rounds: usize,
    pub chunks: usize,
    pub sessions: usize,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub real: bool,
    pub nonce: String,
}
impl Config {
    pub fn read() -> Self {
        let a: Vec<_> = std::env::args().collect();
        Self {
            rounds: a[1].parse().unwrap(),
            chunks: a[2].parse().unwrap(),
            sessions: a[3].parse().unwrap(),
            executable: a[4].clone().into(),
            args: serde_json::from_str(&std::env::var("BENCH_AGENT_ARGS").unwrap_or("[]".into()))
                .unwrap(),
            cwd: std::env::var_os("BENCH_CWD")
                .map(Into::into)
                .unwrap_or_else(|| std::env::current_dir().unwrap()),
            real: std::env::var("BENCH_REAL").is_ok_and(|v| v == "1"),
            nonce: std::env::var("BENCH_NONCE").unwrap_or("SDKPERF".into()),
        }
    }
    pub fn prompt(&self, session: usize, round: usize) -> String {
        if !self.real {
            return self.chunks.to_string();
        }
        let code = format!("{}-{session}", self.nonce);
        if round == 0 {
            format!(
                "Remember exactly {code} for this conversation. Reply exactly ACK {code}. Do not use tools."
            )
        } else {
            "Recall the exact code I asked you to remember. Start with that code, then explain connection pooling in 60 English words. Do not use tools.".into()
        }
    }
}
pub struct Sample {
    pub start: Instant,
    pub first: Option<f64>,
    pub events: usize,
    pub bytes: usize,
    pub text: String,
}
impl Sample {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            first: None,
            events: 0,
            bytes: 0,
            text: String::new(),
        }
    }
    pub fn observe(&mut self, text: &str, real: bool) {
        if text.is_empty() {
            return;
        }
        self.first
            .get_or_insert_with(|| self.start.elapsed().as_secs_f64() * 1000.);
        self.events += 1;
        self.bytes += text.len();
        if real {
            self.text.push_str(text);
        }
    }
    pub fn finish(&self, c: &Config, session: usize, round: usize) -> Value {
        let valid = if c.real {
            self.text.contains(&format!("{}-{session}", c.nonce))
                && (round == 0 || self.bytes >= 128)
        } else {
            self.events == c.chunks && self.bytes == c.chunks * 64
        };
        assert!(
            valid,
            "invalid output for session {session}, round {round}: {} events, {} bytes",
            self.events, self.bytes
        );
        json!({"session":session,"round":round,"elapsed_ms":self.start.elapsed().as_secs_f64()*1000.,"first_text_ms":self.first,"events":self.events,"bytes":self.bytes,"passed":valid})
    }
}
pub fn report(
    client: &str,
    c: &Config,
    init: f64,
    wall: f64,
    cpu: f64,
    turns: Vec<Value>,
) -> Value {
    json!({"client":client,"rounds":c.rounds,"sessions":c.sessions,"chunks":c.chunks,"initialization_ms":init,"import_ms":0.,"prompt_wall_ms":wall,"prompt_cpu_ms":cpu,"peak_client_rss_mib":resources().1,"events":turns.iter().map(|t|t["events"].as_u64().unwrap()).sum::<u64>(),"bytes":turns.iter().map(|t|t["bytes"].as_u64().unwrap()).sum::<u64>(),"turns":turns})
}
