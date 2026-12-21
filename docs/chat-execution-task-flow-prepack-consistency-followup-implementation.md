# ZoneCode 聊天执行与任务队列第四轮打包前完善（Z23）

2026-12-19 · **本地实施与验收：Z23 `completed`。** [本轮验收记录](verification/chat-execution-task-flow-prepack-consistency.md#review-1219b) · [Z20～Z22 实施方案](chat-execution-task-flow-prepack-consistency-implementation.md) · [三轮验收记录](verification/chat-execution-task-flow-prepack-consistency.md#review-1219)。状态仅指本地工作；本会话没有扩展建流或回写工具，未获得扩展回执（见 `.LLSOAI/task_error.md`）。只进入内部候选复核，未打包。

接续第三轮方案与 12 月 19 日复查。`src-tauri/src/runtime/queue.rs` 的 2.1.2 适用范围把“入队、FIFO 认领”归为普通内部写入；复查用真实临时目录故障确认，**用户通过 `submit_execution` 提交消息（`enqueue`）与直接命令（`Dispatch::Command`）恰好走这两条写入**。目录同步在重命名之后失败时，提交返回 `DurabilityUncertain`，但既没有写锁见证/基线，也没有 `pending_queue` 与恢复目标，导致未确认内容被当作已确认视图、运行时版本停在旧值，或磁盘残留一个没有子进程的认领。该路径属于原发起动作，不满足“替换前/后判别”和“不得留下无入口故障”的验收口径，本轮把用户提交的两条写入纳入现有确认屏障与恢复路径；内部普通写入保持原设计。

## 一、复查证据与问题

用独立临时目录、受控管道子进程和 `storage::tests::{Fault, inject}` 复现（`z23_probe_submit_uncertain`，日志只含合成状态与计数）：

| 编号 | 触发条件与改前实测 | 根因入口 |
| --- | --- | --- |
| F53 | 首条消息提交时 `main/queue.json` 在替换后目录同步失败（`Fault::Directory`）。`submit_text` 返回 `DurabilityUncertain`；磁盘已为 `v2`、1 条 `waiting`，`queue_pending=false`；`startup.view` 已把该条作为确认队列返回（`queuePending=false`、`items=1`）；运行时仍 `status=Idle`、`failure=None`、`recovery_pending=false`、`queue_version=1`、`execution_ready=true`；`retry` 不换代、不恢复。提交没有派发，条目滞留等待且输入被桥接设为“结果不明”阻断。 | [`enqueue`](../src-tauri/src/runtime/submission.rs) 的 `area.commit` 走 `Publication::Ordinary`（[`publish_queue`](../src-tauri/src/storage/sessions.rs)），替换后同步失败不保留 `QueueWitness`，[`commit_inner`](../src-tauri/src/runtime/queue.rs) 也不置 `pending_queue` / `recovery_pending` / 运行时故障。 |
| F54 | 入队已确认后，首次认领写入在目录同步失败（`Fault::DirectoryAfterSave`）。`submit_text` 返回 `DurabilityUncertain`；磁盘 `v3`、`head=true`、首条 `dispatching/claimed` 带 `executionId`；运行时 `status=Idle`、`failure=None`、`recovery_pending=false`、`queue_version=2`、`execution_ready=false`；`retry` 不换代。替换前失败走同一分支，仅多一个 `execution_ready=false`，磁盘留下 `waiting` 项；两种失败都无故障行、无恢复目标，区域在本次进程内永久无入口。 | [`enqueue`](../src-tauri/src/runtime/submission.rs) 在 `area.commit` 后直接 `area.advance(store)`；失败只写 `execution_ready=false` 并返回 `DurabilityUncertain`。`advance` 用 `Dispatch::Queued` 随机生成执行号，未保留 `Recovery` 目标，`commit_inner` 的 Ordinary 分支也不登记见证或待恢复版本。 |
| F55 | 直接命令（`command(text)` 非空，如 `/cost`）的合并认领写入在目录同步失败后：`submit_text` 返回 `DurabilityUncertain`；磁盘已含 `dispatching/claimed` 认领；运行时保持 `execution_ready=true`、`failure=None`、`recovery_pending=false`、`queue_version` 未推进；无任何确认或恢复入口，重挂后队首是无子进程的认领。 | [`enqueue`](../src-tauri/src/runtime/submission.rs) 的直接分支 `area.dispatch(..., Dispatch::Command)` 同样以 `Publication::Ordinary` 保存；[`dispatch`](../src-tauri/src/runtime/queue.rs) 的 `Resumed` 之外不保留后像见证，也没有用于“未受理认领”的恢复目标。 |

以上为改前临时探针 `z23_probe_submit_uncertain` 的实测基线（探针已删除）；正式用例迁入 `src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs`：`z23_submit_enqueue_barrier`、`z23_submit_claim_failure_recovers`、`z23_submit_single_directory_failure_confirms_in_place`、`z23_command_claim_barrier`。

## 二、共同约束

1. **只改 ZoneCode。** 扩展与中控仅作只读参照或隔离联调。使用临时项目、独立数据根、已有 CLI 和本机回环服务；不接触真实用户历史、不启用远程注册或派发、不调用收费服务、不替换扩展、不推送或发布。
2. **凭据只用安全存储。** 不把原始参数、凭据、附件内容、私有推理或真实目录写入日志和验收材料；只记录合成身份、相对源码路径、状态和计数。
3. 禁止静默切换模型、通道、权限或凭据；同一故障只提示一次；不自动重放模型、图片、工具、授权、核对或提交。重读、重连、换代和重挂只恢复观察，不自动继续或重新执行。
4. 区分“替换前失败”“新内容已经可见”“持久化已确认”：仅凭文件存在、版本变大、队首消失或进程空闲不能认定成功。恢复入口必须可达，禁止覆盖较新的有效状态。
5. 复用现有 `QueueWitness`、`save_barrier`、`pending_queue`、`recovery_pending`、`Recovery` 与 `settle_head`，不新增页面、控件、翻译或样式；不改内部普通写入（`written`、检查点推进、图片认领、报告 ACK）的既定语义。
6. 打包只在本轮所有门槛通过且有后续明确授权后，按 [DISTRIBUTION.md](../DISTRIBUTION.md) 复核并运行 `npm run package:test`；**本轮任务不执行打包。**

## 三、修改方案

### 3.1 F53：提交入队使用确认屏障

- [`enqueue`](../src-tauri/src/runtime/submission.rs) 的追加保存由 `area.commit` 改为 `area.commit_user`（`Publication::Barrier`）。保存成功才更新 `state.queue_version` 等；替换后目录同步失败时由 [`commit_inner`](../src-tauri/src/runtime/queue.rs) 的 Barrier 分支登记后像见证、`pending_queue=(queue_id, version)`、`recovery_pending` 与 `Failure::Preparation`，由既有运行时重试入口处理。
- 恢复严格沿用现有路径：`retry` → [`recover_pending_queue`](../src-tauri/src/runtime/queue.rs) 校验队列身份与指纹并补目录同步 → 若队列为无 head、未暂停且有等待项，则生成 `Recovery::from_queue` 持有目标 → [`restore_hold`](../src-tauri/src/runtime/flow_delay.rs) 将其置为 `paused=manual` 并再次屏障保存；不派发、不重发提交。
- 待确认期间 [`view_snapshot`](../src-tauri/src/storage/sessions.rs) 使用上一确认基线：`queuePending=true`，页面只显示旧队列，不暴露未确认条目与版本。

### 3.2 F54：提交后的首次认领失败保留恢复目标

- 入队屏障保存成功后，不再直接调用无目标的 `area.advance`。仅当队列无 head、未暂停时，由已确认的 `Queue` 计算 `Recovery::from_queue` 并通过 `area.advance_successor(store, target)` 认领；`advance_successor` 在认领失败时登记 `flow_recovery` 并置 `Failure::Preparation`，本路径再返回 `DurabilityUncertain`。
- 认领目标携带预先分配的 `executionId`（`Dispatch::Successor`）：
  - 替换前失败：重试时队列仍为等待项，`restore_hold` 校验前缀后写入手动暂停并确认，用户可显式继续。
  - 替换后失败：磁盘为已认领行，`restore_hold` 校验 `Boundary::Waiting` 的版本、提交、执行号、`claimedRevision` 后调用 `settle_head("unknown", Settlement::Live, …)` 转为待核对，不自动派发；不重写原命令或正文。
- 移除 `execution_ready=false` 后直接返回的分支，避免“有故障无重试、有认领无进程”的不可达状态。

### 3.3 F55：直接命令认领使用屏障并恢复未受理认领

- [`dispatch`](../src-tauri/src/runtime/queue.rs) 中 `Dispatch::Command` 的认领保存改用 `Publication::Barrier`；共享派发器的预检暂停按用户写入处理，但直接命令带附件或共享时在入队前被拒，直接命令路由准备失败返回 `InvalidReference`，不能计作暂停已保存。Z23 当时的 `pending_claim` 仅覆盖认领写入不确定；后续受理失败和二次恢复边界由 [Z24、Z25](project-evaluation-implementation.md#first) 补齐。
- [`recover_pending_queue`](../src-tauri/src/runtime/queue.rs) 先按现有见证校验并 `confirm_queue`；若 `pending_claim` 存在，则要求磁盘队列队首正是该执行的 `dispatching/claimed` 行（同一提交、项目、区域、队列、修订），由 `settle_head("unknown", Settlement::Live, …)` 转为待核对，并清除 `pending_queue` / `pending_claim`。任何不匹配返回 `StaleRevision`，绝不覆盖较新状态。
- 未登记 `pending_claim` 的普通待确认写入保持原恢复逻辑（只在无 head、未暂停时生成持有目标），不会把暂停期间仍在运行的认领误判为“未受理”。

### 3.4 不在本轮修改的已知限制

- 内部普通写入（`written` 阶段、步骤检查点推进、图片结果认领、报告 ACK）按 2.1.2 保持 Ordinary；其中远程报告 ACK 默认关闭且本轮不启用，`confirm_report` 在替换后同步失败时仍只返回错误、不保留见证，记为后续远程路径待办，不在本轮判为通过。
- 今天验证仍不覆盖真实用户历史、生产共享服务或中控派发、真实计费、断电、系统读屏器、其他系统/架构与其他 CLI、签名/公证/安装升级；WebKit 偶发超时与 Vite 分块大小提示继续按前轮记录，未用本轮改成“已修复”。

## 四、测试与验收出口

1. 原生正式用例（临时目录 + 真实目录同步故障，不用 mock 写盘）：
   - `z23_submit_enqueue_barrier`：追加写入双次目录同步失败 → 返回 `DurabilityUncertain`、`queue_pending=true`、视图队列为旧版本、运行时 `recovery_pending`+`Failure::Preparation`；`retry` 精确确认后队列为手动暂停、仅 1 个等待项、用户帧 0、结果 0；再次 `retry` 不重复确认、不自动派发。
   - `z23_submit_single_directory_failure_confirms_in_place`：单次同步失败可在原锁下确认，原提交仅发送 1 帧。认领与异步写入按实际阶段匹配版本。
   - `z23_submit_claim_failure_recovers`：同一用例循环两种故障。入队成功后，认领替换后失败重试转 `unknown`，替换前失败重试仅手动暂停。核对或显式继续前用户帧均为 0。
   - `z23_command_claim_barrier`：`/cost` 直接命令认领替换后目录失败 → 待确认期间视图用旧队列，`retry` 先确认后把未受理认领转为 `unknown`；不产生用户帧或额外模型/工具请求。
   - 负例：篡改见证同版队尾、错误执行号/提交、其他区域或旧版本队列时，重试拒绝、不改盘、不清见证；`replace-before` 对照保持原错误类型。
2. 回归门槛：格式、两套严格 Clippy（默认与 `lifecycle-probe`）、锁定离线单线程 Rust 库与应用测试（逐名保留此前通过项并新增）、`npm run typecheck`、`npm test`、`npm run test:protocol`、`npm run build`、第三方声明检查；前端未改时不重跑无关浏览器全量，改到桥接或渲染器时补双引擎浏览器用例与页面截图。
3. 文档：更新[验收记录](verification/chat-execution-task-flow-prepack-consistency.md)新增 `#review-1219b` 小节、日志路径与未测限制；更新[第三轮实施方案](chat-execution-task-flow-prepack-consistency-implementation.md)顶部链接。所有日志脱敏，只留合成身份、相对路径、状态和计数。

### 改后实测（2026-12-19）

日志目录 `tests/.data/chat-execution-task-flow/review-z23-Q8m2Vx41/`：`native.log`、`clippy.log`、`fmt.log`、`web-gates.log`、`regression.log`。

- 新增 4 项原生用例全部通过，改前探针的三种失败均未再出现：追加双同步失败保留见证与旧视图，重试只确认原追加并置手动暂停，无用户帧；认领替换前/后失败都进入 `Failure::Preparation` 与恢复目标，重试后分别得到手动暂停或 `unknown` 待核对，核对后可清空且用户帧为 0；直接命令认领双失败经 `pending_claim` 转为 `unknown` 待核对，不产生用户帧；单次目录同步失败由屏障同锁补同步，原提交继续且只发送 1 帧。同版篡改队列被拒绝且文件不变，见证保持。直接命令恢复自身结算写入再遇双同步失败时，物理队列前进一版且保留该后像见证，下一次重试确认同一后像并继续换代，不重复结算。
- 定向回归通过：`z23_` 4、`z20_` 14、`z21_` 8、`z22_` 5、`z15_resume_after_claim` 1、`z09_explicit_resume_rename_boundary` 1、`batch_admission_before_and_after_last_settlement` 1、`z18_shared_review_ack` 1。
- 原生全量：`native.log` 为库 **372 通过、30 默认忽略**，应用 **6/6**，文档 0 项；`fmt.log` 格式检查 0；`clippy.log` 默认与 `lifecycle-probe` 两套严格 Clippy 均 0。
- Web 门槛：`web-gates.log` 类型检查 0、前端 19/19、协议 Node 7/7 与 Rust 7/7、构建 0（仍有 Vite 500 kB 分块提示）、第三方声明 69/318/222。
- 本轮只改 Rust 运行时、存储调用点与原生测试，未改前端、协议样例、布局和样式，未重跑浏览器全量；12 月 19 日已记录的 666 项双引擎通过结果保持不变。

<a id="tasks"></a>
## 五、任务摘要（本地记录，非扩展回执）

| taskId | 本地实施与验收状态 | 标题 | 依赖与交付 |
| --- | --- | --- | --- |
| `Z23` | `completed` | 用户提交入队与直接命令认领的确认屏障和恢复 | 依赖 Z20～Z22。修复 F53～F55：提交追加改为确认屏障并复用待确认恢复；入队后认领改用带恢复目标的 `advance_successor`；直接命令认领登记 `pending_claim` 并在确认后把未受理认领转为待核对。新增原生正反例、全量原生与 Web 门槛复跑、验收记录与未测限制，不打包。 |
