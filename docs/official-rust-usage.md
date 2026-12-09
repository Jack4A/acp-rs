> 历史参考文档：当前实现已完全移除官方 ACP SDK、schema 与适配器依赖，见 [当前架构](design.md)。下文描述外部 SDK，不是本项目当前构建方式。

# 官方 ACP Rust SDK 当前怎么用

核对日期：2026-11-11。来源为官方当前 main 分支的 README、示例及 session.rs。本地可编译示例使用项目已固定的 `agent-client-protocol 5.0.0`；不把该版本称为最新版本，也不把 SDK 5.x 与协议版本 v1 混为一谈。

本文展示官方 API，不是本项目的 Agent / Session / Turn 接口。

## 1. 依赖和连接入口

官方 README 建议的依赖形状：

```toml
[dependencies]
agent-client-protocol = { version = "5", features = ["process"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

`AcpAgent` 用于启动本地 ACP 程序，`Client.v1()` 创建稳定 ACP v1 客户端；`connect_with` 在连接存活期间运行闭包。initialize 仍是显式请求。`block_task()` 表示异步等待请求结果，不是阻塞操作系统线程。

```rust,ignore
let program = AcpAgent::new(AcpAgentConfig::new("opencode").arg("acp"));

Client.v1().connect_with(program, async |cx| {
    let info = cx
        .send_request(InitializeRequest::new(ProtocolVersion::V1))
        .block_task()
        .await?;

    // 在这里创建 / 恢复会话并处理消息。
    Ok(())
}).await?;
```

闭包结束意味着该连接使用范围结束，AcpAgent 负责相应进程清理。官方这个入口不直接返回我们拟定的那种长期持有的 Agent 句柄。

## 2. 两种会话用法

### 协议请求形式

```rust,ignore
let created = cx.send_request(NewSessionRequest::new(&cwd))
    .block_task().await?;

let response = cx.send_request(PromptRequest::new(
    created.session_id,
    vec![ContentBlock::Text(TextContent::new("解释项目入口"))],
)).block_task().await?;
```

此路径通过连接 handler 接收 `SessionNotification` 并处理反向请求，prompt response 是本轮最终响应。官方 yolo_one_shot_client 使用这一风格。

### 高层 ActiveSession 形式

```rust,ignore
let setup = cx.build_session(&cwd)
    .block_task()
    .start_session()
    .await?;

let mut session = setup.session;
let id = session.session_id().clone();
session.send_prompt("解释项目入口")?;
```

setup 还包含原始会话创建响应。`send_prompt` 提交输入，并不等待完成；接着从 Session 消息流读取结果。

```rust,ignore
loop {
    match session.read_update().await? {
        SessionMessage::Message(message) => {
            // 通过 MatchDispatch 识别 SessionNotification、权限请求等。
            // 通知里的 update 仍是官方 SessionUpdate。
            handle_message(message).await?;
        }
        SessionMessage::PromptResponse(response) => {
            println!("{:?}", response?.stop_reason);
            break;
        }
        _ => {}
    }
}
```

`handle_message` 是这里用于简化展示的应用函数；[完整示例](../examples/official_client.rs) 已写出实际 MatchDispatch 分支，不要求用户自己猜实现。

正文是 `SessionUpdate::AgentMessageChunk`，工具是 ToolCall / ToolCallUpdate，计划是 Plan。`SessionMessage::PromptResponse` 与这些更新是不同分支，不能把收到一个工具结果当作整个 prompt 完成。

文本收集辅助方法 `read_to_string()` 也存在，但它不处理交互请求，只返回正文字符串；涉及审批、工具和 stop reason 时应使用完整消息循环。

## 3. 按 ID 恢复和加载

检查 Agent 的 initialize 能力后，可以这样恢复：

```rust,ignore
let mut session = cx.resume_session(saved_id, &cwd)
    .block_task()
    .start_session()
    .await?
    .session;
```

支持 `loadSession` 的 Agent 可以加载并回放历史：

```rust,ignore
let mut session = cx.load_session(saved_id, &cwd)
    .block_task()
    .start_session()
    .await?
    .session;
```

两个 API 都明确需要 ID 和工作区。resume 不回放历史，load 会回放；读取 load 后的消息时要考虑加载期间已缓冲的历史，不能直接把它全当作下一轮新正文。源码说明恢复路径在发布请求前接好 Session 路由，避免提前到来的回放被遗漏。

## 4. 权限和取消

权限作为 Agent 发来的请求处理，调用 responder 返回原始请求的结果。完整示例默认返回 Cancelled，不复制 yolo 示例的自动放行策略。需要等待 UI 时把请求 / responder 交给应用自己的异步工作，避免阻塞消息读取。

当前 ActiveSession 没有一个直接的 cancel() 方法，使用其连接和 ID 发送标准消息：

```rust,ignore
session.connection().send_notification(
    CancelNotification::new(session.session_id().clone()),
)?;
```

这只是发送取消；继续等待原 prompt 的响应才能判断是否已停止。要从另一个任务取消，可以先保存 connection 的克隆和 Session ID，不需要持有整个读取句柄的可变借用。

steer 不是这个 ActiveSession 的统一成员方法；特定适配器的扩展需要额外的能力 / 版本检查。本地输入 FIFO 也不是仅凭连续调用 send_prompt 就自然获得的统一语义。

## 5. 可编译的官方 API 示例

项目中的 [official_client.rs](../examples/official_client.rs) 只引用官方库，完全不调用本项目的 Agent / Session 封装。用法：

```sh
cargo run --example official_client -- opencode acp

# 使用同一工作区和已保存的原生 ID 恢复。
ACP_SESSION_ID='保存的 ID' ACP_PROMPT='继续上次的分析' \
cargo run --example official_client -- opencode acp
```

首次默认输入仅要求回复 hello；权限默认拒绝。需要正常的 Agent 安装和认证配置。示例已通过当前固定依赖的编译，并用项目本地确定性 stdio fixture 验证了新建、正文和完成响应；没有为本文调用真实模型，resume 路径仅编译核对，未在本文重新做真实恢复验收。

## 一手来源

- [官方 crate README](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/README.md)
- [官方原始请求客户端示例](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/examples/yolo_one_shot_client.rs)
- [官方 ActiveSession 与恢复实现](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/src/session.rs)

结论是官方既有原始请求 API，也有 Session 辅助 API；它不是只能手写 JSON-RPC 的底层类型库。自主 SDK 的改进应针对真实的接口成本和运行开销作对照，不能凭遗漏官方已有方法制造差异。
