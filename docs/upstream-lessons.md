> 2026-11-12 更新：已按用户确认的依赖边界改用官方 Claude Agent SDK 0.3.322，并补齐输入流 steer。以下记录保留此前调研过程；“当前仍 Unsupported/直接维护 stream-json”的表述已过时。当前实现见 [claude-agent-sdk.md](claude-agent-sdk.md)。

# 学习 ACP SDK 与主流 Agent 的实现

核对时间：2026-11-11。Claude 适配器源码克隆在独立研究目录，commit `4f690e129c01f22e2c2a87e0e0a3c5b503241f15`，包版本 0.106.0。学习接口与状态规则，不将其 SDK、schema 或适配器加入本库依赖。

| 来源 | 实际做法 | 我们采用的方式 |
| --- | --- | --- |
| [官方 Rust 客户端示例](https://github.com/agentclientprotocol/rust-sdk/blob/main/src/agent-client-protocol/examples/yolo_one_shot_client.rs) | 接受调用方提供的 Agent 命令，连接传输后 initialize/new/prompt，回调处理事件与权限；该示例不承担交互安装 | 保持 Agent/Session/Turn 的 async API；安装放在独立的 setup 命令，不在库初始化或 Cargo build 中读取终端 |
| [Codex 适配器](https://github.com/agentclientprotocol/codex-acp) | 启动 Codex app-server，转换 ACP 请求和原生事件 | 现有 Rust 原生驱动同样直连 app-server，无外部适配器依赖 |
| [Claude 适配器](https://github.com/agentclientprotocol/claude-agent-acp/blob/4f690e129c01f22e2c2a87e0e0a3c5b503241f15/src/v1/acp-agent.ts) | 每会话保有 Query 与输入流，通过官方 Agent SDK 启动原生 CLI，事件与控制走同一会话；并非每轮重新执行一次 CLI | 保留每 Session 一个长期存活的原生 stream-json CLI；会话状态、权限回调和事件路由独立 |
| [ACP Registry 分发规范](https://github.com/agentclientprotocol/registry/blob/main/CONTRIBUTING.md) | binary/npx/uvx 分发分开描述，包版本固定，二进制推荐 SHA-256，禁止 latest | 当前三种 Agent 用固定原生 npm 包版本，优先已有 CLI，其次离线缓存；不为三个预设构建 registry 服务 |

本次落地：固定目录集中到 AgentKind；AgentKind.install/install_offline 与安装器共用同一准备路径；新增 --version 检查、离线缓存优先、多选菜单、非交互参数、逐项失败报告。依赖 Cargo 安装本身不能自然承载 npm 式交互 postinstall；[Cargo 文档](https://doc.rust-lang.org/cargo/reference/build-scripts.html)说明 build.rs 在构建前执行，输出通常隐藏，文件输出应局限于 OUT_DIR。安装向导放在 install.sh → agent-acp setup。

## Claude steer：需要纠正的结论

“当前 Rust 驱动没有实现”与“Claude 原生无法实现”不同。官方适配器确实已实现运行中追加消息，入口是 `_session/steering`。上面固定 commit 的 `src/v1/acp-agent.ts` 中 `steer()`、`steeredEchoes`、`steeredUuids` 和 `settleOrDefer()` 展示了关键规则：

1. 向同一个输入流推送带 UUID 的 user message，不新建 Session，也不把它简单排成下一轮。
2. 正常执行时使用 now 优先级；用户问题/权限尚未回答时使用 later，避免中断授权回调导致请求卡住。
3. 打开 replay-user-messages，用消息回放与 UUID 确认哪条输入被消费。一个逻辑 Turn 可能跨多个 CLI 执行周期。
4. 中途被抢占的执行周期也可能产生 result，不能看到第一个 result 就宣称整个 Turn 已完成。优先用 user_message_uuids 关联结果，旧生产者需要原生 idle 与已回放输入共同证明结束。
5. 没有活跃 Turn 时返回 promptRequired，不偷偷启动无人持有的新任务；取消、断连都清理等待状态。

这些逻辑必须在自主 Rust 驱动里实现并对真实 CLI 版本验收，才能广告 steer。当前仍明确 Unsupported，不复制官方 TypeScript SDK，也不以 cancel/restart 或计时器伪造注入成功。本次修改安装路径，没有把源码调研算成该功能已通过。后续完善应优先验证结果归属和等待权限时的追加输入，而非只验证发出了消息。

Claude 的 load/list、Session MCP 注入、子 Agent 历史等也需要额外映射；官方适配器的支持范围比当前驱动完整，不能用协议 microbench 的结果宣称功能全面超越。OpenCode 继续使用它自身的 ACP 接口，支持范围按实际协商能力与真实测试记录认定。
