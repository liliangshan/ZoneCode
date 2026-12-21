# Z03 验收：任务过程与最终答复

2026-12-16，macOS arm64，Rust 1.99.1、Node 25.8.1。对应[实施文档 Z03](../chat-execution-task-flow-implementation.md#z03)。验证在 ZoneCode 仓库内进行，使用临时项目、受控子进程、本机回环模型和浏览器 IPC 夹具。没有向在线模型发送请求，没有修改已安装扩展、真实会话或中控，未推送、发布。

## 展示依据

- [队列认领和结算](../../src-tauri/src/runtime/queue.rs)为同一任务保留首次结构化执行的展示锚点。`cli-user-<anchor>` 只记原始用户输入一次；物理记录仍是 `cli-reply-<executionId>`。执行 ID 决定停止和交互权限，展示别名没有操作权限。
- [保存](../../src-tauri/src/runtime/submission.rs)沿用 `requestTrace.format = 1`，每次执行只追加本次增量。正文只写在 `Event.text`，片段引用按 UTF-8 字节边界切片。工具仅保留公开名称、调用摘要、位置、边界与状态；没有输入、原始结果、私有推理或自动压缩正文。[恢复](../../src-tauri/src/storage/recovery/history.rs)对照[执行序号和队列证据](../../src-tauri/src/runtime/presentation/task.rs)，仅整项成功可保留最终片段。缺少结构化字段的旧记录仍按原消息呈现。
- [执行桥](../../src/bridge/execution.ts)和[历史入口](../../src/bridge/layoutHost.ts)共用[任务投影](../../src/bridge/taskProjection.ts)。同一锚点只追加一次；正文按执行次序与包序号更新，临时丢订阅不占用落盘终态修订。同修订只采纳已绑定请求的较新用量，不能替换正文或折叠偏好。共享协议的 [TypeScript](../../packages/chat-protocol/index.ts) 和 [Rust](../../src-tauri/src/protocol.rs) 校验使用[同一组样例](../../packages/chat-protocol/samples.json)。

## 行为与回归

| 场景 | 实际结果 |
| --- | --- |
| 直接问答 | 单请求用量、仅有整轮汇总分别测试。实时和切区返回都只有一份用量脚注，不创建空过程区。 |
| 连续工具、搜索和复制 | 正文和三条 Bash 命令在同一过程区，工具组显示「执行了 3 条命令 · 1 条失败」。折叠后新增内容不撑开。流式更新期间选区保留，选区复制得到「进度内容」，最终复制只得到「最终答案」。搜索命中临时展开，Esc 还原。 |
| 三次执行 | 一次提交、三次订阅，只有一个用户气泡和一个助手锚点。前两步不显示完成，第三步成功时仅第三步进入最终区；手动展开后切区重挂不重折、不重新提交。 |
| 异常与交互 | 收起过程后授权和问题仍可见。失败、未知和取消都不提升中间回复。失败原因只显示一次；重挂不再弹出已关闭的交互，待核对队首不会因旧轮询再订阅。 |
| 快照与订阅 | 迟到的旧补丁、重复追加、历史空快照、别名重排不能替换已确认答复。用量独立更新；切换德语及键盘展开后偏好保留。订阅前已完成时按已保存执行恢复；缺少证据时显示待核对，即便队列为空也不显示成功。两种情况均只有一次提交和一次订阅。 |
| 图片 | 成功的 Read 位图在折叠区外只有一张，可放大；切区后仅恢复安全摘要，不按路径重读。新旧两种回复都保留独立的 `image-result-<taskId>` 用户行，草稿不变，无二次模型投递。 |
| 安全与导出 | [原生测试](../../src-tauri/src/runtime/tests/streaming/request_trace.rs)覆盖伪造成功、错误锚点、重复执行序号、非法字节边界、陌生版本和夹带原始参数。[真实工作流测试](../../src-tauri/src/runtime/tests/toolbar.rs)核对原始记录与 Markdown：一段用户、一段助手，三次执行各自的同文回复各出现一次，不按字符串去重，不输出工具载荷或内部步骤指令。 |
| 重启与人工核对 | [断点](../../src-tauri/src/runtime/tests/checkpoints.rs)覆盖保存前、认领后、写入后和结算未通知。[重启测试](../../src-tauri/src/runtime/tests/shortcuts.rs)在第一步结算后重开，最终 stdin 顺序为 `step-one → step-two → step-three`；中断在第二步时，普通继续及错误执行 ID 被拒绝，只有显式核对保留并继续后才再次写入第二步。读取历史不产生输入。 |

## 浏览器比对与证据

在本地 Chromium、WebKit 打开桌面聊天页及共享聊天探针，参照原有请求计量脚注、Read/Bash 工具状态、队列箭头和相邻助手正文。1120px 深色实际展开工具组并悬停过程按钮，失败项仍有文字状态；320px 浅色完成后标题为「已完成，用时 1 分 13 秒」，答复与复制按钮位于折叠区外。长文件名换行，聊天容器横向溢出不超过 1px。760px 探针检查 Space、Enter、语言切换和迟到用量。

[执行中与命令组](task-process/process-open.png) · [收起后与复制](task-process/process-final.png) · [窄屏直接回复](task-process/direct-narrow.png) · [图片交付后重挂](task-process/delivered.png)

本地日志位于 `tests/.data/chat-execution-task-flow/`。先复现旧行为：`z03-red-rust.log` 的用户正文仅有第一步，`z03-red-browser.log` 找不到过程按钮；`z03-scenarios.log` 暴露未知任务重复订阅；`z03-edge-red.log` 复现迟到空历史清屏和汇总单独生成折叠区。`z03-anchor-red.log`、`z03-contract-red.log` 分别保存错误锚点和私有字段校验的失败记录。

- `z03-check-front.log`：类型检查通过，Node 测试 19 项通过。`z03-edge-native.log`：双端样例对应的原生协议及归属专项 8 项通过。
- `z03-final-native.log`：离线 `cargo fmt --check`、`clippy --all-targets -- -D warnings` 通过；串行库测试 193 项、应用测试 6 项通过，默认忽略 27 项。`z03-restart.log` 另存两次重启的实际 stdin 顺序。
- `z03-final-cli.log`：单独选择已核对为本机回环的 7 个忽略项，CLI 2.1.141 全部通过，覆盖工作流与压缩、父子请求、Read 位图、图片服务、Responses 缓存、流中断和中转错误。使用临时配置及本地 Node/npm 归档，不是在线模型或其他版本的测试结果。
- `z03-all-process.log`：[桌面执行](../../tests/browser/execution.spec.ts)及[共享聊天](../../tests/browser/chat-probe.spec.mjs)的任务展示和图片专项共 26 项通过。旧样式参照在 `z03-reference/`，专项截图在 `z03-all-process/`。
- `z03-final-browser.log`：Chromium 与 WebKit 合计 144 项通过，退出码 0，覆盖执行、共享聊天、FIFO、语言、会话、快捷指令、附件与恢复。包含上述 26 项，不重复计数。早期回归的外层 zsh 脚本误用了只读变量 `status`，已改用 `rc` 并完整重跑。

Windows、Linux 实机和安装包未测。浏览器测试验证的是实际页面与模拟 IPC，真实 CLI、文件和队列另由原生夹具验证；不以其中一类代替另一类。
