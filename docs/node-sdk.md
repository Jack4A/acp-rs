# JavaScript / TypeScript SDK

The npm package is [**@jack4a/acp-ts**](https://github.com/Jack4A/acp-ts), with an actual importable API. It uses Node-API to
call the same Rust crate that crates.io consumers use. There is no second agent
loop, HTTP service, Rust CLI process or CLI downloader in this binding. Native
agent processes and Claude's existing official Agent SDK host remain unchanged.

**npm publication is pending.** From a source checkout:

```sh
npm ci --ignore-scripts
npm run build
npm test
npm run typecheck
```

Once published, consumers will use `npm install @jack4a/acp-ts`. The npm archive contains
the JS API, declarations and prebuilt addons; installation does not run Cargo,
download a CLI or require a postinstall script. Node 22.19+ is required. ESM and
CommonJS are both supported. This is a Node SDK, not a browser/WASM SDK.
Declarations require TypeScript 5.2+; strict checks use TypeScript 5.9.3.

```js
import { Agent } from '@jack4a/acp-ts'; // CommonJS: const { Agent } = require('@jack4a/acp-ts')

const agent = await Agent.codex({
  // model: 'an-agent-advertised-model-id',
  thinkingEffort: 'high',
  approvalMode: 'ask',
  onPermission: async (request) => false,
  onQuestion: async (request) => ({ action: 'decline' }),
});
try {
  const session = await agent.session({ cwd: process.cwd(), queueCapacity: 8 });
  const id = session.id; // Native ID: save it in your application.
  console.log((await session.prompt('Explain this project.')).text);
  const turn = await session.start('Inspect error handling.');
  for await (const event of turn) {
    if (event.text) process.stdout.write(event.text);
    // event.update preserves native ACP tool/plan/usage/etc. fields.
  }
  console.log(await turn.result());
} finally { await agent.shutdown(); }
```

Preset factories: codex, claude, opencode, gemini, qwen, kimi, copilot, cursor.
`Agent.command(executable, { args })` connects to another ACP stdio program.
Native runtime preparation is done by the Rust core when explicitly starting or
installing an agent; `Agent.install(kind)` is also available. Agent credentials,
provider access and capability differences remain native.

## Sessions, input controls and settings

- `agent.resume(id, cwdOrOptions)` uses a real native ID; no JS history database.
- `session.start(input)` returns a Turn; `enqueue(input)` uses the bounded Rust
  FIFO. Input may be text or standard ACP content blocks.
- `turn.steer(text)` injects only when negotiated. Unsupported stays explicit.
- `turn.cancel()` targets that Turn, including a queued Turn; it cannot cancel
  the following task accidentally. Cancellation aborts queued follow-ups.
- `turn.result()` is independent of event consumption; reading a blocked stream
  never locks out steering, cancellation or completion.
- Breaking a `for await` loop cancels that Turn and awaits its native outcome.
  Always await `result()` after normal streaming to observe terminal errors.
- `session.compact()` and `command(name, args)` use advertised native commands.
- `session.models`, `settings`, `setModel`, `setMode`, `setThinkingEffort` and
  `setApprovalMode` use the same real selectors as Rust. Unknown/unsupported
  choices reject with `SdkError.code`, rather than silently accepting them.
- `session.state`, `pendingInteractions`, `queue`, `usage` and `plan` are current
  snapshots. No missing usage is fabricated as zero.

Across application restarts, create an Agent with the same native account/profile
and provider definitions before `resume(id, ...)`. Local queues are not persisted.
Session-global event subscriptions and explicit history-replay callbacks are not
yet part of the JS API; Turn events and snapshots are provided.

## Permissions and questions

Permission callbacks may return **true** to allow this request once, **false** to
reject it, `allow-once`/`reject-once`, or `{ optionId }` selecting an advertised
native option. Async callbacks are supported. Incoming permission requests are declined by default;
this does not override the native CLI approval/sandbox configuration.
Questions return `{ action: 'accept', content }`, `decline` or `cancel`.
`onInteraction` optionally handles both through one discriminated request type.
URL consent additionally requires explicit `allowUrlElicitation: true`.

Pending requests keep the Session in its actual waiting state. Cancellation
expires their Rust callbacks; a late JS response cannot authorize a cancelled
tool. Exceptions and invalid answers become observable failed interaction events.
Cancelling a Rust future cannot stop arbitrary user JavaScript already executing.

## Implementation and scope

The `acp-ts` root crate is a private cdylib depending on a pinned acp-rs Git
revision and the shared `bindings/common` crate from that same revision.
`npm/index.cjs` adds idiomatic JS factories, async iteration, typed errors and
callback normalization. `npm/index.mjs` reexports that API for ESM; index.d.ts
defines its TypeScript interface. Rust consumers do not depend on napi-rs.

Only macOS ARM64 has been built and run locally in this change. The package
workflow is prepared to build/test macOS and glibc Linux on x64/arm64, then bundle
all four addons in one npm archive. It has not run remotely. Registry publication
checks reject incomplete platform bundles. Windows/musl support is not claimed.

The deterministic Node tests cover streaming, multi-session isolation, native-ID
resume, queue/steer/cancel ordering, async permissions/questions, settings,
authentication/errors, and process cleanup. They are protocol fixtures, not LLM
benchmarks. Real-model evidence and packaging checks are recorded separately in
[node-sdk-results.json](node-sdk-results.json). CLI version and provider access
limit those observations; no speed/quality improvement claim follows from them.
