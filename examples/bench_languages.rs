//! Public Rust SDK performance driver. No model calls unless BENCH_REAL=1.
#[path = "support/benchmark.rs"]
mod benchmark;
use benchmark::{Config, Sample, resources};
use std::time::Instant;
#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let c = Config::read();
    let init = Instant::now();
    let agent = acp_rs::Agent::command(&c.executable)
        .args(c.args.clone())
        .spawn()
        .await?;
    let mut sessions = Vec::new();
    for _ in 0..c.sessions {
        sessions.push(agent.session(&c.cwd).await?);
    }
    let initialization = init.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let cpu = resources().0;
    let mut tasks = tokio::task::JoinSet::new();
    for (index, session) in sessions.into_iter().enumerate() {
        let config = c.clone();
        tasks.spawn(async move {
            let mut rows=Vec::new();
            for round in 0..config.rounds {
                let mut sample=Sample::new();
                let mut turn=session.start(config.prompt(index,round)).await?;
                while let Some(event)=turn.next_event().await? {
                    if let Some(text)=event.text() {sample.observe(text,config.real);}
                }
                let outcome=turn.result().await?;
                anyhow::ensure!(matches!(outcome,acp_rs::TurnOutcome::Agent(r) if r.stop_reason==acp_rs::schema::StopReason::EndTurn),"unexpected stop reason");
                rows.push(sample.finish(&config,index,round));
            }
            Ok::<_,anyhow::Error>(rows)
        });
    }
    let mut rows = Vec::new();
    while let Some(result) = tasks.join_next().await {
        rows.extend(result??);
    }
    let result = benchmark::report(
        "ours-rust",
        &c,
        initialization,
        start.elapsed().as_secs_f64() * 1000.,
        resources().0 - cpu,
        rows,
    );
    agent.shutdown().await?;
    println!("{result}");
    Ok(())
}
