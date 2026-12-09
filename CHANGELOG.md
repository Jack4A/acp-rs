# Changelog

## 0.1.0

Initial public preview of an async Rust SDK for local coding agents.

- Unified Agent, Session and Turn APIs, streaming events, native session IDs,
  bounded input queues, capability-gated steering, cancellation and compaction.
- Codex app-server and official Claude Agent SDK integrations; native ACP
  presets for OpenCode, Gemini, Qwen, Kimi, Copilot and Cursor.
- Async permission/question callbacks, model discovery and supported settings.
- Explicit setup menu and private runtime caches.
- Importable npm SDK with ESM, CommonJS and TypeScript declarations, linked
  directly to the Rust core via Node-API; no CLI downloader or postinstall.
- Importable Python SDK through PyO3/asyncio, sharing the Rust core, with typed
  events, async contexts, permissions, native-ID resume and cancellation cleanup.
  Stable-ABI wheels target CPython 3.10+; macOS ARM64 tested on 3.12 and 3.13.

Codex, Claude and OpenCode have separate real-model acceptance records. The five
new native ACP presets have installation/handshake checks; their complete model
workflows are not verified. See docs/mainstream-acp.md and docs/testing.md.

Prebuilt Node addon targets: macOS and Linux, x64 and arm64. Windows is not verified.
Linux binaries target glibc (x64: 2.35+, arm64: 2.39+); Alpine/musl is not covered.

The npm package exports the Agent/Session/Turn JavaScript SDK. Registry
publication is separate from the GitHub Release. Agent login and provider access
remain with each native CLI.
