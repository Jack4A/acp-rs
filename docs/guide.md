# acp-rs SDK 完整使用指南

核心 Rust 0.1.0 · Python 0.2.0 · Node 0.1.0（源码构建） · 2026-12-12

此文档与在线文档网站由同一内容源生成。除完整入口外，代码片段默认位于异步函数内，已有 agent、session、cwd。所有占位端点、模型、路径、图片数据须替换；能力边界见对应章节。

## 目录

- [把本地 Agent，接入你的应用](#overview)
- [安装与准备](#install)
- [快速开始](#quickstart)
- [选择与启动 Agent](#agents)
- [多轮对话与会话参数](#sessions)
- [保存 ID 与恢复会话](#resume)
- [实时事件与工具输出](#streaming)
- [排队执行后续输入](#queue)
- [运行中追加要求](#steer)
- [取消、超时与提前退出](#cancel)
- [Compact 与原生命令](#compact)
- [多个 Session 并发](#concurrency)
- [查询与切换模型](#models)
- [新增模型与自定义 Provider](#providers)
- [Thinking、Plan / Build 与批准模式](#settings)
- [结构化输入与图片](#input)
- [MCP 与会话元数据](#mcp)
- [工具审批与等待用户](#permissions)
- [结构化问题与 URL 同意](#questions)
- [统一应答与可观测状态](#interactions)
- [认证与登录状态](#auth)
- [清理与资源生命周期](#lifecycle)
- [错误、取消结果与恢复策略](#errors)
- [能力与已知限制](#capabilities)
- [性能与事件交付](#performance)
- [Rust 订阅与底层接口](#rust-advanced)
- [API 索引](#api)
- [常见问题](#faq)

<a id="overview"></a>
## 把本地 Agent，接入你的应用

一个异步 SDK，三种语言。同一套 Session、实时事件与控制接口。

### Agent · Session · Turn

Agent 管理与本地 Agent 的连接和进程。Session 是一段有原生 ID 的独立对话；同一 Session 保留多轮上下文。Turn 是其中一轮执行，负责事件流、steer、取消和最终结果。

| 对象 | 你用它做什么 | 生命周期 |
| --- | --- | --- |
| Agent | 选择 Codex / Claude / OpenCode，准备运行时，处理交互 | 应用连接 → shutdown |
| Session | 保存上下文、切换设置、排队后续输入 | 新建或 resume → close（能力允许时） |
| Turn | 消费实时输出，追加要求，取消并等待结果 | start / enqueue → result |

> Rust acp-rs 0.1.0 已发布到 crates.io，Python acp-local-py 0.2.0 已发布到 PyPI。Python 0.2.0 只使用 acp_py，旧 acp_rs 导入已删除；Rust 仍使用 acp_rs。Node @jack4a/acp-ts 尚未发布到 npm，以下 Node 示例在发布前使用源码构建。


### 从一段对话开始

**最小调用 · Rust**

```rust
let reply = session.prompt("解释这个项目").await?;
println!("{}", reply.text);
println!("{}", session.id());
```

**最小调用 · Node / TypeScript**

```javascript
const reply = await session.prompt("解释这个项目");
console.log(reply.text);
console.log(session.id);
```

**最小调用 · Python**

```python
reply = await session.prompt("解释这个项目")
print(reply.text)
print(session.id)
```

先阅读「安装与准备」和「快速开始」。后续片段默认位于异步函数内，并已持有 agent、session 和 cwd；代码示例相互独立，不要求按页面顺序执行。需要登录或真实模型的例子会调用你配置的原生 Agent。


### 这份指南覆盖什么

覆盖当前 SDK 的启动、安装、会话、多轮、恢复、流式事件、排队、steer、取消、compact、模型与 Provider、配置、结构化输入、MCP、审批、问题、认证、并发、清理和错误处理。API 索引列出语言绑定差异。

Rust 自行实现 ACP 客户端；Codex 走 app-server，Claude 通过官方 Claude Agent SDK 的 Node 桥，其余预设走原生 ACP。Node/Python 使用进程内原生扩展共用 Rust 核心。SDK 没有 HTTP 网关、分布式调度或业务任务数据库。


<a id="install"></a>
## 安装与准备

安装 SDK、准备 Agent 运行时、使用已有登录，是三个不同步骤。

### 环境要求

| 用途 | 要求 |
| --- | --- |
| Rust 源码构建 | Rust 1.88+，Tokio 1 |
| Node / TypeScript | Node 22.19+；源码构建还需要 Rust；声明使用 TypeScript 5.2+ |
| Python | CPython 3.10+；源码构建需要 Rust 与 maturin；已有匹配 wheel 可直接安装 |
| 本地验收范围 | macOS ARM64；其他平台的 CI 配置不等于已在本机验收 |
| Agent | 可用原生登录或 Provider 凭据；Claude 桥还需要 Node.js |

> Rust crate 是 acp-rs，npm 包是 @jack4a/acp-ts，Python 发行包是 acp-local-py；Rust 导入名是 acp_rs，Python 导入名是 acp_py。cargo add 引入 Rust 库；cargo install 安装可选 agent-acp 准备工具。npm 包是可 import 的 SDK，不是 Rust CLI 下载器。


### 安装已发布版本

| 语言 | 当前可用版本 | 代码导入名 |
| --- | --- | --- |
| Rust | acp-rs 0.1.0 · crates.io | acp_rs |
| Python | acp-local-py 0.2.0 · PyPI | acp_py |
| Node / TypeScript | @jack4a/acp-ts · npm 尚未发布 | @jack4a/acp-ts（源码构建） |

**复制安装命令 · Rust**

```bash
# 终端命令：在 Rust 业务项目中执行
cargo add acp-rs@0.1.0
cargo add tokio@1 --features macros,rt-multi-thread
```

**复制安装命令 · Node / TypeScript**

```javascript
# npm 尚未发布，先从源码构建
# 需要 Rust 1.88+ 和 Node.js 22.19+
git clone https://github.com/Jack4A/acp-ts.git
cd acp-ts
npm ci --ignore-scripts
npm run build

# 再在业务项目中安装本地包
cd /path/to/your-app
npm install /path/to/acp-ts
```

**复制安装命令 · Python**

```python
# CPython 3.10+
python3 -m venv .venv
source .venv/bin/activate
python -m pip install acp-local-py==0.2.0

# 验证安装（应输出 0.2.0）
python -c "import acp_py; print(acp_py.__version__)"
```

> 升级 Python 0.1.0 时，请将所有 from acp_rs import ... 改为 from acp_py import ...。0.2.0 已移除旧导入，不安装兼容别名。Rust 代码不受影响，仍用 use acp_rs::Agent。


### 从源码安装

**在业务项目中引入 · Rust**

```bash
# 终端命令，在你的业务项目目录执行
cargo add acp-rs --path /path/to/acp-rs
cargo add tokio@1 --features macros,rt-multi-thread
```

**在业务项目中引入 · Node / TypeScript**

```bash
# 先在 SDK 源码目录构建
cd /path/to/acp-ts
npm ci --ignore-scripts
npm run build

# 再进入业务项目
cd /path/to/your-app
npm install /path/to/acp-ts
```

**在业务项目中引入 · Python**

```bash
# 在你的业务项目目录创建环境
python3.12 -m venv .venv
source .venv/bin/activate
python -m pip install /path/to/acp-py
```

> 这里的 /path/to/acp-rs、/path/to/acp-ts、/path/to/acp-py 分别是对应仓库的 checkout。代码与原生 .node / .so 必须同版；修改绑定后重新构建并安装。


### 准备或离线检查运行时

**显式准备 · Rust**

```rust
use acp_rs::AgentKind;
for kind in AgentKind::ALL {
    println!("{} {}", kind.id(), kind.name());
}
let installed = AgentKind::Codex.install().await?;
println!("{}", installed.version);
let prepared = Agent::codex().prepare().await?;
let connection = prepared.offline(true).spawn().await?;
connection.shutdown().await?;
```

**显式准备 · Node / TypeScript**

```javascript
console.table(Agent.available());
const installed = await Agent.install("codex");
console.log(installed.version);
const connection = await Agent.codex({ offline: true });
await connection.shutdown();
```

**显式准备 · Python**

```python
print(Agent.available())
installed = await Agent.install("codex")
print(installed["version"])
async with await Agent.codex(offline=True):
    pass
```

启动预设时先使用已有可执行文件，缺少时准备固定版本的运行时。offline 只允许已有程序或缓存，缺少时明确报错。安装不会替你完成账号登录。

```bash
./install.sh
# 或明确选择，不弹交互菜单
./install.sh codex claude opencode
agent-acp setup opencode --offline
```


<a id="quickstart"></a>
## 快速开始

可作为应用入口的完整示例：启动、两轮对话、实时输出、清理。

### 完整示例

**保存后运行 · Rust**

```rust
use acp_rs::Agent;

#[tokio::main]
async fn main() -> acp_rs::Result<()> {
    let agent = Agent::codex().spawn().await?;
    let cwd = std::env::current_dir().unwrap();
    let work = async {
        let session = agent.session(&cwd).await?;
        println!("session_id={}", session.id());
        println!("{}", session.prompt("解释这个项目").await?.text);
        println!("{}", session.prompt("重点说说错误处理").await?.text);
        let mut turn = session.start("列出三个改进建议").await?;
        while let Some(event) = turn.next_event().await? {
            if let Some(text) = event.text() { print!("{text}"); }
        }
        println!("{:?}", turn.result().await?);
        Ok::<(), acp_rs::Error>(())
    }.await;
    let cleanup = agent.shutdown().await;
    work?;
    cleanup
}
```

**保存后运行 · Node / TypeScript**

```javascript
import { Agent } from "@jack4a/acp-ts";

const agent = await Agent.codex();
try {
  const session = await agent.session(process.cwd());
  console.log("session_id=", session.id);
  console.log((await session.prompt("解释这个项目")).text);
  console.log((await session.prompt("重点说说错误处理")).text);
  const turn = await session.start("列出三个改进建议");
  for await (const event of turn) {
    if (event.text) process.stdout.write(event.text);
  }
  console.log(await turn.result());
} finally {
  await agent.shutdown();
}
```

**保存后运行 · Python**

```python
import asyncio
from acp_py import Agent

async def main():
    async with await Agent.codex() as agent:
        session = await agent.session()
        print("session_id=", session.id)
        print((await session.prompt("解释这个项目")).text)
        print((await session.prompt("重点说说错误处理")).text)
        async with await session.start("列出三个改进建议") as turn:
            async for event in turn:
                if event.text:
                    print(event.text, end="", flush=True)
            print(await turn.result())

asyncio.run(main())
```


### 运行与替换 Agent

```bash
# Rust：src/main.rs
cargo run
# Node：main.mjs
node main.mjs
# Python：main.py（已激活安装 SDK 的环境）
python main.py
```

将 codex 换成 claude 或 opencode 可使用相同的会话接口。其他预设见「选择 Agent」。没有默认任务 token 或轮数限制；应用负责自己的业务超时与成本策略。


<a id="agents"></a>
## 选择与启动 Agent

使用预设，或连接已有的 ACP stdio 程序。

### 八种内置预设

**按名称启动 · Rust**

```rust
use acp_rs::AgentKind;
let selected: AgentKind = "opencode".parse()?;
let connection = selected.builder().spawn().await?;
println!("{:?}", connection.info());
connection.shutdown().await?;
```

**按名称启动 · Node / TypeScript**

```javascript
const connection = await Agent.spawn({ agent: "opencode" });
console.log(connection.info);
await connection.shutdown();
```

**按名称启动 · Python**

```python
async with await Agent.spawn(agent="opencode") as connection:
    print(connection.info)
```

| 预设 | 连接路径 | 本仓库记录的验收范围 |
| --- | --- | --- |
| codex | 原生 app-server | 多轮 / 恢复 / 事件 / 权限 / 取消 / compact / steer |
| claude | 官方 Claude Agent SDK + Node 桥 | 多轮 / 恢复 / 事件 / 权限 / 取消 / compact / steer |
| opencode | 原生 ACP | 多轮 / 恢复 / 事件 / 权限 / 取消 / compact；固定验收版不支持 steer |
| gemini · qwen · kimi · copilot · cursor | 原生 ACP 预设 | 安装 / 握手记录；不能当作所有真实模型流程已验收 |

每个名称都有同名工厂：Rust Agent::claude()，Node Agent.claude()，Python await Agent.claude()。能力以实际握手为准，第三方新版本不自动继承旧验收结论。


### 自定义命令、参数和环境

**连接自己的 ACP 程序 · Rust**

```rust
let connection = Agent::command("my-agent")
    .args(["acp", "--profile", "dev"])
    .env("LOG_LEVEL", "info")
    .spawn().await?;
connection.shutdown().await?;
```

**连接自己的 ACP 程序 · Node / TypeScript**

```javascript
const connection = await Agent.command("my-agent", {
  args: ["acp", "--profile", "dev"],
  env: { LOG_LEVEL: "info" },
});
await connection.shutdown();
```

**连接自己的 ACP 程序 · Python**

```python
async with await Agent.command(
    "my-agent", args=["acp", "--profile", "dev"],
    env={"LOG_LEVEL": "info"},
):
    pass
```

程序与参数分开传入，不走 shell。环境只影响该子进程。自定义 command 不自动安装程序，也不把任意 CLI 的文本输出自动转换成 ACP。


### 指定已有原生 CLI

**保留预设的启动协议 · Rust**

```rust
let connection = Agent::opencode()
    .executable("/opt/bin/opencode")
    .offline(true).spawn().await?;
connection.shutdown().await?;
```

**保留预设的启动协议 · Node / TypeScript**

```javascript
const connection = await Agent.opencode({
  executable: "/opt/bin/opencode", offline: true,
});
await connection.shutdown();
```

**保留预设的启动协议 · Python**

```python
async with await Agent.opencode(
    executable="/opt/bin/opencode", offline=True,
):
    pass
```

> 指定 Codex/Claude 原生可执行文件时使用对应预设的 executable，而不是 Agent.command；两者的原生协议不同。


<a id="sessions"></a>
## 多轮对话与会话参数

同一 Session 保留上下文；不同 Session 相互隔离。

### 连续对话

**同一原生会话 · Rust**

```rust
session.prompt("记住代号 BLUE-42").await?;
println!("{}", session.prompt("代号是什么？").await?.text);
println!("{}", session.id());
```

**同一原生会话 · Node / TypeScript**

```javascript
await session.prompt("记住代号 BLUE-42");
console.log((await session.prompt("代号是什么？")).text);
console.log(session.id);
```

**同一原生会话 · Python**

```python
await session.prompt("记住代号 BLUE-42")
print((await session.prompt("代号是什么？")).text)
print(session.id)
```


### 新建时设置工作目录与队列容量

**SessionOptions · Rust**

```rust
use acp_rs::SessionOptions;
let mut options = SessionOptions::new(cwd);
options.queue_capacity = 8;
let scoped = agent.session_with(options).await?;
println!("{}", scoped.id());
```

**SessionOptions · Node / TypeScript**

```javascript
const scoped = await agent.session({ cwd, queueCapacity: 8 });
console.log(scoped.id);
```

**SessionOptions · Python**

```python
scoped = await agent.session(cwd, queue_capacity=8)
print(scoped.id)
```

默认 FIFO 容量是 32。cwd 传项目根目录，不是 SDK 安装目录。构造器上的模型/模式默认值只作用于新会话；恢复时保留 Agent 的真实配置，除非显式选择。


### 读取完整结果

**正文和原生 stop reason · Rust**

```rust
let reply = session.prompt("给出检查清单").await?;
println!("{}", reply.text);
println!("{:?}", reply.response.stop_reason);
```

**正文和原生 stop reason · Node / TypeScript**

```javascript
const reply = await session.prompt("给出检查清单");
console.log(reply.text, reply.stopReason, reply.response);
```

**正文和原生 stop reason · Python**

```python
reply = await session.prompt("给出检查清单")
print(reply.text, reply.stop_reason, reply.response)
```

prompt 自动收集正文，不把思考或工具输出拼进答案。需要实时 UI 时改用 start；同一 Session 忙时再次 start/prompt 返回 Busy，要排队请显式使用 enqueue。


<a id="resume"></a>
## 保存 ID 与恢复会话

resume 使用 Agent 的原生 Session / Thread ID。

### 保存与重新恢复

**跨连接恢复 · Rust**

```rust
let id = session.id().to_string();
std::fs::write("session-id.txt", &id).map_err(|e| acp_rs::Error::Io(e.to_string()))?;
agent.shutdown().await?;
let restarted = Agent::codex().spawn().await?;
let saved = std::fs::read_to_string("session-id.txt").map_err(|e| acp_rs::Error::Io(e.to_string()))?;
let restored = restarted.resume(saved.trim(), cwd).await?;
println!("{}", restored.prompt("继续刚才的工作").await?.text);
restarted.shutdown().await?;
```

**跨连接恢复 · Node / TypeScript**

```javascript
const { writeFile, readFile } = await import("node:fs/promises");
await writeFile("session-id.txt", session.id);
await agent.shutdown();
const restarted = await Agent.codex();
try {
  const id = (await readFile("session-id.txt", "utf8")).trim();
  const restored = await restarted.resume(id, cwd);
  console.log((await restored.prompt("继续刚才的工作")).text);
} finally { await restarted.shutdown(); }
```

**跨连接恢复 · Python**

```python
from pathlib import Path
Path("session-id.txt").write_text(session.id)
await agent.shutdown()
async with await Agent.codex() as restarted:
    saved = Path("session-id.txt").read_text().strip()
    restored = await restarted.resume(saved, cwd)
    print((await restored.prompt("继续刚才的工作")).text)
```

> 沿用相同 Agent、账号/profile、Provider 定义及工作区。不存在的 ID 会报错；SDK 不重发全部历史冒充恢复。队列、未完成工具进程和应用 UI 状态不会自动持久化。


### 列出原生会话

**分页发现 · Rust**

```rust
let page = agent.list_sessions(Some(cwd.to_path_buf()), None).await?;
println!("{page:?}");
```

**分页发现 · Node / TypeScript**

```javascript
const page = await agent.listSessions({ cwd });
console.log(page.sessions, page.nextCursor);
```

**分页发现 · Python**

```python
page = await agent.list_sessions(cwd=cwd)
print(page.get("sessions"), page.get("nextCursor"))
```

调用前检查 capabilities.list。部分原生驱动没有 list 能力；Claude 当前驱动没有广告 load/list。


### Rust：恢复时展示历史

**仅 Rust 暴露回放回调 · Rust**

```rust
let id = session.id().to_string();
agent.shutdown().await?;
// 不要同时为同一 ID 保留另一个写控制器。
// 在重启后的连接中执行：
let restarted = Agent::codex().spawn().await?;
let restored = restarted.resume_with(id, cwd, |notification| {
    println!("history: {notification:?}");
}).await?;
println!("{}", restored.id());
restarted.shutdown().await?;
```

**仅 Rust 暴露回放回调 · Node / TypeScript**

```javascript
// JS 当前不暴露 resume_with 历史回放回调。
console.log(agent.capabilities.history);
// resume 恢复原生上下文；它不返回一份 JS 历史数组。
```

**仅 Rust 暴露回放回调 · Python**

```python
# Python 当前不暴露 resume_with 历史回放回调。
print(agent.capabilities["history"])
# resume 恢复原生上下文，不返回 Python 历史数组。
```

resume_with 依赖原生 load 能力；未提供该能力时 Unsupported。跨进程同时写同一原生 ID 的互斥由应用负责。


<a id="streaming"></a>
## 实时事件与工具输出

显示正文、思考、工具、计划、usage 和准确的结束状态。

### 消费一轮事件

**流式正文与原生更新 · Rust**

```rust
let mut turn = session.start("检查项目并汇报进度").await?;
while let Some(event) = turn.next_event().await? {
    if let Some(text) = event.text() { print!("{text}"); }
    if let Some(tool) = event.tool_call() { println!("tool: {tool:?}"); }
    if let Some(update) = event.tool_update() { println!("tool update: {update:?}"); }
}
println!("{:?}", turn.result().await?);
```

**流式正文与原生更新 · Node / TypeScript**

```javascript
const turn = await session.start("检查项目并汇报进度");
for await (const event of turn) {
  if (event.text) process.stdout.write(event.text);
  if (event.update) console.log(event.update.sessionUpdate, event.update);
}
console.log(await turn.result());
```

**流式正文与原生更新 · Python**

```python
async with await session.start("检查项目并汇报进度") as turn:
    async for event in turn:
        if event.text:
            print(event.text, end="", flush=True)
        if event.update:
            print(event.update["sessionUpdate"], event.update)
    print(await turn.result())
```


### 工具 Hook 与调用历史

在启动 Agent 前注册工具观察回调。多个回调按注册顺序运行。Rust 的 ToolHooks::on、Node 的 ToolHooks.on 和 Python 的 Hooks.on 支持按工具名筛选。Rust 用 AgentBuilder::tool_hooks 挂载注册表。Rust 和 Node 调用 on 返回的函数即可取消订阅，Python 使用 hooks.remove(handler)。历史收集按轮开启，按工具调用首次出现的顺序返回。只想收集历史时可以省略回调。

输入过滤器 before_prompt（Node 为 beforePrompt）在启动、入队、执行斜杠命令和 steer 前接收内容块。排队输入只过滤一次。Rust 返回 Ok(blocks) 放行，返回 Err(Error::PromptRejected) 拒绝。Python 和 Node 可以返回修改后的文本或内容块，分别用 None 和 null 拒绝。只注册输入过滤器不会启动工具回调队列。

每轮默认最多跟踪 1024 个工具 ID，字段累计预算为 4 MiB。Rust 使用 tool_limits，Python 使用 max_tool_calls 和 max_tool_bytes，Node 使用 maxToolCalls 和 maxToolBytes。skipped_updates（Node 为 skippedUpdates）统计超出 ID 上限的通知，truncated 表示字段因字节预算不足被省略。开启 redact_tools（Node 为 redactTools）后，观察回调和历史会隐藏标题、参数、输出和内容。显式工具名、ID 和原始 ACP 事件仍然可见。

**观察工具完成事件并读取本轮历史 · Rust**

```rust
let agent = Agent::codex().tool_hook_limits(1000, 64)?.on_tool(|event| async move {
    if let acp_rs::ToolEvent::Finished(tool) = event {
        println!("{:?} {:?}", tool.name, tool.status);
    }
}).spawn().await?;
let session = agent.session(cwd).await?;
let reply = session.prompt_with_tools("读取 README.md").await?;
println!("{} {:?}", reply.tool_calls.len(), reply.hook_stats);
agent.shutdown().await?;
```

**观察工具完成事件并读取本轮历史 · Node / TypeScript**

```javascript
const client = await Agent.codex({
  hookTimeoutMs: 1000, hookCapacity: 64,
  hooks: { toolFinished(tool) { console.log(tool.name, tool.status); } }
});
try {
  const chat = await client.session(cwd);
  const reply = await chat.prompt("读取 README.md", { collectTools: true });
  console.log(reply.toolCalls.length, reply.hookStats);
} finally {
  await client.shutdown();
}
```

**观察工具完成事件并读取本轮历史 · Python**

```python
from acp_py import Hooks, ToolRecord
hooks = Hooks()

@hooks.tool_finished
def finished(tool: ToolRecord) -> None:
    print(tool.name, tool.status)

async with await Agent.codex(hooks=hooks, hook_timeout_ms=1000, hook_capacity=64) as client:
    chat = await client.session(cwd)
    reply = await chat.prompt("读取 README.md", collect_tools=True)
    print(len(reply.tool_calls), reply.hook_stats)
```

每轮队列默认可容纳 256 个事件，每次回调默认超时 5000 毫秒。结束后剩余回调共享一次超时预算。dropped 统计队列满或等待结束时未分发的事件，timed_out（Node 为 timedOut）统计超时回调，failed 统计回调报错。Rust 可用 on_tool_fallible 返回错误。即使关闭历史收集，也能读取本轮统计。流式调用请在 result 完成后读取 Rust turn.control().hook_stats()、Python turn.hook_stats 或 Node turn.hookStats。

开始事件对应 Rust ToolEvent::Started、Node toolStarted 和 Python @hooks.tool_started。只收到结束更新时，SDK 不补发开始事件，耗时为空。name 优先使用 Agent 上报的工具名，缺失时使用显示标题 title。更新省略字段或传 null 时保留已有值，content 传 [] 时清空内容。Rust 原始 ToolCallUpdate.content 现为 Option<Vec<Value>>，需要切片时使用 update.content.as_deref().unwrap_or_default()。

> 观察回调只接收 Agent 上报的调用，队列满或超时可能丢失事件。需要回应权限请求时，请使用权限审批接口。


### 执行前决策与执行后结果替换

源码版支持 Claude Code 及显式协商 toolHooks v1 的 ACP Agent。启用这些回调时，外部 Claude CLI 需为 2.1.322 或更新版本。没有指定或找到本地 CLI 时使用官方 SDK 自带的版本。Codex 等只提供事件或审批请求的适配器不支持这项扩展，注册后启动会报 Unsupported。

每个阶段注册一个决策回调。before_tool（Node 为 beforeTool）可返回 continue、deny 或 replace_input，替换时要提供完整参数。继续执行和改写参数都保留原生审批。after_tool（Node 为 afterTool）在工具成功后运行，可返回 continue 或 replace_output。替换值应保持原工具结果的结构，只改变发给模型的结果，无法撤销已发生的操作。

**拒绝 Edit、修改指定 Read 路径并替换文本内容 · Rust**

```rust
use acp_rs::{BeforeToolDecision, AfterToolDecision};

let agent = Agent::claude()
    .before_tool(|mut t| async move {
        if t.name == "Edit" {
            return Ok(BeforeToolDecision::Deny { reason: "Editing disabled".into() });
        }
        if t.name == "Read" && t.input.get("file_path").and_then(|v| v.as_str()) == Some("draft.txt") {
            t.input.insert("file_path".into(), "public.txt".into());
            return Ok(BeforeToolDecision::ReplaceInput { input: t.input });
        }
        Ok(BeforeToolDecision::Continue)
    })
    .after_tool(|mut t| async move {
        if t.name == "Read" && t.output["file"]["content"].is_string() {
            t.output["file"]["content"] = "[hidden]".into();
            return Ok(AfterToolDecision::ReplaceOutput { output: t.output });
        }
        Ok(AfterToolDecision::Continue)
    })
    .spawn().await?;
agent.shutdown().await?;
```

**拒绝 Edit、修改指定 Read 路径并替换文本内容 · Node / TypeScript**

```javascript
const client = await Agent.claude({
  hooks: {
    beforeTool({ name, input }) {
      if (name === 'Edit') return { action: 'deny', reason: 'Editing disabled' };
      if (name === 'Read' && input.file_path === 'draft.txt') {
        return { action: 'replace_input', input: { ...input, file_path: 'public.txt' } };
      }
      return { action: 'continue' };
    },
    afterTool({ name, output }) {
      const result = output as { file?: { content?: string } } | null;
      if (name === 'Read' && typeof result?.file?.content === 'string') {
        return { action: 'replace_output', output: {
          ...result, file: { ...result.file, content: '[hidden]' }
        } };
      }
      return { action: 'continue' };
    }
  }
});
await client.shutdown();
```

**拒绝 Edit、修改指定 Read 路径并替换文本内容 · Python**

```python
from acp_py import Hooks, ToolRequest, BeforeToolDecision, AfterToolDecision

hooks = Hooks()

@hooks.before_tool
def before(tool: ToolRequest) -> BeforeToolDecision:
    if tool.name == "Edit":
        return {"action": "deny", "reason": "Editing disabled"}
    if tool.name == "Read" and tool.input.get("file_path") == "draft.txt":
        return {"action": "replace_input", "input": {**tool.input, "file_path": "public.txt"}}
    return {"action": "continue"}

@hooks.after_tool
def after(tool: ToolRequest) -> AfterToolDecision:
    if tool.name == "Read" and isinstance(tool.output, dict):
        file = tool.output.get("file")
        if isinstance(file, dict) and isinstance(file.get("content"), str):
            file["content"] = "[hidden]"
            return {"action": "replace_output", "output": tool.output}
    return {"action": "continue"}

async with await Agent.claude(hooks=hooks) as client:
    print(client.capabilities["toolInterception"])
```

> 决策回调需要真实输入和输出，不受观察历史的脱敏和字节预算影响。回调超时默认 5000 毫秒，连接上的并发请求上限使用 hookCapacity。执行前异常、超时或无效返回会拒绝调用，执行后失败会使 Claude 当前轮报错。取消后会忽略迟到的结果，已在宿主运行的代码可能继续执行。请勿把应用级 Hook 作为安全沙箱。


### 流式和排队调用的工具历史

**等待完成后读取历史快照 · Rust**

```rust
let turn = session.start_with_tools("读取 README.md").await?;
let queued = session.enqueue_with_tools("总结内容").await?;
turn.result().await?;
queued.result().await?;
println!("{:?}", turn.control().tool_calls());
```

**等待完成后读取历史快照 · Node / TypeScript**

```javascript
const turn = await session.start("读取 README.md", { collectTools: true });
const queued = await session.enqueue("总结内容", { collectTools: true });
await turn.result();
await queued.result();
console.log(turn.toolCalls);
```

**等待完成后读取历史快照 · Python**

```python
turn = await session.start("读取 README.md", collect_tools=True)
queued = await session.enqueue("总结内容", collect_tools=True)
await turn.result()
await queued.result()
print(turn.tool_calls)
```

默认关闭收集。读取历史会复制当前快照，大结果建议等本轮完成后再读取。Python 可用 Hooks(run_sync_in_thread=True) 将线程安全的同步回调交给线程池，异步回调仍在事件循环内执行。超时无法终止已运行的线程。Node 可用 workerHook(moduleURL) 在工作线程中调用模块默认导出的观察函数。


### 事件字段

| 字段 / 类型 | 含义 |
| --- | --- |
| sessionId / session_id | 原生会话 ID |
| turnId / turn_id | SDK 本地轮次 ID；不能代替 resume 的 ID |
| sequence | 会话递增序号，可用于 UI 去重和排序 |
| text / thought / update | 正文、思考、完整原生通知；思考只在 Agent 提供时出现 |
| queued / submitted | 本地队列 / 已提交；不代表模型已开始推理 |
| interaction / steer / finished | 交互变化 / 已确认注入 / 终止结果或错误 |

> 保持持续消费。每个订阅 256 条；落后时明确报 Lagged，不能将不完整正文作为完整答案。Node/Python 内部最多批量转移 64 条已就绪事件，公开接口仍逐条交付。


### Rust 事件辅助方法与快照

**观察更细的进度 · Rust**

```rust
let mut turn = session.start("分析架构并列计划").await?;
while let Some(event) = turn.next_event().await? {
    println!("id={:?}, thought={:?}", event.message_id(), event.thought());
    println!("plan={:?}, usage={:?}", event.plan(), event.usage());
    println!("compact={:?}, summary={:?}", event.compaction(), event.compaction_summary());
    println!("notice={:?}, interaction={:?}", event.notice(), event.interaction());
    if let Some(raw) = event.native() { println!("{raw:?}"); }
}
turn.result().await?;
```

**观察更细的进度 · Node / TypeScript**

```javascript
console.log(session.plan, session.usage, session.commands);
console.log(session.state, session.pendingInteractions);
// 工具、messageId、compact、notice 等载荷从 event.update 读取。
```

**观察更细的进度 · Python**

```python
print(session.plan, session.usage, session.commands)
print(session.state, session.pending_interactions)
# 工具、messageId、compact、notice 等载荷从 event.update 读取。
```


### Rust：读取已就绪事件

**无等待轮询与会话级订阅 · Rust**

```rust
let mut turn = session.start("给出建议").await?;
if let Some(event) = turn.try_next_event()? { println!("{event:?}"); }
// None 可能只是暂时没有事件；继续用异步读取，避免忙轮询。
while let Some(event) = turn.next_event().await? { println!("{event:?}"); }
turn.result().await?;
// 会话级订阅可观察轮次之外的通知：
let mut updates = session.events();
// 在自己的异步任务中使用 updates.next().await?。
let _ = &mut updates;
```

**无等待轮询与会话级订阅 · Node / TypeScript**

```javascript
// JS 提供 Turn 事件和 Session 快照，不提供会话级事件订阅。
console.log(session.state);
```

**无等待轮询与会话级订阅 · Python**

```python
# Python 提供 Turn 事件和 Session 快照，不提供会话级事件订阅。
print(session.state)
```


<a id="queue"></a>
## 排队执行后续输入

一段会话，一轮工作；enqueue 明确安排下一轮。

### 边执行边排队

**消费两轮完整事件 · Rust**

```rust
let mut current = session.start("先分析现有实现").await?;
let mut next = session.enqueue("再给出改造步骤").await?;
println!("queue: {:?}", session.queue());
while let Some(e) = current.next_event().await? { if let Some(t) = e.text() { print!("{t}"); } }
println!("{:?}", current.result().await?);
while let Some(e) = next.next_event().await? { if let Some(t) = e.text() { print!("{t}"); } }
println!("{:?}", next.result().await?);
```

**消费两轮完整事件 · Node / TypeScript**

```javascript
const current = await session.start("先分析现有实现");
const next = await session.enqueue("再给出改造步骤");
console.log(session.queue);
for (const turn of [current, next]) {
  for await (const event of turn) if (event.text) process.stdout.write(event.text);
  console.log(await turn.result());
}
```

**消费两轮完整事件 · Python**

```python
current = await session.start("先分析现有实现")
next_turn = await session.enqueue("再给出改造步骤")
print(session.queue)
for turn in (current, next_turn):
    async for event in turn:
        if event.text:
            print(event.text, end="", flush=True)
    print(await turn.result())
```

> 后续只在前一轮正常 end_turn 且未取消时推进。取消、错误、断连或其他 stop reason 会将后续标记为 NotStarted。队列是 SDK 本地内存，不是持久化任务系统。


### 撤回某项与清空队列

**保留当前工作，移除排队输入 · Rust**

```rust
let queued = session.enqueue("稍后执行的要求").await?;
queued.cancel().await?;
println!("{:?}", queued.result().await?);
session.clear_queue().await;
```

**保留当前工作，移除排队输入 · Node / TypeScript**

```javascript
const queued = await session.enqueue("稍后执行的要求");
await queued.cancel();
console.log(await queued.result());
await session.clearQueue();
```

**保留当前工作，移除排队输入 · Python**

```python
queued = await session.enqueue("稍后执行的要求")
await queued.cancel()
print(await queued.result())
await session.clear_queue()
```

若会话空闲，enqueue 可以立即开始；撤回与开始也存在竞争，最终状态以 result 为准。需要保证先排队时，先启动一轮尚未完成的工作。队列满返回 QueueFull。


<a id="steer"></a>
## 运行中追加要求

steer 针对正在运行的这一轮，不创建下一轮。

### 按协商能力注入

**保持一个事件消费者 · Rust**

```rust
let mut turn = session.start("检查项目").await?;
if agent.capabilities().steer && !turn.is_finished() {
    turn.steer("重点检查错误处理，不修改文件").await?;
}
while let Some(e) = turn.next_event().await? { if let Some(t) = e.text() { print!("{t}"); } }
println!("{:?}", turn.result().await?);
```

**保持一个事件消费者 · Node / TypeScript**

```javascript
const turn = await session.start("检查项目");
if (agent.capabilities.steer) {
  await turn.steer("重点检查错误处理，不修改文件");
}
for await (const e of turn) if (e.text) process.stdout.write(e.text);
console.log(await turn.result());
```

**保持一个事件消费者 · Python**

```python
async with await session.start("检查项目") as turn:
    if agent.capabilities["steer"]:
        await turn.steer("重点检查错误处理，不修改文件")
    async for event in turn:
        if event.text:
            print(event.text, end="", flush=True)
    print(await turn.result())
```

> 能力检查与调用之间可能已经结束，仍要处理 NoActiveTurn。固定验收版 Codex/Claude 支持 steer，OpenCode 未广告。SDK 不把不支持的 steer 偷换成取消或排队。


### 等待权限时追加

同样调用 turn.steer。Claude 路径在运行中采用官方 SDK 的 now，等待交互时采用 later；权限仍由审批回调解决。steer 不等于批准工具，也不解除等待。事件读取与权限 UI 可在不同异步任务中进行；不要在同一 Turn 上启动多个事件消费者。


<a id="cancel"></a>
## 取消、超时与提前退出

取消是控制请求，最终结果才是本轮结束的证据。

### 取消指定 Turn

**等待原生结果 · Rust**

```rust
let turn = session.start("执行一次检查").await?;
turn.cancel().await?;
println!("{:?}", turn.result().await?);
// 取消所有当前 / 排队工作：
session.cancel_all().await?;
```

**等待原生结果 · Node / TypeScript**

```javascript
const turn = await session.start("执行一次检查");
await turn.cancel();
console.log(await turn.result());
await session.cancelAll();
```

**等待原生结果 · Python**

```python
turn = await session.start("执行一次检查")
await turn.cancel()
print(await turn.result())
await session.cancel_all()
```

旧 Turn 的 cancel 不会错误地取消后续 Turn。正常完成与取消可能竞争，必须检查返回的原生 stop reason。Session.cancel 取消当前轮；cancel_all 也清理排队输入。


### 应用自定义超时

**超时后显式取消并结算 · Rust**

```rust
let turn = session.start("执行检查").await?;
match tokio::time::timeout(std::time::Duration::from_secs(30), turn.result()).await {
    Ok(outcome) => { println!("{:?}", outcome?); }
    Err(_) => { turn.cancel().await?; println!("{:?}", turn.result().await?); }
}
// 若需要正文，另一个任务必须持续消费事件。
```

**超时后显式取消并结算 · Node / TypeScript**

```javascript
const turn = await session.start("执行检查");
const timer = setTimeout(() => { void turn.cancel().catch(console.error); }, 30_000);
try {
  for await (const e of turn) if (e.text) process.stdout.write(e.text);
  console.log(await turn.result());
} finally { clearTimeout(timer); }
```

**超时后显式取消并结算 · Python**

```python
import asyncio
try:
    # prompt 拥有它创建的 Turn；取消 Task 时会取消并清理该 Turn。
    reply = await asyncio.wait_for(session.prompt("执行检查"), timeout=30)
    print(reply.text)
except asyncio.TimeoutError:
    print("等待超时，prompt 已执行取消清理")
```

Rust result 等待者被丢弃不会自动取消任务；例子只观察结果，不消费正文，输出多时若还需要正文必须并行消费。Python 取消 next_event/result 只取消观察者；读取中的批次保存在 Turn 内，下次读取继续交付，已返回事件不重放。停止工作用 turn.cancel。


### 提前退出流

**明确清理 · Rust**

```rust
let mut turn = session.start("执行检查").await?;
if let Some(e) = turn.next_event().await? { println!("{e:?}"); }
turn.cancel().await?;
turn.result().await?;
```

**明确清理 · Node / TypeScript**

```javascript
const turn = await session.start("执行检查");
for await (const event of turn) {
  console.log(event);
  break; // JS iterator.return 会取消该轮并等待结果。
}
```

**明确清理 · Python**

```python
async with await session.start("执行检查") as turn:
    async for event in turn:
        print(event)
        break
# Python async for 自身不清理，async with 负责该 Turn 的清理。
```


<a id="compact"></a>
## Compact 与原生命令

使用 Agent 广告的原生命令，而不是 SDK 另造一段摘要。

### 手动压缩当前会话

**空闲时执行 compact · Rust**

```rust
println!("{:?}", session.commands());
let mut turn = session.compact().await?;
while let Some(e) = turn.next_event().await? { println!("{e:?}"); }
println!("{:?}", turn.result().await?);
println!("{}", session.prompt("继续刚才的工作").await?.text);
```

**空闲时执行 compact · Node / TypeScript**

```javascript
console.log(session.commands);
const turn = await session.compact();
for await (const event of turn) console.log(event);
console.log(await turn.result());
console.log((await session.prompt("继续刚才的工作")).text);
```

**空闲时执行 compact · Python**

```python
print(session.commands)
async with await session.compact() as turn:
    async for event in turn:
        print(event)
    print(await turn.result())
print((await session.prompt("继续刚才的工作")).text)
```

> 忙时 Busy；未广告 compact 时 Unsupported。结束响应只表示命令结束，是否实际压缩及效果要看原生更新或文本。自动压缩由 Agent 决定，SDK 不设置额外 token 阈值。


### 运行其他已广告命令

**先发现再选择 · Rust**

```rust
if let Some(commands) = session.commands() {
    if let Some(command) = commands.iter().find(|c| c.name == "status") {
        let mut turn = session.command(&command.name, "").await?;
        while let Some(e) = turn.next_event().await? { println!("{e:?}"); }
        turn.result().await?;
    }
}
```

**先发现再选择 · Node / TypeScript**

```javascript
const command = session.commands.find(c => c.name === "status");
if (command) {
  const turn = await session.command(command.name, "");
  for await (const event of turn) console.log(event);
  console.log(await turn.result());
}
```

**先发现再选择 · Python**

```python
command = next((c for c in session.commands if c["name"] == "status"), None)
if command:
    async with await session.command(command["name"], "") as turn:
        async for event in turn:
            print(event)
        print(await turn.result())
```


<a id="concurrency"></a>
## 多个 Session 并发

把互不依赖的工作放到不同上下文；不要并发写同一 Session。

### 同时处理两段对话

**按 ID 分流 · Rust**

```rust
let frontend = agent.session(cwd).await?;
let backend = agent.session(cwd).await?;
let (a, b) = tokio::join!(
    frontend.prompt("分析前端目录"),
    backend.prompt("分析后端目录")
);
println!("{}
{}", a?.text, b?.text);
```

**按 ID 分流 · Node / TypeScript**

```javascript
const frontend = await agent.session(cwd);
const backend = await agent.session(cwd);
const [a, b] = await Promise.all([
  frontend.prompt("分析前端目录"),
  backend.prompt("分析后端目录"),
]);
console.log(a.text, b.text);
```

**按 ID 分流 · Python**

```python
import asyncio
frontend = await agent.session(cwd)
backend = await agent.session(cwd)
a, b = await asyncio.gather(
    frontend.prompt("分析前端目录"),
    backend.prompt("分析后端目录"),
)
print(a.text, b.text)
```

Codex / OpenCode 的多个 Session 可共用 Agent 进程并按 ID 分流；Claude 每个 Session 使用独立原生 CLI，由共同 Node 桥管理。模型/provider 的实际并发限制仍生效。工作目录相同不等于文件写入隔离，需要应用安排不同 worktree 或锁。


<a id="models"></a>
## 查询与切换模型

使用 Agent 实际广告的 ID，不猜模型名。

### 发现可用模型和设置

**读取真实选择项 · Rust**

```rust
let models = session.models()?;
println!("current={} options={:?}", models.current, models.models);
println!("settings={:?}", session.settings());
let current = session.model()?;
session.set_model(current).await?;
```

**读取真实选择项 · Node / TypeScript**

```javascript
const models = session.models;
console.log(models.current, models.models);
console.log(session.settings);
await session.setModel(models.current);
```

**读取真实选择项 · Python**

```python
models = session.models
print(models.current, models.models)
print(session.settings)
await session.set_model(models.current)
```

示例重选当前模型以演示接口；实际切换时从 models.models 中选择用户要求的 ID。未知模型返回 UnknownModel；忙时配置可能 Busy。


### 新会话默认模型与恢复时显式模型

**恢复时不盲目覆盖原配置 · Rust**

```rust
use acp_rs::SessionOptions;
let model_id = session.model()?;
let options = SessionOptions::new(cwd).model(model_id);
// 新会话：
let selected = agent.session_with(options).await?;
println!("{}", selected.id());
// 恢复时可用 agent.resume_with_options(id, options)。
```

**恢复时不盲目覆盖原配置 · Node / TypeScript**

```javascript
const selected = await agent.session({ cwd, model: session.models.current });
console.log(selected.id);
// await restarted.resume(savedId, { cwd, model: selected.models.current });
```

**恢复时不盲目覆盖原配置 · Python**

```python
selected = await agent.session(cwd, model=session.models.current)
print(selected.id)
# await restarted.resume(saved_id, cwd, model=selected.models.current)
```


<a id="providers"></a>
## 新增模型与自定义 Provider

注册的是 Agent 使用的配置，SDK 不代理模型 HTTP 请求。

### 注册模型和端点

**Codex / Responses 示例 · Rust**

```rust
use acp_rs::{Model, Provider};
let connection = Agent::codex()
    .provider(Provider::responses("https://provider.example/v1").api_key_env("MY_PROVIDER_KEY"))
    .add_model(Model::new("my-model").name("My Model").context_window(128_000))
    .model("my-model").spawn().await?;
let selected = connection.session(cwd).await?;
println!("{:?}", selected.models()?);
connection.shutdown().await?;
```

**Codex / Responses 示例 · Node / TypeScript**

```javascript
const connection = await Agent.codex({
  models: [{ id: "my-model", name: "My Model", contextWindow: 128000 }],
  provider: { protocol: "responses", baseUrl: "https://provider.example/v1", apiKeyEnv: "MY_PROVIDER_KEY" },
  model: "my-model",
});
try { console.log((await connection.session(cwd)).models); }
finally { await connection.shutdown(); }
```

**Codex / Responses 示例 · Python**

```python
async with await Agent.codex(
    models=[{"id": "my-model", "name": "My Model", "context_window": 128000}],
    provider={"protocol": "responses", "base_url": "https://provider.example/v1", "api_key_env": "MY_PROVIDER_KEY"},
    model="my-model",
) as connection:
    print((await connection.session(cwd)).models)
```

> 示例域名与模型名是占位值，运行前替换并在应用环境中提供 MY_PROVIDER_KEY。api_key_env/apiKeyEnv 与直接 api_key/apiKey 二选一；不要将真实凭据写进示例或提交到仓库。


### 三个原生配置适配

| Agent | Provider 协议 | Rust 构造器 |
| --- | --- | --- |
| Codex | responses | Provider::responses(url) |
| Claude | messages | Provider::messages(url) |
| OpenCode | chat-completions | Provider::chat_completions(url) |

Node/Python 对应 provider.protocol。模型注册、自定义 Provider 便捷配置只为这三个 Agent 实现；其他预设返回 Unsupported。设置仅影响本次启动，不改用户的全局配置。


<a id="settings"></a>
## Thinking、Plan / Build 与批准模式

先检查 Session.settings，再选择真实提供的选项。

### 启动默认值

**Codex 示例 · Rust**

```rust
let connection = Agent::codex()
    .thinking_effort("high").mode("plan").approval_mode("ask")
    .spawn().await?;
println!("{:?}", connection.session(cwd).await?.settings());
connection.shutdown().await?;
```

**Codex 示例 · Node / TypeScript**

```javascript
const connection = await Agent.codex({
  thinkingEffort: "high", mode: "plan", approvalMode: "ask",
});
try { console.log((await connection.session(cwd)).settings); }
finally { await connection.shutdown(); }
```

**Codex 示例 · Python**

```python
async with await Agent.codex(
    thinking_effort="high", mode="plan", approval_mode="ask",
) as connection:
    print((await connection.session(cwd)).settings)
```


### 运行时修改

**空闲会话中选择 · Rust**

```rust
println!("{:?}", session.settings());
session.set_thinking_effort("high").await?;
session.set_mode("build").await?;
session.set_approval_mode("ask").await?;
// 明确需要原生完全授权模式时才选择：
// session.set_approval_mode("yolo").await?;
```

**空闲会话中选择 · Node / TypeScript**

```javascript
console.log(session.settings);
await session.setThinkingEffort("high");
await session.setMode("build");
await session.setApprovalMode("ask");
// await session.setApprovalMode("yolo");
```

**空闲会话中选择 · Python**

```python
print(session.settings)
await session.set_thinking_effort("high")
await session.set_mode("build")
await session.set_approval_mode("ask")
# await session.set_approval_mode("yolo")
```

| 快捷值 | 含义与限制 |
| --- | --- |
| ask | 映射到该 Agent 实际提供的审批模式，不承诺每次工具都弹窗 |
| auto | 原生自动模式，按真实选择项映射 |
| yolo | 原生完全授权模式，必须显式选择 |
| plan / build | 原生计划 / 执行模式；Claude 可能共用权限选择器 |
| thinking effort | 依赖 Agent 和模型广告的选项，未暴露时 Unsupported |

> OpenCode 当前配置适配的批准策略是启动时生效，不支持此运行时 setter。不能把 Plan 当作通用安全沙箱。


### 底层配置选择器

**使用真实 config ID · Rust**

```rust
if let Some(config) = session.config() { println!("{config:?}"); }
// 从 settings 取一个已知选择器，重选其当前值。
if let Some(setting) = session.settings().thinking_effort {
    session.set_config(setting.id, setting.current).await?;
}
```

**使用真实 config ID · Node / TypeScript**

```javascript
const selector = session.settings.thinkingEffort;
if (selector) await session.setConfig(selector.id, selector.current);
```

**使用真实 config ID · Python**

```python
selector = session.settings.thinking_effort
if selector:
    await session.set_config(selector.id, selector.current)
```


<a id="input"></a>
## 结构化输入与图片

正文以外的内容用标准 ACP content blocks 传递。

### 文本与图片

**保留原生字段 · Rust**

```rust
use acp_rs::schema::{ContentBlock, TextContent};
let blocks = vec![
    ContentBlock::Text(TextContent::new("解释这张图")),
    ContentBlock::Image(serde_json::json!({
        "data": "<BASE64_IMAGE>", "mimeType": "image/png"
    })),
];
let mut turn = session.start_blocks(blocks).await?;
while let Some(e) = turn.next_event().await? { println!("{e:?}"); }
turn.result().await?;
```

**保留原生字段 · Node / TypeScript**

```javascript
const turn = await session.start([
  { type: "text", text: "解释这张图" },
  { type: "image", data: "<BASE64_IMAGE>", mimeType: "image/png" },
]);
for await (const event of turn) console.log(event);
console.log(await turn.result());
```

**保留原生字段 · Python**

```python
async with await session.start([
    {"type": "text", "text": "解释这张图"},
    {"type": "image", "data": "<BASE64_IMAGE>", "mimeType": "image/png"},
]) as turn:
    async for event in turn:
        print(event)
    print(await turn.result())
```

> BASE64_IMAGE 必须替换为真实图片数据。能力与模型必须支持图片。Python SDK 配置使用 snake_case，但 ACP block、MCP、原生 update 内的字段保持 camelCase。


### 非流式、排队与低层回调

**结构化文本的其他入口 · Rust**

```rust
use acp_rs::schema::{ContentBlock, TextContent};
let response = session.prompt_blocks(vec![ContentBlock::Text(TextContent::new("解释项目"))]).await?;
println!("{:?}", response.stop_reason);
let response = session.prompt_with("给出建议", |notification| {
    println!("native: {notification:?}");
}).await?;
println!("{:?}", response.stop_reason);
// 排队结构化输入：session.enqueue_blocks(blocks).await?。
```

**结构化文本的其他入口 · Node / TypeScript**

```javascript
console.log(await session.prompt([{ type: "text", text: "解释项目" }]));
const queued = await session.enqueue([{ type: "text", text: "给出建议" }]);
for await (const e of queued) console.log(e);
console.log(await queued.result());
```

**结构化文本的其他入口 · Python**

```python
print(await session.prompt([{"type": "text", "text": "解释项目"}]))
queued = await session.enqueue([{"type": "text", "text": "给出建议"}])
async for event in queued:
    print(event)
print(await queued.result())
```

Rust prompt_blocks 返回原生 PromptResponse，不自动返回收集后的正文；要处理正文可用 start_blocks 或 prompt_with。JS/Python prompt 的 text 与结构化 block 都返回 Reply。


<a id="mcp"></a>
## MCP 与会话元数据

只向支持该注入路径的 Agent 传递。

### 为通用 ACP 会话注入

**stdio MCP server 示例 · Rust**

```rust
use acp_rs::SessionOptions;
let mut options = SessionOptions::new(cwd);
options.mcp_servers = vec![serde_json::json!({
    "name": "project-tools", "command": "my-mcp-server",
    "args": ["--stdio"], "env": []
})];
options.meta = Some(std::collections::BTreeMap::from([
    ("appTraceId".into(), serde_json::json!("example-trace")),
]));
let scoped = agent.session_with(options).await?;
println!("{}", scoped.id());
```

**stdio MCP server 示例 · Node / TypeScript**

```javascript
const scoped = await agent.session({
  cwd,
  mcpServers: [{ name: "project-tools", command: "my-mcp-server", args: ["--stdio"], env: [] }],
  meta: { appTraceId: "example-trace" },
});
console.log(scoped.id);
```

**stdio MCP server 示例 · Python**

```python
scoped = await agent.session(
    cwd,
    mcp_servers=[{"name": "project-tools", "command": "my-mcp-server", "args": ["--stdio"], "env": []}],
    meta={"appTraceId": "example-trace"},
)
print(scoped.id)
```

> 以上例子面向通用 ACP Agent，不代表 Codex 支持这套会话注入。Codex 原生驱动暂不支持 per-session MCP；Claude MCP 转交官方 SDK但真实 MCP 服务未验收，其私有 meta 注入不支持。可以沿用 Agent 自己的原生 MCP 配置。恢复时由调用方重新提供必要的 mcp/meta。


<a id="permissions"></a>
## 工具审批与等待用户

回调返回一次原生决定，SDK 负责请求与响应关联。

### 处理工具权限

**默认拒绝，可替换成应用 UI 的异步决定 · Rust**

```rust
use acp_rs::PermissionDecision;
let connection = Agent::codex().approval_mode("ask")
    .on_permission(|request| async move {
        println!("待审批: {:?}", request.tool_call);
        PermissionDecision::RejectOnce
    }).spawn().await?;
connection.shutdown().await?;
```

**默认拒绝，可替换成应用 UI 的异步决定 · Node / TypeScript**

```javascript
const connection = await Agent.codex({
  approvalMode: "ask",
  onPermission: async request => {
    console.log("待审批", request.toolCall, request.options);
    return false; // 替换为你自己的 UI 决定；true 本次允许。
  },
});
await connection.shutdown();
```

**默认拒绝，可替换成应用 UI 的异步决定 · Python**

```python
async def permission(request):
    print("待审批", request["toolCall"], request["options"])
    return False  # 替换为应用 UI 决定；True 本次允许。

async with await Agent.codex(approval_mode="ask", on_permission=permission):
    pass
```

| 返回值 | 含义 |
| --- | --- |
| Rust AllowOnce / JS true / Python True | 只允许本次请求 |
| Rust RejectOnce / JS false / Python False | 拒绝本次请求 |
| Rust Select(id) / JS {optionId} / Python {option_id} | 选择 Agent 实际广告的选项 |
| 未设置回调 | 默认拒绝收到的权限请求；不覆盖原生 CLI 的批准策略 |

在回调中 await 你自己的弹窗/消息应答即可。不要用阻塞函数卡住 Node/asyncio；Python 阻塞 IO 可交给 asyncio.to_thread。等待时 session.state 与 pending interactions 可用于界面恢复；其他 Session 继续执行。


### 选择原生选项

**只选择真实存在的允许一次选项 · Rust**

```rust
use acp_rs::PermissionDecision;
let connection = Agent::codex().on_permission(|request| async move {
    match request.options.iter().find(|o| o.kind == acp_rs::schema::PermissionOptionKind::AllowOnce) {
        Some(option) => PermissionDecision::Select(option.option_id.clone()),
        None => PermissionDecision::RejectOnce,
    }
}).spawn().await?;
connection.shutdown().await?;
```

**只选择真实存在的允许一次选项 · Node / TypeScript**

```javascript
const connection = await Agent.codex({ onPermission: async request => {
  const option = request.options.find(o => o.kind === "allow_once");
  return option ? { optionId: option.optionId } : false;
} });
await connection.shutdown();
```

**只选择真实存在的允许一次选项 · Python**

```python
async def permission(request):
    option = next((o for o in request["options"] if o["kind"] == "allow_once"), None)
    return {"option_id": option["optionId"]} if option else False

async with await Agent.codex(on_permission=permission):
    pass
```

> 该段示例会允许广告的 allow_once 选项，用于演示选项返回格式。不要把所有工具无条件允许作为默认产品策略。


<a id="questions"></a>
## 结构化问题与 URL 同意

审批和问题是两种交互，不把问题伪装成普通聊天文本。

### 回答原生 form 问题

**接受一份符合 requestedSchema 的内容 · Rust**

```rust
use acp_rs::schema::{CreateElicitationResponse, ElicitationAction};
let connection = Agent::claude().on_elicitation(|request| async move {
    println!("问题: {}", request.message);
    let mut answer = CreateElicitationResponse::new(ElicitationAction::Accept);
    answer.content = Some(serde_json::json!({"color": "blue"}));
    answer
}).spawn().await?;
connection.shutdown().await?;
```

**接受一份符合 requestedSchema 的内容 · Node / TypeScript**

```javascript
const connection = await Agent.claude({ onQuestion: async request => {
  console.log(request.message, request.requestedSchema);
  return { action: "accept", content: { color: "blue" } };
} });
await connection.shutdown();
```

**接受一份符合 requestedSchema 的内容 · Python**

```python
async def question(request):
    print(request["message"], request.get("requestedSchema"))
    return {"action": "accept", "content": {"color": "blue"}}

async with await Agent.claude(on_question=question):
    pass
```

color 只是示例；实际 UI 依据 requestedSchema 收集并验证字段。可返回 decline 或 cancel。SDK 不内置问题窗口。


### URL 交互需要明确开启

**展示 URL 后由应用决定 · Rust**

```rust
use acp_rs::schema::{CreateElicitationResponse, ElicitationAction};
let connection = Agent::claude().allow_url_elicitation(true)
    .on_elicitation(|request| async move {
        println!("请在应用 UI 查看请求: {request:?}");
        CreateElicitationResponse::new(ElicitationAction::Cancel)
    }).spawn().await?;
connection.shutdown().await?;
```

**展示 URL 后由应用决定 · Node / TypeScript**

```javascript
const connection = await Agent.claude({
  allowUrlElicitation: true,
  onQuestion: async request => {
    if (request.mode === "url") console.log(request.url);
    return { action: "cancel" };
  },
});
await connection.shutdown();
```

**展示 URL 后由应用决定 · Python**

```python
async def question(request):
    if request.get("mode") == "url":
        print(request.get("url"))
    return {"action": "cancel"}

async with await Agent.claude(allow_url_elicitation=True, on_question=question):
    pass
```

SDK 不自动打开浏览器；URL 同意和工作流完成是不同事件，应用需展示真实状态。晚到的应答不能批准已取消的工具。


<a id="interactions"></a>
## 统一应答与可观测状态

一套回调管理权限和问题，按本地交互 ID 恢复 UI。

### 统一处理器

**优先于分类型回调 · Rust**

```rust
use acp_rs::{InteractionKind, InteractionResponse, PermissionDecision};
use acp_rs::schema::{CreateElicitationResponse, ElicitationAction};
let connection = Agent::claude().on_interaction(|request| async move {
    println!("id={:?} session={:?} blocking={}", request.id, request.session_id, request.blocking);
    match &request.kind {
        InteractionKind::Permission(_) => InteractionResponse::Permission(PermissionDecision::RejectOnce),
        InteractionKind::Elicitation(_) => InteractionResponse::Elicitation(
            CreateElicitationResponse::new(ElicitationAction::Cancel)),
    }
}).spawn().await?;
connection.shutdown().await?;
```

**优先于分类型回调 · Node / TypeScript**

```javascript
const connection = await Agent.claude({ onInteraction: async item => {
  console.log(item.id, item.sessionId, item.turnId, item.blocking);
  return item.type === "permission" ? false : { action: "cancel" };
} });
await connection.shutdown();
```

**优先于分类型回调 · Python**

```python
async def interaction(item):
    print(item.id, item.session_id, item.turn_id, item.blocking)
    return False if item.type == "permission" else {"action": "cancel"}

async with await Agent.claude(on_interaction=interaction):
    pass
```


### 快照与 UI 恢复

**等待中与完成后的状态 · Rust**

```rust
println!("{:?}", session.state());
println!("{:?}", session.pending_interactions());
println!("{:?}", agent.pending_interactions());
let mut changes = session.interactions();
// 先订阅，再取快照，按 InteractionId 合并去重。
let snapshot = session.pending_interactions();
println!("{snapshot:?}");
// 在 UI 任务中使用 changes.next().await?，收到 Resolved 后关闭应答卡。
let _ = &mut changes;
```

**等待中与完成后的状态 · Node / TypeScript**

```javascript
console.log(session.state, session.pendingInteractions);
console.log(agent.pendingInteractions);
// Turn 事件中的 event.interaction 提供 requested / resolved / complete。
// JS 尚无独立 interactions() 订阅接口。
```

**等待中与完成后的状态 · Python**

```python
print(session.state, session.pending_interactions)
print(agent.pending_interactions)
# Turn 事件的 event.interaction 提供 requested / resolved / complete。
# Python 尚无独立 interactions() 订阅接口。
```

| 状态 | UI 应表达什么 |
| --- | --- |
| running / submitted | 任务进行中；不虚构工具执行进度 |
| waiting | 有阻塞的用户交互；展示 pending 卡片 |
| compacting / cancelling / updating | 原生压缩中 / 取消等待中 / 配置更新中 |
| resolved / expired / disconnected | 关闭或禁用旧应答卡，不重复授权 |
| finished / closed | 轮次已结算 / 连接或会话已关闭 |

交互 ID 只在当前连接中有效，不作为 ACP request ID 或跨进程持久化 ID。blocking=false 的问题不代表所有工具停下。


<a id="auth"></a>
## 认证与登录状态

沿用原生账号，标准认证方法由握手发现。

### 发现与执行支持的认证方法

**不要盲选第一个方法 · Rust**

```rust
println!("{:?}", agent.authentication());
println!("{:?}", agent.auth_methods());
if let Some(method) = agent.auth_methods().iter().find(|m| matches!(m, acp_rs::schema::AuthMethod::Agent(_))) {
    agent.authenticate(method.id().to_string()).await?;
}
```

**不要盲选第一个方法 · Node / TypeScript**

```javascript
console.log(agent.authentication, agent.authMethods);
const method = agent.authMethods.find(m => m.type !== "terminal");
if (method) await agent.authenticate(method.id);
```

**不要盲选第一个方法 · Python**

```python
print(agent.authentication, agent.auth_methods)
method = next((m for m in agent.auth_methods if m.get("type") != "terminal"), None)
if method:
    await agent.authenticate(method["id"])
```

> 终端型登录尚未通过 SDK 实现，使用 Agent 的原生登录命令。unverified 不等于凭据无效，authenticated 也不保证某个模型的使用权限。SDK 不保存你的登录 token。


### 认证变化与诊断

**状态和 stderr · Rust**

```rust
let mut states = agent.watch_authentication();
println!("{:?}", states.borrow().clone());
// 观察任务中循环 states.changed().await，避免持有 borrow 跨 await。
println!("{}", agent.stderr());
println!("closed={}", agent.is_closed());
let _ = &mut states;
```

**状态和 stderr · Node / TypeScript**

```javascript
console.log(agent.authentication.status);
console.log(agent.stderr, agent.closed);
// JS 使用快照；没有 watch_authentication 接口。
```

**状态和 stderr · Python**

```python
print(agent.authentication.status)
print(agent.stderr, agent.closed)
# Python 使用快照；没有 watch_authentication 接口。
```


<a id="lifecycle"></a>
## 清理与资源生命周期

关闭连接前，结算应用关心的执行结果。

### 订阅生命周期事件

调用 agent.lifecycle() 即开始订阅，已有连接先返回 agent_ready。可以在独立任务中运行以下循环，主任务继续发起请求。每个订阅有 256 条缓冲，读取落后时会收到 Lagged 错误。

**监听用量、结束和失败事件 · Rust**

```rust
let mut events = agent.lifecycle();
while let Some(event) = events.next().await? {
    println!("{event:?}");
}
```

**监听用量、结束和失败事件 · Node / TypeScript**

```javascript
for await (const event of agent.lifecycle()) {
  console.log(event.type);
}
```

**监听用量、结束和失败事件 · Python**

```python
async for event in agent.lifecycle():
    print(event["type"])
```

session_started 的 resumed 标识恢复会话。turn_queued 表示排队，turn_started 表示 SDK 开始提交。usage_updated 仅在 Agent 上报时出现。turn_finished 包含停止原因，turn_skipped 表示未启动，turn_error 表示请求失败。显式关闭会话成功后触发 session_closed。连接断开后以 agent_closed 结束，断线时请用 turn.result() 确认最终结果。

能力查询的 toolEvents、toolResults、usage 在本连接首次观察到相应数据前为空，历史回放也会计入。Rust 字段使用 snake_case。toolInterception 和 toolOutputReplacement 分别表示 Agent 在初始化时确认了执行前决策和执行后结果替换能力。观察回调本身不参与决策。


### 关闭会话与 Agent

**close 与 shutdown 不同 · Rust**

```rust
if agent.capabilities().close { session.close().await?; }
agent.shutdown().await?;
```

**close 与 shutdown 不同 · Node / TypeScript**

```javascript
if (agent.capabilities.close) await session.close();
await agent.shutdown();
```

**close 与 shutdown 不同 · Python**

```python
if agent.capabilities["close"]:
    await session.close()
await agent.shutdown()
```

Session.close 需要原生 close 能力，释放会话资源，不删除历史。关闭时状态为 closing，新的输入返回 Busy；并发 close 共享同一次清理。关闭失败可重试，已关闭会话重复 close 成功返回。新建或恢复会话时配置失败、或创建调用被取消，SDK 会在支持 close 时清理未交付的原生会话。Agent.shutdown 关闭全部会话与连接并回收子进程。


### 语言级清理入口

**自动清理语法 · Rust**

```rust
let connection = Agent::codex().spawn().await?;
let work = connection.session(cwd).await;
let cleanup = connection.shutdown().await;
let _ = work?;
cleanup?;
```

**自动清理语法 · Node / TypeScript**

```javascript
// 支持 Explicit Resource Management 的 TypeScript 环境：
// await using connection = await Agent.codex();
// 不支持该语法时用 try / finally + shutdown。
console.log(agent.closed);
```

**自动清理语法 · Python**

```python
async with await Agent.codex() as connection:
    scoped = await connection.session(cwd)
    print((await scoped.prompt("解释项目")).text)
```

Python Session 的 async with 会调用 close；Agent 不支持 close 时不要使用该 Session 清理模式，改用 Agent context / shutdown。Node Agent 与 Session 提供 Symbol.asyncDispose；运行时或编译器必须支持对应语法。


<a id="errors"></a>
## 错误、取消结果与恢复策略

错误是明确的控制信号，不靠空字符串掩盖失败。

### 按错误代码处理

**识别 Busy / Unsupported / Lagged · Rust**

```rust
match session.prompt("解释项目").await {
    Ok(reply) => println!("{}", reply.text),
    Err(acp_rs::Error::Busy) => println!("会话忙，请稍后 enqueue"),
    Err(acp_rs::Error::Unsupported(feature)) => println!("不支持: {feature}"),
    Err(acp_rs::Error::Lagged(n)) => println!("缺少 {n} 条事件，输出不完整"),
    Err(error) => return Err(error),
}
```

**识别 Busy / Unsupported / Lagged · Node / TypeScript**

```javascript
try {
  console.log((await session.prompt("解释项目")).text);
} catch (error) {
  if (error instanceof SdkError) console.error(error.code, error.details);
  else throw error;
}
```

**识别 Busy / Unsupported / Lagged · Python**

```python
try:
    print((await session.prompt("解释项目")).text)
except SdkError as error:
    print(error.code, error.details)
```

| 错误 | 建议处理 |
| --- | --- |
| Busy / QueueFull | 选择排队、等待或向用户说明容量；不默默丢弃输入 |
| Unsupported / UnknownModel | 检查 capabilities/settings/models；提供真实替代选项 |
| NoActiveTurn | steer 与结束发生竞争，重新决定发起新一轮或排队 |
| Lagged | 标记输出不完整，停止把当前拼接文本当完整答案 |
| Rpc / Closed / AgentExited | 保留原生错误与 stderr；结果未知时不自动重试有副作用操作 |
| InitializeTimeout / ShutdownTimeout | 连接初始化 / 回收超时，不是任务 token 或轮数限制 |


### 区分未启动与取消

**检查结果而不是只看流结束 · Rust**

```rust
let turn = session.start("解释项目").await?;
match turn.result().await? {
    acp_rs::TurnOutcome::Agent(response) => println!("{:?}", response.stop_reason),
    acp_rs::TurnOutcome::NotStarted(reason) => println!("未执行: {reason}"),
}
```

**检查结果而不是只看流结束 · Node / TypeScript**

```javascript
const turn = await session.start("解释项目");
const outcome = await turn.result();
if (outcome.status === "not_started") console.log(outcome.reason);
else console.log(outcome.status, outcome.stopReason);
```

**检查结果而不是只看流结束 · Python**

```python
turn = await session.start("解释项目")
outcome = await turn.result()
if outcome.status == "not_started":
    print(outcome.reason)
else:
    print(outcome.status, outcome.stop_reason)
```

本节仅演示独立结果观察。若还需要完整正文，同时持续消费同一个 Turn 的事件。没有消费者时原生工作仍可完成，但未读事件可能溢出。


<a id="capabilities"></a>
## 能力与已知限制

支持矩阵按当前源码和固定验收记录呈现。

### 读取实际能力

**每次连接都看实际握手 · Rust**

```rust
println!("{:?}", agent.capabilities());
println!("{:?}", agent.info());
```

**每次连接都看实际握手 · Node / TypeScript**

```javascript
console.log(agent.capabilities);
console.log(agent.info);
```

**每次连接都看实际握手 · Python**

```python
print(agent.capabilities)
print(agent.info)
```

| 能力 | 来源与边界 |
| --- | --- |
| resume / history / list / close / steer | agent.capabilities；不同版本 / profile 可以不同 |
| model / thinking / mode / approval | session.settings 与 models 的实际广告选择项 |
| compact / slash commands | session.commands 中发现 |
| 图片 / MCP / 元数据 | Agent 和模型支持，不由统一 SDK 接口自动保证 |
| 文件系统 / 终端反向 RPC | 客户端服务尚未实现，不广告为已支持 |
| HTTP / 分布式 / 持久化队列 | 不在当前 SDK 中 |
| 协议扩展完整性 | 已记录部分顶层 _meta 保留缺口；不能声称完整替代官方所有 wire types |


<a id="performance"></a>
## 性能与事件交付

绑定使用同一 Rust 核心，性能结论按实际负载理解。

### 固定协议源的前后对照

| 场景（ms） | Node 旧 → 新 | Python 旧 → 新 |
| --- | --- | --- |
| 5,000 次短请求 | 407.2 → 300.1 | 1287.5 → 757.2 |
| 64,000 个流式事件 | 885.6 → 246.1 | 2649.0 → 301.0 |
| 10 Session × 100 轮 × 16 块 | 123.5 → 61.7 | 532.8 → 126.0 |

2026-11-16，Apple M3 Pro，本地固定 ACP peer；每项 2 组预热 + 8 组正式采样的中位数。180 次采样，510 万文本事件计数通过。新绑定每次最多转移 64 条已到达的事件，减少跨运行时异步唤醒。

> 短请求仍慢于官方同语言 SDK；密集流式与本协议源并发场景优于本次参考。Node 流式首事件约 0.100 → 0.186 ms；吞吐提升不等于首字或真实模型全面提速。完整原始指标与样本见仓库 docs/bindings-performance.md。


### 应用侧的高效用法

长连接复用 Agent；按上下文边界创建 Session；实时消费事件，避免同步阻塞回调；只在需要完整文本时使用 prompt。CPU/内存上限由实际 Agent、原生进程架构、模型和输出量共同决定，不能把协议源吞吐换算成真实模型并发上限。


<a id="rust-advanced"></a>
## Rust 订阅与底层接口

仅 Rust 公开的订阅、低层启动与额外控制入口。

### 仅保留控制句柄

turn.control() 返回可 clone 的 TurnControl，提供 id、state、is_finished、result、steer 与 cancel，不订阅事件。需要将控制交给另一个任务时使用它；Turn.clone() 仍表示新增事件订阅。Node/Python 绑定内部自动采用无订阅控制句柄，已消费输出不会因控制句柄被保留。


### 在独立任务中订阅

**原生更新、交互、认证变化 · Rust**

```rust
let mut updates = session.events();
let events_task = tokio::spawn(async move {
    while let Ok(update) = updates.next().await { println!("update: {update:?}"); }
});
let mut interactions = agent.interactions();
let interactions_task = tokio::spawn(async move {
    while let Ok(event) = interactions.next().await {
        if let Some(item) = event.interaction() {
            println!("kind={:?} session={:?}", item.kind, item.kind.session_id());
            println!("permission={:?} question={:?}", item.kind.permission(), item.kind.elicitation());
        }
    }
});
let mut auth = agent.watch_authentication();
let auth_task = tokio::spawn(async move {
    while auth.changed().await.is_ok() { println!("auth: {:?}", auth.borrow().clone()); }
});
let reply = session.prompt("解释项目").await;
events_task.abort(); interactions_task.abort(); auth_task.abort();
println!("{}", reply?.text);
```

**原生更新、交互、认证变化 · Node / TypeScript**

```javascript
// Node 绑定没有独立 events/interactions/watch_authentication 订阅。
console.log(session.state, session.pendingInteractions, agent.authentication);
```

**原生更新、交互、认证变化 · Python**

```python
# Python 绑定没有独立 events/interactions/watch_authentication 订阅。
print(session.state, session.pending_interactions, agent.authentication)
```

Session.events 是原生通知订阅，不能替代 Turn 的 Finished/结果。先建立订阅，再读 pending 快照并按 ID 去重。示例显式 abort 观察任务，防止无止境等待；生产 UI 应把它们绑定到视图生命周期。


### 底层 Command 与原生授权响应

**兼容已有低层调用方 · Rust**

```rust
use acp_rs::{Command, schema::{RequestPermissionResponse, RequestPermissionOutcome}};
let command = Command::new("my-agent").arg("acp").args(["--profile", "dev"]).env("LOG_LEVEL", "info");
println!("{:?} {:?}", command.command(), command.arguments());
let connection = Agent::spawn(command, |_request| async {
    RequestPermissionResponse::new(RequestPermissionOutcome::Cancelled)
}).await?;
connection.shutdown().await?;
```

**兼容已有低层调用方 · Node / TypeScript**

```javascript
// Node 绑定使用高级 command + onPermission，不暴露 Rust Command 类型。
const connection = await Agent.command("my-agent", { args: ["acp"], onPermission: () => false });
await connection.shutdown();
```

**兼容已有低层调用方 · Python**

```python
# Python 绑定使用高级 command + on_permission。
async with await Agent.command("my-agent", args=["acp"], on_permission=lambda request: False):
    pass
```


### 预设元数据与离线安装

**构建自己的 Agent 选择 UI · Rust**

```rust
use acp_rs::AgentKind;
let kind = AgentKind::Codex;
println!("{} {} {} {} {:?}", kind.id(), kind.name(), kind.package(), kind.executable(), kind.arguments());
let cached = kind.install_offline().await?;
println!("{}", cached.version);
// 原生配置快照：
println!("{:?} {:?}", session.config(), session.modes());
// 结构化排队：
let mut queued = session.enqueue_blocks(vec![acp_rs::schema::ContentBlock::Text(acp_rs::schema::TextContent::new("给出建议"))]).await?;
while let Some(event) = queued.next_event().await? { println!("{event:?}"); }
println!("{:?}", queued.result().await?.stop_reason());
session.cancel().await?;
```

**构建自己的 Agent 选择 UI · Node / TypeScript**

```javascript
console.table(Agent.available());
console.log(await Agent.install("codex", { offline: true }));
console.log(session.settings, session.queue);
await session.cancel();
```

**构建自己的 Agent 选择 UI · Python**

```python
print(Agent.available())
print(await Agent.install("codex", offline=True))
print(session.settings, session.queue)
await session.cancel()
```


<a id="api"></a>
## API 索引

从当前源码提取的方法与属性，链接到对应示例。

### 按当前语言查看

索引覆盖应用可调用的 Agent、Session、Turn、安装、配置和事件辅助接口；私有 native 绑定与协议内部模块不作为用户 API。协议 payload 的字段参考各语言类型声明和 Rust schema。

**rust API**

| 对象 | 方法 / 属性 | 示例章节 |
| --- | --- | --- |
| Agent | auth_methods(...) | [auth](#auth) |
| Agent | authentication(...) | [auth](#auth) |
| Agent | watch_authentication(...) | [auth](#auth) |
| Agent | async authenticate(...) | [auth](#auth) |
| Agent | lifecycle(...) | [lifecycle](#lifecycle) |
| Agent | pending_interactions(...) | [interactions](#interactions) |
| Agent | interactions(...) | [interactions](#interactions) |
| Agent | is_closed(...) | [lifecycle](#lifecycle) |
| Agent | command(...) | [agents](#agents) |
| Agent | opencode(...) | [agents](#agents) |
| Agent | codex(...) | [agents](#agents) |
| Agent | claude(...) | [agents](#agents) |
| Agent | gemini(...) | [agents](#agents) |
| Agent | qwen(...) | [agents](#agents) |
| Agent | kimi(...) | [agents](#agents) |
| Agent | copilot(...) | [agents](#agents) |
| Agent | cursor(...) | [agents](#agents) |
| Agent | async spawn(...) | [agents](#agents) |
| Agent | info(...) | [agents](#agents) |
| Agent | capabilities(...) | [capabilities](#capabilities) |
| Agent | stderr(...) | [auth](#auth) |
| Agent | async session(...) | [sessions](#sessions) |
| Agent | async session_with(...) | [sessions](#sessions) |
| Agent | async resume(...) | [resume](#resume) |
| Agent | async resume_with_options(...) | [resume](#resume) |
| Agent | async resume_with(...) | [resume](#resume) |
| Agent | async list_sessions(...) | [resume](#resume) |
| Agent | async shutdown(...) | [lifecycle](#lifecycle) |
| AgentBuilder | thinking_effort(...) | [settings](#settings) |
| AgentBuilder | mode(...) | [settings](#settings) |
| AgentBuilder | approval_mode(...) | [settings](#settings) |
| AgentBuilder | offline(...) | [install](#install) |
| AgentBuilder | async prepare(...) | [install](#install) |
| AgentBuilder | before_tool(...) | [streaming](#streaming) |
| AgentBuilder | after_tool(...) | [streaming](#streaming) |
| AgentBuilder | model(...) | [models](#models) |
| AgentBuilder | add_model(...) | [providers](#providers) |
| AgentBuilder | provider(...) | [providers](#providers) |
| AgentBuilder | before_prompt(...) | [streaming](#streaming) |
| AgentBuilder | arg(...) | [agents](#agents) |
| AgentBuilder | args(...) | [agents](#agents) |
| AgentBuilder | env(...) | [agents](#agents) |
| AgentBuilder | executable(...) | [agents](#agents) |
| AgentBuilder | on_tool(...) | [streaming](#streaming) |
| AgentBuilder | on_tool_fallible(...) | [streaming](#streaming) |
| AgentBuilder | tool_hook_limits(...) | [streaming](#streaming) |
| AgentBuilder | tool_limits(...) | [streaming](#streaming) |
| AgentBuilder | redact_tools(...) | [streaming](#streaming) |
| AgentBuilder | on_permission(...) | [permissions](#permissions) |
| AgentBuilder | on_elicitation(...) | [questions](#questions) |
| AgentBuilder | on_interaction(...) | [interactions](#interactions) |
| AgentBuilder | allow_url_elicitation(...) | [questions](#questions) |
| AgentBuilder | async spawn(...) | [agents](#agents) |
| AgentBuilder | tool_hooks(...) | [streaming](#streaming) |
| AgentKind | id(...) | [install](#install) |
| AgentKind | name(...) | [install](#install) |
| AgentKind | package(...) | [rust-advanced](#rust-advanced) |
| AgentKind | executable(...) | [rust-advanced](#rust-advanced) |
| AgentKind | arguments(...) | [rust-advanced](#rust-advanced) |
| AgentKind | builder(...) | [install](#install) |
| AgentKind | async install(...) | [install](#install) |
| AgentKind | async install_offline(...) | [install](#install) |
| Command | new(...) | [rust-advanced](#rust-advanced) |
| Command | arg(...) | [rust-advanced](#rust-advanced) |
| Command | args(...) | [rust-advanced](#rust-advanced) |
| Command | env(...) | [rust-advanced](#rust-advanced) |
| Command | command(...) | [rust-advanced](#rust-advanced) |
| Command | arguments(...) | [rust-advanced](#rust-advanced) |
| Event | text(...) | [streaming](#streaming) |
| Event | message_id(...) | [streaming](#streaming) |
| Event | thought(...) | [streaming](#streaming) |
| Event | tool_call(...) | [streaming](#streaming) |
| Event | tool_update(...) | [streaming](#streaming) |
| Event | plan(...) | [streaming](#streaming) |
| Event | usage(...) | [streaming](#streaming) |
| Event | compaction(...) | [streaming](#streaming) |
| Event | compaction_summary(...) | [streaming](#streaming) |
| Event | notice(...) | [streaming](#streaming) |
| Event | interaction(...) | [streaming](#streaming) |
| Event | native(...) | [streaming](#streaming) |
| Events | async next(...) | [streaming](#streaming) |
| InteractionEvent | interaction(...) | [interactions](#interactions) |
| InteractionEvents | async next(...) | [interactions](#interactions) |
| InteractionKind | session_id(...) | [interactions](#interactions) |
| InteractionKind | permission(...) | [interactions](#interactions) |
| InteractionKind | elicitation(...) | [interactions](#interactions) |
| LifecycleEvents | async next(...) | [lifecycle](#lifecycle) |
| Model | new(...) | [providers](#providers) |
| Model | name(...) | [providers](#providers) |
| Model | context_window(...) | [providers](#providers) |
| Provider | responses(...) | [providers](#providers) |
| Provider | messages(...) | [providers](#providers) |
| Provider | chat_completions(...) | [providers](#providers) |
| Provider | api_key_env(...) | [providers](#providers) |
| Provider | api_key(...) | [providers](#providers) |
| Session | settings(...) | [settings](#settings) |
| Session | async set_thinking_effort(...) | [settings](#settings) |
| Session | async set_approval_mode(...) | [settings](#settings) |
| Session | pending_interactions(...) | [interactions](#interactions) |
| Session | interactions(...) | [interactions](#interactions) |
| Session | models(...) | [models](#models) |
| Session | model(...) | [models](#models) |
| Session | async set_model(...) | [models](#models) |
| Session | id(...) | [sessions](#sessions) |
| Session | events(...) | [streaming](#streaming) |
| Session | config(...) | [settings](#settings) |
| Session | modes(...) | [settings](#settings) |
| Session | commands(...) | [streaming](#streaming) |
| Session | state(...) | [interactions](#interactions) |
| Session | usage(...) | [streaming](#streaming) |
| Session | plan(...) | [streaming](#streaming) |
| Session | async start_blocks(...) | [input](#input) |
| Session | async enqueue_blocks(...) | [input](#input) |
| Session | async start(...) | [streaming](#streaming) |
| Session | async enqueue(...) | [queue](#queue) |
| Session | async start_blocks_with_tools(...) | [streaming](#streaming) |
| Session | async enqueue_blocks_with_tools(...) | [streaming](#streaming) |
| Session | async start_with_tools(...) | [streaming](#streaming) |
| Session | async enqueue_with_tools(...) | [streaming](#streaming) |
| Session | async prompt(...) | [sessions](#sessions) |
| Session | async prompt_with_tools(...) | [streaming](#streaming) |
| Session | async prompt_blocks(...) | [input](#input) |
| Session | async prompt_with(...) | [input](#input) |
| Session | async cancel(...) | [cancel](#cancel) |
| Session | async clear_queue(...) | [queue](#queue) |
| Session | async cancel_all(...) | [cancel](#cancel) |
| Session | queue(...) | [queue](#queue) |
| Session | async close(...) | [lifecycle](#lifecycle) |
| Session | async set_config(...) | [settings](#settings) |
| Session | async set_mode(...) | [settings](#settings) |
| Session | async command(...) | [compact](#compact) |
| Session | async compact(...) | [compact](#compact) |
| SessionOptions | new(...) | [agents](#agents) |
| SessionOptions | model(...) | [models](#models) |
| ToolHooks | on(...) | [streaming](#streaming) |
| Turn | control(...) | [rust-advanced](#rust-advanced) |
| Turn | state(...) | [interactions](#interactions) |
| Turn | id(...) | [streaming](#streaming) |
| Turn | is_finished(...) | [streaming](#streaming) |
| Turn | async result(...) | [streaming](#streaming) |
| Turn | async cancel(...) | [cancel](#cancel) |
| Turn | async steer(...) | [steer](#steer) |
| Turn | async next_event(...) | [streaming](#streaming) |
| Turn | try_next_event(...) | [streaming](#streaming) |
| TurnControl | hook_stats(...) | [streaming](#streaming) |
| TurnControl | tool_calls(...) | [streaming](#streaming) |
| TurnControl | state(...) | [rust-advanced](#rust-advanced) |
| TurnControl | id(...) | [rust-advanced](#rust-advanced) |
| TurnControl | is_finished(...) | [rust-advanced](#rust-advanced) |
| TurnControl | async result(...) | [rust-advanced](#rust-advanced) |
| TurnControl | async cancel(...) | [cancel](#cancel) |
| TurnControl | async steer(...) | [steer](#steer) |
| TurnOutcome | stop_reason(...) | [errors](#errors) |

**node API**

| 对象 | 方法 / 属性 | 示例章节 |
| --- | --- | --- |
| @jack4a/acp-ts | workerHook(moduleURL: string \| { toString(): string }, options?: { timeoutMs?: number; concurrency?: number }): ToolHandler | [streaming](#streaming) |
| Agent | static spawn(options: SpawnOptions): Promise<Agent> | [agents](#agents) |
| Agent | static codex(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static claude(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static opencode(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static gemini(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static qwen(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static kimi(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static copilot(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static cursor(options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static command(executable: string, options?: PresetOptions): Promise<Agent> | [agents](#agents) |
| Agent | static available(): { id: AgentKind; name: string }[] | [install](#install) |
| Agent | static install(agent: AgentKind, options?: { offline?: boolean }): Promise<{ agent: AgentKind; version: string; launcher: string; cached: boolean }> | [install](#install) |
| Agent | readonly info: InitializeInfo | [agents](#agents) |
| Agent | lifecycle(): AsyncIterableIterator<LifecycleEvent> | [lifecycle](#lifecycle) |
| Agent | readonly capabilities: Capabilities | [capabilities](#capabilities) |
| Agent | readonly authentication: AuthenticationState | [auth](#auth) |
| Agent | readonly authMethods: AuthMethod[] | [auth](#auth) |
| Agent | readonly pendingInteractions: Interaction[] | [interactions](#interactions) |
| Agent | readonly closed: boolean | [lifecycle](#lifecycle) |
| Agent | readonly stderr: string | [auth](#auth) |
| Agent | session(options?: string \| SessionOptions): Promise<Session> | [sessions](#sessions) |
| Agent | resume(id: string, options?: string \| SessionOptions): Promise<Session> | [resume](#resume) |
| Agent | listSessions(options?: { cwd?: string; cursor?: string }): Promise<{ sessions: { sessionId: string; cwd: string; [key: string]: unknown }[]; nextCursor?: string }> | [resume](#resume) |
| Agent | authenticate(methodId: string): Promise<JsonObject> | [auth](#auth) |
| Agent | shutdown(): Promise<void> | [lifecycle](#lifecycle) |
| Agent | [Symbol.asyncDispose](): Promise<void> | [lifecycle](#lifecycle) |
| Hooks | beforeTool?: (request: ToolRequest) => MaybePromise<BeforeToolDecision> | [streaming](#streaming) |
| Hooks | afterTool?: (request: ToolRequest) => MaybePromise<AfterToolDecision> | [streaming](#streaming) |
| Hooks | beforePrompt?: (blocks: ContentBlock[]) => MaybePromise<Input \| null> | [streaming](#streaming) |
| Hooks | toolStarted?: (tool: ToolRecord) => MaybePromise<void> | [streaming](#streaming) |
| Hooks | toolFinished?: (tool: ToolRecord) => MaybePromise<void> | [streaming](#streaming) |
| SdkError | constructor(message: string, code: string, details?: unknown, cause?: unknown) | [errors](#errors) |
| SdkError | readonly code: string | [errors](#errors) |
| SdkError | readonly details?: unknown | [errors](#errors) |
| Session | readonly id: string | [sessions](#sessions) |
| Session | readonly state: SessionState | [interactions](#interactions) |
| Session | readonly settings: SessionSettings | [settings](#settings) |
| Session | readonly models: ModelList | [models](#models) |
| Session | readonly usage: JsonObject \| null | [streaming](#streaming) |
| Session | readonly plan: JsonObject \| null | [streaming](#streaming) |
| Session | readonly commands: { name: string; description: string; [key: string]: unknown }[] | [streaming](#streaming) |
| Session | readonly queue: string[] | [queue](#queue) |
| Session | readonly pendingInteractions: Interaction[] | [interactions](#interactions) |
| Session | prompt(input: Input, options?: { collectTools?: boolean }): Promise<Reply> | [sessions](#sessions) |
| Session | start(input: Input, options?: { collectTools?: boolean }): Promise<Turn> | [streaming](#streaming) |
| Session | enqueue(input: Input, options?: { collectTools?: boolean }): Promise<Turn> | [queue](#queue) |
| Session | compact(): Promise<Turn> | [compact](#compact) |
| Session | command(name: string, args?: string): Promise<Turn> | [compact](#compact) |
| Session | setModel(id: string): Promise<void> | [models](#models) |
| Session | setMode(id: string): Promise<unknown> | [settings](#settings) |
| Session | setThinkingEffort(effort: string): Promise<void> | [settings](#settings) |
| Session | setApprovalMode(mode: string): Promise<void> | [settings](#settings) |
| Session | setConfig(id: string, value: string): Promise<unknown> | [settings](#settings) |
| Session | cancel(): Promise<void> | [cancel](#cancel) |
| Session | cancelAll(): Promise<void> | [cancel](#cancel) |
| Session | clearQueue(): Promise<void> | [queue](#queue) |
| Session | close(): Promise<void> | [lifecycle](#lifecycle) |
| Session | [Symbol.asyncDispose](): Promise<void> | [lifecycle](#lifecycle) |
| ToolHooks | beforeTool?: (request: ToolRequest) => MaybePromise<BeforeToolDecision> | [streaming](#streaming) |
| ToolHooks | afterTool?: (request: ToolRequest) => MaybePromise<AfterToolDecision> | [streaming](#streaming) |
| ToolHooks | beforePrompt?: (blocks: ContentBlock[]) => MaybePromise<Input \| null> | [streaming](#streaming) |
| ToolHooks | on(phase: 'started' \| 'finished', handler: ToolHandler, options?: { name?: string }): () => void | [streaming](#streaming) |
| ToolHooks | toolStarted(tool: ToolRecord): Promise<void> | [streaming](#streaming) |
| ToolHooks | toolFinished(tool: ToolRecord): Promise<void> | [streaming](#streaming) |
| Turn | readonly id: string | [streaming](#streaming) |
| Turn | readonly state: TurnState | [interactions](#interactions) |
| Turn | readonly toolCalls: ToolRecord[] | [streaming](#streaming) |
| Turn | readonly hookStats: HookStats | [streaming](#streaming) |
| Turn | result(): Promise<TurnOutcome> | [streaming](#streaming) |
| Turn | steer(input: string): Promise<JsonObject> | [steer](#steer) |
| Turn | cancel(): Promise<void> | [cancel](#cancel) |
| Turn | nextEvent(): Promise<Event \| null> | [streaming](#streaming) |
| Turn | next(): Promise<IteratorResult<Event>> | [streaming](#streaming) |
| Turn | return(): Promise<IteratorResult<Event>> | [cancel](#cancel) |

**python API**

| 对象 | 方法 / 属性 | 示例章节 |
| --- | --- | --- |
| Agent | async spawn(cls, *, agent: str \| None=None, executable: str \| None=None, args: list[str] \| None=None, env: dict[str, str] \| None=None, offline: bool=False, model: str … | [agents](#agents) |
| Agent | async codex(cls, **options: Any) | [agents](#agents) |
| Agent | async claude(cls, **options: Any) | [agents](#agents) |
| Agent | async opencode(cls, **options: Any) | [agents](#agents) |
| Agent | async gemini(cls, **options: Any) | [agents](#agents) |
| Agent | async qwen(cls, **options: Any) | [agents](#agents) |
| Agent | async kimi(cls, **options: Any) | [agents](#agents) |
| Agent | async copilot(cls, **options: Any) | [agents](#agents) |
| Agent | async cursor(cls, **options: Any) | [agents](#agents) |
| Agent | async command(cls, executable: str, **options: Any) | [agents](#agents) |
| Agent | available() | [install](#install) |
| Agent | async install(agent: str, *, offline: bool=False) | [install](#install) |
| Agent | info | [agents](#agents) |
| Agent | capabilities | [capabilities](#capabilities) |
| Agent | lifecycle(self) | [lifecycle](#lifecycle) |
| Agent | authentication | [auth](#auth) |
| Agent | auth_methods | [auth](#auth) |
| Agent | pending_interactions | [interactions](#interactions) |
| Agent | closed | [lifecycle](#lifecycle) |
| Agent | stderr | [auth](#auth) |
| Agent | async session(self, cwd: str \| os.PathLike[str] \| None=None, *, model: str \| None=None, queue_capacity: int \| None=None, mcp_servers: list[Json] \| None=None, meta: Jso… | [sessions](#sessions) |
| Agent | async resume(self, id: str, cwd: str \| os.PathLike[str] \| None=None, *, model: str \| None=None, queue_capacity: int \| None=None, mcp_servers: list[Json] \| None=None, m… | [resume](#resume) |
| Agent | async list_sessions(self, *, cwd: str \| os.PathLike[str] \| None=None, cursor: str \| None=None) | [resume](#resume) |
| Agent | async authenticate(self, method_id: str) | [auth](#auth) |
| Agent | async shutdown(self) | [lifecycle](#lifecycle) |
| Agent | async __aenter__(self) | [lifecycle](#lifecycle) |
| Agent | async __aexit__(self, exc_type: type[BaseException] \| None, exc: BaseException \| None, tb: TracebackType \| None) | [lifecycle](#lifecycle) |
| Hooks | before_tool(self, handler: _Before) | [streaming](#streaming) |
| Hooks | after_tool(self, handler: _After) | [streaming](#streaming) |
| Hooks | before_prompt(self, handler: _Prompt) | [streaming](#streaming) |
| Hooks | on(self, phase: Literal['started', 'finished'], *, name: str \| None=None) | [streaming](#streaming) |
| Hooks | remove(self, handler: ToolHandler) | [streaming](#streaming) |
| Hooks | tool_started(self, handler: _Handler) | [streaming](#streaming) |
| Hooks | tool_finished(self, handler: _Handler) | [streaming](#streaming) |
| Session | id | [sessions](#sessions) |
| Session | state | [interactions](#interactions) |
| Session | settings | [settings](#settings) |
| Session | models | [models](#models) |
| Session | usage | [streaming](#streaming) |
| Session | plan | [streaming](#streaming) |
| Session | commands | [streaming](#streaming) |
| Session | queue | [queue](#queue) |
| Session | pending_interactions | [interactions](#interactions) |
| Session | async start(self, input: Input, *, collect_tools: bool=False) | [streaming](#streaming) |
| Session | async enqueue(self, input: Input, *, collect_tools: bool=False) | [queue](#queue) |
| Session | async prompt(self, input: Input, *, collect_tools: bool=False) | [sessions](#sessions) |
| Session | async compact(self) | [compact](#compact) |
| Session | async command(self, name: str, args: str='') | [compact](#compact) |
| Session | async set_model(self, id: str) | [models](#models) |
| Session | async set_mode(self, mode: str) | [settings](#settings) |
| Session | async set_thinking_effort(self, effort: str) | [settings](#settings) |
| Session | async set_approval_mode(self, mode: str) | [settings](#settings) |
| Session | async set_config(self, id: str, value: str) | [settings](#settings) |
| Session | async cancel(self) | [cancel](#cancel) |
| Session | async cancel_all(self) | [cancel](#cancel) |
| Session | async clear_queue(self) | [queue](#queue) |
| Session | async close(self) | [lifecycle](#lifecycle) |
| Session | async __aenter__(self) | [lifecycle](#lifecycle) |
| Session | async __aexit__(self, exc_type: type[BaseException] \| None, exc: BaseException \| None, tb: TracebackType \| None) | [lifecycle](#lifecycle) |
| Turn | id | [streaming](#streaming) |
| Turn | state | [interactions](#interactions) |
| Turn | tool_calls | [streaming](#streaming) |
| Turn | hook_stats | [streaming](#streaming) |
| Turn | async result(self) | [streaming](#streaming) |
| Turn | async steer(self, text: str) | [steer](#steer) |
| Turn | async cancel(self) | [cancel](#cancel) |
| Turn | async next_event(self) | [streaming](#streaming) |
| Turn | __aiter__(self) | [streaming](#streaming) |
| Turn | async __anext__(self) | [streaming](#streaming) |
| Turn | async __aenter__(self) | [lifecycle](#lifecycle) |
| Turn | async __aexit__(self, exc_type: type[BaseException] \| None, exc: BaseException \| None, tb: TracebackType \| None) | [lifecycle](#lifecycle) |


### 语言间的差异

| 项目 | Rust | Node / Python |
| --- | --- | --- |
| 方法命名 | snake_case | Node camelCase；Python snake_case |
| 会话参数 | SessionOptions / session_with / resume_with_options | JS options 对象；Python keyword 参数 |
| 事件字段 | EventKind + 借用 helper | Event envelope + 原生 update |
| 历史 / 会话级订阅 | resume_with / events / interactions / watch_authentication | 尚无同等订阅与历史回调 |
| 清理 | 显式 shutdown / 原生 close | JS try-finally / asyncDispose；Python async with |


<a id="faq"></a>
## 常见问题

先确认 ID、能力和状态，再决定下一步。

### 使用中最常见的疑问

| 问题 | 回答 |
| --- | --- |
| SDK 安装时会弹 Agent 选择菜单吗？ | 普通库安装不会；可选 ./install.sh 或 agent-acp setup 提供菜单 / 显式列表。 |
| resume 用 turnId 还是 sessionId？ | 用原生 session.id；Turn ID 只在 SDK 当前连接中识别一轮工作。 |
| 为什么 start 第二次报 Busy？ | 同一 Session 只跑一轮；下一轮用 enqueue，独立任务用另一个 Session。 |
| result 完成但没有完整文本？ | result 与消费独立；持续读事件并检查 Lagged。 |
| 为什么权限回调不触发？ | 只有原生 Agent 发起审批时触发；批准模式 / 沙箱 / 工具行为仍由 Agent 决定。 |
| 为什么 yolo / thinking 切换失败？ | 先看真实 settings/options。OpenCode 批准策略是启动时配置，未提供通用运行时 setter。 |
| 新 Agent 握手成功就支持所有功能吗？ | 不；模型、工具、恢复、审批、取消、隔离还需逐项验收。 |
| 这个网页能直接执行本地 Agent 吗？ | 文档站只展示和复制示例；不会从浏览器连接你的本地 Agent 或索取 API key。 |
| 为什么 Python 提示缺少 next_events？ | 源码 facade 与旧 native .so 混用。重新构建 wheel / maturin develop，并确认使用正确虚拟环境。 |
