# toolHooks v1

这是本项目的可选 ACP 扩展。它要求 Agent 在执行工具和向模型交付成功结果时等待宿主决策。标准的 `session/update` 仅供观察，`session/request_permission` 继续负责权限审批。扩展依赖 Agent 正确执行协议，不能约束绕过协议的进程。

## 能力协商

仅在注册决策回调后，客户端才在 `initialize.params._meta` 中发送如下字段。

```json
{"toolHooks":{"version":1,"before":true,"after":true,"timeoutMs":5000}}
```

Agent 在 `initialize.result._meta.toolHooks` 中明确确认版本和已启用的阶段。可以只协商一个阶段。任何请求的阶段未获确认，客户端关闭连接并返回 `Unsupported`。不要把请求中的能力原样回显给不支持的适配器。

启用后，每条 `session/prompt` 都包含字符串 `_meta.toolTurnId`。Agent 必须将其带回该轮的每个决策请求。追加输入沿用当前轮次，排队输入在真正提交时获得自己的轮次。每次请求使用独立的 JSON-RPC ID。同一次工具调用的两个阶段沿用同一个 `toolCallId`。

## 执行前

Agent 在执行前发送请求并等待响应。

```json
{"jsonrpc":"2.0","id":"pre-1","method":"_session/before_tool","params":{"sessionId":"s","turnId":"1","toolCallId":"t","name":"Read","input":{"file_path":"draft.txt"}}}
```

| result | Agent 行为 |
| --- | --- |
| `{"action":"continue"}` | 按原参数继续原生权限检查 |
| `{"action":"deny","reason":"Editing disabled"}` | 停止该次调用，向模型说明拒绝原因 |
| `{"action":"replace_input","input":{"file_path":"public.txt"}}` | 用完整参数对象替换输入，再做原生校验和权限检查 |

没有自动批准权限的返回值。未收到有效决策时必须拒绝执行。宿主异常、处理超时和取消都不能成为继续执行的理由。

## 执行后

工具成功后，在将结果发给模型前发送请求。`input` 是实际执行的参数，`output` 是原始结果，可为任意 JSON 值。没有执行或执行失败的工具不发此请求。

```json
{"jsonrpc":"2.0","id":"post-1","method":"_session/after_tool","params":{"sessionId":"s","turnId":"1","toolCallId":"t","name":"Read","input":{"file_path":"public.txt"},"output":{"content":"original"}}}
```

| result | Agent 行为 |
| --- | --- |
| `{"action":"continue"}` | 交付原结果 |
| `{"action":"replace_output","output":{"content":"filtered"}}` | 交付符合工具返回结构的新结果 |

无效决策或 JSON-RPC 错误应停止当前轮。替换结果无法撤销操作，无法改变先前已产生的通知、日志或遥测。观察历史的脱敏和字节预算不作用于决策请求。仅向可信处理函数提供原始数据。

## 超时与取消

阻塞请求的最长等待时间由 `timeoutMs` 配置，默认 5000 毫秒。并发决策数受连接的 `hookCapacity` 限制，默认 256。宿主会拒绝过期轮次、未知会话和超限请求。Agent 取消单次请求时，发送 `$/cancel_request` 并带上原 JSON-RPC `requestId`。取消、会话关闭或连接中断后必须忽略迟到的响应。宿主回调可能仍有代码在执行。

## Claude 适配器

Claude 使用 [PreToolUse 和 PostToolUse](https://code.claude.com/docs/en/hooks) 分别处理两阶段。外部 CLI 的最低版本按本项目验证的 2.1.322 设置。未指定启动器且 PATH 中没有 Claude 时，启用决策回调会使用官方 Agent SDK 0.3.322 自带的 CLI。未启用决策回调时沿用原先的启动方式。旧 CLI 和只支持通知的 Agent 可继续使用观察回调。

运行 `cargo test --test tool_control` 验证协商、改写、取消和错误路径。使用配套 Python 仓库的 `scripts/verify_claude_hooks.py` 可在本地用真实 CLI 和模拟模型端点检查执行结果，无需付费模型。
