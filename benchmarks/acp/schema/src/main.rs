//! Identical harness, separately compiled feature graphs to prevent serde_json
//! feature unification from changing either implementation's normal behavior.
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};
#[cfg(all(feature = "ours", feature = "official"))]
compile_error!("Build one schema implementation at a time");
#[cfg(feature = "ours")]
use acp_rs::schema::{RequestPermissionRequest, SessionNotification};
#[cfg(feature = "official")]
use agent_client_protocol_schema::v1::{RequestPermissionRequest, SessionNotification};
fn contains(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => e
            .iter()
            .all(|(k, v)| a.get(k).is_some_and(|a| contains(v, a))),
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(e, a)| contains(e, a))
        }
        _ => expected == actual,
    }
}
fn measure<T: Serialize + DeserializeOwned>(
    payload: &[u8],
    iterations: usize,
) -> anyhow::Result<Value> {
    let value: T = serde_json::from_slice(payload)?;
    let encoded = serde_json::to_vec(&value)?;
    let original: Value = serde_json::from_slice(payload)?;
    let roundtrip: Value = serde_json::from_slice(&encoded)?;
    let preserved = contains(&original, &roundtrip);
    if iterations > 0 {
        anyhow::ensure!(preserved, "serialization lost an input field");
    }
    let start = Instant::now();
    for _ in 0..iterations {
        black_box(serde_json::from_slice::<T>(black_box(payload))?);
    }
    let decode = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let mut total_bytes = 0usize;
    for _ in 0..iterations {
        let wire = serde_json::to_vec(black_box(&value))?;
        total_bytes += black_box(wire.len());
        black_box(wire);
    }
    let encode = start.elapsed().as_secs_f64() * 1000.;
    anyhow::ensure!(total_bytes == iterations * encoded.len());
    Ok(
        json!({"iterations":iterations,"decode_ms":decode,"encode_ms":encode,"input_bytes":payload.len(),"output_bytes":encoded.len(),"roundtrip_fields_preserved":preserved,"encoded_example":roundtrip}),
    )
}
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let payload = std::fs::read(&args[2])?;
    let iterations = args[3].parse()?;
    let mut report = match args[1].as_str() {
        "text" | "tool" => measure::<SessionNotification>(&payload, iterations)?,
        "permission" => measure::<RequestPermissionRequest>(&payload, iterations)?,
        _ => anyhow::bail!("unknown case"),
    };
    report["client"] = json!(if cfg!(feature = "ours") {
        "ours"
    } else {
        "official"
    });
    report["scenario"] = json!(args[1]);
    println!("{report}");
    Ok(())
}
