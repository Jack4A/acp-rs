# Contributing

Keep the SDK small: one async session/turn API, explicit capability checks and
bounded resources. Agent behavior stays with the native runtime. Do not add a
gateway, scheduler, database or a second agent loop here.

Requirements: Rust 1.88+ and Node 22.19+. Python 3 is used by protocol fixtures.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo test --doc --locked
node --test bridge/claude.test.mjs
cargo package --allow-dirty --locked
```

Tests do not call real models by default. The optional Claude SDK wire fixture
requires Node and a cached official Claude Agent SDK:

```sh
agent-acp setup claude
cargo test --test native -- --include-ignored
```

Real-agent examples need your own credentials and explicit model access. Model
tests require MODEL_TEST_FIRST and MODEL_TEST_SECOND. Custom provider tests also
require MODEL_TEST_BASE_URL and MODEL_TEST_API_KEY. AGENT_TEST_COMMAND can override
the executable and arguments as a JSON array. Never commit credentials, native
profiles, npm caches or raw model transcripts. The test-results directory is
ignored; publish only reviewed, sanitized summaries.

For new agents, prefer a catalog entry for a native ACP command. Add an adapter
only when the native interface requires one. Do not advertise capabilities that
have not been negotiated or count protocol fixtures as real model acceptance.

Changes are licensed under the repository's MIT OR Apache-2.0 license. Dependency
licenses remain with their respective owners. Release steps: docs/releasing.md.

The Python and Node bindings live in the independent
[acp-py](https://github.com/Jack4A/acp-py) and
[acp-ts](https://github.com/Jack4A/acp-ts) repositories. Both pin this repository
and `bindings/common` to the same explicit commit. After merging a core change,
update those pins deliberately and run each repository's tests. Do not
reimplement native agent protocols or scheduling in either binding.
