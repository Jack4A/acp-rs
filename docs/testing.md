> 2026-11-12 Claude 路径更新：当前明确依赖官方 Claude Agent SDK 0.3.322，已删除自行维护的 Claude 控制协议。当前 Claude 验收见 [claude-sdk-results.json](claude-sdk-results.json)；下方 2026-11-11 的零厂商 SDK 结果为历史阶段记录，不代表当前 Claude 实现。
>
> 同日新增五个原生 ACP 预设的安装/握手验收见 [mainstream-acp.md](mainstream-acp.md)：五个真实 CLI 安装、离线复用和 initialize 均通过，Qwen 能建会话，其余四个明确提示需要认证/Key。未把这些检查计作模型工作流通过。当前自动化合计 53 项通过，另有编译 doctest 1 项。

# 独立实现验收

2026-11-11，macOS ARM64。当前正常、开发和测试运行依赖均无官方 ACP Rust SDK、schema crate、TypeScript SDK 或外部 ACP 适配器。完整摘要及原始记录哈希见 [zero-acp-results.json](zero-acp-results.json)。旧版适配器结果单独存档，不计入本次通过。

| Agent / 接入 | 多轮、streaming、queue | 模型切换、自定义 Provider、冷恢复 | 权限批准/拒绝、Ask/YOLO、提问、取消 | 原生 compact 后及重启后记忆 | steer |
| --- | --- | --- | --- | --- | --- |
| Codex 0.164.0 / 原生 app-server | 通过 | 通过 | 通过 | 通过 | 原生 turn/steer 通过 |
| Claude Code 2.1.100 / 原生 stream-json | 通过 | 通过 | 通过 | 通过 | 明确 Unsupported |
| OpenCode 2.1.4 / 自主 ACP 客户端 | 通过 | 通过 | 通过 | 通过 | 明确 Unsupported |

本次重新运行共 18 组真实验收记录：6 组模型/Provider，3 组权限策略，3 组完整工作流，3 组交互，3 组等待权限时取消。测试使用已有登录与 Provider；Claude 使用原生 JS CLI 和用户网关，不能外推为 Anthropic 托管模型的可用性。

模型测试要求：第一轮记随机标记，切换模型后回忆；销毁 Agent，按同一个原生 ID 恢复，再次回忆。Codex / Claude 冷恢复显式提供 SessionOptions.model；OpenCode 恢复原生保存模型。原生/自定义模型都拒绝未知 ID；无能力元数据的自定义模型不伪造 effort/Auto 支持。

副作用检查：Ask 时观察到实际权限请求，拒绝后文件不存在；显式 YOLO 时没有权限回调，临时文件精确写出预期内容，随后清理。取消等待授权要求原生 cancelled、待处理卡清空、文件不存在。提问验证真实结构化问题与答案，而不是普通聊天文本。

工作流要求：活跃工具产生 STARTED 标记后 enqueue；前轮结束才运行后轮，正文在结束响应前到达。Codex 同轮 steer 要求原轮产出新指令并正常完成，不能用重启替代。Compact 必须出现原生完成事件，且随后和进程重启后仍记住随机标记。它验证压缩链路，不保证长上下文无损或交付质量提升。

可控测试共 **44 项通过**，另有 1 个编译 doctest 通过；fmt 和 clippy `-D warnings` 通过。原生 wire fixture 不依赖任何厂商/ACP SDK，覆盖 Codex 原生控制、历史回放、权限，以及 Claude 双 Session 隔离、取消和关闭后 PID 回收。其他测试覆盖队列、异步问题、断连、慢消费者、配置确认、认证和通用进程组清理。Fixture 不计入真实 Agent 验收。

复现：

```sh
cargo test --all-targets --offline
cargo test --doc --offline
cargo clippy --all-targets --offline -- -D warnings
cargo build --examples --offline
python3 scripts/verify_models.py codex
python3 scripts/verify_models.py claude --custom
python3 scripts/verify_models.py opencode --custom
python3 scripts/verify_real.py codex workflows
python3 scripts/verify_real.py claude interact
python3 scripts/verify_real.py opencode interact --cancel-only
```

当时的本机 runner 指定本机 CLI 路径，读取已有凭据，不打印环境变量。公开版本 runner 改为从 PATH 发现程序，可通过 AGENT_TEST_COMMAND JSON 数组指定命令；自定义模型测试显式提供 MODEL_TEST_BASE_URL / MODEL_TEST_API_KEY，模型 ID 显式提供 MODEL_TEST_FIRST / MODEL_TEST_SECOND，不再自动读取私有 Provider profile。各例仍可传入 LABEL、工作区、executable 与 args。该阶段预设缺失 CLI 下载路径没有重新联网安装，不能将 PATH 命中算成下载验收。

Codex / OpenCode 可在同一 Agent 进程并发多 Session；Claude 原生 stream-json 每 Session 一个 CLI。没有重跑历史 40 Session 资源压测。Windows 进程树、完整 ACP schema 一致性、每 Session MCP 注入与全部厂商私有方法均不在已通过范围。性能对照仅测协议开销，见 [sdk-benchmark.md](sdk-benchmark.md)。

## 一键安装验收

[setup-results.json](setup-results.json) 记录本次安装验证。真实 TTY 中运行 install.sh，菜单选择 all，从全新 npm 缓存准备 Codex 0.166.0、Claude 2.1.100、OpenCode 1.19.5；三者 --version 和 SDK initialize/new Session/shutdown 均通过。再次 setup all --offline 通过。账号/数据目录隔离，模型请求数为 0，未替换用户全局 CLI。

本次新增 4 项自动化测试：多选输入与去重；已有 CLI 不调用包管理器；空缓存按固定版本准备一次后离线复用；非 TTY/非法输入不下载、不等待。完整测试数现为 44，clippy 通过。原生缓存版的安装/握手不是新的完整 LLM 功能验收，前文模型工作流仍对应其原有版本。

曾有旧预设 opencode-ai@2.1.4 无法下载的问题；本机 CLI 版本不能直接当作 npm 发布版本。官方 npm 只读核对与真实下载后，预设修正为已发布的 1.19.5。主流实现的源码对照见 [upstream-lessons.md](upstream-lessons.md)。

## 官方 Claude Agent SDK 当前验收（2026-11-12）

Rust 常规套件 43 项通过，另一个依赖已安装 SDK 的 Rust 原生 CLI fixture 测试单独执行通过；Node 桥状态测试 7 项通过。合计 51 项自动化测试，另有编译 doctest 通过；fmt、clippy -D warnings 通过。Fixture 测试与真实模型验收分开统计。

真实 Agent 使用官方 Claude Agent SDK 0.3.322、原生 JS CLI 2.1.100 和现有 Provider。四个关键场景全部通过：生成中追加输入后 FIFO 继续；保持真实权限请求待答时追加（later），批准后完成追加指令再执行 FIFO；等待权限时追加后取消，未授权文件不产生、迟到回答失效、队列 NotStarted、同 Session 继续；生成中追加后取消，队列 NotStarted、同 Session 继续。

另已通过普通/自定义模型切换与冷恢复、effort/批准模式、结构化问题、权限允许/拒绝、compact 后记忆和跨进程恢复。默认 Agent::claude() 的缓存 CLI 解析、SDK 初始化和关闭也通过，未每 Session 常驻 npm 进程。

完整记录：[claude-sdk-results.json](claude-sdk-results.json)。性能对照直接官方 SDK，零 LLM 调用，不是 SDK 能让模型生成更快的证明。原始 CLI 的内置模型或批准行为受 Provider/版本影响；权限用例使用独立会话和明确 ask 规则，不能将没有出现回调算作通过。

复现：

```sh
node --test bridge/claude.test.mjs
cargo test --all-targets --offline
# SDK fixture 需要 Node 和已经准备的官方 SDK 缓存。
cargo test --test native --offline -- --include-ignored
cargo build --example claude_steer --offline
# 本机真实验收程序读取已有凭据，仅在临时工作区写文件。
cargo run --example claude_steer
# 零模型调用的性能对照需设置 AGENT_ACP_CACHE_DIR。
cargo build --release --example bench_client
python3 scripts/bench_claude_sdk.py
```
