# OpenCode 10 会话资源实测

历史结果：使用原 POC（官方 SDK 执行核心），不代表 2026-11-11 自主核心的测量；新版对照见 [sdk-benchmark.md](sdk-benchmark.md)。

日期：2026-11-10。机器：Apple M3 Pro，11 个逻辑核心，36 GiB 内存。OpenCode 2.1.4，模型配置 `configured-provider/GLM-5.3`，Rust 客户端使用 release 构建。使用真实 OpenCode 和现有模型服务。

## 结果

CPU 的 100% 表示占满一个核心，不是占满整台机器。内存为 Rust 客户端及其整个子进程树的 RSS 合计。

| 模式 | 整段峰值 RSS | 工作后空闲平均 RSS | 执行两轮平均 CPU | 工作后空闲 CPU | 整段约 1 秒窗口 CPU 峰值 | Rust 客户端峰值 RSS |
| --- | --- | --- | --- | --- | --- | --- |
| 1 个进程入口 / 1 Session | 509 MiB | 509 MiB | 13.6% | 1.6% | 78.2% | 5.00 MiB |
| 10 个进程入口 / 10 Session | 4.92 GiB | 5033 MiB | 30.0% | 3.6% | 215.6% | 7.73 MiB |
| 1 个进程入口 / 10 Session | 0.58 GiB | 597 MiB | 12.4% | 2.4% | 90.2% | 6.06 MiB |

单进程承载 10 个 Session 的峰值 RSS 比 10 个独立入口低约 **88.1%**。这说明 OpenCode 的固定进程成本在本测试中占主要部分；Rust 封装自身不到 8 MiB。共享进程不是共享同一个 Session：10 个原生 Session 使用不同 ID，各自两轮记住自己的会话专属代号，均通过检查。

`opencode acp` 会再启动一个 OpenCode 服务进程。因此独立 10 会话的稳定状态是 20 个 OpenCode 进程加 1 个 Rust 客户端；共享 10 Session 稳定状态是 2 个 OpenCode 进程加 1 个 Rust 客户端。启动或执行时还采到短暂辅助进程，进程数峰值分别为 22 和 4。没有把用户原本运行的 OpenCode 计入。

10 个独立入口的 CPU 峰值约 216%，即约 2.16 个核心，主要发生在启动阶段；在 11 核机器上约占整机 CPU 容量的 19.6%。执行两轮平均约 30%，工作后空闲约 3.6%。第一次空闲窗口仍有启动后初始化工作，因此表中空闲数据采用对话完成后的 10 秒窗口。

## 工作负载和成功检查

每组启动后空闲 10 秒，所有 Session 同时执行第一轮，待第一轮全部结束后同时执行第二轮，再空闲 10 秒并关闭。

- 第一轮：记住此 Session 独有的 `RESOURCE-SESSION-<index>-42`，只回复 ACK 和代号。
- 第二轮：不再提供代号，要求回忆代号，并用约 250 个英文单词解释连接池和背压；不使用工具。
- 三组共 42 次真实 prompt，全部返回 `end_turn` 并包含各自正确代号。共享进程组的 10 个 Session 可以同时提交，不需要客户端串行。
- 所有 shutdown 均成功，结束后未发现本次采到的残留进程。

本轮目的仅为测文本对话和事件传递时的本地资源，不包含编译、大型搜索、浏览器、MCP 或长时间累计上下文。模型推理在远端；CPU 较低不代表本地运行了低成本模型推理。

## 第二轮延迟

| 模式 | 单 Session p50 | 单 Session p95 | 整组第二轮约耗时 |
| --- | --- | --- | --- |
| 1 个进程入口 / 1 Session | 2.35 s | 2.35 s | 2.40 s |
| 10 个进程入口 / 10 Session | 6.50 s | 17.95 s | 17.91 s |
| 1 个进程入口 / 10 Session | 8.06 s | 19.65 s | 19.55 s |

每组只跑一次；10 Session 的 p95 用 nearest-rank，样本量 10 时就是最大值。顺序运行三组，未随机化服务端负载或控制缓存，所以这些时间不能用于证明共享进程更快或更慢。并发时延明显增长，但本轮 CPU 没有占满，不能仅凭这些数据把瓶颈归因于 Rust 或 OpenCode；远端并发、网络和调度尚未单独定位。

## 采样方法与限制

[资源采样脚本](../scripts/perf_opencode.py) 每约 250 ms 读取 `ps`，从 Rust 根进程递归跟踪子进程，也继续跟踪已经采到但被重新托管的后代。每个 PID 的累计 CPU 时间做差分，按实际墙钟时间计算 CPU；不使用 `ps %cpu` 的生命周期平均数。峰值按约 1 秒的滚动窗口计算。

RSS 会重复计算共享页，不等于物理内存净增量，也没有测 PSS / physical footprint。采样会漏掉两个采样点间创建并退出的极短进程，因此 CPU 与峰值也存在采样误差。本次没有测 swap、长期内存泄漏、吞吐极限或断线恢复。每轮 180 秒超时只存在于负载脚本中，库本身没有新增限制。

## 复跑

```sh
cargo build --release --example load
python3 scripts/perf_opencode.py
```

脚本要求 macOS / Unix 的 `ps`、`sysctl`，使用 `~/.opencode/bin/opencode` 和 `~/.config/opencode/opencode.json` 中已有的模型设置，要求允许访问模型服务和 OpenCode 本地日志目录。只读取模型名称用于元数据，不复制凭据，不修改全局配置。脚本拒绝权限请求；此负载不需要执行工具。

[负载示例](../examples/load.rs) 没有修改生产库实现。[机器可读汇总](performance-results.json) 可用于后续对比。完整原始记录在本地 `test-results/resources-20261110-115845/`：每组的 `samples.csv`、`agent.json`、`resources.json` 以及根目录 `report.json`；该目录已忽略，汇总保留原始报告 SHA-256。
