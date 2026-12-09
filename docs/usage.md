# 完整用法

更新：2026-11-12。本文对应当前实现。SDK 只处理本地 Agent 的原生接口或 ACP 连接与会话，不管理业务任务或分布式服务。

## 一键安装与选择 Agent

Rust SDK 目标发布到 crates.io，使用 `cargo add acp-rs` 引入，Rust 中 `use acp_rs::Agent`。`cargo install acp-rs` 仅安装可选的 `agent-acp` runtime 准备工具；不是引入 SDK。npm 包 `@jack4a/acp-ts` 现已实现可 import 的 JS/TS SDK，通过 Node-API 共用 Rust 核心，见 [Node SDK](node-sdk.md)。正式 registry 发布由手动工作流完成，步骤见 [安装与发布](releasing.md)。

在当前源码目录执行一个命令：

```sh
./install.sh
```

安装器先用 Cargo 安装 `agent-acp` 命令，然后自动显示多选菜单：

```text
选择要准备的 Agent（支持多选）
  1  Codex
  2  Claude Code
  3  OpenCode
  4  Gemini CLI
  5  Qwen Code
  6  Kimi Code
  7  GitHub Copilot CLI
  8  Cursor CLI
选择 > 1,2
```

支持编号/名称、空格/逗号分隔、all 全选、q 退出。准备过程为：查 PATH → 尝试固定版本的离线缓存 → 缺少时下载原生 CLI → 执行 --version → 显示逐项结果。不安装官方 ACP SDK 或适配器，不全局安装 Node 包，不发送模型请求。部分失败会继续检查其他所选 Agent，最后返回非零退出码；重跑可复用已经准备的 CLI。

需要 Rust/Cargo；缺少 npm 分发的原生 CLI 时需要 Node.js/npm（新增 npm 预设统一建议 Node 22.19+）。Claude 还需要 Node.js，官方 Agent SDK 未缓存时需要 npm。Cursor 使用官方 macOS/Linux 固定版本归档，下载/解压需要 curl/tar；不运行会覆盖全局命令的官方安装脚本。Windows 当前需自行提供 Cursor 可执行文件，尚未验收。安装完成不等于已登录，仍需原生账号登录或已有 Provider 凭据。SDK 自动使用缓存，不要求把每个 CLI 加到 PATH。

脚本/CI 可显式指定，非交互环境不读取 stdin：

```sh
./install.sh codex claude
agent-acp setup all
agent-acp setup opencode --offline
agent-acp setup gemini qwen kimi copilot cursor
```

默认将 SDK 命令安装到 Cargo 的安装目录；可用 CARGO_INSTALL_ROOT 自定义。安装器不修改 shell 配置，目录未在 PATH 时可用完整路径运行。`cargo add` 只声明依赖，Cargo build 不是交互式安装向导；因此没有在 build.rs 中读取终端或下载 Agent。直接 Cargo 安装命令的用户可运行 `agent-acp` 打开相同菜单。

在应用自己的设置界面，也可通过小型目录和安装 API 使用同一逻辑：

```rust,ignore
use acp_rs::AgentKind;
for kind in AgentKind::ALL { println!("{}: {}", kind.id(), kind.name()); }
let installed = AgentKind::Claude.install().await?;
println!("{}", installed.version);
// 离线安装/检查；缺失返回明确错误。
let installed = AgentKind::Codex.install_offline().await?;
let agent = AgentKind::Claude.builder().spawn().await?;
```

SDK 安装 API 不弹菜单；菜单属于安装器或调用方 UI。安装检查有时限，但不对 Agent 任务施加轮数/token 限制。

## 启动与准备

```rust,ignore
let agent = Agent::codex().spawn().await?;
let agent = Agent::claude().spawn().await?;
let agent = Agent::opencode().spawn().await?;
let agent = Agent::gemini().spawn().await?;
let agent = Agent::qwen().spawn().await?;
let agent = Agent::kimi().spawn().await?;
let agent = Agent::copilot().spawn().await?;
let agent = Agent::cursor().spawn().await?;

// 自定义或已有 ACP Agent。参数与程序分开传递，不经过 shell。
let agent = Agent::command("my-agent").arg("acp").spawn().await?;

// 指定现有原生 CLI；不会下载。OpenCode 预设仍保留 acp 参数。
let agent = Agent::codex().executable("/opt/bin/codex").spawn().await?;
let agent = Agent::opencode().executable("/opt/bin/opencode").spawn().await?;

// 预热依赖；离线时只能使用本地程序或 npm 已有缓存。
let prepared = Agent::codex().prepare().await?;
let agent = prepared.offline(true).spawn().await?;
```

预设先查 PATH。缺少时通过 `npm exec` 准备固定版本的原生 CLI，后续启动用 npm 的离线缓存；Cursor 使用私有归档缓存。固定版本集中在 `AgentKind::package()`，新增版本和启动参数见 [主流 Agent 接入记录](mainstream-acp.md)。Kimi 使用当前 npm 包 `@moonshot-ai/kimi-code`，不用已归档的 Python 包。Cursor 查找 `cursor-agent`；只有 `agent` 别名时可 `.executable("/path/to/agent")`。本地程序优先时实际版本由应用管理；不会替换已有程序。自定义 executable 和普通 command 不做依赖安装。

SDK 自有缓存（Claude Agent SDK、Cursor）可用 `AGENT_ACP_CACHE_DIR` 指定；默认 `$XDG_CACHE_HOME/agent-acp` 或 `~/.cache/agent-acp`。npm 缓存遵循 npm 自身配置。Cursor 官方归档较大，首次安装下载最多等待 15 分钟；重复启动复用已解压版本。

Rust 协议实现及 Claude 桥无官方 ACP SDK/schema/外部适配器依赖；预设不会安装额外 ACP 兼容包。原生 CLI 自身的内部依赖由厂商决定。Codex 使用 app-server；Claude 依赖官方 Claude Agent SDK 0.3.322，通过一条 Agent 连接共用的 Node 桥接进程调用；其余预设使用原生 ACP。原生驱动沿用已有 CLI 登录，需登录时使用原生登录命令；通用 ACP 的认证方法按 initialize 协商。

新增五个 ACP 预设复用现有 streaming/queue/权限/取消实现，没有各复制一套循环；resume、模型/模式切换、compact 按上游声明开放。新增模型/自定义 Provider 的便捷配置目前只为 Codex/Claude/OpenCode 实现，其他预设会明确返回 Unsupported。新增预设握手成功不代表这些模型工作流全部验收通过，详见记录。

`.env(key, value)` 只影响子进程。CLI 登录、模型及 provider 仍使用 Agent 的原生配置；SDK 不存 API key、不代理模型请求。`agent.info()` 是完整初始化结果，`capabilities()` 是 resume/history/steer/list/close 支持情况。`authenticate(method_id)` 调用 Agent 声明的标准认证方法；是否需要浏览器、终端或额外客户端能力取决于该 Agent，未支持的交互会明确报错。

## 新建、多轮与恢复

```rust,ignore
let session = agent.session(&cwd).await?;
let reply = session.prompt("记住项目使用 Rust").await?;
println!("{}", reply.text);
println!("{:?}", reply.response.stop_reason);
let reply = session.prompt("项目用什么语言？").await?;

let id = session.id().to_string(); // 原生 Session / Thread ID，调用方自行保存。
agent.shutdown().await?;
let agent = Agent::codex().spawn().await?;
let session = agent.resume(id, &cwd).await?;
```

恢复必须使用相同 Agent 的历史存储、账号/profile 和工作区。SDK 不重发整份历史，不用新建空会话冒充恢复。`resume` 优先 `session/resume`，只有 load 能力时退回 `session/load` 并消费历史；不存在的 ID 返回错误。同一连接不能为同一个 ID 创建两个写控制器。

```rust,ignore
// 需要展示原生历史时，回放从 load 请求前就接好。
let session = agent.resume_with(id, &cwd, |notification| {
    render_history(notification);
}).await?;

// 通用 ACP Agent 的 MCP / 自定义 _meta 由调用方明确重新提供；原生驱动不支持该注入。
let mut options = SessionOptions::new(&cwd);
options.queue_capacity = 8;
options.mcp_servers = servers; // Vec<schema::McpServer>
let session = agent.session_with(options.clone()).await?;
let session = agent.resume_with_options(id, options).await?;

let page = agent.list_sessions(Some(cwd.clone()), None).await?;
```

Codex 支持分页历史回放；Claude 原生驱动暂不广告 load/list，调用对应接口会明确 Unsupported。

`resume_with` 用 Agent 的 load 能力，历史与恢复阶段的更新通过回调传出。未读完的待发队列、已被杀掉的工具进程不随恢复复活。跨进程同时控制同一 ID 的互斥由应用负责。

## Streaming 与事件

```rust,ignore
let mut turn = session.start("修复问题").await?;
while let Some(event) = turn.next_event().await? {
    if let Some(text) = event.text() { print!("{text}"); }
    if let Some(native) = event.native() { render_native(native); }
}
let outcome = turn.result().await?;
```

每个 `Event` 有 `session_id`、本地 `turn_id`、本会话递增的 `sequence` 和 `kind`。`EventKind` 包含：

| kind | 含义 |
| --- | --- |
| `Queued` | 已进入 SDK 的本地 FIFO，尚未发送 |
| `Submitted` | SDK 已交给独立连接任务执行，不代表模型已经开始 |
| `Acp(Arc<SessionNotification>)` | 原生更新：正文、思考、工具、Plan、usage、命令列表、配置、compact 等 |
| `SteerAccepted(Value)` | 上游明确返回 injected；不是任务完成 |
| `Finished(Result<TurnOutcome>)` | 本轮终止或明确失败 |

`event.text()` 只返回借用的 Agent 正文，不混入思考、用户回放或工具输出。工具调用及后续增量以 `native().update` 的标准 schema 表达，不把工具 JSON 转成一段文本。还可用 `session.events().next().await` 订阅会话级原生更新，包括轮次之外的变化。

事件缓冲每个订阅 256 条，连接写队列 64 条，单帧最大 16 MiB，stderr 保留末尾 64 KiB。消费者落后会收到 `Error::Lagged(n)`，不能把截断正文当完整答案。`Turn::result()` 独立于事件消费，慢 UI 不阻塞协议读取和取消。`prompt()` 遇到事件丢失会请求取消、等待本轮结束并返回错误；需要完整输出就持续读取，或让应用及时落盘。SDK 本身不另建一份无界历史。

## steer、queue、cancel

```rust,ignore
let turn = session.start("实现登录").await?;
// 只针对该句柄对应的运行轮。是否支持必须检查。
if agent.capabilities().steer {
    turn.steer("保持公开 API 不变，先补测试").await?;
}
let followup = session.enqueue("完成后解释修改点").await?;
let obsolete = session.enqueue("这条先不要执行").await?;
obsolete.cancel().await?;
let first = turn.result().await?;
let second = followup.result().await?;
```

- `start/prompt` 忙时返回 Busy；不会默默排队。
- `enqueue` 默认最多 32 条，可用 SessionOptions 调整；它是 SDK 本地队列，不伪装成 ACP 原生消息队列。
- FIFO 只在前一轮原生 `end_turn` 且未请求取消时推进。取消、错误、断连或其他 stop reason 会把后续输入标记为 `NotStarted`，不会擅自继续。
- Codex 的 `turn.steer` 直接调用原生 `turn/steer`。通用 ACP 路径需要 `_meta.steering.supported` 并使用 `_session/steering` 扩展。Claude 通过官方 Agent SDK 的同一输入流追加带 UUID 的消息：运行中使用 now，等待权限/问题时使用 later。跟踪回放、结果 UUID 和原生 idle；中间 result 不会提前结束 Turn。OpenCode 以其实际 ACP 能力为准。已结束返回 NoActiveTurn；不支持返回 Unsupported；不会偷偷退化为 cancel 或 queue。
- 程序保证 prompt 已写出后才发 steer/cancel，且控制请求未结算前不启动下一条队列。旧 Turn 不能取消后续轮次。

```rust,ignore
turn.cancel().await?;       // 取消已发送，或撤回排队输入。
let outcome = turn.result().await?; // 原生结果才是结束证据。
session.clear_queue().await;
session.cancel_all().await?;
```

Claude 取消会调用官方 SDK interrupt，等到原生结束证据并关闭该 Query 后，才结束 Turn，清理仍排队的追加输入。下一轮按同一原生 ID 恢复 Query，保留 SDK 层 Session 句柄；因此取消后的下一轮可能有重启 CLI 的开销。steer 本身不会重启 CLI。

取消是请求，Agent 可能与正常完成发生竞争；始终查看返回的原生 stop reason。丢弃 Turn 或等待 Future 不会自动取消远端工作；仍可通过 Session 取消，或显式 shutdown。SDK 不在结果未知时自动重试有副作用的请求。

## compact

```rust,ignore
let mut compaction = session.compact().await?;
while let Some(event) = compaction.next_event().await? {
    render(event); // 有些适配器发 CompactionUpdate，有些发工具/文本事件。
}
let outcome = compaction.result().await?;
let reply = session.prompt("继续刚才的工作").await?;
```

**由 Agent 原生执行上下文压缩。** SDK 检查会话已广告的命令中存在 compact 后发送 `/compact`，沿用同一个 Session，等待原生 prompt 完成响应。SDK 不自行让另一个模型生成摘要，不替换 Agent 的历史文件，也不清空会话。已向 Agent 声明能接收标准 compaction 更新；是否实际提供这些更新由适配器决定。

手动 compact 需要空闲会话，忙时 Busy；未广告命令时 Unsupported。自动 compact 仍由 Agent 的上下文策略决定，SDK 不额外设 token 阈值。`end_turn` 表示该命令结束；具体压缩是否发生、是否失败还要看 Agent 的文本和 compact 状态更新，不能把它等同于质量验收。三种 Agent 均真实执行过手动 compact，并在随后一轮及进程重启后记住随机测试代号；这验证链路，不保证长任务的所有细节都会保留。

需要先停止当前工作时：先 `turn.cancel()`，再等待 `turn.result()`，然后 compact。不要把 compact 当 steer 发送。也可 `session.command("status", "")` 执行其他已广告命令，通过 `commands()` 发现可用项。

## 权限与向用户提问

```rust,ignore
let agent = Agent::codex()
    .on_permission(|request| async move {
        // 此处可以等待应用自己的 UI；IO reader 和其他 Session 不受阻塞。
        ask_user(request).await // PermissionDecision
    })
    .spawn().await?;
```

PermissionDecision 有 `AllowOnce`、`RejectOnce` 和 `Select(option_id)`。只选择 Agent 实际提供的选项，AllowOnce 不会升级成 AllowAlways；未设置 handler 默认取消授权。审批卡显示什么由原生 request 提供，SDK 不内置 UI。

```rust,ignore
let agent = Agent::claude()
    .on_elicitation(|request| async move {
        // 标准 ACP form；返回 schema::CreateElicitationResponse。
        CreateElicitationResponse::new(ElicitationAction::Cancel)
    })
    .spawn().await?;
```

设置回调才声明 form elicitation 能力。标准用户提问与工具审批分开；此回调及统一交互接口经过可控协议测试；固定版本 Codex、Claude、OpenCode 的结构化问题和权限往返已实测，具体差异见后文，不外推到所有版本。协议取消或关闭会丢弃对应待答回调，UI 应处理自己的 Future 被取消。客户端文件系统与终端服务未实现，未声明相应能力；URL elicitation 需显式 opt-in，见后文。

## 配置、结构化输入与并发

模型、思考强度、工作模式、批准模式都有便捷接口。启动构造器只设置**新会话**默认值。resume 采用 Agent 实际恢复的配置，不重新应用 SDK 默认值；需要固定模型时，可在 SessionOptions 中显式指定，也可调用 setter。

```rust,ignore
let agent = Agent::codex()
    .model("gpt-6.1-sol")
    .thinking_effort("high")
    .mode("plan")
    .approval_mode("auto")
    .spawn().await?;
let session = agent.session(&cwd).await?;

println!("{:#?}", session.models()?);   // current + models，包含 ID、名称、分组
println!("{:#?}", session.settings()); // 各项 current + options；未暴露的能力为 None
session.set_model("gpt-6-astra").await?;
session.set_thinking_effort("medium").await?;
session.set_mode("build").await?;
session.set_approval_mode("ask").await?;
// 显式选择原生完全授权模式：
session.set_approval_mode("yolo").await?;
```

每个 Session 可以单独选择模型，恢复时同样使用这个参数：

```rust,ignore
use acp_rs::SessionOptions;
let session = agent.session_with(SessionOptions::new(&cwd).model("gpt-6-astra")).await?;
let id = session.id().clone();
drop(session);
// 重启 Agent 后，使用已保存的 id 和所需模型：
let resumed = agent.resume_with_options(id, SessionOptions::new(&cwd).model("gpt-6-astra")).await?;
```

真实验证中，OpenCode 可跨进程恢复先前模型；Codex / Claude 冷恢复使用上面的显式参数保证所选模型，不假定原生恢复一定返回当前选择器。SDK 不额外维护一个模型/会话数据库。

| 设置 | Codex | Claude | OpenCode 2 |
| --- | --- | --- | --- |
| 查询 / 切换模型 | 支持 | 支持，sonnet/opus 可解析到当前提供的 1M 选项 | 支持 provider/model ID |
| thinking_effort | 原生 reasoning_effort 可选值 | 原生 effort，可用值随模型变化 | 原生 effort，可用值随模型变化 |
| plan / build | collaboration_mode plan / default | 原生 plan / default，规划与批准共用一个模式选择器 | 原生 plan / build |
| auto | 原生 agent（自动风险审核） | 原生 auto，模型或策略可拒绝 | 没有暴露对应的运行时选择器，明确 Unsupported |
| yolo | agent-full-access | bypassPermissions | 构造器支持，使用原生允许规则；运行中切换 Unsupported |
| ask | read-only | default（Manual） | 构造器设置原生 ask 规则 |

这些别名保留原生差异，`ask` 不是三个 Agent 完全相同的沙箱。Claude 的 plan 和批准共用一个选择器，运行时以最后一次设置为准；build 会保留已在使用的批准模式，离开 plan 时回到原生 default。构造器不能同时选择 plan 和单独批准模式，冲突会返回 InvalidConfig。YOLO 必须显式选择，受原生管理策略约束，不会绕过组织策略。通用 ACP Agent 也能使用其实际公布的模型和配置选择器；尚未适配的自定义模型注册返回 Unsupported。

新增模型或连接网关无需拼原生配置：

```rust,ignore
use acp_rs::{Agent, Model, Provider};

let agent = Agent::opencode()
    .provider(Provider::chat_completions("https://llm.example.com/v1")
        .api_key_env("COMPANY_API_KEY"))
    .add_model(Model::new("actual-coder-id").name("Company Coder"))
    .add_model(Model::new("actual-fast-id").name("Company Fast"))
    .model("actual-coder-id")
    .approval_mode("ask")
    .spawn().await?;
let session = agent.session(&cwd).await?;
session.set_model("actual-fast-id").await?;
```

`actual-...` 是服务端真实模型 ID，SDK 不创建推理路由，也不会自动把失败请求换成其他模型。OpenCode 将本构造器的模型放在 sdk Provider 下，查询会返回 `sdk/actual-coder-id`；setter 同时接受注册时的原 ID。Codex 使用 `Provider::responses(url)`，Claude 使用 `Provider::messages(url)`，OpenCode 支持三种协议。协议不兼容会在启动前报错。凭证可通过 `api_key_env` 或 `api_key` 传入，不放进 Debug 输出。

已有原生 Provider 可只用 `add_model`：Codex/Claude 填真实模型 ID，OpenCode 填 provider/model。`Model::context_window(tokens)` 可配置 Codex/OpenCode 的上下文元数据，Claude 暂不支持该元数据覆盖。新注册的未知 Codex 模型使用保守的原生目录模板，不伪造其 reasoning、视觉等能力；已有本机缓存的同名模型保留原生元数据。没有目录缓存时，目录只包含本次注册的模型。

配置只对当前 Agent 生效，不修改全局配置。Claude 使用临时用户配置，链接已有登录/会话数据；OpenCode 2 使用 providers/package/settings 配置，自定义 Provider 通过临时用户配置合并原有权限与 Provider 设置，保留系统管理策略。两者的临时目录随最后一个 Agent/Session 句柄释放后清理。

Codex 使用原生 -c 配置参数；生成的模型目录文件放在 `$XDG_CACHE_HOME/agent-acp/models`（默认 `~/.cache/agent-acp/models`），进程退出后保留，以便按 ID 恢复；这不是 SDK 的会话数据库。CODEX_HOME、原生 SQLite 和认证位置不更改。不再为 Codex 创建临时 home；仍需恢复会话时不要删除对应模型目录文件。当前 OpenCode 用户配置合并要求 opencode.json 为有效 JSON；JSONC 和 Windows 的符号链接权限尚未真实验收。Windows 若不能创建链接，返回 I/O 错误。

查询是最近一次 ACP 通知/响应的快照，不发额外模型 API 请求。模型列表不保证账户有权限；原生 API 拒绝会直接返回错误。执行或排队期间配置变更返回 Busy，配置变更期间不会开始新 prompt。setter 同时检查 Agent 是否确认了目标值；若确认通过异步通知到达，会最多等待 5 秒，期间状态为 Updating，不会开始新 prompt。已观察到的确认通知不会被较旧的响应快照覆盖。没有确认返回 Unsupported，不能把原生忽略的配置算成功；这不代表远端一定没有执行，应用应查看最新 settings 快照。原生低层接口仍可使用：

```rust,ignore
println!("{:?}", session.config());
println!("{:?}", session.modes());
// 使用 Agent 返回的配置 ID 和合法值，SDK 不维护厂商模型名枚举。
session.set_config("model", "agent-provided-model-id").await?;
session.set_mode("agent-provided-mode-id").await?;

let turn = session.start_blocks(vec![
    ContentBlock::Text(TextContent::new("分析附件")),
    image_or_resource,
]).await?;
let queued = session.enqueue_blocks(blocks).await?;
```

配置请求只能空闲执行，执行期间拒绝新的 prompt；不支持的方法由 Agent 返回原生错误。结构化输入使用 ContentBlock，图片/音频等需实际驱动支持，由 Agent 校验。通用 ACP 的 MCP 服务可通过 SessionOptions 提供；Codex 原生驱动暂不支持每 Session 注入 MCP；Claude 的 MCP 配置转交官方 SDK，尚未做真实 MCP 服务验收。两者的适配器私有 _meta 均返回 Unsupported，仍可使用 CLI 自身配置。

```rust,ignore
let a = agent.session(&cwd).await?;
let b = agent.session(&cwd).await?;
let (x, y) = tokio::join!(a.prompt("分析前端"), b.prompt("分析后端"));
```

Agent/Session 可 clone 并跨 Tokio 任务使用。Codex / OpenCode 不同 Session 的请求在同一 Agent 进程上按 ID 分流；Claude 每个 Session 使用独立原生 CLI。实际模型并发能力仍由 Agent 和 provider 决定。`session.state()`、`turn.state()`、`session.queue()` 可用于 UI 展示。

`session.close()` 需要 Agent 原生 close 能力；它取消当前工作并等待释放，不删除历史。`agent.shutdown()` 关闭所有会话和连接并等待子进程回收；Unix 也终止所属进程组。Windows 未做真实进程树验收。CLI 初始化上限 60 秒，shutdown 上限 10 秒；任务本身不设默认 token/轮数/时长限制。应用可用 tokio::time::timeout 设置自己的等待期限，超时后显式取消并等待结果。

## 用户交互与准确状态（2026-11-11 新增）

简单应用仍可使用 on_permission / on_elicitation。要构建完整 UI，可用一个统一的应答回调；`ui.ask` 是应用自己的弹窗或消息投递代码：

```rust,ignore
let agent = Agent::claude()
    .on_interaction(|request| async move {
        // Arc<Interaction>：本地 id、session_id、turn_id、blocking 和原生问题。
        ui.ask(request).await // 返回 InteractionResponse
    })
    .spawn().await?;
```

InteractionKind 有 Permission 和 Elicitation。返回 Permission(PermissionDecision) 或 Elicitation(CreateElicitationResponse)，SDK 负责原生响应关联；回答类型与请求不匹配会明确失败。统一回调优先于旧的分类型回调。应用可以异步等用户，其他 Session 和协议读取继续运行；无需自己操作 JSON-RPC ID。

### 观察、恢复界面与关闭过期卡片

```rust,ignore
let mut changes = session.interactions();  // 先订阅。
let current = session.pending_interactions(); // 再读快照，按 id 合并去重。

while let Ok(event) = changes.next().await {
    match event {
        InteractionEvent::Requested(request) => show_card(request),
        InteractionEvent::Resolved { interaction, resolution } => {
            close_card(interaction.id, resolution);
        }
        _ => {}
    }
}
```

Agent 也有同样的 interactions / pending_interactions，能看到所有 Session 和认证阶段的请求。Session 订阅按 ID 过滤。InteractionId 只在这一条 Agent 连接内唯一；应用管理多个 Agent 时应附上自己的 Agent 标识。恢复/重启不复活旧交互 ID。

- Requested：用户交互建立。请求携带完整原生选项/表单，不伪造单选题或授权范围。
- Resolved.Answered：回调已提供原生答复，用户不再需要回答；它不是 Agent 收到答复或工具执行成功的确认，后续仍须看 Turn 结果/连接状态。
- Resolved.Cancelled：用户/Agent 请求取消。
- Resolved.Expired：所属轮次结束，旧回答已不能再用于该轮。
- Resolved.Disconnected：连接关闭。
- Resolved.Failed：回调、类型校验或处理失败。
- ElicitationComplete：Agent 报告 URL 工作流已结束，只在 Agent 级订阅交付。

取消/过期会丢弃待答回调 Future，并清除快照；不会把旧回复交给下一轮。回调 panic 会转成可观测失败并释放等待，不让卡片永久挂起。观察流缓冲仍为 256，Lagged 后重新读快照；缺失的历史结果应视为未知，不补造成功。

### 状态与异步问题

SessionStatus 包括 Idle、Running、Waiting、Compacting、Cancelling、Updating、Closed。Waiting 给出当前 turn_id 和需要等待的交互数；pending_interactions 提供具体原因与内容。TurnStatus 也能区分 Waiting / Compacting / Cancelling / Disconnected / Finished。断连后不会再把原本空闲的 Session 显示为空闲可用。

**待回答不总等于 Agent 停止工作。** 原生 Codex 问题在 `_meta.codex.delivery=async` 时继续执行。SDK 将这类请求的 blocking 标为 false，仍展示在 pending_interactions，但不把 Session 标成 Waiting。轮次结束时问题失效；迟到的回答不能继续投递。默认的标准同步问题 blocking=true；有待授权也不代表其他并行工具全部停止。

### 常用事件访问器与快照

```rust,ignore
if let Some(id) = event.message_id() { group_message(id); }
if let Some(tool) = event.tool_call() { render_tool(tool); }
if let Some(update) = event.tool_update() { apply_tool_patch(update); }
if let Some(plan) = event.plan() { render_plan(plan); }
if let Some(usage) = event.usage() { render_usage(usage); }
if let Some(compaction) = event.compaction() { render_compaction(compaction); }
if let Some(notice) = event.notice() { show_notice(notice); }
```

这些访问器借用本库自主定义的 wire 类型。已适配原生事件映射为统一类型；未知扩展通过 native 原始字段保留，不承诺覆盖所有厂商的全部私有字段。另有 thought、compaction_summary、interaction、native。message_id 只返回 Agent 提供的 ID；同一轮可能有多条消息，不能把问题回显和最终答复直接当成同一条消息拼接。

session.usage() / session.plan() 返回最近收到的原生快照。未提供 usage 或费用时保持 None。usage.used 是当前上下文占用，不等于累计输入/输出 Token；plan 不是 SDK 合成的任务清单，也不是验收结果。手动 compact 和标准原生自动压缩会反映在状态里；完成后的摘要追加不会重新标成正在压缩。

## 认证与 URL 交互

```rust,ignore
let methods = agent.auth_methods();
let status = agent.authentication();
let changes = agent.watch_authentication(); // Tokio watch，先读当前值再等 changed。
agent.authenticate("advertised-agent-method-id").await?;
```

AuthenticationStatus：Unverified / Required / Authenticating / Authenticated / Failed / Closed。initialize 成功不会被标成已经登录；原有登录配置仍可直接使用。只有 Agent 报告 authenticate 完成才设置 Authenticated，不代表特定模型有使用额度。认证相关 RPC 报 auth_required 时设置 Required，不静默切换账号或重试。

```rust,ignore
let agent = Agent::claude()
    .on_interaction(|request| async move { ui.ask(request).await })
    .allow_url_elicitation(true)
    .spawn().await?;
```

有提问处理器时默认只广告 form；没有处理器时不广告提问能力。启用 URL 必须有应答处理器；应用展示 message 和目标地址，由用户决定是否打开，SDK 不自动打开浏览器。接受 URL 只表示同意进入该流程；还需等待原生完成通知及认证结果。认证阶段可能没有 Session，请在 Agent 级观察请求。不会把敏感登录信息放进普通聊天或 SDK 自建凭据文件。

当前 authenticate 只执行 Agent 类型的方法。未广告的 ID 和 terminal 类型明确返回 Unsupported；终端登录需使用 Agent 的原生登录程序，完成后重新连接。库没有替用户退出/重登真实账号。URL 协议生命周期由本地可控 peer 验证，真实 provider 的 OAuth 登录仍需用户在应用 UI 完成。

Claude 运行时细节及性能基线见 [claude-agent-sdk.md](claude-agent-sdk.md)。`Agent::claude().executable(...)` 仍指定原生 Claude CLI；它不会绕过官方 Agent SDK。SDK 缓存在 `$AGENT_ACP_CACHE_DIR/claude-sdk-0.3.322`；未指定时使用 `$XDG_CACHE_HOME/agent-acp` 或 `~/.cache/agent-acp`。准备后按不可变文件名复用桥脚本，不会每轮执行 npm 安装或启动新的 Node 桥。
