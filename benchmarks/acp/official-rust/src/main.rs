//! Official Rust ACP SDK callback API; no session-helper buffering added by the harness.
#[path = "../../../../examples/support/benchmark.rs"]
mod benchmark;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::{ConnectionTo, schema::*};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent, Client};
use benchmark::{Config, Sample, resources};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};
#[tokio::main(worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    let c = Config::read();
    let init = Instant::now();
    let samples: Arc<Mutex<HashMap<String, Sample>>> = Arc::default();
    let observed = samples.clone();
    let real = c.real;
    let transport = AcpAgent::new(AcpAgentConfig::new(&c.executable).args(c.args.clone()));
    let report = Client
        .v1()
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                if let SessionUpdate::AgentMessageChunk(ContentChunk {
                    content: ContentBlock::Text(text),
                    ..
                }) = n.update
                {
                    if let Some(sample) =
                        observed.lock().unwrap().get_mut(&n.session_id.to_string())
                    {
                        sample.observe(&text.text, real);
                    }
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |_: RequestPermissionRequest, responder, _cx| {
                responder.respond(RequestPermissionResponse::new(
                    RequestPermissionOutcome::Cancelled,
                ))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
            cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
                .block_task()
                .await?;
            let mut sessions = Vec::new();
            for _ in 0..c.sessions {
                sessions.push(
                    cx.send_request(NewSessionRequest::new(&c.cwd))
                        .block_task()
                        .await?
                        .session_id,
                );
            }
            let initialization = init.elapsed().as_secs_f64() * 1000.;
            let start = Instant::now();
            let cpu = resources().0;
            let mut tasks = tokio::task::JoinSet::new();
            for (index, id) in sessions.into_iter().enumerate() {
                let config = c.clone();
                let cx = cx.clone();
                let samples = samples.clone();
                tasks.spawn(async move {
                    let mut rows = Vec::new();
                    for round in 0..config.rounds {
                        samples
                            .lock()
                            .unwrap()
                            .insert(id.to_string(), Sample::new());
                        let response = cx
                            .send_request(PromptRequest::new(
                                id.clone(),
                                vec![ContentBlock::Text(TextContent::new(
                                    config.prompt(index, round),
                                ))],
                            ))
                            .block_task()
                            .await?;
                        assert_eq!(response.stop_reason, StopReason::EndTurn);
                        rows.push(
                            samples
                                .lock()
                                .unwrap()
                                .remove(&id.to_string())
                                .unwrap()
                                .finish(&config, index, round),
                        );
                    }
                    Ok::<_, agent_client_protocol::Error>(rows)
                });
            }
            let mut rows = Vec::new();
            while let Some(result) = tasks.join_next().await {
                rows.extend(result.map_err(|_| agent_client_protocol::Error::internal_error())??);
            }
            Ok(benchmark::report(
                "official-rust",
                &c,
                initialization,
                start.elapsed().as_secs_f64() * 1000.,
                resources().0 - cpu,
                rows,
            ))
        })
        .await?;
    println!("{report}");
    Ok(())
}
