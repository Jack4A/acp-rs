> 2026-11-12：Claude 使用官方 Claude Agent SDK 0.3.322，steer 已通过真实验收；SDK 另新增 Gemini、Qwen、当前 Kimi、Copilot、Cursor 的原生 ACP 预设和自动准备。新增预设的安装/握手验证与完整模型工作流分开统计，见 [mainstream-acp.md](mainstream-acp.md)。Rust 核心和 Claude 桥没有官方 ACP SDK/schema/适配器依赖；原生 CLI 自己的依赖由厂商决定。Claude 当前证据见 [claude-sdk-results.json](claude-sdk-results.json)。下方生态调研保留原核对日期。

# 主流 Agent 的 ACP 接入调研

核对日期：2026-11-09。范围：常见本地 / CLI 编程 Agent，以及与本项目相关的通用 Agent。

## 1. 如何读这份表

本表回答的是“有没有可核实的 ACP 服务端接入路径”。文档调查不自动代表本 crate 已完成兼容验收。

- **原生 / 项目内置**：厂商或项目提供 ACP 服务端入口，可以由我们的客户端启动。
- **适配器**：外部程序将 ACP 转换到 Agent 原有的 SDK、RPC 或 CLI。
- **待适配 / 未核实**：有其他程序接口，但本次没有核实到可直接使用的 ACP 服务端路径。不能据此断言不存在任何社区实现。
- **仅客户端证据**：产品可以调用其他 ACP Agent，不能由此推导其自身 Agent 可以通过 ACP 被调用。

命令是官方文档或当前源码中的接入入口。不同安装渠道和版本可能改变程序名、参数、能力及认证方式；安装后仍需检查版本、帮助和 initialize。当前源码存在实现，也不自动证明任意已发布版本都包含该实现。

2026-11-11 历史实现：当时 Claude 直接 stream-json 且不支持 steer；这一实现已被官方 Claude Agent SDK 路径替换。以下生态历史调研不代表当前库依赖这些适配器；当前能力以 [验收记录](testing.md) 为准。

## 2. 已核实的原生 / 项目内置 ACP 入口

下表的“已核实”均指官方文档或项目源码证据，不是本地实测通过。

| Agent | 接入入口 | 需要安装 / 准备 | 范围与限制 | 一手依据 |
| --- | --- | --- | --- | --- |
| Cursor CLI | `agent acp` | Cursor CLI 及其认证 | 面向 CLI Agent，不是控制任意已打开的 Cursor UI；有私有交互请求 | [官方 ACP 文档](https://cursor.com/docs/cli/acp) |
| GitHub Copilot CLI | `copilot --acp --stdio` | Copilot CLI 及可用认证 | 官方仍标 public preview；另有 TCP 模式，首轮使用 stdio | [官方 ACP Server](https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server) |
| Gemini CLI | `gemini --acp` | Gemini CLI 及当前可用账号 / 凭据 | 新版文档使用 `--acp`；旧 experimental 参数不要作为固定契约 | [官方 ACP 模式](https://geminicli.com/docs/cli/acp-mode/) |
| Google Antigravity CLI | `agy acp` | Antigravity CLI 及认证 | 官方已提供 ACP；不能沿用早期“只有社区桥接”的结论 | [官方 ACP 文档](https://antigravity.google/docs/cli/acp/) |
| OpenCode | `opencode acp` | OpenCode，配置模型提供商 | 当前文档说明使用 ACP v1，并创建私有 OpenCode server；提供恢复与取消说明 | [官方协议说明](https://opencode.ai/docs/cli/acp/) |
| Qwen Code | `qwen --acp` | Qwen Code 及模型配置 | 当前文档将 `--acp` 列为稳定入口；另有 daemon，但调用 stdio 不要求先搭 daemon | [官方架构](https://qwenlm.github.io/qwen-code-docs/en/developers/architecture/) / [配置说明](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/settings/) |
| Kimi Code CLI | `kimi acp` | 当前 Kimi Code CLI 及认证 | 旧 `MoonshotAI/kimi-cli` 仓库已归档，应核对当前 `kimi-code`；有详细能力矩阵 | [当前项目](https://github.com/MoonshotAI/kimi-code) / [ACP 参考](https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/reference/kimi-acp.md) |
| Kiro CLI | `kiro-cli acp` | Kiro CLI 及登录状态 | 有不同 agent engine，engine 版本不等于 ACP 协议版本；需锁定配置 | [官方 ACP 文档](https://kiro.dev/docs/cli/acp/) |
| Qoder CLI | `qoder --acp` | 当前 Qoder CLI，登录或受支持的 Token | 官方当前示例使用 `qoder`；部分外部列表仍写 `qodercli`。文件 / 终端可能由客户端提供 | [官方 ACP 文档](https://docs.qoder.com/cli/acp) |
| Cline CLI | `cline --acp` | Cline CLI 及 provider 配置 / 认证 | 使用 CLI 服务端，不要求把 VS Code 插件当作自动化界面 | [项目 ACP 文档](https://github.com/cline/cline/blob/main/docs/usage/acp.mdx) |
| Kilo Code CLI | `kilo acp` | 当前 Kilo CLI 及 provider 配置 | 当前官方文档使用 `kilo`，旧包名 / 第三方列表可能仍写 `kilocode` | [官方 CLI 文档](https://kilo.ai/docs/code-with-ai/platforms/cli) |
| Factory Droid | `droid exec --output-format acp` | Droid CLI，登录或 API Key | 已有官方 ACP，不必再默认使用旧社区适配器；官方提示 Zed 面板不恢复过去的 Droid 会话，不能据此承诺任意客户端恢复 | [官方集成说明](https://docs.factory.com/ide-integrations) |
| JetBrains Junie CLI | `junie --acp true` | Junie CLI 及认证 | CLI 发布渠道、平台和功能以安装版本为准；不是要求我们先启动 JetBrains IDE | [官方 ACP 说明](https://junie.jetbrains.com/docs/junie-cli-acp.html) |
| OpenHands CLI | `openhands acp` | OpenHands CLI，LLM / runtime 配置 | 复用 CLI 配置；有不同确认模式；不等同于任意 OpenHands 云端部署 | [官方 IDE / ACP 文档](https://docs.openhands.dev/openhands/usage/cli/ide/overview) |
| Goose | `goose acp` | Goose CLI，provider / 扩展配置 | 项目已迁到 aaif-goose；无人值守时注意系统 keyring 交互；不是只有 ACP Client 能力 | [当前项目命令文档](https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/goose-cli-commands.md) |
| Mistral Vibe | `vibe-acp` | Mistral Vibe 及配置 | 项目提供 ACP 入口；以安装的入口和依赖为准 | [官方仓库](https://github.com/mistralai/mistral-vibe) |
| DeepSeek Harness | `dsh acp` / `dsh --profile acp` | dsh 及 ACP profile 所需依赖 | 当前 master 的 CLI 帮助明确列出 stdio ACP profile；不把模型 API 本身当作 Agent | [项目 CLI 帮助](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/cli-help.md) |
| MiMo Code | `mimo acp`，需核对安装版 | MiMo Code 及模型配置 | 当前 main 源码包含 `acp` 命令、AgentSideConnection 和 stdio；具体发行版仍需验证 | [ACP 命令源码](https://github.com/XiaomiMiMo/MiMo-Code/blob/main/packages/cli/src/cli/cmd/acp.ts) |
| TraeCode CLI（中国站文档） | `traecli acp serve`，或文档中的 `traecli --acp` | 对应 CLI 和认证配置 | 不能等同于另一个开源 `bytedance/trae-agent` 项目，也不能据此证明国际站账号适用 | [官方 ACP 文档](https://docs.trae.cn/cli_agent-client-protocol) |
| Hermes Agent | `hermes acp` / `hermes-acp` | Hermes、ACP 相关依赖和 provider 配置 | 项目维护的 ACP 服务端；使用为编辑器整理的工具集，不等同于全部消息投递 / cron 功能 | [官方 ACP 集成](https://hermes-agent.nousresearch.com/docs/user-guide/features/acp) |

### 当前产品版本变化

- Gemini CLI 当前仓库 README 将它定位于企业 Code Assist 场景，并将部分个人使用入口指向 Antigravity CLI。协议支持与账号能否使用要分别检查，不能照搬旧的免费额度 / 登录结论。[仓库说明](https://github.com/google-gemini/gemini-cli)
- Kimi 旧 Python 仓库和当前 Kimi Code CLI 的入口、依赖和版本不同；新接入应按当前项目测试。[旧仓库](https://github.com/MoonshotAI/kimi-cli) / [当前仓库](https://github.com/MoonshotAI/kimi-code)
- 命令别名与 ACP SDK 版本仍会演进。我们的启动配置必须允许自定义 executable / args，不能把一个第三方 Agent 名称表当作永远准确的事实。

## 3. 已有适配器 / 桥接路径

| Agent | 已有入口 | 内部怎么接 | 维护归属和限制 |
| --- | --- | --- | --- |
| Codex | `codex-acp` | 适配器启动 `codex app-server`，映射原生 Thread / Turn RPC 及事件 | [ACP 组织适配器](https://github.com/agentclientprotocol/codex-acp)。不是据此声称 Codex 原生 CLI 已实现 ACP；npm 包带兼容 Codex 依赖 |
| Claude Code | `claude-agent-acp` | 适配器调用官方 Claude Agent SDK，由 SDK 启动 Claude Code 二进制并处理原生消息 | [独立 ACP 适配器](https://github.com/agentclientprotocol/claude-agent-acp)。Anthropic 官方的是 Agent SDK；两者不要混称。SDK 带平台二进制依赖 |
| Pi coding agent | `pi-acp` | 适配器启动 `pi --mode rpc` 并转换请求和事件 | [社区适配器](https://github.com/svkozak/pi-acp)。不是 Pi 原生 ACP；需单独验证版本兼容和依赖 |
| Aider | `aider-acp` 社区项目，按其文档构建启动 | 项目调用 Aider 子进程，并解析输出 / diff 后映射到 ACP | [社区项目](https://github.com/jorgejhms/aider-acp)。README 仍列输出格式和 diff 等未完成项，不按成熟完整支持处理 |
| OpenClaw | `openclaw acp` | 项目自己的 stdio ACP 桥接，通过 WebSocket 转发到 OpenClaw Gateway | [官方桥接说明](https://docs.openclaw.ai/cli/acp)。需要已有 Gateway；不是完整本地 ACP 原生执行器，不支持逐会话传入 mcpServers |

适配器不是天然低质量，原生也不代表没有 bug。归类只描述架构路径，成熟度需要实际测试。

## 4. 尚不能列入本 crate 的直接 ACP 支持名单

| 产品 / 项目 | 查证结果 | 本项目应怎样处理 | 一手依据 |
| --- | --- | --- | --- |
| Continue CLI（cn） | 官方已提供 headless、JSON 输出和 resume；本次检查的文档及 CLI 入口未核实到可直接使用的 ACP Server | 可后续写适配器；当前不把 headless 自动等同于 ACP，也不宣称永远不支持 | [Headless 文档](https://docs.continue.dev/cli/headless-mode) / [CLI 入口](https://github.com/continuedev/continue/blob/main/extensions/cli/src/index.ts) |
| 开源 `bytedance/trae-agent` | 有 Agent 运行时与 Python / CLI 接口，项目内有 ACP 支持请求；本次未核实到可发布使用的原生 ACP 入口 | 与中国站 TraeCode CLI 分开；开源运行时可自行适配，但不列现成支持 | [项目](https://github.com/bytedance/trae-agent) / [ACP 讨论](https://github.com/bytedance/trae-agent/issues/344) |
| Roo Code | 官方 CLI 文档有 print / stream-json 等能力，但本次未核实原生 ACP；主 README 已说明扩展于 5 月 15 日关闭 | 旧 CLI 可以研究适配，但不作为首轮维护目标 | [CLI 文档](https://github.com/RooCodeInc/Roo-Code/blob/main/apps/cli/README.md) / [官方现状说明](https://github.com/RooCodeInc/Roo-Code) |
| Devin Desktop / Windsurf 桌面集成 | 已核实的是 Desktop 可以启动第三方 ACP Agent，即 ACP Client 能力 | 不能把它当作其内置 Agent 的 ACP Server 证据；Devin CLI / Cloud 要单独核实。本次未单独确认它们的 ACP 服务端路径 | [Desktop ACP 文档](https://docs.devin.ai/desktop/acp) |
| TRAE 国际站桌面产品 / 账号 | 中国站 CLI 文档不能自动证明国际站账号与 CLI 的兼容性 | 发行渠道、认证和协议接口确认前标待核实；不复制未验证的登录或私有接口方案 | [中国站 CLI 证据范围](https://docs.trae.cn/cli_agent-client-protocol) |

这里没有把“搜索不到”当作产品确定不支持的证明。“不纳入已支持名单”是我们的接入决策，不是对所有社区代码的穷尽结论。

## 5. 都叫 ACP，为什么仍需要兼容测试

### 客户端能力可能是必需条件

Qoder 文档说明文件和终端使用客户端能力。Kimi 同样会根据客户端声明使用反向文件 / 终端 RPC。SDK 不能声明支持这些能力后不实现，否则 Agent 可能卡住或报错。

第一版客户端必须只声明已实现的能力，并给权限和必要反向请求提供处理器。能回答一句 hello 不能代表能完成代码任务。

### 标准之外还有私有方法

Cursor 文档包含等待应答的 `cursor/ask_question` 和 `cursor/create_plan`。只实现标准文本流，并不保证其所有任务顺畅运行。

原始 `_meta` 和结构化更新要保留。第一版至少可识别未支持的请求、明确返回协议错误并向调用方显示原因；不悄悄忽略后永久等待。不在 POC 同时实现所有厂商扩展。

### 恢复与多 Session 不能凭名字推断

需要分别检查 initialize 的实际能力、会话数据是否可达、session/load 与 resume 的语义及工作区要求。官方 Droid 文档中的 Zed 恢复限制不能外推为所有 ACP Server 一律不支持恢复。

一个进程是否安全隔离多个 Session 也必须单独测试。首轮仍以独立进程承载一条会话的路径验收，不提前建设池化和多节点调度。

### ACP Registry 不等于完整验收

[Registry](https://github.com/agentclientprotocol/registry) 是发现入口，其 README 明确说明 CI 检查认证方法等内容；不能据此声称所有工具、取消、恢复和隔离场景都已通过本项目验收。

## 6. 给 Rust crate 的结论

1. 统一 stdio ACP Client 是可行方向；已有足够多的原生 Agent，不需要首轮为每个厂商做驱动。
2. 核心接收启动命令、参数、环境和工作区；预设优先原生 CLI，无需外部 ACP 兼容层。
3. 当前已实现 Codex / Claude 的自主 Rust 原生驱动；OpenCode 使用自主 ACP 客户端。历史 POC 适配路径不属于当前实现。
4. 表中没有任何项目因文档调查而自动升级为“我们的 SDK 已支持”。发布支持名单前，记录具体 Agent、适配器、模型、平台和版本的真实测试结果。

最小验收继续沿用 [当前 SDK 设计](design.md)：初始化、两轮原生会话、实时文本和工具事件、权限批准 / 拒绝、取消、错误退出、清理和会话隔离。此次调查不扩大成 Gateway 实现。
