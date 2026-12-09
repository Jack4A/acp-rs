//! Same peer, prompt count, payload and validation for this client vs official SDK.
use serde_json::{Value, json};
use std::time::Instant;
#[cfg(unix)]
fn resources() -> (f64, f64) {
    unsafe {
        let mut r: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut r);
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        #[cfg(target_os = "macos")]
        let rss = r.ru_maxrss as f64 / 1048576.;
        #[cfg(not(target_os = "macos"))]
        let rss = r.ru_maxrss as f64 / 1024.;
        (seconds(r.ru_utime) + seconds(r.ru_stime), rss)
    }
}
#[cfg(not(unix))]
fn resources() -> (f64, f64) {
    (0., 0.)
}
#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("ours");
    let rounds: usize = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(2000);
    let chunks: usize = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(1);
    let peer = std::env::var_os("AGENT_BENCH_PEER")
        .map(std::path::PathBuf::from)
        .unwrap_or(std::env::current_exe()?.with_file_name("bench_peer"));
    let cpu = resources().0;
    let total = Instant::now();
    let mut timings = Vec::<u128>::new();
    let prompt_wall;
    let prompt_cpu;
    let init_ms;
    let mut bytes = 0usize;
    let mut events = 0usize;
    if mode == "ours" || mode == "claude" {
        let builder = if mode == "claude" {
            acp_rs::Agent::claude().executable(&peer)
        } else {
            acp_rs::Agent::command(&peer)
        };
        let a = builder.spawn().await?;
        let s = a.session(".").await?;
        init_ms = total.elapsed().as_secs_f64() * 1000.;
        let prompt_start = Instant::now();
        let cpu_start = resources().0;
        for _ in 0..rounds {
            let start = Instant::now();
            let mut turn = s.start(chunks.to_string()).await?;
            while let Some(e) = turn.next_event().await? {
                if let Some(t) = e.text() {
                    bytes += t.len();
                    events += 1;
                }
            }
            turn.result().await?;
            timings.push(start.elapsed().as_micros());
        }
        prompt_wall = prompt_start.elapsed().as_secs_f64();
        prompt_cpu = resources().0 - cpu_start;
        a.shutdown().await?;
    } else {
        anyhow::bail!(
            "official SDK baseline removed; historical reports are reference artifacts only"
        );
    }

    let wall = total.elapsed().as_secs_f64();
    let (end_cpu, rss) = resources();
    anyhow::ensure!(
        events == rounds * chunks && bytes == events * 64,
        "event loss: {events}"
    );
    timings.sort();
    let report: Value = json!({"client":mode,"rounds":rounds,"chunks_per_round":chunks,"events":events,"bytes":bytes,"wall_ms":wall*1000.,"client_cpu_ms":(end_cpu-cpu)*1000.,"peak_client_rss_mib":rss,"turn_p50_us":timings[rounds/2],"turn_p95_us":timings[rounds*95/100],"events_per_second":events as f64/prompt_wall,"prompt_wall_ms":prompt_wall*1000.,"prompt_cpu_ms":prompt_cpu*1000.,"initialization_ms":init_ms});
    println!("{report}");
    Ok(())
}
