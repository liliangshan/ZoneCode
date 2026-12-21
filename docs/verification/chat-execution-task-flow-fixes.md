# 聊天执行与任务队列修复验收

2026-12-17 · [实施方案](../chat-execution-task-flow-fixes-implementation.md) · [Z07 基线](chat-execution-task-flow.md)

## Z08｜结算一致性、工具授权与异常响应保护

**本机专项通过。** F01、F02、F05、F06、F07 已复现并回归。确认成功以已提交的队列事实为准；任务工具只能消费当前主请求的单次授权。此结论不覆盖 Z09、Z10，也不是安装或发布许可。

### 环境与计数

- ZoneCode 0.1.0，macOS 27.2.1 arm64，Rust/Cargo 1.99.1，Tauri 2.13.1，Node 25.8.1。Rust 用锁定依赖、离线编译、串行测试。受控进程使用仓库夹具，真实 CLI 固定 2.1.141，使用临时项目、私有配置及本机回环模型和图片服务。
- 帧顺序为 `[用户帧, control_request, control_response]`，取自原生管道刷新点。HTTP 按本地服务接收次数；通知检查活动日志和通知订阅，不等同于操作系统实际展示横幅。版本差值从故障前最后一次认领或显式暂停起算。未接入 HTTP、帧或版本计数的纯解析测试记为未测，不从事件数量推算。
- 日志统一在 `tests/.data/chat-execution-task-flow/`，下文列文件名。原始失败、修复中间轮和最终轮分开保留。专项 26 项包含在默认 Rust 套件中，协议子集也有重叠，不能累加。

### 失败证据与修复后断言

| 编号 | 修复前的实测反例 | 修复后同场景结果 | 测试入口 |
| --- | --- | --- | --- |
| F01 | 聊天追加或队列替换失败后，关窗时原 `head` 变空；先开关闭确认再到结果时仍为 `running`。目录同步或提交后回读失败又会把已保存成功降为 `Unknown`。 | 普通、逐行、CC 三类任务均保留未确认认领，不推进 `flowDone`；关闭、取消、再次关闭、重启不补发。已提交的整项和检查点不回退。 | [结算矩阵](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)、[共享回执](../../src-tauri/src/runtime/tests/fifo/reports.rs) |
| F05 | 物理成功但需核对时订阅收到 `[Succeeded]`。 | 开通知只收到 `[Unknown]`，关通知收到 `[]`，两者日志各记一次 `Unknown`；批次完成数为 0。订阅端断开后关窗不补发。 | `z08_review_notifies_once`、`z08_disconnected_notification_does_not_repeat`、[模拟图片](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs) |
| F02 | 一字节下游管道阻塞尾帧，读到首个 `content_block_stop` 立即调用，建流和步骤更新均得到 `accepted=false`。 | 两者首次合法回写恰好成功一次；重放、错误参数、错误步骤、非法 ID、旧代次、子请求和压缩来源均拒绝。尾帧断开时，无论是否已消费提议，原步骤不推进、无续推票据。 | [早到屏障](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/early.rs)、[步骤与取消](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs) |
| F06 | Chat、Messages 声明工具却没有调用、Responses 最终项不完整仍可被接受。补测还发现空 ID 被判为传输丢失，普通任务有前序副作用时仍按普通失败结算。 | 全量 JSON 与逐字节 SSE 验证停止原因、调用和最终输出一致性；半包、空白或重复 ID、冲突停止、未闭合工具块及参数冲突不发可执行帧。回环矛盾终态仅一个 `ZC_TOOL_ARGUMENTS`，没有最终答复；无副作用为 `failed`，已有副作用证据为 `unknown`。 | [解码正反例](../../src-tauri/src/providers/terminal_tests.rs)、`z08_malformed_stop_once_and_prior_effect_needs_review` |
| F07 | 两次请求复用 ID，第二块参数增量触发协议错误，或把迟到结果绑定给不唯一的调用；还曾借第一块的结果确认最后答复。 | 两个主请求分别生成工具块和参数补丁各 2 个。冲突前已确认的结果 1 个，歧义迟到结果丢弃 1 个；原文保留，不提升最终段。写入预检和任务授权冲突均要求核对，父子同名不互相归属。 | [请求追踪](../../src-tauri/src/runtime/tests/streaming/request_trace.rs)、[写入预检](../../src-tauri/src/runtime/tests/streaming/relay_write.rs) |

原始失败：`z08-settle-red.log` 6/8 失败，`z08-tools-red.log` 9/9 失败（含屏障夹具的早期失败），单独固定屏障后 `z08-barrier-red.log` 3/3 失败；`z08-edge-red.log` 3/4、`z08-recovery-red.log` 2/4、`z08-preflight-red.log` 2/3 失败。补测中非字符串工具 ID 曾被当作缺省 ID，写入预检曾在设核对标记前返回，已分别修复。对应复测见 `z08-{settle,tools,edge,recovery,preflight}-check.log`，最终以 `z08-focused-final.log` 的全部 26 项为准。

### 结算及授权边界

[原生结算](../../src-tauri/src/storage/closing.rs)返回整项结果、内部检查点、待核对或已有提交及对应快照。[队列驱动](../../src-tauri/src/runtime/queue.rs)只对新提交决定是否继续，在释放执行锁前同步修正关闭路径和流终态。队列原子替换后目录同步失败时，仅在同一写锁内核对完全相同的快照并重试目录同步，不重复写整项或发通知。

| 受控场景 | 实测帧、版本和结果 |
| --- | --- |
| 原队首追加失败、替换失败，含关闭先到 | 普通及逐行 `[1,1,0]`，CC `[2,1,0]`；结算及关窗帧增量 0，版本 +1 仅用于核对。私有结果 0，通知 `Unknown` 一次。重启用户帧 0。 |
| 正常、目录同步单次失败、提交后回读单次失败（已暂停） | 三类帧数同上，版本 +1；普通结果 1、通知 `Succeeded` 一次；逐行与 CC 均只完成一步、整项结果及完成通知 0。 |
| 提交后回读单次失败且仍有等待项 | 三类版本均 +2：先保存原结算，再精确重读并手动暂停。帧增量 0，原队尾不变，不留自动票据。 |
| 原写和核对写均失败 | 版本增量 0，无成功事件或最终段，运行时阻断。存储恢复后关闭只能把原认领保存为 `unknown`。单次故障已成功保存核对时，显式核对后健康进程不再被永久禁用。 |
| 共享任务替换失败、重复结果、取消关闭与 ACK | `[1,1,0]`，增量 0，版本 +1；一条 `unknown` 与一个同执行回执同版保存，成功回执 0。ACK 后仅移除待发送项，版本增量 0，原结果不变。没有使用远程注册或派发。 |
| 早到建流、早到更新、更新尾帧中断 | 建流 `[1,1,0]`，更新 `[2,1,0]`，每个屏障场景 HTTP 1 次。正常首次消费 1 次；断流分别在消费 0 次及 1 次后触发，无补发。该组未单独统计版本差值。 |
| 矛盾停止原因，有／无前序副作用标记 | 两组各 `[1,1,0]`，帧增量 0、HTTP 1、工具 0、错误事件 1、版本 +1。前序副作用由受控标记注入，实际图片受理另测。 |

[中继](../../src-tauri/src/runtime/relay.rs)在协议完成和写目标预检之后、释放首个可执行块之前登记授权，网络写入不持槽位锁。传输结束只确认或撤销，不重新授权。[任务入口](../../src-tauri/src/runtime/task_mcp.rs)同时核对原认领、修订、步骤、请求、名称、参数和单次消费；[解析](../../src-tauri/src/runtime/stream.rs)与[请求归属](../../src-tauri/src/runtime/presentation.rs)分开处理。明确的协议拒绝不等同于 EOF；未可靠结束或可能已有副作用时不自动补发。

### 真实 CLI 回环

仅执行[实施方案的十项白名单](../chat-execution-task-flow-fixes-implementation.md#checks)。`z08-cli-first.log` 首轮 9/10，三步重启读取断言失败。初始化 ACK 并非两个 SDK 工具列表均已刷新；修改测试观测点，等待两个列表确实写完，等待期间用户帧始终须为 0，未放宽读取增量断言。`z08-handshake.log` 定向通过，`z08-cli-recheck.log` 和 `z08-cli-final.log` 均 10/10。以下取最终轮，控制应答数是当轮实测，不是固定预算。

| 场景 | 帧 | HTTP 与工具 | 队列及展示 |
| --- | --- | --- | --- |
| 三步成功 | `[4,1,14]` | 模型 9；Read 1、建流 1、更新 3 | 提交 1，执行 4，结果 1，版本 18；中间回复 `1`、`2`，最终仅 `3`。重启从 ACK `[0,1,2]` 到列表完成 `[0,1,6]`；随后切区读取帧增量 `[0,0,0]`，版本和结果不变，额外 HTTP 0。 |
| 第二步无进展 | `[6,1,8]` | 模型 8；建流 1、更新 1 | 提交 1，执行 6，结果 0，版本 22；当前步重试计数 0/1/2/3 后暂停，读取版本增量 0，额外 HTTP 0。 |
| 模拟图片受理后未确认完成 | `[2,1,8]` | 模型脚本 4，图片 1，进入核对后额外模型与图片请求均 0 | `physicalOutcome=succeeded`，逻辑 `unknown`，已完成步骤 0，结果 0，观察窗口版本增量 0，仅一次 `Unknown`。 |

### 验证命令与边界

在仓库根目录按[验证顺序](../chat-execution-task-flow-fixes-implementation.md#checks)运行；专项筛选为 `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --test-threads=1 --nocapture z08_`。

- `z08-regression-final.log`：默认 Rust 库 239 通过、30 忽略，应用 6 通过，0 失败。包括断点、旧版兼容、共享 ACK、权限及跨请求回放。另选的 10 项 CLI 来自忽略集，未无筛选运行其余项目。
- `z08-lint-final.log`：格式检查、默认与 `lifecycle-probe` 两套全目标 Clippy `-D warnings` 通过。`z08-web-final.log`：类型检查、Node 19 项、协议 Node 7 项与 Rust 7 项、Vite 构建通过。
- `z08-e2e-local.log`：Chromium / WebKit 的 `execution`、`execution-process`、`fifo`、`queue-batch`、`shortcuts` 共 84 项通过。参照现有桌面聊天任务行、队列行与批次详情控件，实测展开、悬停、切区、手动核对及 320 px 视口下长内容，受测消息和列表横向溢出不超过 1 px；失败和未知不提升阶段文字，重复错误不重发。包括 1,000 个增量、50 对工具事件和 55 行队列样本。浏览器使用模拟 IPC，不替代原生故障或 CLI 实测；本轮未改界面或主题。
- 无新增队列顶层必填字段，未改共享 ACK 协议。回退时先暂停派发，保留原认领、回执、聊天和核对屏障；不可直接降级为不识别 `displayBatch` 的严格旧读者。双写持续不可用期间不能保证落盘，需恢复存储并核对原执行，不能重发试探。断流重连及延时票据故障的恢复入口归 Z09；完整跨任务、语言和样式矩阵归 Z10。
- 未测其他平台或 CLI 版本、实际系统横幅展示、外部中控和真实收费。未改已安装扩展、真实用户数据或生产设置，未推送或发布。

## Z09｜断流恢复、自动续推容错与任务历史修复

2026-12-17 · ZoneCode 0.1.0，macOS arm64，Rust/Cargo 1.99.1，Node 25.8.1，Tauri 2.13.1。沿用上文的隔离目录、帧计数和回环口径。**F03、F04、F08、F09 本机专项通过。** 重新连接只恢复观察；只有用户确认继续并通过原生身份、版本和步骤检查，才允许恢复暂停的工作。

### 复现和修复结果

| 项目 | 修复前的失败证据 | 修复后实测 |
| --- | --- | --- |
| F03 订阅丢失 | `z09-evidence-red.log`：首次订阅报错、回读仍运行、随后提交。Chromium、WebKit 的成功、失败、取消共 6 例已显示终态但输入权限标记为 0；原生未决 2 例保持阻断。 | 正常结算后恢复输入，成功答复仅一份，原提交 1 次。另发新任务必须有下一次用户操作。未决保留核对入口；进程故障不解锁。验证静默丢终态、旧通道迟到、换代、切区后回读、保留草稿及后继授权，自动应答 0。 |
| F04 续推失效 | `z09-rust-red.log`：未认领时无暂停；已认领时停在 `dispatching`。`z09-supplement.log`：已用 1 次的步骤核对后计数变为 0。`z09-resume-red.log`：手动继续的替换已生效但目录同步失败，仍停在 `dispatching`。 | 票据创建失败、唤醒读取失败、认领替换失败均不自动补发。未认领时暂停并显示检查提示；连续读或写失败进入可重试的进程故障，重试先核对磁盘。已认领时同一执行转 `unknown`，保留次数；不会因再次点击、旧票据或重启重复发帧。 |
| F08 维护后编辑 | `z09-compact-red.log`：维护轮已固化未发送的 A。仅延迟写入用户行后，旧详情收集器仍拒绝维护记录先于用户行的顺序，见 `z09-wake-check2.log`。 | 首次实际负载认领才绑定修订、原文及有序附件清单摘要。验证替换附件与文字、取消编辑、过期修订、保存失败、删除、重启和连续两轮维护。编辑后实际帧、用户行、重挂、导出、批次标题与详情均指向 B；删除未发送等待项没有整项结果或已执行历史。 |
| F09 人工核对缺口 | `z09-rust-red.log`：`written` 中断后继续成功但详情为 `unavailable`；`claimed` 边界还会把损坏尾行当作无正文。 | 两个边界均按原序号记录人工核对，只有完整读取且确实不存在对应事件才登记缺口。每组 5 次尝试、1 条整项结果和 1 条历史；列表与批次详情相同。已保存的部分回复仍按原执行展示，不冒充最终答案。 |

### 关键边界与可复核计数

- [执行桥](../../src/bridge/execution.ts)、[原生订阅](../../src-tauri/src/workspace/execution.rs)：断流后立即只读核对，同一执行仍运行时按 250、750、1500 ms 最多再试 3 次。首次加重试共 4 次订阅；耗尽后点击“重新连接”才有第 5 次。新观察者接管旧订阅，按原序号去重，不自动提交、停止或答复。已验证的任务投影或原生结果关联须匹配原执行与任务，队首消失和普通助手文字不能单独证明完成。无结果依据的 `fast=missing` 保持待核对，`fast=saved` 正常恢复。原生接管及重复回放期间队列版本与三类管道帧增量均为 0。
- [延时票据](../../src-tauri/src/runtime/flow_delay.rs)、[认领与核对](../../src-tauri/src/runtime/queue.rs)：同一槽位只保留一张约 4 秒票据。未认领故障时版本 +1 用于暂停，旧唤醒及读取用户帧增量 0；手动继续只发 1 帧，待认领的重试计数由 1 到 2。已消耗的 1 次经核对后仍为 1；连续无进展最多额外 3 次。手动继续的解除暂停与认领同一次保存：替换前失败保留旧版本和原暂停；替换后同步失败只核对本次认领，不发用户帧。
- [维护及附件夹具](../../src-tauri/src/runtime/tests/attachments.rs)：1 或 2 个维护帧与实际负载分开计数，维护帧不携带附件；真实负载 1 帧、提交 1 条、结果 1 条。用可区分的合成图片检查实际发送内容。取消编辑保留 A，删除路径实际负载 0 帧。
- [恢复及篡改用例](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery.rs)、[详情收集器](../../src-tauri/src/storage/task_history/detail.rs)：`claimed` / `written` 中断前分别观察到 2 / 3 个用户帧，重启及核对增量 0，明确继续及下一步共 +2。每组拒绝 8 个变体：删除任一中间回复或最终回复、伪造缺口、改序号、交换尝试、跨项目、移除核对证据。另有跨执行、同前缀换尾及旧证明回归。读取前后 `queue.json`、`messages.jsonl`、`draft.json` 逐字节不变，三类帧增量 0。格式 2 绑定有序尝试、负载、缺口和截断前事件；格式 1 保留原字段顺序与摘要算法，旧记录不补签。缺口提示与容量截断独立，复制只取现有段落。

### 浏览器与样式验收

改前在 Chromium / WebKit 打开同端队列核对、批次重试与历史分段复制弹窗，8 项通过（`z09-reference.log`）。沿用现有队列按钮、暂停说明和历史提示样式。实测 320 px 浅色和 760 px 深色聊天容器，触发悬停、键盘确认、取消恢复、打开和收起详情、切区、复制、Esc 关闭。长标题和附件名不挤出容器；重连页面、暂停提示及历史弹窗受测横向溢出均为 0 px。队首仍运行时不显示原生待核对；提示不会自动同意权限或发出恢复草稿。

| Chromium 截图 | 320 px | 760 px |
| --- | --- | --- |
| 重新连接 | [浅色](chat-execution-task-flow-fixes/z09-reconnect-320.png) | [深色](chat-execution-task-flow-fixes/z09-reconnect-760.png) |
| 自动继续未启动 | [浅色](chat-execution-task-flow-fixes/z09-auto-320.png) | [深色](chat-execution-task-flow-fixes/z09-auto-760.png) |
| 历史缺口与截断 | [浅色](chat-execution-task-flow-fixes/z09-gap-320.png) | [深色](chat-execution-task-flow-fixes/z09-gap-760.png) |

### 最终回归与范围

日志位于 `tests/.data/chat-execution-task-flow/`。专项是回归子集，不重复计入总数。

- `z09-resume-verified.log`：`z09_` 原生专项 10/10。`z09-resume-native.log`：格式、默认和 `lifecycle-probe` 两组全目标 Clippy `-D warnings` 通过；锁定离线依赖、串行 Rust 库 249、应用 6 通过，30 项默认忽略。早期可选通道参数编译失败已改为使用 Tauri 支持的可选通道标识。
- `z09-final-web.log`：类型检查、Node 19 项、协议 Node 7 项和 Rust 7 项、前端构建通过。`z09-final-browser.log`：实施方案所列两组共 10 个浏览器测试文件，Chromium / WebKit 共 186 项通过，其中 Z09 专项 26 项。浏览器为模拟 IPC，未独立测量模型 HTTP。最后补充的手动继续目录同步失败只改原生路径，已复跑原生和回环。
- `z09-resume-cli.log`：仅运行方案白名单的 CLI 2.1.141 私有回环，10/10。三步 `[4,1,10]`，模型 HTTP 9、Read 1、建流 1、更新 3、整项结果 1，版本 18，最终仅 `3`；重启握手后读取增量 `[0,0,0]`，额外 HTTP 0。无进展 `[6,1,8]`，模型 HTTP 8、建流 1、更新 1、结果 0，版本 22。模拟图片 `[2,1,12]`，受理 1 次，额外模型请求 0，仅 `Unknown` 通知。控制应答数是本轮值，不是固定预算。
- 未进行远程注册、生产中控联调、真实收费、安装或发布。其他平台、系统读屏器及 Z10 联合矩阵不在本节结论内。回退应保留能读取新证明和阻止未决重发的原生层，先暂停相关队列，保留核对记录、原始聊天及草稿。

## Z10｜工作流清除、原生待办展示与联合回归

2026-12-17 · ZoneCode 0.1.0，macOS 27.2.1 arm64，Rust/Cargo 1.99.1，Tauri 2.13.1，Node 25.8.1。沿用 Z08 的帧计数顺序 `[用户帧, control_request, control_response]`。日志均在 `tests/.data/chat-execution-task-flow/`；只用临时项目、独立数据目录和本地回环。浏览器走共享探针和桌面模拟 IPC，不能由界面事件数推算模型 HTTP 或真实管道帧。表中未单列的计数未测。

### F10、F11：复现、修复和复测

| 场景 | 失败证据 | 修复后相同检查点 |
| --- | --- | --- |
| F10 清除后仍在交接 | `z10-native-red.log` 原生 3 例均失败，其中清除后实际是 `betweenSteps`，预期 `cleared`。`z10-ui-red.log` 两引擎共 4 例失败，包含旧阶段无法替换。 | 建流后、首步提交后、重试耗尽后分别清除，原帧 `[1,1,0]`、`[2,1,0]`、`[5,1,0]`，清除及旧票据唤醒三类帧均不增加。版本各 +1，结果、成功数、通知和待发报告均为 0；队尾保留且手动暂停。替换失败保持旧版本和原行，重复、过期、运行中及未核对清除均拒绝。 |
| F09 × F10 人工核对缺口后直接清除 | `z10-gap-clear-red.log`：中断轮无助手事件，清除回执指向最后认领，但上条可见消息仍为 `betweenSteps`。 | 复用历史的核对证据校验，只有连续、已核对且确无回复的尾部尝试能被跳过。两轮后清除的展示修订为 3,000,000，回执仍指向原中断执行。清除前后消息数不变，未补正文、未发第 3 帧。重启一致，改错缺口序号即拒绝该投影。`z10-gap-clear-check.log` 3/3，含两组原有缺口篡改测试。 |
| F11 成功待办丢失 | `z10-native-red.log` 普通和 CC 两次均读到空，`z10-ui-red.log` 桌面找不到面板，`z10-protocol-red.log` 新样例被判 `INVALID_MESSAGE`。 | 普通与 CC 分别执行相同序列，各 4 次有效更新，重放新增 0，队列内容、版本和三类管道帧不变。失败、子请求、压缩、半包、参数不符、异常结果类型、额外字段、重复、同名歧义或迟到结果不覆盖。102 项、每项 510 个 Unicode 字符截至 100 项、每字段 500 字符，有截断提示；成功空列表清空。 |
| F11 非展示内容和侧文件 | `z10-todo-privacy-red.log`：仅列举常见目录不足以拦截活动文本中的其他路径。 | 改为按路径分隔符过滤，覆盖其他根目录、相对路径、反斜杠和私有标记；允许普通数字比例。合成非展示字段未出现在观察包、待办文件、桌面 DOM 或 Markdown 导出。替换失败保留上一快照；不支持的文件或快照版本、摘要不符、额外行字段、异会话、异项目、旧上下文、非法状态共 8 种变体均不展示，读取不改文件。 |

- [原生清除](../../src-tauri/src/runtime/presentation/task.rs)与[队列操作](../../src-tauri/src/runtime/queue.rs)：在移除等待项的同一次原子提交内写入 `submissions[].cleared` 格式 1，绑定队列、任务、提交、锚点、最后尝试、轮次、修订及队列版本。只有回执匹配、无活动认领、无对应队列项和结果，才显示已清除。物理终态修订为 `轮次 × 1,000,000 + 999,999`，清除使用最后认领的下一展示修订，不产生新轮次。旧回执缺少该事实时不猜清除。
- [执行桥](../../src/bridge/execution.ts)、[任务投影](../../src/bridge/taskProjection.ts)和[聊天渲染](../../packages/chat-ui/legacy/main.js)在同一锚点落实 `pending=false`，保留原回复，不提供最终答案复制或继续执行。验证旧补丁、历史替换和伪高修订不能复活已清除任务；切回、重挂、重启状态一致。
- [待办来源](../../src-tauri/src/runtime/todos.rs)要求已完成且归属明确的最新主请求、同执行、同调用、同段、参数摘要一致的 CLI 回显和成功工具结果。[会话存储](../../src-tauri/src/storage/sessions.rs)写入前重查当前认领、项目、区域、队列和上下文代次。`native-todos.json` 只存格式化展示快照和摘要；摘要是损坏检查，不是抵御本地任意改写的签名。快照只含作用域、版本、截断标记和 `content/status/activeForm?`，不恢复工具参数或结果正文。切换会话及重置上下文不沿用旧列表，切回未重置会话恢复最近快照。
- [共享清单](../../packages/chat-protocol/contract.json)、[样例](../../packages/chat-protocol/samples.json)、[TS](../../packages/chat-protocol/index.ts) 与 [Rust](../../src-tauri/src/protocol.rs) 校验新旧格式；`cleared` 不得挂起或含最终段。待办快照校验项目、结构、状态、长度和修订，投递再核队列；桌面宿主另核上下文和递增修订。待办不加入远程共享结果或 ACK，不改 CC 步骤、重试额度和授权。

### R01～R20 逐项复跑

按 [Z07 用例定义](../chat-execution-task-flow-implementation.md#z07) 核对。表中为套件内的对应场景，不是另加 20 个测试。浏览器入口位于 `tests/browser/`，原生入口位于 `src-tauri/src/runtime/tests/`，存储用例位于 `src-tauri/src/storage/`。

| 编号 | 入口 | 实测结果 |
| --- | --- | --- |
| R01 | `execution-process`、`recovery::usage_stays_on_one_reply` | 单答无空过程，重开至多一份用量。 |
| R02 | `streaming::request_trace`、`execution` | 三请求分别归属，同文保留，晚到统计不移动答案或另加总计。 |
| R03 | `request_trace_child_calls`、`installed_toolbar` | 父子同名不混用，子回复不冒充父答案。 |
| R04 | `execution-process`、`chat-probe` | 手动收起在流式更新后保持，成功后可展开、搜索和复制。 |
| R05 | `terminal_tests`、`installed_relay_failures`、`execution-process` | 400、错误参数、断线、取消均未提升进度文字；原因不重复，未知可核对。 |
| R06 | `fifo::timing`、`fifo` | 双区、午夜、迟到及交接不串时间；只读活动不写入管道。 |
| R07 | `fifo::batch`、`chat-probe` | 删除后保留 #1、#3、#4，分母与实际成员一致，重复提交不重编号。 |
| R08 | `batch_admission_before_and_after_last_settlement`、`queue-batch` | 交换提交与结算顺序分别得到原批 #4、新批 #1；拒写不丢原批和草稿。 |
| R09 | `attachments`、`fifo::failure_pause_cancel_and_remove` | 失败不计成功，损坏附件阻断后继，显式恢复前不派发。 |
| R10 | `checkpoints`、`z09_gap_claimed`、`z09_gap_written` | 两个断点重启均保留原执行，核对不重发。 |
| R11 | `guards::settlement`、`fifo::reports` | 替换失败需核对，已提交后丢通知不重结算。 |
| R12 | `installed_three_step_projection`、`installed_workflow_and_compaction`、`execution-process` | 同锚点，过程 1、2，最终仅 3；维护不增逻辑项，普通队尾不插队。 |
| R13 | `budget_wrong_id_tail_and_manual_resume`、`installed_no_progress_budget` | 无有效推进时每步最多额外 3 次，暂停后保留步骤与计数。 |
| R14 | `guards::recovery`、`paused_clear_preserves_tail_and_cancels_the_only_ticket`、`shortcuts` | 约 4 秒复核；暂停、关闭、手动继续、追加和旧唤醒不产生第二张有效票据。 |
| R15 | `long_tool_cannot_be_timed_out_into_another_execution`、`execution`、`installed_cc_paid_call_never_repeats` | 长工具及待授权不因延迟另起执行，已受理图片不重发。 |
| R16 | `image_mcp`、`installed_read_image`、`shortcuts`、`execution` | 重复通知不增气泡，Read、缺图、SVG 和切回不按历史路径取图或重复生成。 |
| R17 | `storage::task_history`、`task-history` | 同前缀换尾、跨项目、无证明和缺正文不暴露未验证全文。 |
| R18 | `chat-probe`、`composer`、`task-history`、`execution-process` | 隐藏段搜索、复制、切语言、后台更新保持选区和滚动；仅时间或用量不另计未读。 |
| R19 | `fifo::reports`、`protocol`、`z09_replacement_view_is_read_only_and_scoped` | ACK 只移除匹配回执，版本不变；旧订阅与异会话请求无控制权。 |
| R20 | `storage::batch`、`storage::tests::recovery`、`z10_todo_disk_is_optional_scoped_and_read_only` | 旧记录可读，未知展示格式降级，核心归属冲突拒绝，未静默重建。 |

### 五组交叉故障

| 组合 | 注入与结论 |
| --- | --- |
| F01 × F05 | 聊天或队列替换失败，关窗先到和后到均无整项结果。普通、旧逐行 `[1,1,0]`，CC `[2,1,0]`；版本 +1 用于核对。通知开启仅 `Unknown` 一次，关闭无通知。 |
| F02 × F07 | 尾帧屏障前最早合法更新只消费一次，后续请求复用同 ID 不重获授权。`[2,1,0]`、HTTP 1、`flowDone=0`、无票据，保留核对。 |
| F03 × F04 | 两端模拟丢订阅同时丢续推票据，回读显示暂停、已用 1/3、无倒计时；取消恢复不写，明确清除后除订阅仅一次提交、一次 `clearFlow`，旧通道不回填。 |
| F08 × F09 | 维护、编辑并替换附件、再次维护、认领中断、人工核对后继续。维护 2 帧，实际负载 1 帧，结果 1，缺口明示，读取帧增量 0。 |
| F10 × F11 | CC 清除后保留独立待办及原过程，无最终段、整项结果或新用户帧。切区不串，切回可见；清空待办不改变 CC。 |

原生证据：[专项](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs)、[早到与复用](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/early.rs)、[维护与中断](../../src-tauri/src/runtime/tests/attachments.rs)，`z10-native-check.log` 3/3，`z10-todo-privacy-check.log` 6/6，`z10-cross-final.log` 10/10。桌面和共享界面分别见 [execution-process](../../tests/browser/execution-process.spec.ts)、[chat-probe](../../tests/browser/chat-probe.spec.mjs)。

### 浏览器实测与截图

改前对照桌面现有 CC 折叠标题、相邻队列操作、恢复弹窗、聊天过程及输入区；`z10-reference.log` 两端 12/12。保留原有面板位置、按钮和折叠方式，未引入扩展专属开关。Chromium 149.0.7827.55、WebKit 26.5 各测实际聊天容器 320 / 760 px × 浅 / 深 × 简中、繁中、英、日、韩、法、德，共 28 组/引擎。两端最大横向溢出均 0 px。长步骤省略、活动文本换行并可纵向滚动，标签样本文字不解析成 HTML；两面板独立折叠，焦点和草稿不被后台更新替换。

- 实测悬停、Space、Enter、Esc、输入法合成期间选区 `[1,4]`、切区、授权弹窗和历史焦点归还。320 px 额外核对：Chromium 用 Tab / Shift+Tab 在标题间往返。首次假设 WebKit 相同未通过；macOS WebKit 的普通 Tab 到输入框，Option+Tab / Shift+Option+Tab 在两个按钮间往返，未改系统键盘策略。两端更新后标题保持焦点、列表滚动保持 48 px，三个状态图标均有不同可访问名称。计时器 `aria-live=off`。见 `z10-keyboard.log`、`z10-keyboard-compare.log`。
- `z10-joined-second.log` 8/8；`z10-e2e-full.log` 全量 **372/372**（两端各 186）。全量突发样本为 55 行、1,000 次正文增量、50 对工具事件。两端均 2 个补丁、35,260 字节，末段齐全，首行节点稳定，时钟写入 1 次，观察窗额外 `load_area` 和命令均 0。Chromium / WebKit 渲染累计 4 / 8 ms，双帧观察窗 17 / 22 ms；这是本机单轮值，不是延迟承诺。原生 `streaming_burst_does_not_replace_queue_or_write_input` 独立核对版本及用户帧增量 0。
- 中间失败保留：`z10-native-first.log` 的测试状态缺代次字段、`z10-joined-check.log` 的 TS 可空访问已修复。`z10-ui-first.log` 将历史重放已有的一次只读图片列表查询误算为面板操作，现单独断言该查询，之后展示操作请求为 0。`z10-ui-check.log` 中 WebKit 截图助手注入内联样式被 CSP 拒绝，保留策略及两端相同布局断言，仅 Chromium 截图；`z10-probe-check.log` 2/2。强制高对比仅 Chromium 模拟，边界、图标及键盘焦点环可辨。

| Chromium 实测图 | 浅色 | 深色 |
| --- | --- | --- |
| 320 px 德语 | [双面板](chat-execution-task-flow-fixes/z10-todos-320-light-de.png) | [双面板](chat-execution-task-flow-fixes/z10-todos-320-dark-de.png) |
| 760 px 简中 | [长待办](chat-execution-task-flow-fixes/z10-todos-760-light-zh-cn.png) | [长待办](chat-execution-task-flow-fixes/z10-todos-760-dark-zh-cn.png) |

[强制高对比](chat-execution-task-flow-fixes/z10-todos-contrast.png) · [桌面切回后待办与草稿](chat-execution-task-flow-fixes/z10-desktop-todo.png) · [清除后保留原过程和独立待办](chat-execution-task-flow-fixes/z10-desktop-cleared.png)。七张图均与 `z10-joined-second/` 对应原文件逐字节一致。

### 最终检查与私有 CLI 回环

按[方案验证命令](../chat-execution-task-flow-fixes-implementation.md#checks)执行。**R01～R20、五组交叉故障及本机质量检查通过。** 专项与全量有重叠，不相加。

- `z10-web-build.log`、`z10-groups-final.log`：类型检查、Node 19、离线协议 Node 7 + Rust 7、Vite 构建通过。两组双浏览器专项分别为 112/112、80/80，最终轮两端 28 组宽度、主题、语言组合仍无横向溢出。
- `z10-joint-rust.log` 首轮库 254、应用 6。补充核对缺口和侧文件用例后，`z10-native-final.log`：`cargo fmt --check`、默认及 `lifecycle-probe` 两套锁定离线全目标 Clippy `-D warnings` 通过，串行库 **256**、应用 **6** 通过，0 失败、30 默认忽略。全量浏览器之后的改动仅涉及原生和测试，另复跑上述两组浏览器专项。
- `z10-joint-cli.log`、`z10-cli-final.log`：仅执行既有 CLI 2.1.141、私有 Node/npm 归档和回环服务的十项白名单，两轮均 **10/10**。三步首轮 `[4,1,14]`，最终轮如下；SDK 控制应答次数不作为模型调用次数。另覆盖工具栏、逐行工作流与压缩、中继拒绝、Read 图片、图片服务、Responses 缓存和会话切换。

| 最终轮 | 帧 | 服务与工具 | 结论 |
| --- | --- | --- | --- |
| 三步投影 | `[4,1,10]` | 模型 HTTP 9，Read 1、建流 1、更新 3 | 提交 1、执行 4、整项结果 1、版本 18。过程为 1、2，最终仅 3，历史 1 条。重启 ACK `[0,1,4]`、SDK 列表完成 `[0,1,6]`；再读取增量 `[0,0,0]`，版本不变，额外 HTTP 0。 |
| 无进展 | `[6,1,8]` | 模型 HTTP 8，建流 1、更新 1 | 提交 1、执行 6、结果 0、版本 22，第二步 0/1/2/3 后暂停；读取版本增量 0，额外 HTTP 0。 |
| 模拟已受理图片 | `[2,1,12]` | 模型脚本 4、图片 1，进入核对后额外模型及图片请求均 0 | 物理成功，原任务 `unknown`，已完成步骤 0、结果 0，仅一次 `Unknown`，观察窗版本不变。 |

### 兼容、回退与未测范围

- 无新增队列顶层必填字段。缺少清除证明的历史保持旧展示，不根据任务消失补记；缺少可靠待办文件时面板为空，不扫描旧工具输入。格式 1 历史摘要沿用旧算法，格式 2 验证负载和缺口。无法辨认的展示数据不授予执行或核对权限。
- 回退时先暂停相关队列、撤销未认领票据，再停用新增展示或自动续推。保留能读取新数据并阻断错误结算的原生层，以及聊天、草稿、认领、人工核对、回执与待办文件。不能直接换为拒绝 `displayBatch` 的严格旧读者，不删证据、不重签、不自动重放。
- 未测 Windows、Linux、其他 CLI 版本、真实系统读屏器及系统横幅、安装包、生产中控、真实计费、大会话冷启动专项。TodoWrite 配对使用受控请求及 CLI 事件，未把合成事件当成真实供应商结果；字段过滤不是任意自然语言的保密保证，含路径的正常待办也可能被拒绝展示。不含远程注册、真实数据变更、扩展替换、推送或发布。
