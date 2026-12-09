> 历史参考文档：当前实现已完全移除官方 ACP SDK、schema 与适配器依赖，见 [当前架构](design.md)。下文描述外部 SDK，不是本项目当前构建方式。

# ACP SDK 用法对照与自主实现边界

日期：2026-11-11。核对仓库 README、客户端示例和 Session 实现，不仅参考介绍页。选择官方维护且与本项目直接相关的 Rust、TypeScript、Python、Kotlin 四个 SDK；不将它们称作所有项目的热度排名。

## 1. 核对的项目

GitHub Stars 是本次读取仓库元数据的快照，不用于证明质量：

| 项目 | Stars | 核对入口 |
| --- | --- | --- |
| [官方 Python SDK](https://github.com/agentclientprotocol/python-sdk) | 348 | [quickstart](https://github.com/agentclientprotocol/python-sdk/blob/main/docs/quickstart.md)、[client 示例](https://github.com/agentclientprotocol/python-sdk/blob/main/examples/client.py) |
| [官方 TypeScript SDK](https://github.com/agentclientprotocol/typescript-sdk) | 270 | [client 示例](https://github.com/agentclientprotocol/typescript-sdk/blob/main/src/examples/client.ts) |
| [官方 Rust SDK](https://github.com/agentclientprotocol/rust-sdk) | 245 | [session.rs](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/src/session.rs)、[yopo](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/yopo/src/lib.rs) |
| [官方 Kotlin SDK](https://github.com/agentclientprotocol/kotlin-sdk) | 101 | [Client](https://github.com/agentclientprotocol/kotlin-sdk/blob/master/acp/src/commonMain/kotlin/com/agentclientprotocol/client/Client.kt)、[ClientSession](https://github.com/agentclientprotocol/kotlin-sdk/blob/master/acp/src/commonMain/kotlin/com/agentclientprotocol/client/ClientSession.kt) |

本项目 Cargo.toml 已直接依赖官方 `agent-client-protocol = 5.0.0`。本地该固定版本也包含下述 Rust Session API，不只是网上 main 分支才有。这里不把所用版本说成最新版本。

## 2. 实际调用风格

| SDK | 创建与恢复 | 输出与完成 | 可借鉴内容 |
| --- | --- | --- | --- |
| Rust | `build_session(cwd)`，`load_session(id, cwd)`，`resume_session(id, cwd)`，通过 builder 获得 ActiveSession | `send_prompt` 后 `read_update`；原生通知 / 请求与 PromptResponse 以不同 SessionMessage 分支交付；另有 read_to_string | 复用已有 Session、恢复前安装路由、保留最终响应 |
| TypeScript | 客户端 builder 注册 handler，connectWith 中 initialize；示例通过 buildSession / withSession 管理会话 | session.prompt 后 nextUpdate，stop 分支提供最终 response | 事件与完成有清楚的分界；通用 request 入口仍可使用协议方法 |
| Python | spawn_agent_process 管进程和 stdio；new_session 返回 ID，prompt 显式携带 session_id | Client.session_update 收流式更新；await conn.prompt 得到完成响应 | 明确的 ID 和参数，进程生命周期辅助函数，不把事件回调返回当完成 |
| Kotlin | Client.newSession；loadSession / resumeSession 显式接收 SessionId 和会话参数 | ClientSession.prompt 返回 Flow<Event>，区分更新事件与 PromptResponse 事件 | 新建 / 恢复都返回同一种 Session；流是常规使用方式，状态和配置依能力暴露 |

这些是读取相应示例及实现所得的观察，不代表四个 SDK 所有版本都使用同一套方法名字。尤其 TypeScript 新入口已经采用 client / onRequest / connectWith，不能继续照搬旧版 ClientSideConnection 教程作为当前唯一用法。

## 3. 最重要的发现：官方 Rust 已有高层 Session

官方提供的能力已经包括：

- ACP 类型、连接、进程启动 / 清理。
- SessionBuilder、ActiveSession 和 Session ID。
- 按 ID 的 load / resume，以及发送恢复请求前安装事件接收路径。
- 文本和结构化 prompt、Session 流式消息、独立的原生完成响应。
- 一次性文本调用的 yopo 示例辅助库。

**定位纠正：官方具有这些能力，不等于本项目只能做一层包装。用户的目标是自主实现、性能和使用方式更好的 Rust SDK。** 本次研究用于参考接口、确认协议语义和建立对照基线；不再把“复用官方执行引擎”作为实现前提。研究阶段的原 POC 已存档；2026-11-11 已实现自主连接核心，官方执行引擎仅作 dev 对照，详见 [当前架构](design.md)。

边界也要看清：官方 ActiveSession 的注释说明它没有封装 cancel / set_mode / set_config_option / close 等便捷方法，调用者可通过 connection 发送相应协议类型。这些功能是否便利与运行核心性能是两个问题，不能仅凭方法缺失证明需要新 SDK，也不能凭官方已有方法否定自主实现的价值。

官方当前高层 Session 内部使用 unbounded channel；不能因为外面包装一个有界队列，就宣称整个链路已经有内存硬上限。必须保持读取及时、让用户交互脱离读取循环，并在实际实现时验证突发输出和慢消费者行为，自主实现应针对这些真实的行为和成本作可测改进，但不能只凭发现 unbounded 就断言官方实现性能差。

yopo 的一次性封装会自动批准权限请求；read_to_string 不负责交互请求，且只返回文字。这些是具体辅助 API 的策略，不应直接复制为我们通用客户端的默认行为。

## 4. 我们的接口应保持什么

### 常用入口只需要显式的会话流程

```rust,ignore
let agent = Agent::codex().spawn().await?;
let session = agent.session(&cwd).await?;
let id = session.id().to_string();
let reply = session.prompt("分析项目").await?;
agent.shutdown().await?;

let agent = Agent::codex().spawn().await?;
let session = agent.resume(id, &cwd).await?;
```

这是研究阶段形成的本项目 API，不是官方 SDK 原样代码。基础接口现已实现，精确签名和用法以 [usage.md](usage.md) 为准。为避免反复更名，先保持已经讨论过的 session / resume 名称；内部对应官方的 new / resume 操作。用户始终能看到和保存 ID，不要求 SessionRef。

### 流式是主要使用方式，文本收集是便利方法

原生 SessionUpdate 保持原貌；工具、思考、正文分别处理，完成来自原生响应。Turn 只提供精确的本轮控制 / 等待句柄；普通 prompt 用户无需理解它。不能为匹配某个语言 SDK 的名字就搬入其整个框架。

### load 与 resume 名字需要保持行为清楚

当前草案的 resume(id, cwd) 不向应用回放历史，resume_with(id, cwd, handler) 回放历史，内部使用对应标准方法。文档必须把映射说明白。若后续决定直接命名为 load，也应一次性统一命名；第一版不同时发布多组同义接口。

### queue 和 steer 标为本项目的增量能力

按 Session 的有限待发输入队列由本项目实现，不把任何官方示例的多次 prompt 调用解释成跨 Agent 一致的 FIFO 合同。steer 根据受支持适配器的能力和版本显式处理，不声称它是所有 ACP v1 SDK 的标准基础方法。

## 5. 我们仍需承担的工作

1. Codex / Claude / OpenCode 等主流 Agent 的启动预设、固定兼容包和必要 runtime 准备，用户免手装 ACP 层。
2. 隐藏普通调用中不必要的连接初始化细节，提供进程与会话的正确使用路径。
3. 自主实现必要的 ACP 运行核心、统一 Session / Turn 和事件控制，并以官方实现作为相同工作负载的性能与正确性对照。
4. 做干净机器和真实 Agent 的兼容验收、固定版本支持表及可复现使用示例。

本项目遵守 ACP 协议，按需复用公开 schema 和通用基础库；连接、路由、缓冲、生命周期及 Agent 接入由自己的最小实现承担。自主实现不是为了重造通用组件，而是为了实现已明确的性能和使用体验目标。

本文保留接口研究依据；实际实现与测试后来已完成，见 [接口说明](usage.md)、[真实 Agent 验收](testing.md) 和 [官方 SDK 性能对照](sdk-benchmark.md)。研究中的预期不能代替这些实测记录。
