# SDK performance harness

The [Node/Python binding optimization report](../../docs/bindings-performance.md)
uses `bindings-run.py` to interleave frozen before, after, and official clients on
these same workloads. `BENCH_NODE_SDK_URL` selects the frozen Node facade;
`PYTHONPATH` selects the frozen Python package. Native event-await counters in
`binding-probe.mjs` / `.py` run separately and do not alter timing samples.

Test-only dependencies live here, outside the product Cargo workspace. The root
crate and its JS/Python bindings still do not depend on an official ACP SDK.
Reference versions: Rust 5.3.0, TypeScript 2.7.0, Python 1.0.0; locks and Python
transitive versions are checked in. Official references use typed notification
callbacks and normal prompt requests, with no artificial polling/application
queue added by the harness. Our drivers use public Turn streaming APIs.

All six drivers use the same native stdio peer. Each text event and byte count
is checked per session/turn. Scenarios: 5,000 one-chunk round trips; 500 turns of
128 chunks; 10 concurrent sessions × 100 turns × 16 chunks. Each text chunk is
64 bytes. Tokio uses two worker threads for Rust and native bindings. Peer
execution is single-threaded and deterministic: the concurrent case measures
routing/event throughput, not concurrent model inference.

Eight measured groups follow two warm-up groups. Client order is seeded,
rotated/reversed; benchmark processes run sequentially. Compilation and all model
calls happen outside the protocol experiment. No SDK implementation is tuned
while sampling. Reports are marked running before work, persist each sample,
and become failed on errors. Source/library/binary hashes and machine versions
are retained. All reported comparisons use same-language pairs.

Metrics: monotonic prompt wall, self CPU excluding child processes, process-wide
client peak RSS, per-turn first nonempty text and completion time, event/byte
counts, import time and native process/session initialization. Harness sample
storage is included in client RSS. Parent benchmark-runner memory is excluded.
Real-agent sampled process-tree RSS includes OpenCode and its server; RSS may
double-count shared pages and is not physical footprint/PSS. Cold process wall
also includes output serialization and cleanup; keep it separate from prompt
wall. SDK import and agent initialization are different stages.

## Build

The binding sources default to sibling `../acp-ts` and `../acp-py` checkouts.
Set `ACP_TS_REPO` and `ACP_PY_REPO` to override those locations.

From the acp-rs repository root on the tested macOS ARM64 machine:

```sh
cargo build --release --locked --example bench_languages --example bench_peer
CARGO_TARGET_DIR="$PWD/test-results/sdk-performance/official-target" \
  cargo build --release --locked --manifest-path benchmarks/acp/official-rust/Cargo.toml
npm --prefix "${ACP_TS_REPO:-../acp-ts}" ci --ignore-scripts
npm --prefix "${ACP_TS_REPO:-../acp-ts}" run build
npm ci --prefix benchmarks/acp --ignore-scripts
uv venv --python python3.12 test-results/sdk-performance/python
# Build the current Python SDK wheel first with maturin, then install it and the reference:
uv pip install --python test-results/sdk-performance/python/bin/python \
  -r benchmarks/acp/requirements.txt /path/to/acp_py-wheel.whl
```

## Run

```sh
test-results/sdk-performance/python/bin/python benchmarks/acp/run.py --smoke --samples 1 --warmups 0
test-results/sdk-performance/python/bin/python benchmarks/acp/run.py --samples 8 --warmups 2
```

The runner currently reads macOS hardware metadata via sysctl and resource
metrics via Unix getrusage; it is not claimed portable to Windows.

Real OpenCode uses the same CLI, native account/configured provider, memory
prompt, second 60-word response and explicit deny permissions for all clients.
It checks each session's unique memory code. No credentials are copied or
published. Native-agent overhead, network/model jitter and output length remain
part of real timings; three samples are descriptive, not a significance test.

```sh
# 6 clients × 3 samples × 2 prompts = 36 real model requests; sequential, 1 session.
test-results/sdk-performance/python/bin/python benchmarks/acp/run.py \
  --real --samples 3 --warmups 0
```

Default outputs: test-results/sdk-performance/protocol.json and real.json, with
raw per-turn timings. The SDKs' functionality/permissions/resume checks are in
separate tests; these benchmarks do not score delivery quality or capability
coverage. See docs/sdk-language-performance.md for measured results.
