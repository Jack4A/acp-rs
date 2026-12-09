> 历史基准，使用旧 schema/适配层。当前完全独立实现见 [sdk-benchmark.md](sdk-benchmark.md)。

# 与官方 Rust SDK 的性能对照

2026-11-11。本机 macOS ARM64、rustc 1.99.0、release、同一个 Rust 二进制、2 个 Tokio worker threads。对照 official agent-client-protocol 5.0.0，两侧均使用 ACP v1 / schema 1.15.1。

## 方法

使用同一个真实 stdio 子进程作为**固定协议事件源**：不调用 LLM，也不冒充真实 Agent 功能验收。这样可以单独量出客户端开销。真实 Codex / Claude / OpenCode 的功能验收另见 [testing.md](testing.md)。

每个场景交替先跑 ours / official，再反过来。预热 2 对，正式 10 对独立进程采样。相同 prompt 数、消息数、每条正文 64 字节、JSON-RPC 线格式与输出校验。两侧都消费 typed SessionNotification 并检查全部正文事件和字节数，没有一侧省略事件解析。

- Roundtrip：每个采样执行 5,000 轮，每轮 1 个正文事件。
- Streaming：每个采样执行 500 轮，每轮 128 个正文事件，共 64,000 个事件。
- CPU：getrusage(RUSAGE_SELF)，只统计客户端 CPU，排除子进程。
- RSS：客户端进程 peak RSS 的采样中位数，排除 Agent/协议源进程；不能拿来代表整个本地 Agent 的内存。
- 耗时：prompt 阶段单独计时，排除启动和关闭；另存初始化/总耗时。每轮 p50/p95 先在单次采样内计算，再对 10 次取中位数。

官方侧使用公开的 Client.v1/connect_with/build_session/send_prompt/read_update/MatchDispatch API；本项目侧使用 start/next_event/result。实现见 [bench_client.rs](../examples/bench_client.rs) 与 [bench_peer.rs](../examples/bench_peer.rs)。

## 结果

| 场景 | 指标 | 自主客户端 | 官方 SDK 5.0.0 |
| --- | --- | --- | --- |
| Roundtrip | 5,000 轮 prompt 耗时 | 121.58 ms | 391.85 ms |
| Roundtrip | 客户端 CPU | 116.44 ms | 123.83 ms |
| Roundtrip | 每轮 p50 / p95 | 22 / 28 µs | 77 / 81 µs |
| Roundtrip | 客户端 peak RSS 中位数 | 4.23 MiB | 4.77 MiB |
| Streaming | 64,000 事件 prompt 耗时 | 118.51 ms | 391.54 ms |
| Streaming | 客户端 CPU | 150.21 ms | 370.43 ms |
| Streaming | 事件吞吐 | 540,052 /s | 163,459 /s |
| Streaming | 每轮 p50 / p95 | 232 / 249 µs | 786 / 803 µs |
| Streaming | 客户端 peak RSS 中位数 | 4.17 MiB | 4.98 MiB |

加入交互观察与状态后的本次固定流式负载，客户端 CPU 下降约 **59.5%**，事件吞吐约 **3.30 倍**，客户端 peak RSS 中位数下降约 **16.2%**。简单 roundtrip 的 CPU 下降约 6.0%。这是 SDK 处理开销，不代表模型首字或交付速度同比提升。

未做 CPU 隔离、置信区间、长期内存增长、复杂工具 payload 或所有平台的性能声明。完整逐次数据、源文件 SHA-256、启动/总耗时均在 [sdk-benchmark-results.json](sdk-benchmark-results.json)。没有把原先 POC 的 40-session 资源测试移花接木到新核心。

## 复现

```sh
cargo build --release --example bench_peer --example bench_client
python3 scripts/bench_sdk.py
```

脚本默认输出本地 test-results/sdk-benchmark.json，正式文档中的 JSON 是本次记录副本。无需模型额度，不启动外部 Agent，不提高并发阶梯。
