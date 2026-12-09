# ACP SDK landscape benchmark

This directory compares **ACP client SDK implementations**, not LLM-provider SDKs,
agent reasoning quality, or the inherent speed of programming languages. Product
dependencies are unchanged. Reference dependencies live in isolated test projects.

`inventory.json` records the official mainline and representative community
releases inspected on 2026-11-16. It is not a popularity or complete-coverage list.
The stable common workload is ACP v1 over stdio, using the unchanged
`examples/bench_peer.rs`: initialize, create sessions, prompt, typed text updates,
and end-turn. All events and bytes are validated separately for every turn.

## Prepare

First build the six Rust/Node/Python clients and common peer as described in
[the existing report](../../../docs/sdk-language-performance.md). Keep its exact
reference dependency versions; do not substitute a different historic binary.

Go 1.25.1 was used. From the repository root:

```sh
export GOTOOLCHAIN=local
export GOPATH="$PWD/test-results/sdk-performance/market/gopath"
export GOCACHE="$PWD/test-results/sdk-performance/market/go-cache"
task_root="$PWD"
(cd benchmarks/acp/market/go-coder && go build -o "$task_root/test-results/sdk-performance/market/go-coder" .)
(cd benchmarks/acp/market/go-caelis && go build -o "$task_root/test-results/sdk-performance/market/go-caelis" .)
```

For Java/Kotlin, install JDK 23 and Maven. The pinned Maven POM selects the SDKs,
both Java JSON backends, and Kotlin compiler. No local/global Maven configuration
is included in the repository. From the repository root on macOS:

```sh
task_root="$PWD"
task_jdk=$(/usr/libexec/java_home -v 23)
mvn -B -f benchmarks/acp/market/jvm/pom.xml \
  -Dmaven.repo.local="$task_root/test-results/sdk-performance/market/m2" \
  -Dkotlin.compiler.daemon=false -DskipTests compile dependency:build-classpath \
  -Dmdep.outputFile="$task_root/test-results/sdk-performance/market/jvm-classpath.txt"
cc -O2 -dynamiclib -I "$task_jdk/include" -I "$task_jdk/include/darwin" \
  benchmarks/acp/market/jvm/resources.c \
  -o test-results/sdk-performance/market/libbenchresources.dylib
```

The small JNI helper only obtains **the current JVM's own peak RSS** using
`getrusage`; it is never in the timed ACP request/event path. Java CPU time comes
from the process CPU MXBean. Its first lookup occurs in the prompt measurement;
this measurement setup cost has not been subtracted. `import_ms=0` for compiled
drivers is a placeholder, not evidence that JVM class loading is free. Process
lifetime includes class loading, initialization, reporting, and shutdown.

Swift subdirectories preserve **uncompiled experimental drivers**, not tested
SDK implementations. Both build attempts stopped at a local PackageDescription
manifest linker error before application compilation. They are excluded from
all measured results and from the runnable client map. Their relative source
dependencies point into the ignored pinned clones under `test-results`.

## Run

```sh
python3 benchmarks/acp/market/run.py --smoke --samples 1 --warmups 0
python3 benchmarks/acp/market/run.py
```

Defaults are 2 warmup groups and 8 measured samples per client/scenario. Every run
starts a **fresh process**, including a fresh JVM; this is not JMH or a claim
about warmed steady-state JVM performance. Each client runs sequentially, with
seeded, rotated/reversed order. Tokio worker count and Go GOMAXPROCS are 2; JVM
GC, heap, and thread defaults are left intact. No compilation or other benchmark
should compete with a measurement. Versions, definitions, and source/binary/jar
hashes are saved before workload execution. Full turn traces are stored per run
under ignored `test-results/sdk-performance/market`; compact summaries reference
each trace by SHA-256.

On this machine, nested Go launches repeatedly received OS SIGKILL, while direct
shell launches passed the same workload. Ad hoc re-signing did not resolve it;
no OS protection was disabled. The nine-client batch therefore used:

```sh
python3 benchmarks/acp/market/run.py \
  --clients ours-rust,official-rust,ours-node,official-node,ours-python,official-python,java-jackson2,java-jackson3,kotlin \
  --output test-results/sdk-performance/market/results-nine.json
```

The separate Go batch has 1 warmup + 3 measured samples, alternating client
order. `manual_go.py --prepare` saves its plan **before** measurements. Execute
the plan's argv commands sequentially, redirecting each output to `raw_path`,
after the nine-client batch finishes. Then `manual_go.py --finish` validates and
summarizes all 24 raw outputs. It refuses to overwrite an existing plan. These
are separate-batch descriptive numbers, not an interleaved paired ranking.

The peer is single-threaded: concurrent10 tests SDK multiplexing and routing,
not 10 parallel LLM inferences. Peak RSS includes each runtime and benchmark
record storage, excludes the peer, and is not a library's incremental memory.
It is queried at each driver's reporting point (official Node also closes its
connection before that point); this is not allocation profiling.
