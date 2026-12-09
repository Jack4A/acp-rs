# Python SDK

[在线使用文档](https://jack4a.github.io/acp-rs/) · [Python 快速开始](https://github.com/Jack4A/acp-py#quick-start)

Distribution: [`acp-local-py`](https://github.com/Jack4A/acp-py); import: `acp_py`. The PyO3 extension calls the same Rust
engine as Rust/Node, with asyncio futures backed by Tokio. No Python ACP
package, CLI wrapper or HTTP service. Python runtime dependencies are stdlib and
the bundled extension. Native agents, credentials and Claude's official Agent
SDK host remain unchanged.

## Install and develop

Source development requires CPython 3.10+,
Rust 1.88+ and maturin 1.16+:

```sh
python3.12 -m venv .venv
.venv/bin/python -m pip install 'maturin>=1.16,<2' mypy
.venv/bin/maturin develop --release
.venv/bin/python -m unittest discover -s python/tests -v
.venv/bin/mypy
```

Activate the venv first, or set `VIRTUAL_ENV` for `maturin develop`.
`maturin build --release --out dist` builds a standalone wheel. Install it with
`python -m pip install dist/<wheel>.whl`; matching wheels require no Rust compiler
or maturin. Registry installation: `pip install acp-local-py==0.2.0`. Source distributions do
require a Rust toolchain, maturin build dependency and network access to the pinned acp-rs Git revision.

**Python 0.2.0 migration:** use `from acp_py import Agent`. The old Python `acp_rs`
import was removed and no compatibility alias is installed. Rust applications
continue to use `use acp_rs::Agent;`.

The extension uses CPython's stable ABI (`cp310-abi3`). The release workflow
builds and tests macOS/glibc Linux wheels on x64 and arm64. Local publication
checks also cover installer imports and deterministic SDK tests. Python 3.10/3.11
are compatibility targets. Windows, PyPy, musl and free-threaded builds are not
claimed in this version.

## Start, stream and resume

```python
import asyncio
from acp_py import Agent

async def main():
    async with await Agent.codex(
        thinking_effort="high", approval_mode="ask",
        on_permission=lambda request: False,
    ) as agent:
        session = await agent.session("/path/to/project", queue_capacity=8)
        print((await session.prompt("Explain this project")).text)
        native_id = session.id  # Save this in your application.
        async with await session.start("Inspect error handling") as turn:
            async for event in turn:
                if event.text:
                    print(event.text, end="", flush=True)
                # event.update preserves native ACP tool/plan/usage fields.
            print((await turn.result()).status)

    async with await Agent.codex() as restarted:
        restored = await restarted.resume(native_id, "/path/to/project")
        print((await restored.prompt("Summarize your findings")).text)

asyncio.run(main())
```

Factories: `codex`, `claude`, `opencode`, `gemini`, `qwen`, `kimi`, `copilot`,
`cursor`. `Agent.command(executable, args=[...])` connects to another ACP stdio
program. `Agent.available()` lists presets; `await Agent.install("claude")`
prepares a runtime explicitly. Starting a preset installs missing pinned runtimes
unless `offline=True`. Installing the wheel does not install agent runtimes or
ask interactive installation questions. Authentication remains native.

Resume uses a **native session ID**. Reuse the same account/profile/provider
configuration after restarting. There is no Python history database; local
queues are not durable. Unknown IDs and unsupported capabilities raise SdkError.

## Controls and settings

| API | Behavior |
| --- | --- |
| `await session.prompt(input)` | Collect text and native response into a Reply |
| `await session.start(input)` | Streaming Turn; text or ACP content blocks |
| `await session.enqueue(input)` | Bounded FIFO with its own ID/outcome |
| `await turn.steer(text)` | Inject into running Turn if negotiated |
| `await turn.cancel()` | Target this Turn; active cancellation aborts queued follow-ups |
| `await turn.result()` | Terminal Outcome, independent of event reading |
| `await session.cancel_all()` / `clear_queue()` | Stop work / remove waiting inputs |
| `await session.compact()` / `command(name, args)` | Streaming Turn using native commands |
| `session.models` / `settings` | Actual model IDs and native selectors |
| `await session.set_model(id)` | Switch to an advertised model |
| `await session.set_thinking_effort("high")` | Set native reasoning effort |
| `await session.set_mode("plan")` | Select native Plan/Build mode |
| `await session.set_approval_mode("ask")` | Approval alias resolved against actual options |
| `await session.set_config(id, value)` | Native selector escape hatch |
| `session.state`, `plan`, `usage`, `queue`, `pending_interactions` | Current snapshots |
| `await agent.list_sessions()` / `authenticate(method_id)` | Native listing/authentication |

Unknown models, busy setting changes and unsupported methods fail explicitly.
Current OpenCode does not advertise steer. Provider/model registration for
Codex/Claude/OpenCode uses the Rust configuration adapters:

```python
agent = await Agent.codex(
    models=[{"id": "my-model", "name": "My Model", "context_window": 128000}],
    provider={"protocol": "responses", "base_url": "https://your-provider.example/v1",
              "api_key_env": "MY_PROVIDER_KEY"},
    model="my-model",
)
try:
    session = await agent.session()
    print(session.models.current)
finally:
    await agent.shutdown()
```

Claude uses `messages`; OpenCode uses `chat-completions`. Other presets reject
registration as Unsupported. SDK options are snake_case; raw ACP content blocks,
MCP definitions, tool updates, permissions and question payloads retain wire
field names. Arbitrary env/meta keys are never renamed.

## Permissions, cancellation and cleanup

```python
async def permission(request):
    # request contains native toolCall/options; integrate your own UI here.
    return False  # True allows once; False rejects once.

async def question(request):
    return {"action": "decline"}  # Or accept with content, or cancel.

agent = await Agent.claude(on_permission=permission, on_question=question)
```

Sync/async callbacks run on the creating asyncio loop. Blocking sync handlers
block that loop; use `asyncio.to_thread` for blocking work. `on_interaction`
alternatively receives a typed Interaction with IDs, type, blocking and request.
Permission answers: bool, `allow-once`/`reject-once`, or
`{"option_id": "an-advertised-option"}`. No handler means decline incoming
requests; this does not override native CLI approval policy. URL consent also
requires `allow_url_elicitation=True`. Invalid answers/exceptions produce failed
interaction events. Late answers cannot authorize cancelled operations.

- Cancelling a Task running `session.prompt()` cancels its owned Turn, waits for
  cleanup, then re-raises CancelledError.
- Cancelling `turn.next_event()`/`result()` cancels that observer only. Call
  `turn.cancel()` to stop the Turn. Events consumed by a cancelled reader are not
  replayed. Use one event reader per Turn.
- A blocked event reader does not block steer/cancel/result.
- Python `async for` does not clean up on break. Use
  `async with await session.start(...) as turn:` for early-break cleanup, or
  explicitly cancel and await result. Context cleanup targets only that Turn.
- Agent/Session contexts shut down/close their resources. Cancelled factories
  clean up newly created native handles before propagating cancellation.

SdkError.code retains Rust categories such as Unsupported, Rpc, Busy,
UnknownModel, QueueFull and EventOverflow. Await `turn.result()` after normal
streaming to observe terminal errors. Slow consumers get explicit overflow.

## Code and evidence

The `acp-py` root crate handles PyO3/asyncio conversion. The shared
`bindings/common` crate from the pinned acp-rs revision handles
option/event/interaction conversion with Node; neither adds an agent loop.
`python/acp_py` provides typed dataclasses and async resource ownership. Rust
consumers do not gain PyO3/Node dependencies. Session-global subscriptions and
explicit history replay callbacks are not exposed in Python yet.

`python/tests` uses a deterministic protocol peer, not a model benchmark.
Opt-in `python/verify_real.py` tests real Codex/Claude/OpenCode multi-turn,
streaming and cold resume. `python/verify_controls.py` tests real OpenCode FIFO,
permission waiting, cancellation and continuation in a temporary workspace.
Runtime options come from ACP_PYTHON_OPTIONS; no secrets belong in source.
See [python-sdk-results.json](python-sdk-results.json).
