# acp-rs

An async SDK for local coding agents, with Rust, JavaScript/TypeScript and Python APIs sharing one Rust core. One API for Codex, Claude Code, OpenCode, Gemini, Qwen, Kimi, Copilot, Cursor and custom ACP stdio agents.

**Documentation：[在线使用文档](https://jack4a.github.io/acp-rs/) · [完整 Markdown 指南](docs/sdk-guide.md) · [API 索引](docs/sdk-guide.md#api)**

## Install and import

| Language | Install | Import in your code | Registry status |
| --- | --- | --- | --- |
| Rust | `cargo add acp-rs@0.1.0` | `use acp_rs::Agent;` | Published on crates.io |
| Python 3.10+ | `python -m pip install acp-local-py==0.2.0` | `from acp_py import Agent` | Published on PyPI |
| Node / TypeScript | Build from [acp-ts](https://github.com/Jack4A/acp-ts) | `import { Agent } from '@jack4a/acp-ts';` | npm publication pending |

Python 0.2.0 is a breaking import change: use `acp_py`; the old Python `acp_rs`
import is removed and no compatibility alias is installed. See the
[Python quickstart and migration guide](https://github.com/Jack4A/acp-py#quick-start).

Model discovery/switching, custom providers and model registration, thinking effort,
Plan/Build and approval-mode shortcuts are covered in [usage](docs/usage.md#配置结构化输入与并发).
Configuration is process-local; unsupported agent capabilities return explicit errors.

The Rust API, ACP wire types, transport, session routing and bounded queues are implemented here. **Our Rust core and Claude bridge have no official ACP SDK/schema or external ACP adapter dependency.** Native agents manage their own internal dependencies. Claude uses the official **Claude Agent SDK 0.3.322** through a small persistent Node bridge; the SDK owns Claude's native protocol, process controls and permission callbacks. Codex connects directly to app-server; native ACP presets use our ACP client.

The Rust crate is published on crates.io:

```sh
cargo add acp-rs
cargo add tokio --features macros,rt-multi-thread
```

Or depend on a local checkout:

```toml
[dependencies]
acp-rs = { path = "/path/to/acp-rs" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Rust applications use `cargo add` to introduce the SDK API;
`cargo install` installs the optional `agent-acp setup` runtime-preparation helper.
Most callers can simply start a preset: missing native runtimes are prepared
through the SDK. Existing agent login and provider configuration remain native.

JavaScript/TypeScript uses the same Rust core through an in-process Node-API addon:

```js
import { Agent } from '@jack4a/acp-ts';

const agent = await Agent.codex({
  approvalMode: 'ask',
  onPermission: async (request) => false, // Reject; true allows this request once.
});
try {
  const session = await agent.session(process.cwd());
  console.log((await session.prompt('Explain this project.')).text);
  const turn = await session.start('Inspect error handling.');
  for await (const event of turn) {
    if (event.text) process.stdout.write(event.text);
  }
  console.log(await turn.result());
} finally {
  await agent.shutdown();
}
```

The npm package is [`@jack4a/acp-ts`](https://github.com/Jack4A/acp-ts). It exports an actual SDK for ESM and CommonJS, with
TypeScript declarations, no CLI entry and no installation script. Published npm
archives will contain prebuilt native addons; they do not download a Rust CLI.
Node development and native addon builds live in the independent [acp-ts repository](https://github.com/Jack4A/acp-ts). **The scoped npm package has not been published yet**; follow that repository's source build instructions rather than expecting `npm install @jack4a/acp-ts` to work.

See [Node SDK usage and verification](docs/node-sdk.md) and
[registry publication](docs/releasing.md).

Python uses the same engine through a native extension (CPython 3.10+):

```python
import asyncio
from acp_py import Agent

async def main():
    async with await Agent.codex() as agent:
        session = await agent.session()
        print((await session.prompt("Explain this project")).text)
        async with await session.start("Suggest improvements") as turn:
            async for event in turn:
                if event.text:
                    print(event.text, end="", flush=True)
            print((await turn.result()).status)

asyncio.run(main())
```

The Python distribution is [`acp-local-py`](https://github.com/Jack4A/acp-py), imported as `acp_py`.
Python wheels are built from the independent acp-py repository; install with `python -m pip install acp-local-py`. See
[Python installation, controls and verification](docs/python-sdk.md).

```rust,no_run
use acp_rs::Agent;

#[tokio::main]
async fn main() -> acp_rs::Result<()> {
    let agent = Agent::codex().spawn().await?;
    let session = agent.session(std::env::current_dir().unwrap()).await?;
    println!("{}", session.prompt("Explain this project.").await?.text);
    println!("{}", session.prompt("Where is error handling?").await?.text);
    agent.shutdown().await
}
```

Switch `Agent::codex()` to `Agent::claude()`, `opencode()`, `gemini()`, `qwen()`, `kimi()`, `copilot()` or `cursor()`. Presets prefer an executable on PATH; otherwise a pinned runtime is prepared in the cache. Agent authentication and model configuration remain with the agent. No global package installation or SDK database.

## Session → Turn → events

```rust,ignore
let mut turn = session.start("Fix the failing test.").await?;
while let Some(event) = turn.next_event().await? {
    if let Some(text) = event.text() {
        print!("{text}");
    }
    // event.native(): typed ACP notification, including tools, plans and usage.
}
let outcome = turn.result().await?;
```

- `resume(id, cwd)`: restore native conversation state, including across process restarts.
- `turn.steer(text)`: inject into that running turn, when the agent advertises support.
- `session.enqueue(text)`: bounded local FIFO; starts after the preceding normal completion.
- `turn.cancel()`: cancel this turn, including removing a queued input. Then await `result()`.
- `session.compact()`: execute the agent's advertised native `/compact`; returns a streaming Turn.

See [完整用法](docs/usage.md), [架构与边界](docs/design.md), [真实验收](docs/testing.md), [Rust、JS/TS、Python 性能对照](docs/sdk-language-performance.md) and [Node/Python 绑定性能优化](docs/bindings-performance.md).

## Tool decisions

The source build supports `before_tool` and `after_tool` with the Claude bridge
and ACP peers implementing the opt-in `toolHooks` v1 extension. External Claude
launchers require Claude Code 2.1.322 or later. When no launcher is selected or
found, the bridge uses the SDK's bundled CLI. Unsupported agents reject the
requested phase at startup with `Unsupported`. Register one handler per phase.

```rust,no_run
use acp_rs::Agent;
# async fn configure() -> acp_rs::Result<()> {
use acp_rs::{BeforeToolDecision, AfterToolDecision};

let agent = Agent::claude()
    .before_tool(|mut t| async move {
        if t.name == "Edit" {
            return Ok(BeforeToolDecision::Deny { reason: "Editing disabled".into() });
        }
        if t.name == "Read" && t.input.get("file_path").and_then(|v| v.as_str()) == Some("draft.txt") {
            t.input.insert("file_path".into(), "public.txt".into());
            return Ok(BeforeToolDecision::ReplaceInput { input: t.input });
        }
        Ok(BeforeToolDecision::Continue)
    })
    .after_tool(|mut t| async move {
        if t.name == "Read" && t.output["file"]["content"].is_string() {
            t.output["file"]["content"] = "[hidden]".into();
            return Ok(AfterToolDecision::ReplaceOutput { output: t.output });
        }
        Ok(AfterToolDecision::Continue)
    })
    .spawn().await?;
agent.shutdown().await?;
# Ok(())
# }
```

Continue and input replacement leave native permission checks in place.
Provide the entire replacement input or result, preserving the tool's schema.
A successful result can be changed for the model only. This cannot undo a
write or remove data from raw events or logs. Decision handlers receive raw
values even with observer redaction enabled. The hook timeout also applies to
decisions, and the hook capacity limits concurrent decisions per connection.
An invalid response, error or timeout denies a pending call. A failed result
hook stops the Claude turn with an error. Late decisions are ignored.

See [toolHooks v1](docs/tool-hooks.md) for the ACP extension contract.

## Tool observers and history

Run `cargo run --example tool_hooks` from this checkout after building the SDK. The local fixture
starts Read and Search, then finishes Search first with a simulated failure.
Use `cargo run --example tool_hooks -- codex` to try a configured Codex agent in the current directory.

```rust,no_run
use acp_rs::{Agent, ToolEvent};

# async fn run() -> acp_rs::Result<()> {
let agent = Agent::codex().on_tool(|event| async move {
    match event {
        ToolEvent::Started(call) => println!("started {}", call.tool_call_id),
        ToolEvent::Finished(call) => println!("finished {:?}", call.status),
    }
}).spawn().await?;
let session = agent.session(".").await?;
let reply = session.prompt_with_tools("Inspect the project").await?;
for tool in reply.tool_calls {
    println!("{:?} {:?}", tool.name, tool.duration_ms);
}
agent.shutdown().await?;
# Ok(())
# }
```

Use `prompt_with_tools` for first-seen tool history. For structured input, use
`start_blocks_with_tools` and read `turn.control().tool_calls()` after `turn.result().await`.
Ordinary `prompt` returns an empty history. The observer also runs for streaming and queued turns.

`AgentBuilder::before_prompt` filters content blocks before starting or queuing
a turn, running a slash command, or steering a running turn. Return
`Ok(blocks)` to submit the transformed blocks or `Err(Error::PromptRejected)`
to reject them. Queued input is filtered once. The hook deadline applies to
the filter. Register multiple tool observers in the order they should run.
Use `ToolHooks::default()` and attach a clone with `builder.tool_hooks(hooks.clone())`.
Register with `let unsubscribe = hooks.on(ToolPhase::Finished, Some("Read"), handler);`.
The async handler receives a `ToolRecord`. Use `None` for all names. Call
`unsubscribe()` to stop receiving future events.

`tool_limits(max_calls, max_bytes)` defaults to 1024 IDs and 4 MiB per turn.
`hook_stats.skipped_updates` counts notifications beyond the ID limit.
`truncated` marks records missing fields due to the cumulative byte budget.
`redact_tools(true)` hides display titles, arguments, output and content in
observers and history. Explicit names and IDs remain visible. Raw ACP events are unchanged.

`name` uses the agent's tool name when available and falls back to the display
`title`. A later title change preserves an explicit name. Missing or null
updates retain prior input, output and content. An empty content array clears
previous content.

Use `session.start_with_tools(text)` or `session.enqueue_with_tools(text)`.
For structured inputs use `start_blocks_with_tools` or `enqueue_blocks_with_tools`.
Read `turn.control().tool_calls()` after `turn.result().await`.

`agent.lifecycle()` subscribes immediately. Each subscription starts with
`agent_ready` on a live connection, observes future session and turn changes,
and ends with `agent_closed`. Read it concurrently with prompts. A slow reader
can miss events beyond the 256-event buffer and receives a `Lagged` error.
For capability checks, `tool_events`, `tool_results` and `usage` are unknown until observed on the
connection, including replay. Tool results include structured content or raw
output. Observation never grants permission to veto execution.

Records follow first appearance within a turn. The SDK merges updates by tool
call ID. Agents may omit inputs, outputs, or even entire calls. Check `content`
for structured results such as file diffs. Duration measures the observed
interval. Only a reported `completed` or `failed` status fires the finish hook.
These callbacks observe activity and cannot authorize or block execution.

Callbacks run in order per turn. The default timeout is 5000 ms per callback
and the queue holds 256 events. Call `builder.tool_hook_limits(1000, 64)?` to set both. Use `on_tool_fallible` to count returned errors.
Both values must be positive integers. Once a turn ends, queued callbacks
share a single timeout budget. Host code already running may continue.

Read `reply.hook_stats` or `turn.control().hook_stats()` after completion, even with history disabled.
`dropped` counts events skipped when the queue fills or the drain deadline
expires. `timed_out` counts callbacks exceeding their budget and `failed` counts
reported callback errors. These counters reset per turn. Opt-in history
is independent of this queue.

## Verified agents

| Agent | Multi-turn / resume | Streaming / queue | Permissions / cancel | Native compact | Steer |
| --- | --- | --- | --- | --- | --- |
| Codex | ✓ | ✓ | ✓ | ✓ | ✓ |
| Claude Code + Agent SDK | ✓ | ✓ | ✓ | ✓ | ✓ |
| OpenCode | ✓ | ✓ | ✓ | ✓ | Unsupported by current ACP agent |

See SDK/CLI/provider versions in the acceptance report. Claude tests use the existing custom provider and native JavaScript CLI 2.1.100. Cold Codex/Claude resume accepts an explicit SessionOptions.model; no SDK session database is created. Unsupported native methods fail explicitly.

The five new native ACP presets have a separate [installation/handshake report](docs/mainstream-acp.md). Their launch checks are **not** full model-workflow acceptance. Resume, settings, compact and steering depend on each agent's advertised capabilities. Custom provider registration is currently implemented for Codex/Claude/OpenCode; the new presets return Unsupported rather than generating unverified vendor configuration.

## User interactions and observability

`on_interaction` can handle permissions and structured questions through one async application callback. Existing `on_permission` / `on_elicitation` callbacks remain available.

- `agent.interactions()` / `session.interactions()`: requested and resolved events with connection-scoped IDs.
- `pending_interactions()`: current requests for UI reconciliation.
- `state()`: running, waiting, compacting, cancelling, updating or closed; async questions remain visible while the agent keeps working.
- Borrowed event helpers: message ID, tool calls/updates, plans, usage, compaction, notices and interactions.
- `auth_methods()` / `authentication()` / `watch_authentication()`: explicit authentication discovery and lifecycle. URL elicitation is opt-in; terminal-based login reports Unsupported.

All three fixed agent versions have passed real structured-question and approval/denial tests. See [interaction usage](docs/usage.md#用户交互与准确状态2026-11-11-新增) and [acceptance details](docs/testing.md).

## Scope

A Tokio library for native agent interfaces and ACP v1 over subprocess stdio. Different sessions may run concurrently; Codex/OpenCode share an agent process while Claude uses one native CLI per session. One session has one active prompt. There is no HTTP server, gateway, distributed scheduler or built-in persistence. SDK queues are local memory. No task token budget or iteration cap is imposed.

Filesystem and terminal client services are not advertised. Agents needing those client services cannot use them through this SDK yet. Permission requests are declined unless the application installs an async handler. Slow event consumers receive an explicit `Lagged` error; results remain independently awaitable. Loss of the connection never silently retries an operation.

## Development

```sh
cargo test --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --example bench_peer --example bench_client
python3 scripts/bench_sdk.py
node --test bridge/claude.test.mjs
```

Real-agent tests need working agent credentials and models. `examples/verify.rs` checks memory, live events, approval/denial and cancellation; `examples/workflows.rs` checks native queue, steering, compaction and restart/resume. Deterministic protocol fixtures are tested separately and never counted as real-agent acceptance.

`examples/models.rs` verifies native/custom models, settings and process-restart resume;
`examples/settings_permissions.rs` verifies Ask/YOLO using disposable files.
See the [model/settings acceptance record](docs/model-settings-results.json) for tested capability differences.

Claude's current architecture and measured wrapper overhead: [Claude Agent SDK integration](docs/claude-agent-sdk.md). Older zero-vendor-SDK results are historical records, not the current Claude path.

Documentation: [online guide](https://jack4a.github.io/acp-rs/), [website sources](website/README.md), [API usage](docs/usage.md), [architecture](docs/design.md), [verification](docs/testing.md), [document index](docs/README.md). Contributions: [CONTRIBUTING.md](CONTRIBUTING.md). Licensed under MIT OR Apache-2.0; this project is independent of the agent vendors and the official ACP SDK.
