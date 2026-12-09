> 旧版适配器验收存档。不是当前零 ACP 依赖实现的证据。当前结果见 [testing.md](testing.md)。

# 自主客户端的真实 Agent 验收

日期：2026-11-11；macOS ARM64。使用本项目自主 ACP v1 客户端及 schema 1.15.1，官方 Rust SDK 5.0.0 仅用于 dev 对照。

## 模型与配置新增验收

完整记录：[model-settings-results.json](model-settings-results.json)。新增统一接口为 models/model/set_model、builder.add_model/provider/model/thinking_effort/mode/approval_mode、Session.set_thinking_effort/set_mode/set_approval_mode，以及新建/恢复会话共用的 SessionOptions.model。

| Agent | 已有模型切换 | 自定义 Provider/模型真实调用 | thinking effort | Plan/Build | Auto / YOLO 配置 | 重启后恢复上下文和所选模型 |
| --- | --- | --- | --- | --- | --- | --- |
| Codex ACP 2.6.0 | 通过 | Responses，两个非内置模型 ID，通过 | 原生模型通过；无 reasoning 元数据的自定义模型明确不支持 | 通过 | 通过 | 使用显式 SessionOptions.model，通过 |
| Claude ACP 0.101.0 | 通过 | Messages，自定义模型 ID，通过 | 原生模型通过；自定义模型按实际公布能力处理 | 通过 | 原生模型通过；自定义模型 Auto 被拒绝时明确 Unsupported | 原生恢复先前模型，通过 |
| OpenCode 2.1.4 | 通过 | 自定义 Provider 下两个模型通过 | 通过 | 通过 | 运行中批准策略明确 Unsupported；启动 Ask/YOLO 已实测 | 原生恢复先前模型，通过 |

六组各完成三轮真实文本请求：记住随机标记、切换模型后回忆、销毁进程并重新启动后再次回忆。要求 Session ID 不变、非法模型被拒绝、同进程恢复不受 SDK 默认值覆盖。Codex 使用显式恢复模型选项，不把原生恢复默认模型误写成“自动保持模型”。Codex 的全新目录 ID 也经过无推理的原生清单加载检查，不仅验证 SDK 的本地标签。

批准策略另做真实文件副作用验收：三个 Agent 都在 Ask 模式发出权限请求，回调拒绝后文件不存在；显式 YOLO 模式不触发权限回调，才写出精确的测试内容，随后清理。文件仅在独立测试工作区创建。配置矩阵中的 YOLO/Auto 切换测试在发送文本前恢复原权限。

Claude 使用官方 JS CLI 2.1.100 和本机已有网关；不是对 Anthropic 官方托管服务可用性的断言。Codex 自定义模型也使用已配置网关的 Responses 入口。曾尝试的 Haiku 请求被网关返回 400，无可用路由；该失败没有计入通过，也没有由 SDK 自动换模型。选择器确认是 Agent 原生配置层的确认，不等同于检查服务商内部路由。

可控协议与进程测试目前共 **38 个通过**，另有 README 编译示例通过。新增场景覆盖语义类别查询/分组、模型覆盖和默认值、未知/不支持设置、执行中 Busy、异步确认早于/晚于响应、旧快照不覆盖确认事件、配置目录生命周期、原始配置不变、凭证不进入 Debug，以及错误类型的原生配置不会 panic。fmt 与 clippy（-D warnings）通过。

复现（当前本机测试环境）：

```sh
cargo build --example models --example settings_permissions
python3 scripts/verify_models.py codex
python3 scripts/verify_models.py claude --custom
python3 scripts/verify_models.py opencode --custom
python3 scripts/verify_real.py opencode settings_permissions
```

各 label 可运行普通模型测试；Claude/OpenCode 的 custom 测试读取已有 Provider 配置。Codex custom 测试默认要求 MODEL_TEST_BASE_URL/MODEL_TEST_API_KEY；本机已验证的兼容网关可用 `--custom --existing-claude-gateway`。runner 在启动前记录时间/状态，退出后写最终状态；失败会覆盖 pass，不会把上次成功或前半段成功算作本次通过。

## 结果

| Agent | 同 Session 多轮 | 重启后 resume(id) | Streaming | 本地 FIFO queue | 运行中 steer | 原生 compact + 记忆 | 权限拒绝/批准 | 运行中 cancel |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Codex | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 |
| Claude Code | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 | 通过 |
| OpenCode | 通过 | 通过 | 通过 | 通过 | 上游不支持 | 通过 | 通过 | 通过 |

还实际运行了三个 `Agent::preset().prepare().spawn()` 入口：固定版本依赖准备、初始化、新建原生会话及 shutdown 均通过。测试 CLI 及 provider 使用下述环境；没有用 fixture 代替真实模型。工作区仅在忽略的 test-results/workspaces 内。

机器可读、无凭据摘要：[real-agent-results.json](real-agent-results.json)。里面保留原始报告的路径与 SHA-256。完整事件日志留在本地 test-results，未进入 crate 发布清单。

## 版本与配置

| Agent | 接入方式 | 原生运行时 / provider |
| --- | --- | --- |
| Codex | @agentclientprotocol/codex-acp 2.6.0 | codex-cli 0.164.0；gpt-6.1-sol |
| Claude Code | @agentclientprotocol/claude-agent-acp 0.101.0；官方 Agent SDK 0.3.318 | 官方 JavaScript CLI 2.1.100；用户已有自定义 provider |
| OpenCode | opencode acp | 2.1.4；configured-provider/GLM-5.3 |

Claude 测试证明 Claude Code 运行时与协议链路，不代表 Anthropic 原生模型服务。发现并复现了旧 CLI 2.1.79 与该适配器的兼容问题：steer 已返回 injected 且产生正确文本，但原 prompt 未完成，排队无法推进。升级到官方 JS CLI 2.1.100 后，端到端通过。不能用文本结束或计时器伪造完成。

匹配 SDK 的官方原生 CLI 2.1.318 已核对 manifest SHA-256，但本机连 --version 都被 SIGKILL；测试改用官方 JS 版本，通过 CLAUDE_CODE_EXECUTABLE 指定，没有更改系统安全设置或用户全局配置。此 Mac 复现时也需要该环境覆盖。Claude 的独立测试配置明确 `permissions.ask=["Bash"]`，因为新版 CLI 会自动允许部分无害命令；没有把自动允许算成权限测试通过。

Codex 使用现有 CODEX_PATH，测试 profile 为 read-only + on-request，禁用无关 MCP。OpenCode 通过 OPENCODE_CONFIG_CONTENT 设置现有模型与 permission `{"*":"ask"}`。适配器、provider、操作系统换版本后需要重新验收。

## 验收依据

1. 随机代号记忆：第二轮不再提供代号，验证同 Session 上下文。Streaming 要求正文实际早于原生结束响应。
2. 权限：拒绝创建文件后检查文件不存在；批准另一个请求后检查精确内容。两次都要求观察到实际权限请求。
3. 取消：先观察到 shell 工具调用和落盘 STARTED，再取消 sleep 30，等待原 prompt 返回 cancelled。随后确认可关闭进程。
4. Queue：第一轮 sleep 6 未结束时 enqueue；检查输入确实在本地队列，后来以新轮次返回原先代号。
5. Steer：在 shell 已执行、当前轮未结束时注入新的随机最终答复要求；同时要求响应 injected、原轮次产出新要求且正常结束、下一条 queue 自动执行。OpenCode 未广告能力，明确记为不支持。
6. Compact：检查广告的 compact 命令，通过同一 Session 执行，观察原生完成：Codex 的 compact tool completed，Claude 的 CompactionUpdate completed，OpenCode 的 SessionInfoUpdate._meta[opencode/compaction].status completed。之后仍能回复随机代号。
7. Resume：显式 shutdown 旧 Agent 进程，创建新进程，使用原生 Session ID 恢复，再不带代号地提问。不是在相同活进程里重复引用句柄。

这证明 SDK 生命周期与输入控制可用，不证明任意长任务的交付质量，也不证明 compact 能无损保留所有细节。没有恢复高于此前 40 Session 的压测。

## 复现

```sh
cargo build --examples
# 本机专用 runner：使用已有登录、模型和忽略目录中的测试依赖。
python3 scripts/verify_real.py codex verify
python3 scripts/verify_real.py codex workflows
```

将 codex 换成 claude / opencode 可运行其他两种。脚本中的本机路径、模型以及 Claude 测试 launcher 是当前环境配置，并非库的运行依赖。

可移植的程序入口：

```text
verify LABEL ABSOLUTE_WORKSPACE EXECUTABLE [ARG ...]
workflows LABEL ABSOLUTE_WORKSPACE EXECUTABLE [ARG ...]
```

verify 的 ACP_REPORT 可指定本地 JSON 路径；workflows 默认写 test-results/LABEL-workflows.json。测试程序有等待上限；SDK 不限制任务 token 或轮次。

## 确定性与静态检查

`cargo test --all-targets`：29 个协议/进程测试通过。覆盖：Session 隔离、权限、取消、初始化取消清理、整个 Unix 进程组清理、崩溃、事件溢出、UTF-8 stderr、跨进程恢复、load 响应前的历史回放、FIFO、旧 Turn 句柄不影响下一轮、取消不推进队列、提交前取消排序、标准 form elicitation 与待答权限取消、原生命令及 compact 保持会话。

`cargo test --doc`：README 最短示例编译通过。`cargo clippy --all-targets -- -D warnings` 与 fmt 检查通过。发布文件清单明确排除了 .runtime、test-results、archive，未发布 crate。

尚未宣称验证：Windows 进程树、其他 Agent、所有厂商私有提问协议、客户端文件系统/终端、全部多媒体输入或模型/mode 组合。其他接口的实际支持程度见 [完整用法](usage.md)。

## 用户交互新增验收

对应 [interaction-results.json](interaction-results.json)，使用 `examples/interact.rs` 调用真实 Agent 和已配置的模型，独立于可控协议 fixture。

| Agent | 结构化提问 + Blue 回传 | 权限拒绝 / 批准 | 待授权时取消 | 请求清理 / 关闭状态 |
| --- | --- | --- | --- | --- |
| Codex ACP 2.6.0 | 通过，异步问题仍在执行 | 通过 | 通过 | 通过 |
| Claude ACP 0.101.0 | 通过，等待用户 | 通过 | 通过 | 通过 |
| OpenCode 2.1.4 | 通过，等待用户 | 通过 | 通过 | 通过 |

问题测试同时要求收到实际 form、回传枚举值 Blue、按原生 messageId 拼出的最终消息精确等于 BLUE_ACCEPTED。只在正文出现该字符串不算通过；也不根据选项 description 的关键词猜选项值。曾发现 OpenCode 的测试选项 Red 描述也含 Blue，旧测试误选 Red，现已收紧选择和验收并重新实测通过。

Codex 的实际请求带 `_meta.codex.delivery=async`，测试要求 pending 仍可见且状态保持执行；Claude/OpenCode 的阻塞请求则观察到 Waiting。权限测试要求观察到 Waiting，拒绝后文件不存在、批准后内容精确匹配。取消测试在收到真实权限请求后、异步回调返回之前发出 cancel，要求原轮次 cancelled、对应 Resolved.Cancelled、未执行文件写入、待处理列表为空。

复现（现有本机配置 runner）：

```sh
cargo build --example interact
python3 scripts/verify_real.py codex interact
ACP_INTERACTION_CANCEL_ONLY=1 python3 scripts/verify_real.py codex interact
```

替换 label 可测试其他 Agent。前者记录提问和批准/拒绝，后者只做待授权取消，分别写独立 JSON，不覆盖彼此结果。

新增 14 个确定性测试，覆盖 ID 关联、统一应答、跨 Session 隔离、取消/过期/断连、回调 panic 与类型错误、慢观察者快照恢复、异步提问状态、事件访问器与未知费用、自动 compact、完成后摘要追加、认证方式校验以及 URL 同意/完成的区分。加上原有 15 个，共 29 个。

认证 URL 生命周期使用本地可控 ACP peer（包括 request-scoped 请求、掉弃 awaiter、明确完成与拒绝未声明模式）验证。**没有替用户退出或重登真实账号，不将该测试算成真实 provider OAuth 登录通过。** 终端式登录仍明确 Unsupported，由应用使用原生登录流程。事件观察与快照不是持久化 UI 或浏览器登录状态存储。
