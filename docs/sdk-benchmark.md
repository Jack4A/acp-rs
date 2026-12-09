> 新的 2026-11-16 对照已重新构建官方 Rust 5.3.0，并覆盖 JS/TS、Python：[全语言性能报告](sdk-language-performance.md)。JS/Python 当前绑定的持续吞吐落后于官方同语言 SDK，不能从 Rust 核心结果推广。

> Claude 当前使用官方 Agent SDK；本页仅测 ACP 客户端通用核心。当前 Claude 的端到端封装开销见 [claude-agent-sdk.md](claude-agent-sdk.md) 和 [claude-sdk-benchmark.json](claude-sdk-benchmark.json)。

# 独立客户端性能对照

2026-11-11，macOS ARM64，release 构建，2 个 Tokio worker。当前库无官方 ACP SDK/schema 依赖；对照对象是移除依赖前保存于 crate 外的官方 Rust SDK 5.0.0 历史基线二进制，不参与当前构建。它没有在本轮从源码重新构建，结论限于该基线。

两边使用**完全相同的 bench_peer 可执行文件**，相同事件数和 64-byte 正文；每个场景交替执行 12 对，前 2 对预热，保留 10 对，下面取中位数。每次都校验事件和字节数量。初始化单独计时，表中耗时只含 prompt 区间。原始样本、代码与二进制哈希见 [zero-acp-benchmark.json](zero-acp-benchmark.json)。

| 场景 | 指标 | 自主实现 | 官方 SDK 历史基线 |
| --- | --- | --- | --- |
| 5,000 轮，每轮 1 chunk | 总耗时 | 120.2 ms | 391.3 ms |
| 同上 | 客户端 CPU | 110.2 ms | 125.5 ms |
| 同上 | 客户端峰值 RSS | 3.95 MiB | 4.78 MiB |
| 同上 | 单轮 p95 | 28.0 μs | 81.0 μs |
| 500 轮，每轮 128 chunks | 总耗时 | 123.8 ms | 395.4 ms |
| 同上 | 客户端 CPU | 157.9 ms | 373.5 ms |
| 同上 | 客户端峰值 RSS | 3.88 MiB | 4.98 MiB |
| 同上 | 单轮 p95 | 258.0 μs | 811.0 μs |

本地协议负载中，自主实现吞吐更高、CPU 与 RSS 更低。它不是模型首字时间、真实 Agent 总耗时或交付质量对照，也不覆盖 Codex/Claude 原生转换驱动的开销。官方 SDK 提供的协议功能范围更广；本库只实现明确支持的能力，不能据此声称全面超越。并发 LLM 请求的收益需单独验证。

复现自主实现：

```sh
cargo build --release --example bench_client --example bench_peer --offline
python3 scripts/bench_sdk.py
```

可选对照需要外部已构建的历史 bench_client 及同目录 bench_peer：

```sh
python3 scripts/bench_sdk.py --reference /path/to/reference/bench_client
```

默认仅测本库。脚本不下载、安装或链接官方 SDK；外部基线必须使用兼容的同负载 harness。报告在运行开始标为 running，失败标为 failed，不沿用上次成功值。历史源码基准见 [sdk-benchmark-historical.md](sdk-benchmark-historical.md)。
