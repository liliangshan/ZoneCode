# Z01 验收：模型请求归属、统计与最终答复

2026-12-16，macOS arm64。对应[实施文档 Z01](../chat-execution-task-flow-implementation.md#z01)。只在 ZoneCode 使用临时项目、独立 CLI 配置和本机回环模拟模型。以下统计均来自夹具，不代表在线费用或实际缓存效果。

## 实现与判据

- [中转](../../src-tauri/src/runtime/relay.rs)在绑定路由后分配请求身份，[供应商适配器](../../src-tauri/src/providers/cli.rs)在发送、取得 CLI 响应消息 ID、完成解码时通知原执行。原生 Messages 使用真实消息 ID，Chat 和 Responses 使用转换时生成的消息 ID。发出工具帧之前完成参数校验和调用登记。子请求按父调用分域，不用工具名匹配。
- [请求记录](../../src-tauri/src/runtime/presentation.rs)以每个执行为边界。消息 ID 缺失或冲突时保留可见文字，不猜最近归属。重复统计不累加，供应商已确认字段优先，具名 SDK 消息可补空缺；上下文占用不使用多次请求的合计代替。旧单轮统计保留兼容入口。
- [CLI 事件](../../src-tauri/src/runtime/stream.rs)合并同块重放。终态只补同源快照缺失的后缀；冲突保留原文并标记 `terminalConflict`。以最后主请求的完整回答摘要校验片段；[队列](../../src-tauri/src/runtime/queue.rs)提交整项成功结果后才发最终引用。期间步骤、取消、断流和未完成工具不冒充最终答复。
- 新历史用 `requestTrace` 保存请求、正文 UTF-8 结束偏移和片段引用，不复制模型正文、不保存工具参数或思考内容。父调用仅存摘要。[历史投影](../../src-tauri/src/storage/recovery/history.rs)核对行 ID、结果和字节边界，无有效证据时走原正文。工具过程的持久化和折叠属于 Z03，不在此处提前改动。
- [桌面投影](../../src/bridge/requestProjection.ts)把统计放到对应请求末尾。共享 `request/usage` 只更新当前订阅已绑定的执行及请求，忽略重复和过期修订。三项输入完整且分母为正时计算命中率，否则显示 `—`；旧历史不改计量口径。

## 复测结果

| 检查 | 结果 |
| --- | --- |
| [三协议回环](../../src-tauri/src/runtime/tests/streaming/request_trace.rs) | Messages、Chat、Responses 各 3 次 POST，合计 9 次，无额外请求。两次「检查文件」均保留；调用顺序 c1/c2/c3、回包 c1/c3/c2；同结果重放不新增卡片；迟到用量仅补 R2。另测缺失及冲突 ID、旧执行、仅终态、部分快照、失败、取消、截断和父子同名调用。 |
| 默认 Rust 串行回归 | 库 189 项、应用 6 项通过，27 项默认忽略，0 失败。包含三协议的完整响应、SSE、取消、HTTP 错误、上游错误和截断。 |
| 真实 CLI 2.1.141 隔离回环 | 单独运行 `installed_responses_cache`、`installed_stream_and_interrupt`、`installed_relay_failures`、`installed_toolbar`，4 项通过。检查真实 CLI 的统计恢复、停止、错误、父子三次请求隔离；三次步骤执行只生成一个整项结果，前两次无最终引用。 |
| 共享协议和静态检查 | `npm run typecheck`、`npm test`（19 项）、离线 `npm run test:protocol`（TS 7、Rust 7，包含在相应回归内）、`cargo fmt --check` 和默认 `cargo clippy --all-targets -- -D warnings` 通过。 |
| Chromium + WebKit | [执行](../../tests/browser/execution.spec.ts)和会话切换共 28 项、[共享聊天探针](../../tests/browser/chat-probe.spec.mjs)32 项，复测全部通过。首次增加恢复断言时在 320px 直接点击隐藏的桌面侧栏，两个浏览器均超时；保留窄屏断言，恢复桌面宽度再切区后通过。 |

## 浏览器比对

参照原生单轮页脚、相邻 Read 工具卡，以及共享聊天 VS Code 探针 320px / 760px。实测 1120px 深色下展开工具后补统计，卡片保持展开；无重复请求标题和第四组整轮统计。三组分别显示 84.62%、0%、—。320px 浅色悬停检查长数字，页脚自然换行、无横向溢出。切换到并行区再返回，三组统计、两段相同进度和三段最终文本引用均恢复，不重发任务。

本地证据在 `tests/.data/chat-execution-task-flow/`：`z01-red*.log`、`z01-all.log`、`z01-real-final.log`、`z01-recheck.log`、`z01-shared.log`，以及 `reference/` 和 `browser-recheck/` 中的截图。未测 Windows/Linux 实机和在线计费模型；未安装、推送或发布。
