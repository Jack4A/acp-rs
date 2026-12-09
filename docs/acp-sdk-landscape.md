# ACP SDK 生态与跨语言性能实测

本页保留优化前的生态对照。Node / Python 后续性能改动见 [绑定优化与同批前后对照](bindings-performance.md)。

2026-11-16。这里的 SDK 指 **ACP 客户端 SDK**。调查 15 个仓库，实测 6 种语言的 11 个客户端变体：我们的 Rust/Node/Python、5 种官方语言（Java 两种 JSON 后端）、两个社区 Go 实现。没有把 HTTP 模型 SDK、Agent 本身或协议 Schema 单独的编解码混在速度排名里。

结论：本机三个固定协议负载中，我们的 Rust 核心耗时最低；但 Node/Python 绑定仍明显慢于官方同语言 SDK。**不能宣称 acp-rs 在所有语言上更快，也不能据此推断真实 Agent 更快。** 本轮没有修改产品实现。

## 调查范围

官方入口列出 Rust、TypeScript、Python、Java、Kotlin：[协议仓库](https://github.com/agentclientprotocol/agent-client-protocol#integrations)。其他实现来自[社区 SDK 清单](https://agentclientprotocol.com/libraries/community)。这是官方主线加代表性社区发布包的覆盖，不是按 Stars 排名，也不是完整生态清单。官方 5 种语言的测试版本均核对了当前 release。

| 官方语言 | 包 / 测试版本 | 公开接口 |
| --- | --- | --- |
| Rust | [agent-client-protocol 5.3.0](https://github.com/agentclientprotocol/rust-sdk) | 异步请求、typed 回调和连接运行时 |
| TypeScript | [@agentclientprotocol/sdk 2.7.0](https://github.com/agentclientprotocol/typescript-sdk) | Promise、typed 回调、Web Streams NDJSON |
| Python | [agent-client-protocol 1.0.0](https://github.com/agentclientprotocol/python-sdk) | asyncio、typed 回调、Pydantic 消息类型 |
| Java | [com.agentclientprotocol:acp-core 0.81.0](https://github.com/agentclientprotocol/java-sdk) | 同步 / Reactor 异步；可选 Jackson 2 / 3 |
| Kotlin | [com.agentclientprotocol:acp-jvm 0.34.0](https://github.com/agentclientprotocol/kotlin-sdk) | 协程与 Flow；多平台工程，本次测 JVM |

另外实测 [coder/acp-go-sdk v0.13.5](https://github.com/coder/acp-go-sdk/tree/v0.13.5) 与 [caelis-labs/acp-go-sdk v1.7.0](https://github.com/caelis-labs/acp-go-sdk/tree/v1.7.0)。两者都是社区实现，不因收录于官网而变成官方 SDK。

未进入速度表：Swift 两个固定 release 构建都卡在本地 PackageDescription manifest 链接 ABI 不匹配，尚未编译到客户端代码；C# 缺少 .NET SDK；Ruby 本机 2.6.10 不满足包要求的 3.3+；ironpark Go v0.5.0 要求 1.27.0，本机 1.25.1。其他无已核实发布版本的社区候选也不填估计值。具体版本、来源和排除原因见 [调查清单](../benchmarks/acp/market/inventory.json) 与 [补充来源证据](acp-sdk-market-evidence.json)。这些是测试环境限制，不是 SDK 性能差或有 bug 的证据。

## 统一负载的耗时

| 实现 / 版本 | 5,000 次短请求 ms | 64,000 流式事件 ms | 10 Session ms | 流式峰值 RSS MiB |
| --- | --- | --- | --- | --- |
| acp-rs · Rust 0.1.0 | 86.7 | 83.8 | 20.3 | 4.2 |
| 官方 Rust 5.3.0 | 392.5 | 335.5 | 96.1 | 4.9 |
| acp-rs · Node 0.1.0 | 401.2 | 876.4 | 122.8 | 56.4 |
| 官方 TypeScript 2.7.0 | 159.1 | 272.6 | 95.0 | 82.3 |
| acp-rs · Python 0.1.0 | 1242.7 | 2591.7 | 525.0 | 26.3 |
| 官方 Python 1.0.0 | 500.0 | 782.1 | 216.7 | 50.3 |
| 官方 Java 0.81.0 / Jackson 2 | 695.3 | 2196.5 | 828.1 | 472.5 |
| 官方 Java 0.81.0 / Jackson 3 | 710.5 | 2263.9 | 842.5 | 479.6 |
| 官方 Kotlin 0.34.0 | 580.4 | 1035.7 | 426.1 | 226.1 |
| Go coder 0.13.5 † | 135.0 | 341.4 | 85.0 | 10.1 |
| Go caelis 1.7.0 † | 283.0 | 1658.5 | 381.4 | 11.0 |

越低越好。† Go 为**单独批次**，1 组预热 + 3 组测量；其余 9 个客户端为同一轮换批次，2 组预热 + 8 组测量。表中都是正式样本中位数。Go 可用于数量级参考，不作为与九客户端交错采样的严格配对排名。

- 短请求：1 Session，5,000 轮，每轮 1 个 64-byte 文本通知。
- 流式：1 Session，500 轮，每轮 128 个通知，共 64,000 个事件。
- 并发：10 Session，每个 100 轮、每轮 16 个通知，共 16,000 个事件。所有 Session 共用一个 ACP 连接。协议源单线程，因此不代表 10 路模型推理吞吐。
- 三个负载使用同一 release Rust stdio 协议源。每轮检查结束原因、事件数、字节数和首事件；报告汇总再次检查 Session/轮次唯一性。

共 294 次进程采样、637,000 轮 prompt、8,330,000 个文本事件，全部完成计数校验。正式测量不调用远程模型，不消耗 LLM 额度；启动、安装和下载不计入 prompt 耗时。

## CPU、首事件与预热影响

| 实现 | 流式 CPU ms | 流式首事件中位数 ms | 流式每轮 p50 ms | 最后 1/4 轮 p50 ms |
| --- | --- | --- | --- | --- |
| acp-rs · Rust 0.1.0 | 69.316 | 0.074 | 0.163 | 0.163 |
| 官方 Rust 5.3.0 | 322.251 | 0.321 | 0.669 | 0.671 |
| acp-rs · Node 0.1.0 | 1125.894 | 0.098 | 1.736 | 1.729 |
| 官方 TypeScript 2.7.0 | 354.750 | 0.067 | 0.502 | 0.486 |
| acp-rs · Python 0.1.0 | 2184.402 | 0.156 | 5.157 | 5.122 |
| 官方 Python 1.0.0 | 739.244 | 0.306 | 1.518 | 1.510 |
| 官方 Java 0.81.0 / Jackson 2 | 4804.726 | 0.134 | 3.603 | 3.490 |
| 官方 Java 0.81.0 / Jackson 3 | 5043.460 | 0.138 | 3.685 | 3.542 |
| 官方 Kotlin 0.34.0 | 2683.562 | 0.133 | 1.645 | 1.586 |
| Go coder 0.13.5 † | 450.286 | 0.081 | 0.657 | 0.637 |
| Go caelis 1.7.0 † | 2208.094 | 0.105 | 3.325 | 3.307 |

每个格子是“每进程对应统计量”的跨样本中位数；p50 不是把所有进程的轮次直接混池计算。首事件是本地固定响应的通知延迟，不是模型推理 TTFT。最后 1/4 轮另算，用来观察同一进程内的预热变化，不能替代长时间稳定态实验。

每次均启动新进程，包括新 JVM。预热组只用于排除整组样本，不会把 JIT 编译状态继承给下一次 JVM。Java/Kotlin 使用默认 GC/堆/线程配置，未做 JMH 长时间预热，**不能从本表推出长期运行的 JVM 服务吞吐上限**。JVM 第一次 CPU MXBean 查询还在测量区间内，未扣除测量设置成本；JNI 仅在报告点读取 RSS，不参与 ACP 消息收发。

RSS 是客户端自身进程从启动到报告点的峰值，包括解释器/JVM、堆、SDK 与逐轮记录；排除子进程协议源。它不是 SDK 净分配，不能把 Java 的默认堆行为说成协议本身需要这么多内存。Node 官方在报告点前关闭连接，RSS 同样包含那之前的生命周期。CPU 是客户端自身累计 CPU，不含 peer，多线程 CPU 可高于墙钟。

## 初始化与完整进程

| 实现 | 短请求批次完整进程 ms | SDK 初始化 + 建立 Session ms |
| --- | --- | --- |
| acp-rs · Rust 0.1.0 | 120.7 | 20.3 |
| 官方 Rust 5.3.0 | 413.2 | 8.1 |
| acp-rs · Node 0.1.0 | 685.6 | 8.5 |
| 官方 TypeScript 2.7.0 | 484.6 | 9.4 |
| acp-rs · Python 0.1.0 | 1327.6 | 24.4 |
| 官方 Python 1.0.0 | 810.0 | 20.0 |
| 官方 Java 0.81.0 / Jackson 2 | 1066.4 | 271.5 |
| 官方 Java 0.81.0 / Jackson 3 | 1143.2 | 281.4 |
| 官方 Kotlin 0.34.0 | 907.9 | 119.4 |
| Go coder 0.13.5 † | 未独立测量 | 9.3 |
| Go caelis 1.7.0 † | 未独立测量 | 9.3 |

完整进程耗时还包括运行时启动、模块/类加载、prompt、JSON 报告和关闭；不是单纯冷启动。表中的 SDK 初始化列不含 Node/Python 单独记录的 import_ms，也不包含 JVM 全部类加载。编译语言驱动的 import_ms=0 是占位，不能解读为类加载无开销。完整的逐样本 import_ms、初始化与进程时间保存在 JSON 中。

## 对 acp-rs 的意义

Rust 核心在这三个共同负载上有优势；Node/Python 的每事件原生边界、异步唤醒和对象转换路径值得优先分析。源码能指出这些路径存在，本轮没有 profiler 分解，不能断言某一环节占多少。优化应保留全部事件、顺序、背压与取消语义，不能靠少解析/少交付取得更快结果。

官方 SDK 的类型范围、验证与扩展能力不同；公共接口和基准记录方式也有成本。本表衡量“指定版本公开 API + 驱动”的共同使用负载，不评价语言固有速度或完整功能等价。之前发现我们的顶层 `_meta` 保留仍有缺口，详见 [Schema 对比](acp-repository-comparison.md)，本轮没有掩盖或修复它。**快不能替代协议兼容。**

此前六客户端的 [真实 OpenCode 对照](sdk-language-performance.md#真实-opencode-对照) 已显示：远端模型与 Agent 成本占主导时，没有证明稳定端到端提速。本轮新增语言只跑本地协议源，没有新增真实模型质量、权限/取消或 Agent 性能结论。

## 环境、复现和证据

Apple M3 Pro，11 逻辑核心，36 GiB，macOS 26.5.1 ARM64；Rust 1.99.0、Node 24.2.0、Python 3.12.11、Go 1.25.1、JDK 23.0.1、Kotlin 2.2.20。Tokio worker 与 Go GOMAXPROCS 均为 2，其余运行时使用上述默认配置；没有 CPU 隔离，不是 1 核部署容量测试。

各组顺序执行，未并行跑压测或编译。Go 从测试器间接启动重复收到 OS SIGKILL，而直接启动可通过；签名刷新未解决，也未关闭任何系统防护。没有确证是哪项系统策略造成，因此单独保存批次与限制，不把失败算成 SDK 超时/慢。

[复现步骤与驱动说明](../benchmarks/acp/market/README.md)；[所有正式/预热样本、定义和哈希](acp-sdk-market-performance-results.json)。定义、版本及二进制哈希在对应批次运行前记录。原始逐轮记录本地归档为 `test-results/sdk-performance/market/raw-traces.tar.gz`，SHA-256 `80b9c12e26b56df9cd6ecdd0f991570ce8441da8260e914ba0fb80a5a7ac73aa`；未把大量原始 trace 或依赖缓存提交到仓库。机器 JSON 包含生成报告时新加的汇总/手工批次驱动哈希；它们没有改变已测客户端实现。
