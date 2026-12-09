# 与 agentclientprotocol/agent-client-protocol 仓库的比较

2026-11-16，核实仓库 main 为 `13b765828f961812f0c78ae577220e994209fa2f`。

这个仓库维护协议规范、JSON Schema、Rust 消息类型和生成工具。其 Rust crate 是 **agent-client-protocol-schema 1.18.0**。README 明确将实现 Agent/Client 的用户引导到另一个 **rust-sdk** 仓库的 **agent-client-protocol** 运行时 crate。它的 package.json 是 private 的 `@agentclientprotocol/schema` 文档/生成工程，不是另一个可安装的 JS Agent 运行时 SDK。

| 对象 | 职责 | 与我们测试的关系 |
| --- | --- | --- |
| 本仓库 `agent-client-protocol` | 协议、wire types、Schema 生成 | 本次直接测 Rust Schema 编解码 |
| `rust-sdk` 的 `agent-client-protocol` 5.3.0 | 连接、传输、Agent/Client 运行时 | 已做完整 SDK 性能对照 |
| `typescript-sdk` / `python-sdk` | 各语言运行时 SDK | 已分别与我们的同语言接口对照 |
| 我们的 `acp-rs` 0.1.0 | 自有 ACP 客户端、会话/Turn、Agent 启动及原生适配、JS/Python API | 使用同一 ACP 协议，并非另一套协议标准 |

更直接的证据：上轮官方 Rust 基准的 Cargo.lock 已锁定 Schema **1.18.0**，本机发布包的 `.cargo_vcs_info.json` 指向上述 **同一个提交**。因此上轮不是漏测了一个新 SDK；官方运行时的测试已经包含这个仓库发布的类型代码。但“包含它”不等于“单独测过它”，所以本轮进一步拆出类型层测试。

来源：[README](https://github.com/agentclientprotocol/agent-client-protocol/blob/13b765828f961812f0c78ae577220e994209fa2f/README.md)、[Schema Cargo.toml](https://github.com/agentclientprotocol/agent-client-protocol/blob/13b765828f961812f0c78ae577220e994209fa2f/agent-client-protocol-schema/Cargo.toml)、[package.json](https://github.com/agentclientprotocol/agent-client-protocol/blob/13b765828f961812f0c78ae577220e994209fa2f/package.json)。当前稳定 wire protocol 为 **1**，不能把 Schema 版本 1.18.0、运行时版本 5.3.0 当作协议版本。

## 单独的 Schema 编解码实测

release + thin LTO，同一编译器，同一份基准源码、相同输入字节，分别构建我们和官方的二进制。官方关闭仅用于 JSON Schema 生成的 schemars 特性。两边依赖图独立，避免官方 serde_json 的 preserve_order 特性通过 Cargo feature 合并改变我们正常的依赖行为。产品库不添加官方 ACP 依赖。

每种消息解析 100,000 次、预解析对象编码 100,000 次；交替先后运行，预热 2 对、正式 8 对，取中位数。每次测量前都检查共同负载的全部输入字段在序列化后保留，不能通过丢弃字段取得快的数字。没有传输、Agent 进程、Tokio/事件循环、FFI 或 LLM。

单位 ms，每个单元格为 **我们 / 官方**，越低越好：

| 消息 | JSON → 类型，10 万次 | 类型 → JSON，10 万次 |
| --- | ---: | ---: |
| 64-byte 文本通知 | 49.3 / 44.8 | 18.1 / 17.1 |
| 包含 diff 与 rawOutput 的工具更新 | 257.9 / 271.5 | 95.4 / 97.0 |
| 带两个选项的权限请求 | 136.5 / 199.4 | 42.5 / 41.9 |

类型层不存在统一的优势：文本通知官方较快，工具更新接近，权限请求解码我们较快、编码接近。不能把上轮完整 Rust SDK 的约 4 倍吞吐归因为“我们的 JSON/Schema 实现快 4 倍”；本次不同层次的实验不支持这个结论。Schema 单测也不能替代之前的进程、会话和事件循环对照。

两边序列化长度并不总相同。文本通知输入 178 bytes（含结尾换行），我们输出 **194 bytes**、官方 **177 bytes**：当前我们的 ContentChunk 会额外输出 `messageId: null`。工具更新两边均 1211 bytes，权限请求均 423 bytes。长度差异保留在结果中，编码时间不能假装是在输出完全相同的字节序列。

## 发现的兼容性差距

另加了两个独立的字段往返检查，给文本通知和权限请求的**顶层**各增加一个合法 `_meta`：

| 检查 | 我们 | 官方 |
| --- | --- | --- |
| SessionNotification 顶层 `_meta` 保留 | 丢失 | 保留 |
| RequestPermissionRequest 顶层 `_meta` 保留 | 丢失 | 保留 |

原因可直接定位到 `src/schema.rs`：这两个结构体当前没有顶层 meta/flatten 字段。ContentChunk 或工具载荷内部的扩展字段保留，并不代表所有层级都完整保留。报告状态明确标为 **completed_with_compatibility_gaps**，没有把检查失败藏成全通过。

这说明官方 Schema 的完整性值得学习，我们仍是支持已实现能力的客户端，不应宣称完全替代官方全部 wire types。跨系统追踪等用途可能依赖 `_meta`；在扩展兼容性承诺前，应先补齐字段保留、缺省字段输出策略及对应回归验证，再谈微小编解码优势。本轮按要求做比较和记录，没有修改产品实现来掩盖差异；这些缺口仍待修复。

这两个探针不是完整的 ACP 一致性测试，也没有证明官方所有扩展都能任意往返。输入/类型范围、未知值策略和结构化程度不同，不能仅凭三条良性消息评价完整实现质量。

## 证据与复现

[实测结果、所有采样及字段探针](acp-schema-performance-results.json)；[仓库来源信息](acp-repository-evidence.json)；[完整 SDK 多语言性能报告](sdk-language-performance.md)。

```sh
cargo build --release --locked --offline --manifest-path benchmarks/acp/schema/Cargo.toml \
  --features ours --target-dir test-results/sdk-performance/schema/ours-target
cargo build --release --locked --offline --manifest-path benchmarks/acp/schema/Cargo.toml \
  --features official --target-dir test-results/sdk-performance/schema/official-target
python3 benchmarks/acp/schema/run.py
```

依赖未缓存时先移除 --offline 完成准备；测量阶段顺序运行，不并行编译或跑其他压测。不要同时启用两个 features；基准会拒绝这种构建。
