# 当前 SDK 架构

2026-11-12。Rust 核心和 Claude 桥不依赖官方 ACP SDK/schema/适配器；厂商 CLI 内部依赖由其自行管理。范围只有异步 Rust 库，不含 server、数据库或分布式调度。

```text
应用 → Agent → Session（原生 ID）→ Turn（事件、结果、取消）
         │          └─ 有界 FIFO
         └─ 自主 Connection：请求关联、Session 路由、权限回调、进程回收
              ├─ Codex：Rust 原生驱动 → codex app-server
              ├─ Claude：共用 Node 桥 → 官方 Claude Agent SDK → CLI
              └─ OpenCode / 其他 ACP Agent：自主 ACP stdio 客户端
```

统一 API 和会话状态只有一套。原生驱动把不同 CLI 的消息转成同一事件表示；不再启动 codex-acp / claude-agent-acp，Claude 使用官方 Claude Agent SDK，CLI 原生控制协议由它维护。仍需原生 Agent CLI：它负责模型调用、工具执行与历史持久化。

| 模块 | 职责 |
| --- | --- |
| `src/lib.rs` | Agent / Session / Turn、有限队列、输入控制和事件快照 |
| `src/schema.rs` | 自主定义本库使用的 ACP wire 类型、序列化及未知类型保留；不是完整官方 schema 镜像 |
| `src/connection.rs` | stdio JSON-RPC、请求关联、有界读写、Session 路由和进程 supervisor |
| `src/native/rpc.rs` | Codex 原生 RPC 请求与事件关联 |
| `src/native/codex.rs` | Thread / Turn、模型配置、工具、问题、权限、steer、compact 与历史回放转换 |
| `src/claude_sdk.rs` / `bridge/claude.mjs` | 固定官方 Agent SDK 的准备与复用；SDK Query、权限、模型和事件映射；UUID/idle 关联 steer 结果 |
| `src/interaction.rs` | 权限/提问回调、待处理快照和过期清理 |
| `src/authentication.rs` | 通用 ACP 认证生命周期；原生驱动沿用 CLI 登录 |
| `src/setup.rs` / `src/bin/agent-acp.rs` | 八种 Agent 的固定目录、安装检查和终端多选菜单；安装器 install.sh 在安装 SDK 命令后直接启动向导 |
| `src/models.rs` / `src/presets.rs` | 类型化模型/Provider 配置、原生 CLI 查找及固定版本缓存准备 |
| `src/cursor.rs` | 官方固定归档下载、私有缓存解压与原子发布；不执行全局安装脚本 |

Codex 一个 app-server 可承载多个 Session；OpenCode 使用其原生 ACP 会话隔离；Claude SDK 每个 Session 启动一个 CLI。Claude 在 Session 创建时启动，关闭时等待回收，其他 Session 不被阻塞。新增五个 ACP 预设复用现有 Connection，实际并发能力由各 Agent 决定，尚未做它们的并发压测。

关键约束：

- 同 Session 一个 active prompt；不同 Session 可并发，权限回调不阻塞连接读取。
- 每连接一个 reader / writer；写队列、事件订阅、帧大小和 stderr 都有界。慢消费者显式收到 Lagged，结果单独等待。
- 本地 FIFO 默认 32；只有正常完成才继续，取消/断连/失败使后续输入 NotStarted。不自动重试未知副作用。
- Resume 接受原生 ID，由 Agent 读取历史；SDK 不复制完整上下文或新建空会话冒充恢复。冷恢复 Codex / Claude 时，可显式传 SessionOptions.model 保证模型选择。
- Compact 使用原生压缩命令/事件；SDK 不实现摘要模型或 token 策略。
- Codex 支持真正 turn/steer；Claude 使用 SDK 输入流完成 steer；OpenCode 未广告的 steer 返回 Unsupported，不以取消重启冒充 steer。
- Codex 原生驱动暂不支持按 Session 注入 MCP；Claude MCP 交给官方 SDK（未做真实 MCP 验收）。适配器私有 _meta 明确报错。CLI 原有 MCP 配置仍由 CLI 管理。未知原生反向请求明确返回协议错误，不伪造批准或永久等待。
- 权限默认拒绝；显式 YOLO 使用原生批准策略。Ask 不等于所有厂商具有相同 OS 沙箱。
- Unix 子进程组归 SDK 所有；显式 shutdown 等待回收，Drop 为兜底。Windows 进程树尚未真实验收。

协议兼容不意味着依赖其实现。通用 ACP 路径按协议读写，自主 schema 仅覆盖本库使用的类型；未实现的客户端文件/终端服务不广告支持。没有为未来 gateway 添加抽象层。用法见 [usage.md](usage.md)，当前证据见 [testing.md](testing.md)。

依赖边界更新：零官方 ACP 依赖不等于零厂商 SDK。当前明确依赖官方 Claude Agent SDK；此前“所有原生协议均自主实现”的说明不再适用于 Claude。取消等待 SDK 原生终止并清理 Query 后才发布完成，防止下一轮和旧 Query 清理竞争。
