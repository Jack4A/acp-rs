# SDK 接口与实现取舍

2026-11-11。接口见 [usage.md](usage.md)，模块见 [design.md](design.md)。

- 自主 wire 类型、JSON-RPC 和会话状态；不依赖官方 ACP SDK/schema/外部适配器。Claude 明确依赖官方 Claude Agent SDK，经薄 Node 桥接调用。
- Agent / Session / Turn 三个对象，Tokio async/await。prompt 是 start 加事件收集；没有额外任务框架。
- resume(id, cwd) 使用原生历史；resume_with 提供已支持驱动的历史回放；SessionOptions.model 显式指定恢复模型。
- start、steer、enqueue 分开，能力不足报 Unsupported，不自动退化。
- Reply 保留 text 和原生结束响应；事件保留工具、问题、计划、usage 和未知扩展。
- 原生 compact 沿用 Turn；模型、effort、Plan/Build、批准模式通过统一 setter，按实际能力确认。
- Codex 直接使用 app-server；Claude 使用官方 Agent SDK；OpenCode 使用原生 ACP。通用 ACP Agent 可用 command 接入。
- 预设优先 PATH，缺少时准备固定版本原生 CLI 到 npm 缓存。无全局安装、登录代办、数据库或插件注册服务。
- Claude 的 steer 已基于官方 SDK 输入流实现；OpenCode 未广告的 steer 明确不支持。Codex 每 Session MCP 及适配器私有 _meta 暂不支持。通用 ACP 的协议能力不等于所有原生驱动都支持。

性能对照使用 crate 外已构建的历史基线二进制，可选运行；不会因此重新引入官方依赖。协议开销与 Agent 交付质量是不同指标，分别报告。
