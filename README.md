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

## Desktop launchers (source build)

```sh
agent-acp discover
agent-acp discover --json
agent-acp probe "$ID" version
agent-acp probe "$ID" initialize
agent-acp probe "$ID" session "$PWD"
```

`ID` is the installation identifier printed by discovery. Active probes print
JSON and return a nonzero exit status on failure.

```rust,no_run
use acp_rs::{Agent, Preference, ProbeLevel, ProbeOptions};

# async fn desktop() -> acp_rs::Result<()> {
let found = Agent::discover().await?;
let runtime = found.select("chatgpt", Preference::DesktopOnly)?;
let report = runtime.probe(ProbeOptions::new(ProbeLevel::Initialize)).await?;
if report.status == "ok" {
    let agent = runtime.builder()?.offline(true).spawn().await?;
    agent.shutdown().await?;
}
# Ok(())
# }
```

Choose `Preference::PreferDesktop` for CLI fallback during selection. To search
custom roots use `Search { application_dirs, path_dirs }.discover().await`.
`None` uses host defaults and `Some(vec![])` disables that scan. Inspect
`found.runtimes` to choose a particular path and `found.issues` for broken entries.

Discovery reads launcher metadata only. The eight setup presets keep their existing
behavior. On macOS, the desktop editions are `chatgpt` (bundled Codex app-server),
`codex`, `qoder` and `qoder-work` (the latter two run their own `qodercli --acp`).
Use the returned runtime to pin one installation. Rediscover after an upgrade.
A desktop-only lookup fails when the edition is absent or ambiguous. Desktop
preference also permits the corresponding CLI on PATH. QoderWork never falls
back to standalone Qoder. Only select launchers from directories you trust.

Version and initialize checks start vendor programs. A session check also
requires an absolute working directory and can create vendor history. None of
these checks sends a prompt. The vendor may use the network even in SDK
offline mode. A successful handshake leaves authentication unverified. RPC
`-32000` maps to `authRequired`. Capability flags describe protocol support.
These launchers start fresh connections and provide no guarantee of access
to existing desktop conversations.

### Connect by installed edition

`connect` selects one route without installing software, submitting a prompt or
opening a login page. It uses the native program's normal login environment.
Only trust launchers, configuration and search directories you control.

```rust,no_run
# async fn example() -> acp_rs::Result<()> {
use acp_rs::Agent;
let agent = Agent::connect("workbuddy").await?;
println!("{:?}", agent.route());
agent.shutdown().await?;
# Ok(())
# }
```

The route identifies a live desktop connection (`desktop`), an app-owned
command (`bundled`), a standalone command (`cli`) or an explicit OAuth
integration (`service`). Its login field indicates the mechanism only.
An initialized connection does not establish model entitlement. If a native
session requires authorization, inspect its advertised auth methods. Let the
user authorize one method and reuse the same connection for subsequent
sessions. Never infer a successful login from discovery or automatically
resend a prompt.

On macOS, connecting to Kimi checks the KAP registry of the current user.
A running process must match the selected desktop bundle. Only the active
connection uses the dedicated local KAP credential. Supply an absolute
`cwd` for this connection and use the same directory when creating sessions.
Use `native` to skip KAP, `kap` to require it, or `cliOnly` to require a CLI.
For Rust use `ConnectOptions::new(edition)`, set its fields, then call
`builder().await?.spawn().await?`. No fallback occurs after a launch fails.

On macOS, `dsh` prefers an installed, running
[DSH Agent Bridge](https://github.com/anywhere-labs/dsh-agent-bridge)
when exactly one private instance registration exists. The plugin's stdio
launcher handles authentication with `--protocol acp --no-start`. The SDK
does not read plugin tokens or launch another application. Use `dsh-bridge`
to require this mode, or `native` for the separate ACP profile. A bridge
can host a desktop or another DSH profile. A successful handshake does
not establish model access.

With a bundled Qoder or QoderWork runtime, an explicit initialize probe
also asks the bundled CLI for JSON login status. The report exposes only
`authenticated`, `required` or `unverified`. Passive discovery never runs it.

Codex and ChatGPT's bundled Codex use their native app-server. When the
server reports an account, `_meta.nativeAuth.signedIn` exposes only login
status. Missing metadata means unknown. This does not access ChatGPT chats.

For running WorkBuddy Desktop on macOS, `workbuddy` and `workbuddy-ai`
use separate local IPC registrations. The standard connection prefers the
desktop. Force `wbipc` for desktop only, or `native` for the bundled CLI.
Inspect `info._meta.desktop` for the initial signed-in and sync state. The
local IPC handshake needs no separate CLI login. Session operations require
the user's mobile access permission and use the vendor's encrypted relay for
this device. The sync status reports the service permission, which can differ
from the visible switch. When disabled, those calls return -32010. The SDK never changes
this setting. List and resume are limited to the supplied absolute `cwd`
(default current directory). Cancellation targets the confirmed native request
ID once. It never stops a whole conversation. Verify uncertain writes on the
desktop before resubmitting. Closing a session handle preserves the native task.
The embedded transport uses the Apache-2.0 Agents Anywhere WorkBuddy client.
A confirmed WorkBuddy or Codex login updates the SDK authentication status
to `authenticated` with method ID `workbuddy-desktop` or `codex-account`.
These labels describe an existing login and cannot start a login flow.

### Direct desktop sessions and shared services

The strict `desktop` transport accepts Doubao Work, WorkBuddy, WorkBuddy AI, Kimi Code
(including Preview and Canary) and DeepSeek Harness with the installed bridge
plugin. If the selected service is unavailable, the call fails before any
bundled CLI is launched. On macOS, startup is opt-in at connect time for
supported apps in standard folders. Discovery remains passive.

Use `ConnectOptions::new("workbuddy")`, set `transport` to
`Transport::Desktop` and opt into `auto_start` if needed. Call
`session.workbuddy(WorkBuddyCommand::Status).await?` for fresh status.
`WorkBuddyCommand::History { before_request_id: None }` returns the latest
page. Pass the returned `nextCursor` for older records. Use `resume_with`
to replay history in chronological order.

WorkBuddy commands include status, paged history, catalog, document preview,
model, mode, thought level and expert selection, rename, fork, pin, unpin,
mark read, archive, unarchive and delete. Delete changes the native task.
Native enqueue and steering require a running turn. Only queue IDs returned
to this handle can be promoted or removed. The normal interaction callbacks
handle approvals and questions. Connector authorization stays on the desktop.
Only text prompts are supported. Tool updates and incremental text come from
polling. Replay skips private reasoning and is limited to 256 pages or 32 MiB.
Use paged reads for larger histories. Document previews require a listed
artifact or change from this task and at most 512 KiB of text.

* `codex-ws` attaches to a user-selected Codex app-server on IPv4 loopback.
  Supply `serverPort` in TypeScript or `server_port` in Rust and Python.
  Use a trusted local server. This route never connects to ChatGPT chats.
* `opencode-server` uses the installed OpenCode 2 CLI and its shared service
  in the selected workspace. The CLI owns authentication and may start the
  service. Other clients must use the same service to see the same sessions.
  Cancellation stops the local waiter. Verify remote task status before retry.
* `codebuddy-ide` requests the CLI's optional IDE integration with `--ide`.
  Successful ACP initialization alone cannot confirm IDE attachment.

### Doubao Work on macOS

`doubao-work` now prefers the signed desktop app. Use `desktop` or
`doubao-desktop` to require that route. Discovery reports the installed
candidate in `desktopServices` (`desktop_services` in Rust). The desktop app
is separate from the `doubao` CLI and the explicit `doubao-work` OpenAPI
transport. Discovery never starts the app or checks the account.

```rust,no_run
# async fn inspect_doubao() -> Result<(), Box<dyn std::error::Error>> {
let builder = acp_rs::Agent::doubao_desktop(std::env::current_dir()?, false).await?;
let app = builder.spawn().await?;
let page = app.list_sessions(None, None).await?;
app.shutdown().await?;
# Ok(())
# }
```

The desktop bridge requires Node 22+, an existing login in the official app,
and Accessibility access for the host process. Keep one chat window open
with the sidebar visible. Startup is opt-in with `autoStart` or `auto_start`.
The bridge checks the app publisher before connecting and reads the visible
account menu. A positive status describes the local UI. It does not check
cloud access, quota or server-side validity. Sign in within Doubao Work and
reconnect after a login change.

List returns identifiers for visible conversations without titles or messages.
The desktop controls its selected project. The SDK's `cwd` scopes the handle
and cannot filter the account sidebar or select a native project. An explicit
resume may navigate the app. Close releases only the local handle.

For an ordered text replay, use `app.load_session(id, &cwd).await?` and read
`session.history()`. Ordinary resume skips replay. Loading scrolls the selected
conversation and returns to its latest message. The snapshot contains ACP
user and assistant text notifications, including partial text left after a
stop. No content is fabricated for empty interrupted turns. It excludes
attachments, tool internals and other conversations. A missing page or
ambiguous join returns an error before any partial history is emitted.
Desktop replay has limits of 4,096 messages, 8 MiB of text and 120 seconds.

Prompts use the desktop model and can consume quota. Cancellation checks
the current task and latest user message, presses the native stop control
at most once, and waits for two idle observations. Inspect the turn result
after cancelling. A confirmed native stop includes
`response._meta.desktop.interrupted = true`. The app may keep partial
text and use earlier prompts as context for the next turn. If the result
is uncertain, inspect the app before trying again. The SDK never changes
permissions, approves tools or automatically retries a submission.

The opt-in live example is `examples/doubao_live.rs`. Select a disposable
test chat and set `DOUBAO_TEST_SESSION` to its listed `doubao-work:` ID.
The `replay` action prints only message roles and sizes. The `send` and
`stop` actions each submit one real request and require an explicit
`--checked-gift-quota` flag. Verify the account's allowance and billing
before using them. The `trialLabel` field only reflects the menu label.

To check a local signed-in Mac from the repository root, keep a single idle,
blank chat open with no draft. Run `cargo run --example doubao_readonly` for
automatic discovery or append `-- explicit` to require the desktop adapter.
For an optional draft check, run
`node scripts/doubao-draft-check.mjs --check-empty-draft`. It writes a
temporary marker and cancels before submission. The test driver blocks send
and navigation. Neither the read-only example nor the draft check calls a model.

Explicit transports include `stream-json` for `qwenwork-cn`,
`workbuddy-assistant` for `workbuddy` (China) and `doubao-work` for
`doubao-work`. The latter two use vendor services. Supply an authorized user
token in the individual connection's `env` as
`ACP_WORKBUDDY_USER_ACCESS_TOKEN` or `ACP_DOUBAO_USER_ACCESS_TOKEN`.
Doubao also requires a model ID. WorkBuddy's Local Assistant uses the PC
account's shared conversation. The local cwd cannot select a remote workspace.
Use an exclusive conversation. Ambiguous replies and permission requests stop
the turn. Cancellation detaches locally and remote work can continue.

### Additional desktop integrations (experimental)

`desktopOnly` and `preferDesktop` search for app-owned entry points. Use
`cliOnly` to select a standalone program. Additional edition IDs include
`dsh`, `workbuddy`, `workbuddy-ai`, `codebuddy`, `qoder-cn`, `qwenwork-cn`,
`doubao` and `doubao-work`. Cursor uses `cursor-agent`. The Kimi Python
launcher has variant `legacy-python`. GUI-only installs can appear in
`issues`. A WorkBuddy script needs an available Node executable.
Doubao CLI requires 2.38+ and uses one session per connection.

The optional Kimi KAP, QwenWork CN stream-json and server-side Doubao Work
transports require Node.js 22+ and support text prompts. KAP connects only to
a local loopback port. Use a trusted, authorized endpoint. Its workspace
is checked on resume. Cancellation detaches without stopping a shared Kimi
task. Native QwenWork checks the CLI session ID and workspace before each turn.
Doubao Work OpenAPI creates visible cloud conversations. Only use it on
an authorized backend. Supply a user access token per invocation and an
explicit model ID. The host is responsible for OAuth and renewal. No discovery
operation connects to those services or obtains credentials.

```rust,no_run
# async fn example(port:u16,cwd:std::path::PathBuf,model_id:String,user_token:String) -> acp_rs::Result<()> {
use acp_rs::{Agent,Preference};
let found = Agent::discover().await?;
let dsh = found.select("dsh",Preference::PreferDesktop)?.builder()?;
let cn = found.select("qwenwork-cn",Preference::DesktopOnly)?.stream_json_builder()?;
let kimi = Agent::kimi_desktop(port, cwd)?;
let doubao = Agent::doubao_work(model_id)?.env("ACP_DOUBAO_USER_ACCESS_TOKEN",user_token);
# Ok(())
# }
```

## Session → Turn → events

```rust,no_run
# async fn events(session: &acp_rs::Session) -> acp_rs::Result<()> {
let mut turn = session.start("Fix the failing test.").await?;
while let Some(event) = turn.next_event().await? {
    if let Some(text) = event.text() {
        print!("{text}");
    }
    // event.native(): typed ACP notification, including tools, plans and usage.
}
let outcome = turn.result().await?;
# Ok(())
# }
```

- `resume(id, cwd)`: restore native conversation state, including across process restarts.
- `turn.steer(text)`: inject into that running turn, when the agent advertises support.
- `session.enqueue(text)`: bounded local FIFO; starts after the preceding normal completion.
- `turn.cancel()`: cancel this turn, including removing a queued input. Then await `result()`.
- `session.compact()`: execute the agent's advertised native `/compact`; returns a streaming Turn.

See [完整用法](docs/usage.md), [架构与边界](docs/design.md), [真实验收](docs/testing.md), [Rust、JS/TS、Python 性能对照](docs/sdk-language-performance.md) and [Node/Python 绑定性能优化](docs/bindings-performance.md).

## Verified agents

| Agent | Multi-turn / resume | Streaming / queue | Permissions / cancel | Native compact | Steer |
| --- | --- | --- | --- | --- | --- |
| Codex | ✓ | ✓ | ✓ | ✓ | ✓ |
| Claude Code + Agent SDK | ✓ | ✓ | ✓ | ✓ | ✓ |
| OpenCode | ✓ | ✓ | ✓ | ✓ | Unsupported by current ACP agent |

See SDK/CLI/provider versions in the acceptance report. Claude tests use the existing custom provider and native JavaScript CLI 2.1.100. Cold Codex/Claude resume accepts an explicit SessionOptions.model; no SDK session database is created. Unsupported native methods fail explicitly.

The five new native ACP presets have a separate [installation/handshake report](docs/mainstream-acp.md). Their launch checks are **not** full model-workflow acceptance. Resume, settings, compact and steering depend on each agent's advertised capabilities. See the provider matrix below for process-local routing support.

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


## Import a named OpenCode provider

```rust,no_run
# async fn use_provider() -> acp_rs::Result<()> {
let agent = acp_rs::Agent::qwen()
    .opencode_provider("my-provider/small")
    .offline(true)
    .spawn().await?;
agent.shutdown().await?;
# Ok(()) }
```

Use `.opencode_config(absolute_path)` for a specific trusted JSON file. Otherwise
the SDK checks OPENCODE_CONFIG, OPENCODE_CONFIG_DIR, XDG_CONFIG_HOME, then
`~/.config/opencode/opencode.json`. Select one declared model. An embedded slash
in the model ID is preserved. V1 `provider/npm/options` and V2
`providers/package/settings` are supported for the listed protocols. The SDK
reads the endpoint, key (literal or `{env:NAME}`), model identity and optional
context limit. It does not load arbitrary plugins, expand file references,
or translate provider-specific request bodies and headers. Use trusted
launchers. The selected key is passed to the agent process.

| Native process | Provider API |
| --- | --- |
| OpenCode | Chat Completions, Responses, Messages, Google |
| Qwen Code | Chat Completions |
| Claude Code | Messages |
| Codex and ChatGPT bundled Codex | Responses |
| Kimi Code CLI v2 | Chat Completions, Responses, Messages, Google |
| Copilot CLI | Chat Completions or Messages |
| Gemini CLI | Google |
| DeepSeek Harness | Messages with an advertised DeepSeek model |
| CodeBuddy / WorkBuddy | Experimental models.json for Chat Completions or Responses. The vendor may require login |
| Cursor, Qoder variants, QwenWork, external KAP and Doubao | Native settings and authorization. SDK provider override returns Unsupported |

The old Kimi Python CLI can still require native OAuth. Use a separate process
for a different route. Incompatible protocols, missing models and conflicting
provider selections fail before launch. A prompt is never retried through
another provider by this SDK. Vendor clients can issue auxiliary requests.
