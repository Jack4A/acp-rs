# Documentation

Start with [usage](usage.md), [architecture](design.md) and [test evidence](testing.md).

完整三语言示例：[SDK 使用指南](sdk-guide.md)。由文档网站的同一内容源导出，覆盖 28 个主题和 150 个语言示例；API 索引基于源码 7c67ce1 + 本地修复。

| Topic | Document |
| --- | --- |
| Complete Rust / TypeScript / Python examples and API index | [sdk-guide.md](sdk-guide.md) |
| JavaScript/TypeScript SDK | [node-sdk.md](node-sdk.md) |
| Install, package and release | [releasing.md](releasing.md) |
| Sessions, streaming, settings, permissions and cancellation | [usage.md](usage.md) |
| Modules and scope | [design.md](design.md) |
| Current Claude integration and wrapper benchmark | [claude-agent-sdk.md](claude-agent-sdk.md) |
| New native ACP presets and verification limits | [mainstream-acp.md](mainstream-acp.md) |
| Real-agent acceptance records | [testing.md](testing.md) |
| Deterministic protocol benchmark | [sdk-benchmark.md](sdk-benchmark.md) |
| Existing OpenCode concurrency measurements | [concurrency.md](concurrency.md) |

Other documents preserve research and design history. In particular,
gateway-future.md is an unimplemented future idea; it is not part of this SDK.
Files marked historical and zero-acp results describe older implementations.
Current Claude uses the official Claude Agent SDK. Public report copies have
machine-specific absolute paths and internal provider aliases replaced with placeholders; historical source
hashes refer to the original tested source revision, not subsequent cleanup.
