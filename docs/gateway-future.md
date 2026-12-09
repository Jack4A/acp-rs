# Rust Agent Gateway 后续架构参考

日期：2026-11-09
状态：后置，尚未实现。当前第一个 POC 已调整为独立 Rust ACP 客户端 crate，见 [当前设计](design.md)。本文保留原 Gateway 草案及其中原有阶段编号，不作为当前开发计划。

## 1. 目标与边界

把已有 Agent 接入 ACP Worker，通过统一 Gateway 调用。调用方选择 Agent、申请一个会话地址，然后通过 ACP 与其持续交互。

整体结构为：入口负载均衡 → 无状态 Gateway → Session 路由 → ACP Worker → Agent。

第一阶段只验证 Rust Gateway 与 ACP Worker 的端到端链路。随后验证多 Gateway、多 Worker 和会话归属，不在第一阶段引入完整调度平台。

### 第一版做什么

- 一个 Rust crate，一个二进制，`gateway`、`worker` 两个运行模式。
- Gateway 暴露 HTTP 会话管理接口和 WebSocket ACP 通道。
- Worker 提供 ACP Server，将双向 ACP 消息接到本地 stdio Agent。
- 通过配置接入原生 ACP Agent，或已有 ACP 适配器。
- 同一会话的操作送到原 Worker；不同会话可以并行。
- 支持权限请求、执行取消、明确的错误和进程清理。
- 单机先运行；分布式阶段增加共享会话目录。

### 暂不做什么

- LLM Router、任务拆分、Master/Worker 多 Agent 编排。
- 自研 ACP 协议、为每种 Agent 重写 SDK。
- 自研基础设施负载均衡器、独立调度服务、消息队列。
- 正在执行的 Agent 无缝迁移、自动重放任务、跨节点自动接管。
- 持久事件回放、SSE、完整 Web UI、插件市场。
- 任意 TUI 的屏幕解析、跨机器文件同步、自动沙箱编排。

“支持所有 Agent”的实际含义是有可扩展的接入方式。Agent 没有提供的恢复、权限、工具事件等能力，网关不伪造。

## 2. 关键决策

| 项目 | 决策 |
| --- | --- |
| 协议 | 内部使用现有 ACP；会话分配 API 是网关扩展 |
| 首个网络传输 | WebSocket，便于双向 ACP 和权限交互 |
| 进程模型 | 一个活跃网关 Session 对应一个 Agent 子进程，多轮复用 |
| 第一版连接模型 | 一个网关 Session 只承载一个原生 ACP Session、一个控制连接 |
| 路由 | 一致性 Hash 首次分配，已分配会话使用固定 owner |
| Gateway 状态 | 无必须保存在本机的会话数据；允许临时连接和缓冲 |
| Worker 状态 | 持有 Agent 进程和 ACP 运行态；不宣称进程无状态 |
| 存储 | 单 Gateway 原型用内存；多 Gateway 前接 PostgreSQL |
| Worker 发现 | 第一版静态配置；动态注册后置 |
| 故障策略 | 明确中断、停止自动重试执行请求；恢复后续实现 |
| 实现组织 | 普通 Rust modules，不提前拆成多个 crates 或微服务 |

ACP 的连接、能力协商和会话状态都有实际含义。外置数据库可以保存会话目录，不能通用地序列化任意 Agent 进程。

## 3. 总体架构

```mermaid
flowchart TB
    C[HTTP / ACP Client] --> LB[入口 LB：现成组件]
    LB --> G1[Gateway 1]
    LB --> G2[Gateway 2]
    G1 --> R1[内置 Session 路由]
    G2 --> R2[内置 Session 路由]
    R1 --> W1[ACP Worker 1]
    R1 --> W2[ACP Worker 2]
    R2 --> W1
    R2 --> W2
    W1 --> A1[Agent 子进程 / 会话]
    W2 --> A2[Agent 子进程 / 会话]
    R1 -.-> DB[(共享会话目录：PostgreSQL)]
    R2 -.-> DB
    W1 -.-> DB
    W2 -.-> DB
```

部署上只有 Gateway、Worker 和共享数据库。Session 路由是 Gateway 内的一个模块。入口 LB 使用现成组件，本项目不实现它。

### 最小运行形态

```text
示例客户端 → Gateway → ACP Worker → 测试 Agent / 一个真实 ACP Agent
```

此阶段不需要 PostgreSQL，也不称为完成了分布式部署。增加第二个 Gateway 之前，必须把共享目录接好。

### 分布式运行形态

```text
入口 LB → 任意 Gateway → 查询 Session owner → 指定 ACP Worker
```

Gateway 可以随时增减。扩容 Worker 后，新会话参加新一轮分配，已有会话仍回到原 owner。只调整 Hash 环不等于迁移会话。

## 4. 组件和代码模块

拟定目录：

```text
src/
  main.rs                 # CLI：gateway / worker
  config.rs               # 配置校验
  gateway.rs              # HTTP API、认证、WebSocket 代理
  routing.rs              # Worker 筛选、Hash 首次分配、查 owner
  directory.rs            # 内存 / PostgreSQL 会话目录
  worker.rs               # 内部控制接口、ACP Server
  runtime.rs              # 每 Session 的任务、子进程、I/O 和退出
  agent.rs                # Agent 启动配置与现有 ACP 适配器
tests/
  fixtures/               # 确定性的测试 ACP Agent
  e2e.rs                  # 启动真实进程的端到端测试
```

这是职责划分，不要求每个文件建立一套 trait。只给目录存储等确实有两个实现的边界增加必要抽象。

### Gateway

- 校验身份及 Session 所属用户；第一版可用单个部署级 Bearer Token。
- 接收分配、查询、关闭会话的请求。
- 根据目录中的 owner 转发，不在本机维护权威会话表。
- 双向代理 ACP WebSocket；保持消息和必要头信息。
- 不调用模型，不执行 Agent 工具，不替用户自动批准权限。

### Session 路由

- 从配置获得 Worker ID、地址、Agent 类型和工作区可达性。
- 只在符合 Agent、工作区条件的 Worker 池内进行分配。
- 新会话按 `tenant_id + gateway_session_id` 做一致性 Hash。
- 将分配结果原子写入目录；已有记录永远优先。
- 不因请求慢、节点暂时不健康或扩容，直接给运行中会话换 owner。

首次实现使用固定虚拟节点数的 Ring Hash，按稳定 Worker ID 建环，不使用易变化的 IP 作为节点身份。Hash 函数、编码、虚拟节点数作为固定配置；所有 Gateway 使用同一份 Worker 配置。调权重也视为改变分配集合。

### ACP Worker

- 对外是 ACP Server，对内连接 Agent 的 stdio ACP 接口。
- 管理多个会话，每个会话有独立的子进程和状态。
- 负责进程启动、ACP 初始化转发、会话创建跟踪、执行状态和清理。
- 保留双向请求语义，包括 Agent 发来的权限、文件和终端相关请求。
- 明确拒绝当前不可用、并发冲突或已中断的会话操作。

### Agent 接入

第一版只有一个实现：`StdioAcp`。Agent 差异使用启动命令、参数和环境配置表达。

已有的 Codex、Claude ACP 适配器也按 stdio ACP 程序接入。适配器可以不是 Rust；网关与 Worker 自身使用 Rust。

后续确有需要，再增加原生 SDK、HTTP 或基础 exec 适配。普通 stdout 文本程序不能直接当作 ACP 程序接入。

## 5. 身份与最小数据模型

### 三种身份不要混用

| 身份 | 谁产生 | 用途 |
| --- | --- | --- |
| `gateway_session_id` | Gateway | 在 ACP 初始化前即可路由，全局资源标识 |
| 原生 `sessionId` | Agent | ACP 消息内的会话身份，保留原值 |
| ACP 连接身份 | Worker / SDK | 对应初始化结果、能力和双向请求 |

Gateway Session 是一个外层路由句柄，不强行改写 ACP 中的 `sessionId`。首次 `session/new` 成功后由 Worker 记录原生 ID；同一外层句柄不允许再创建第二个原生会话。

### Session 目录

```text
gateway_session_id  主键
tenant_id           所属用户 / 租户
agent               Agent 配置名
workspace           工作区配置名
owner_worker_id     固定归属
owner_incarnation   Worker 本次启动的唯一标识
native_session_id   创建成功后记录，可为空
status              生命周期状态
created_at / updated_at
```

第一版不实现自动接管，因此不先引入完整 lease、选主和 fencing 系统。Worker 每次启动生成新的 incarnation；即使 Worker ID 相同，也不能把重启前的会话当作仍在运行。

只有目录的创建、状态更新等短操作使用数据库事务，不能让事务或全局锁跨越模型执行、WebSocket 生命周期或子进程 `wait()`。

### 状态

生命周期与本轮执行状态分别表示，避免“Agent 回答结束”被误解为“会话关闭”。

```text
生命周期：allocated → starting → ready
                         └────→ failed
          ready → interrupted / closed

执行状态：idle → running → idle
                   ↕
              waiting_input
```

- 一轮结束后回到 `idle`，会话可以继续对话。
- `waiting_input` 附带可读原因，例如等待权限确认。
- `interrupted` 不能再次提交 prompt 冒充继续原上下文。
- `closed` 不可再次打开；第一版可另建会话。
- 状态响应附带 `reason` 和更新时间；不只显示“已暂停”。

## 6. 对外接口

所有会话管理接口和 ACP 通道都要求认证。下面是本项目拟定的接口，不是 ACP 标准新增方法。

| 方法与路径 | 行为 |
| --- | --- |
| `GET /healthz` | Gateway 进程存活 |
| `GET /readyz` | 配置和目录存储可用，可接收请求 |
| `GET /v1/agents` | 返回部署配置允许使用的 Agent 和工作区 |
| `POST /v1/sessions` | 分配 Session、确定 owner，尚未创建原生 ACP Session |
| `GET /v1/sessions/{id}` | 查询生命周期、执行状态和原因 |
| `DELETE /v1/sessions/{id}` | 关闭会话，停止并回收对应进程 |
| `GET /v1/sessions/{id}/acp` | WebSocket Upgrade，开始双向 ACP |

### 申请会话

```http
POST /v1/sessions
Authorization: Bearer <token>
Content-Type: application/json

{
  "agent": "my-agent",
  "workspace": "demo"
}
```

```json
{
  "id": "s_123",
  "status": "allocated",
  "acpUrl": "/v1/sessions/s_123/acp"
}
```

返回 `201 Created`。这表示路由资源已分配，不表示 Agent 已初始化或开始干活。第一版不承诺创建接口自动重试去重；客户端应保留成功返回的 ID，未连接的分配资源按超时清理。

调用方通过相对地址建立 WebSocket，完成 `initialize`、必要认证、`session/new`、多轮 `session/prompt`、权限应答和取消。具体消息及握手使用锁定版本的官方 SDK，不手工另写一套 ACP 生命周期。

第一版提供一个基于同一 SDK 的命令行示例客户端演示完整流程，不要求用户手写 WebSocket JSON。

### 查询示例

```json
{
  "id": "s_123",
  "status": "ready",
  "execution": "waiting_input",
  "reason": "Agent 正在等待命令执行权限，请在 ACP 客户端中确认",
  "updatedAt": "2026-11-09T08:00:00Z"
}
```

等待中的权限请求通过 ACP 通道到达客户端，客户端按原始请求 ID 应答。HTTP 状态接口提供说明，不复制一套独立审批协议。

### 错误边界

- HTTP：`401` 未认证，`404` 资源不存在或不可访问，`409` 连接 / 状态冲突，`503` owner 不可达或资源不足。
- 返回结构化 `code`、`message`、`requestId`，明确是否可以重试查询。
- WebSocket 建立后，ACP 方法错误沿用协议错误响应；传输关闭使用明确关闭原因。
- `session/prompt` 等执行请求不由 Gateway 自动重试，JSON-RPC `id` 只用于关联响应，不宣称是持久幂等键。

## 7. Gateway 与 Worker 的内部接口

内部接口仅供 Gateway 使用，采用配置的服务 Token；不能直接暴露到公网。Worker 同样校验工作区、Agent 和会话归属，不能直接信任客户端传入的任意路径或命令。

| 方法与路径 | 行为 |
| --- | --- |
| `GET /healthz` | 存活检查 |
| `GET /readyz` | Worker ID、incarnation、是否接新会话及容量信息 |
| `PUT /internal/sessions/{id}` | 幂等准备外层会话，尚未初始化 Agent |
| `GET /internal/sessions/{id}` | 当前运行状态 |
| `GET /internal/sessions/{id}/acp` | WebSocket ACP 通道 |
| `DELETE /internal/sessions/{id}` | 幂等关闭和清理 |

`PUT` 携带 Agent、工作区、租户和预期 incarnation。重复相同参数返回已有资源；不同参数、错误 incarnation 或已关闭资源返回冲突，不能新启动一个 Agent。

多 Gateway 同时连接同一 Session 时，最终由 owner Worker 原子保证只接纳一个控制连接。Gateway 本地锁不能承担这个保证。

## 8. 主要流程

### 创建与对话

1. 客户端申请外层 Session。
2. Gateway 筛选可用 Worker，Hash 选择候选，获取其 incarnation，原子写入 owner。
3. Gateway 对 owner 调用幂等 `PUT` 准备资源；失败保留可查询错误，不悄悄换机器执行。
4. 客户端打开返回的 ACP 地址；任意 Gateway 查 owner，代理到同一 Worker。
5. Worker 接纳唯一控制连接，启动配置的 Agent 子进程。
6. 客户端通过 SDK 完成初始化和原生会话创建；Worker 记录原生 ID。
7. 客户端发送目标，Agent 处理；文本、工具、权限和结果通过 ACP 双向传递。
8. 一轮完成后会话回到 `idle`；下一轮使用同一个进程和原生会话。
9. 显式关闭时清理进程、连接和待处理请求，保留可查询的关闭状态。

### 取消与超时

- 取消当前执行：使用选定版本支持的 ACP 取消机制，不等于关闭 Session。
- 强制关闭：使用 HTTP DELETE，先停止接收新操作，再终止并回收子进程。
- 初始化、单个 RPC、空闲资源回收使用不同超时；不以普通 HTTP 短超时限制整个 Agent 任务。
- stdout、stderr 独立读取；ACP 响应分发不能因等待子进程退出而阻塞。
- 非 ASCII 输出和非法协议帧返回可定位错误，不允许日志截断导致 panic。

### 客户端断开、Gateway 重启

第一版不实现恢复原 ACP 连接、补发全部事件或重新绑定待处理权限请求。通道断开后 Worker 将该外层会话标记中断，终止并清理对应执行；客户端可以通过任意 Gateway 查询中断原因。

因此第一版“Gateway 无状态”表示没有本机权威会话数据，不表示正在运行的连接可无缝迁移。后续若要求后台独立执行，再增加独立执行生命周期、持久事件游标和明确的重连协议，不能仅靠缓存输出实现。

### 扩容与下线

- Gateway 增减：共享目录不变；已有长连接在优雅退出时尽量保留，强制退出按断流规则处理。
- Worker 增加：更新一致的配置快照，新 Session 使用新环，旧 Session 继续查询 owner。
- Worker 下线：标记 draining，不接纳新的 Session；已有资源仍可访问，直到关闭或到达运维设定的退出期限。
- 从新分配集合移除 Worker，不得同时删除已有会话所需的 owner 地址。
- Worker 崩溃或重启：原 incarnation 的会话显示中断，不自动迁到其他节点重跑。

第一版无自动接管，故不承诺 Worker 故障后继续原任务。读接口可以重试，执行请求不能由代理重发。

## 9. 进程、能力与工作区

### 进程管理

- Agent 命令必须来自服务端配置，以参数数组启动，不通过 shell 拼接用户输入。
- 每 Session 的 runtime task 管理 I/O、待处理 RPC 和执行状态；子进程由独立 supervisor 管理退出与终止信号。
- `wait()`、stdout 读取和终止控制相互独立，不在共享 mutex 内长期等待。
- 使用有界通道和按字节限制的消息 / 缓冲上限。慢客户端达到上限时明确中断，不能无限增长内存或悄悄丢协议消息。
- 关闭时终止进程组并回收直接子进程；进程组隔离在 Unix 实现，脱离进程组的后代清理不夸大保证。强隔离后续交给容器 / 作业对象。

### ACP 客户端能力

Gateway 不自动接管客户端文件系统、终端和权限能力。客户端只声明自己真正实现的能力，Worker 保留请求和应答语义。

如果 Agent 请求客户端执行文件 / 终端操作，调用方必须提供对应处理器；第一版示例客户端只实现演示所需的最小能力。不默认批准所有权限，也不为提高兼容率伪造成功。

### 工作区

`workspace` 是服务端配置名，由 Worker 映射到允许访问的本地目录，外部请求不能指定任意绝对路径。

第一版以预置、可达的工作区为前提：访问某台电脑本地目录的 Session，只分配给该电脑的 Worker。多机器可使用预置副本或挂载，但不由网关承诺代码同步。同一可写目录第一版只允许一个活跃 Session，避免两个 Agent 同时改同一工作树。

认证信息仍由本地 Agent 或适配器管理。日志不记录 Token、完整环境变量或用户凭据。

## 10. 技术与拟定配置

采用 Tokio、Axum / Hyper、官方 ACP Rust SDK、serde、tracing。分布式阶段通过 sqlx 使用 PostgreSQL。

先编译官方 SDK 的最小 WebSocket Server、Client 和 stdio 示例，验证可保留完整双向请求语义，再锁定具体依赖版本和 Cargo.lock。SDK 主版本不等于 ACP 协议版本；第一版选择稳定协议面，远程传输按明确版本做兼容验证。

不把 SDK 已有传输能力直接当成已验证的分布式恢复能力。

拟定 Worker 配置：

```toml
[worker]
id = "worker-a"
listen = "127.0.0.1:8091"
max_sessions = 4

[agents.demo]
command = "/absolute/path/to/acp-agent"
args = []

[workspaces.demo]
path = "/absolute/path/to/demo-workspace"
```

拟定 Gateway 配置：

```toml
[gateway]
listen = "127.0.0.1:8080"

[[workers]]
id = "worker-a"
url = "http://127.0.0.1:8091"
agents = ["demo"]
workspaces = ["demo"]
```

访问 Token 和数据库连接串通过环境变量或部署 Secret 注入；不写在示例配置中。

拟定启动方式：

```bash
agent-gateway worker --config worker.toml
agent-gateway gateway --config gateway.toml
```

本地运行说明提供一个脚本启动 Gateway 和 Worker，并在退出时清理；不为一个入口引入新的 daemon 管理系统。

## 11. 实现计划与阶段验收

按顺序完成，每阶段可独立演示。以下全部是待完成的验收项，不是已通过的测试结果。

### P0：Rust Gateway → ACP Worker → Agent

实现：

1. 验证官方 SDK 的 Server / Client / Proxy 组合，锁定版本，确定 WebSocket 与 stdio 接线方式。
2. 建立一个 crate、两个运行模式、静态配置和健康检查。
3. 实现单 Gateway 的内存会话目录，先使用一个 Worker。
4. 实现内部幂等准备接口、Agent supervisor、双向 ACP 代理。
5. 提供确定性测试 ACP Agent 和示例客户端。
6. 接入一个真实 ACP Agent 或现有适配器，验证多轮对话。

验收：

- 从 HTTP 申请会话，到客户端拿到 Agent 最终回复，全流程真实运行。
- 第二轮消息使用相同原生 Session 和相同 Agent 进程。
- Agent 发出的权限请求可到达客户端，拒绝和批准均能回到正确请求。
- 两个不同工作区的 Session 并发执行时，消息和权限应答不串线。
- 同一 Session 的第二个控制连接被明确拒绝。
- 取消可终止本轮；DELETE 可清理直接子进程并关闭会话。
- RPC 超时、非法 UTF-8 边界截断、Agent 退出和慢客户端均不挂死服务。
- Gateway / 客户端断流后，状态显示中断，执行不会被代理自动重放。
- 提供可复现启动命令、配置和一次真实 Agent 演示记录。

本阶段完成才算“Rust Gateway + ACP Worker 已跑通”。

### P1：最小分布式与扩容

实现：

1. 用 PostgreSQL 保存会话目录，保留内存实现用于单机开发。
2. 两个 Gateway 共用目录，加入静态多 Worker 配置和一致性 Hash。
3. 使用唯一约束、条件更新及 Worker incarnation 保证归属一致。
4. 增加 draining、容量检查和跨节点状态查询。
5. 提供两 Gateway、两 Worker 的本地集群启动示例；入口 LB 使用现成组件。

验收：

- 在两个 Gateway 之间交替请求同一会话，始终到达同一 owner。
- 一致性 Hash 在相同配置下输出一致，新增 Worker 仅影响新会话分配。
- 两个 Gateway 同时准备 / 连接同一会话，只创建一个有效 runtime。
- Worker draining 后不接新会话，已有会话仍能完成对话。
- Worker 重启，即使 ID 不变，旧 Session 也不会被当作新 runtime 继续。
- 杀掉 Gateway 后，其他 Gateway 能查询原会话中断状态。
- Worker 不可达时明确返回错误，不能静默切换到另一 Worker 重复干活。

### P2：有明确需求再做

后台持续执行和重连、持久事件回放、Agent 原生恢复、动态 Worker 注册、工作区迁移、SSE 兼容和 UI。

自动接管需要先解决旧执行停止、原生历史可达、工作区一致性及外部副作用；不能通过一条 Hash 或 lease 就宣布完成。

## 12. 验证与最小可观测性

P0 的关键测试使用真实 Gateway / Worker 进程和确定性的测试 ACP Agent，不只用 mock HTTP。真实模型测试单独运行，记录 Agent / 适配器版本、模型、用量和结果；不把模型延迟计入纯网关转发开销。

最小结构化日志包含：`request_id`、`gateway_session_id`、`worker_id`、`incarnation`、事件类型、耗时和错误。正文默认不落日志。初期使用 tracing 日志和状态 API，不单独搭监控平台。

第一次性能记录保存机器环境、依赖版本、并发 Session 数、请求数、错误率、转发 p50 / p95、内存峰值及子进程数量。先有基线，再决定是否需要连接池、批写和路由缓存，不预先编造性能指标。

文档交付、P0 跑通、P1 分布式验证分别记录完成情况，不能互相代替。

## 13. 参考与设计依据

以下是调研参考；具体 API 以实施时锁定的 SDK 版本为准。

- [官方 Rust ACP SDK](https://github.com/agentclientprotocol/rust-sdk)：复用协议类型、角色和代理能力。
- [官方 HTTP / WebSocket 传输库](https://github.com/agentclientprotocol/rust-sdk/tree/main/src/agent-client-protocol-http)：验证后复用网络传输。
- [ACP 会话建立与恢复](https://agentclientprotocol.com/protocol/v1/session-setup)：原生 ID 由 Agent 返回，恢复取决于能力协商。
- [ACP 远程传输提案](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport)：连接级状态与会话级状态需要区分；传输提案不等于持久恢复保证。
- [Envoy Ring Hash](https://www.envoyproxy.io/docs/envoy/latest/intro/arch_overview/upstream/load_balancing/load_balancers)：首次分配的参考。
- [Istio ConsistentHashLB](https://istio.io/latest/docs/reference/config/networking/destination-rule/)：节点变化会破坏部分亲和性，不能只靠 Hash 固定活跃会话。
- [Orleans 会话位置目录的类似设计](https://learn.microsoft.com/en-us/dotnet/orleans/host/grain-directory)：参考身份到当前实例位置的映射，不引入其完整 Actor 框架。
