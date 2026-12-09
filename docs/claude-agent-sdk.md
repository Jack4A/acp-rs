# Claude Agent SDK 接入

2026-11-12。Claude 接入明确依赖官方 `@anthropic-ai/claude-agent-sdk@0.3.322`；不依赖官方 ACP SDK、schema crate 或 claude-agent-acp。用户不需要自行寻找或安装 ACP 兼容层。

```text
Rust Agent / Session / Turn
    ↓ 自主 stdio 传输、有界事件、队列及统一权限 API
一个 Node 桥进程 / Agent 连接
    ↓ 官方 Claude Agent SDK Query
一个原生 Claude CLI / Session
```

SDK 控制原生 CLI 启动参数、流式协议、权限回调、中断、模型和 effort 设置。我们只实现公共接口和事件映射。旧 `src/native/claude.rs` 及 Claude 原生控制协议分支已删除；Codex 的 app-server 和 OpenCode 的 ACP 路径继续保留。

应用用法保持不变：

```rust,ignore
let agent = Agent::claude().on_permission(|request| async move {
    app.ask_permission(request).await
}).spawn().await?;
let session = agent.session(&cwd).await?;
let turn = session.start("实现登录功能").await?;
turn.steer("保留现有 API").await?;
let next = session.enqueue("完成后解释修改").await?;
let outcome = turn.result().await?;
```

## 输入与结果的关联

普通 prompt 和 steer 都送入同一 Query 的输入流，不为 steer 新建 Session 或重启 CLI。追加消息带唯一 UUID：运行中用 now；权限或用户问题未回答时用 later，保护原回调。steer 的 injected 响应确认送入输入流，不代表任务已经完成。

一轮工作可能产生多个原生 result。桥跟踪尚未回放的 UUID，优先使用结果的 user_message_uuids；旧 CLI 没有这些字段时，等待相应输入回放、后续 result 和 SDK 原生 idle。旧轮次的迟到 idle 不会完成新轮次。没有用超时或输出文本“看起来结束了”来模拟成功。

Rust 本地 FIFO 仍然只在前一轮正常完成后运行。取消调用官方 SDK interrupt；原生 result/idle 给出结束证据后，清理 Query 与其未执行输入，再发布 cancelled。下一轮按同一原生 ID 恢复，避免旧清理操作关闭新工作。steer 没有 cancel/restart 退化；显式取消之后的下一轮可能承担 CLI 重启成本。

## 安装与进程开销

`./install.sh` 的 Claude 选项会一并准备 CLI 和官方 SDK。Node.js 必需；SDK/CLI 缺失时需要 npm。依赖使用固定 lockfile 和 npm 完整性校验，安装到用户缓存，不更改全局 Node 包。热启动直接复用 SDK 目录和不可变桥脚本；并发安装先在临时目录完成再原子放入缓存。

缓存中的 npm CLI 路径在准备时解析一次。每个 Session 直接启动实际 CLI，不常驻额外的 npm 包管理进程。一个 Agent 连接复用一个 Node 桥，多 Session 各有 Query；不会为每条输入重新启动桥。stdout 使用流背压；本地输入、Rust 写入和事件缓冲有界。

## 验证与性能

验收摘要见 [claude-sdk-results.json](claude-sdk-results.json)。真实模型检查覆盖多轮、模型/effort/批准模式、原生 compact、冷恢复、结构化提问、权限批准与拒绝；steer 检查覆盖生成中追加、权限等待时追加、两者的 queue 和取消后同 Session 继续。

[claude-sdk-benchmark.json](claude-sdk-benchmark.json) 对比直接官方 SDK 和 Rust API 加桥，两边使用同版本 SDK、同一个固定响应 CLI fixture、相同轮数/事件/字节数。它没有真实 LLM 调用，不能据此宣称模型或交付质量变好。

官方 SDK 是底层，Rust 封装仍有额外 IPC/事件处理开销。我们提供统一 Rust API、状态和队列语义，同时测量封装成本；不将“依赖官方 SDK”描述为能比直接调用底层更快。此前官方 Rust ACP 客户端的 microbench 不衡量本次 Claude SDK 路径。

Claude Session 历史展示/list 和完整厂商扩展仍未适配；MCP 配置虽然能转交 SDK，尚未完成真实 MCP 服务验收。SDK 自带的当前原生二进制未代替本次验证的 JS CLI 2.1.100；实际平台和 CLI 版本需要分别记录。


本次基准中位数（5 对测量，1 对预热）：

| 负载 | 直接 SDK 总 prompt 时间 | Rust 封装 | 每轮新增耗时 | 进程树峰值 RSS 增量 |
| --- | --- | --- | --- | --- |
| 1,000 轮，每轮 1 个 64-byte 块 | 51.44 ms | 114.56 ms | 0.063 ms | 4.97 MiB |
| 300 轮，每轮 128 个 64-byte 块 | 185.02 ms | 260.99 ms | 0.253 ms | 3.70 MiB |

RSS 是采样的进程树 RSS 总和，包含共享页重复计数，不是独占物理内存。CPU 记录为完整进程树生命周期，表中 prompt 时间不含初始化；不能直接混算。逐轮校验事件/字节数一致，无丢失。固定响应源只测 SDK 及封装开销，不运行真实工具或模型；新增 Node 桥对真实 CLI 的总资源占用需另测。
