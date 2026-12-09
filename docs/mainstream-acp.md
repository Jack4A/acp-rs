# 原生 ACP 预设扩展

2026-11-12，macOS ARM64。新增五个预设，复用同一个 Rust ACP 客户端；没有新增 Agent 循环、网关或多进程调度层。原来的 Codex app-server、Claude Agent SDK 和 OpenCode 路径保持各自的协议适配。

## 用户怎么用

```sh
./install.sh
# 或已有 SDK 命令：
agent-acp setup gemini qwen kimi copilot cursor
```

```rust,ignore
let agent = Agent::qwen().spawn().await?;
let session = agent.session(&cwd).await?;
let reply = session.prompt("Explain the project.").await?;
let id = session.id().to_string();
// 同样支持现有 Turn 流式事件和本地 enqueue。
agent.shutdown().await?;
```

更换 Agent 只需更换为 `gemini()`、`kimi()`、`copilot()`、`cursor()`；也可使用 `AgentKind::builder()`。所有预设支持 `.executable(path)` 指向已有 CLI，保留对应协议参数。运行不经过 shell。

## 启动目录

| 预设 | 原生入口 | 缺少 CLI 时准备的固定包 |
| --- | --- | --- |
| Gemini | `gemini --acp` | `@google/gemini-cli@0.68.0` |
| Qwen | `qwen --acp` | `@qwen-code/qwen-code@0.27.2` |
| Kimi | `kimi acp` | `@moonshot-ai/kimi-code@2.5.3` |
| Copilot | `copilot --acp --stdio` | `@github/copilot@1.0.109` |
| Cursor | `cursor-agent acp` | 官方归档 `2026.11.11-b912975` |

入口依据：[Gemini 官方 ACP](https://geminicli.com/docs/cli/acp-mode/)、[Qwen 官方架构](https://qwenlm.github.io/qwen-code-docs/en/developers/architecture/)、[当前 Kimi 源码](https://github.com/MoonshotAI/kimi-code)、[Copilot 官方 ACP](https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server)、[Cursor 官方 ACP](https://cursor.com/docs/cli/acp)。固定 npm 版本已逐个查证发布存在，并实际下载安装检查版本。不是用本地构建的版本号猜 npm 包。

Kimi 使用当前 npm 项目，不使用已归档的 Python `kimi-cli`。npm 分发预设建议 Node 22.19+；实测 Node 24.2.0。Cursor 官方脚本会写全局目录和命令链接，因此 SDK 直接下载固定版本的官方 macOS/Linux 归档到私有缓存，使用 curl/tar 解压，不执行全局安装脚本。Windows 当前仅支持显式提供已有 Cursor 可执行文件，未验收。

## 测试边界

机器可读记录与原始记录哈希见 [mainstream-acp-results.json](mainstream-acp-results.json)。真实 CLI 检查使用 SDK 自己的默认预设和缓存启动路径；没有发出 prompt、执行 Agent 任务或登录账号。

四个新增 npm 包均从空的测试 npm 缓存安装成功，随后 `setup --offline` 成功。Gemini、Qwen、Kimi、Copilot 的真实 ACP initialize 全部成功；Qwen `session/new` 成功并读到了真实模型选择列表。Gemini 提示缺少 API Key；Kimi、Copilot 提示需要认证。SDK 保留原生 RPC 错误并公开 `AuthenticationStatus::Required` 和认证方法，没有自动打开登录页面。成功建会话也不代表模型调用权限已验证。

Cursor 真实在线安装、解压、版本检查和离线复用也通过；真实 ACP initialize 成功，`session/new` 明确返回 Authentication required，并给出 `cursor_login` 方法。未登录账号，未进行模型工作流。macOS ARM64 官方下载包为 175,088,185 字节；独立检查副本的 SHA-256 记录在 JSON 中，这是本地测得的复现标识，不是厂商公布的校验值。

当前 Rust 默认套件 45 项通过，另有依赖已缓存官方 Claude Agent SDK 的 Rust fixture 单独通过 1 项；Node 桥 7 项通过，共 53 项自动化测试。编译 doctest 1 项、fmt、clippy `-D warnings` 通过。本轮未重跑原有三个 Agent 的真实 LLM 完整工作流，也未对新增预设做吞吐或质量评分。

新增预设不计入原有三个 Agent 的完整模型工作流验收。resume/history/list/close 只报告 initialize 声明的能力；模型/模式/effort 切换只使用上游给出的选择项，compact 要求上游公布对应命令；steer 未明确协商支持时返回 Unsupported。额外客户端文件/终端服务和厂商私有方法不在本次实现范围。新增五个 Agent 的自定义 Provider/模型注册便捷接口尚未实现，明确返回 Unsupported。

复现启动检查：

```sh
cargo build --bin agent-acp --example ready
cargo run --example ready -- qwen --offline
# 输出 JSON：能力、认证方式、握手耗时、session/new 结果。
# 未认证导致建会话失败时程序返回非零；握手结果仍在 JSON 中。
cargo test --all-targets --offline
cargo test --doc --offline
cargo clippy --all-targets --offline -- -D warnings
node --test bridge/claude.test.mjs
```

自动化覆盖安装菜单编号/名称、非法输入不下载、已有 CLI 直接复用、固定 npm 缓存与离线行为、Copilot 两个协议参数不泄漏进版本检查、Cursor 离线缓存缺失/命中。通用协议/队列/交互测试沿用现有套件；这些 fixture 不冒充真实模型工作流。

Rust 核心和 Claude 桥没有官方 ACP SDK/schema/外部 ACP 适配器依赖。原生 CLI 内部是否依赖 ACP SDK 由厂商决定，SDK 不改写它们的内部实现。Claude 仍明确依赖官方 Claude Agent SDK，符合当前接入方案。
