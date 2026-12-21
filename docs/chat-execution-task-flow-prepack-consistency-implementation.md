# ZoneCode 聊天执行与任务队列第三轮打包前修复实施方案（Z20～Z22）

2026-12-18 · **本地实施与验收：Z20、Z21、Z22 均为 `completed`。** [本轮验收记录与截图](verification/chat-execution-task-flow-prepack-consistency.md) · [12 月 18 日追加复查](verification/chat-execution-task-flow-prepack-consistency.md#review) · [12 月 19 日重启与连续缺口复查](verification/chat-execution-task-flow-prepack-consistency.md#review-1219) · [12 月 19 日提交写入复查](verification/chat-execution-task-flow-prepack-consistency.md#review-1219b) · [Z23 完善方案](chat-execution-task-flow-prepack-consistency-followup-implementation.md) · [Z20](verification/chat-execution-task-flow-prepack-consistency.md#z20) · [Z21](verification/chat-execution-task-flow-prepack-consistency.md#z21) · [Z22](verification/chat-execution-task-flow-prepack-consistency.md#z22)。状态仅指本地工作；本会话没有扩展建流或回写工具，未获得扩展回执，已记入 `.LLSOAI/task_error.md`。仅进入内部候选复核，本轮未打包。以下根因、行号和实施步骤保留修复前方案口径，实际结果与差异见验收记录。

接续 [Z17～Z19 实施方案](chat-execution-task-flow-prepack-recovery-implementation.md)和 [Z17～Z19 验收记录](verification/chat-execution-task-flow-prepack-recovery.md#z19)。上一轮的通过记录保留；本轮追加复查又在隔离副本中复现了 10 个未被上轮用例覆盖的问题（F43～F52），**在新一轮验收通过前，不沿用上轮的试用包放行判断。**

[问题与证据](#evidence) · [共同判据与数据模型](#design) · [Z20 故障写入与恢复](#z20) · [Z21 跨端证明与换代](#z21) · [Z22 阶段一致性与联合验收](#z22) · [联合回归与交付](#checks) · [放行与回退](#release) · [建流摘要](#tasks)

<a id="evidence"></a>
## 一、修复前基线与证据

### 1.1 已复现的问题

| 编号 | 优先级 | 触发条件与复查实测 | 根因入口 | 任务 |
| --- | --- | --- | --- | --- |
| F43 | P0 | 流程暂停后点击继续，`queue.json` 在替换前失败。磁盘仍为原暂停队列，但运行时已被置为故障；重试两次 generation 仍为 `1/1/1`，再次点击继续失败；用户帧停在 2。对照 `z09_explicit_resume_rename_boundary` 通过。 | [`apply_queue_change`](../src-tauri/src/runtime/queue.rs) 的 `ResumeFlow` → [`dispatch_resumed` / `restore_hold`](../src-tauri/src/runtime/flow_delay.rs) 把已修改的内存修订当成已发布目标，`recover_or_fail` 又把原错误盖成 `StaleRevision`。 | Z20 |
| F44 | P0 | 旧执行仍待结算时，用户先编辑后继任务；随后旧执行结算的目录屏障两次失败。新执行进入合法的 `editing` 状态，但重试两次 generation 仍为 `1/1/1`，取消编辑报 `DurabilityUncertain`，`recovery_pending=true`，用户帧 1。对照 `z18_retry_retired_waiting` 通过。 | [`recover_execution`](../src-tauri/src/runtime/flow_delay.rs) 只接受 `next["state"] == "waiting"`，拒绝已取得编辑锁、未认领的 `editing` 后继。 | Z20 |
| F45 | P0 | 最后一步成功结算，队列已替换但目录屏障两次失败。`queue_pending=true`，运行时 `outcome=Unknown`，回读却已是 `phase="succeeded"`、`finalSegments` 1 个；重挂后仍显示成功和最终答案复制按钮，输入入口 0。正常对照为 `pending=false`、`Succeeded`、最终段 1。 | [`publish_queue`](../src-tauri/src/storage/sessions.rs) 只记指纹不保留上一确认快照；[`view`](../src-tauri/src/storage/recovery.rs) 仅在 pending 时隐藏 `reviewDecision`，仍用磁盘新队列重建历史；[`Display::apply`](../src-tauri/src/storage/recovery/history.rs) 据此保留最终段。 | Z20 |
| F46 | P0 | 任务流清除（`ClearFlow`）仅目录同步失败。操作返回 `Err(DurabilityUncertain)`，但磁盘 `version` 已 +1、队列已清除，`queue_pending=false`、`recovery_pending=false`，回读阶段已为 `cleared`，没有保留待恢复记录；用户帧 1。 | [`commit_change`](../src-tauri/src/runtime/queue.rs) 对无核对决定的操作走 `commit` → `save_queue`，未启用 [`save_barrier`](../src-tauri/src/storage/sessions.rs)；只有 `settling=true` 的写入才创建 `QueueWitness`。 | Z20 |
| F47 | P1 | 本页点击“核对并停止”，另一端先以“核对后继续”提交同一执行。本页收到 `StaleRevision`，回读的 `reviewDecision` 身份正确但 `action="review"`；`confirmsReview` 因要求 action 完全相等而拒绝，4 次自动读 + 1 次手动读后输入仍为 0，重挂后为 1。原生队列此时已空、`results=1`、运行时 ready，本页额外队列操作 0。 | [`confirmsReview`](../src/bridge/execution.ts) 要求 `proof.action === ref.action`；只比较本地请求动作，未按实际处置的落盘结果核验同一原执行。 | Z21 |
| F48 | P1 | 两次轮询之间，另一端先后核对两个执行。原生两个提交各保存一份 `reviewDecision`，但视图只返回版本最大的第二份；本页持有第一执行的阻断，4 次自动读 + 1 次手动读后输入仍为 0，重挂后为 1。原生实测 `results=2`、空队列、ready，`shows_first=false`。 | [`review_decision`](../src-tauri/src/storage/recovery/history.rs) 用 `max_by_key(version)` 只返回最新一条；提交行的单字段会被后续核对覆盖，无法同时证明两次处置。 | Z21 |
| F49 | P1 | 原执行 `unknown` 后运行时重试换代（G1→G2），另一端对 G1 的原执行完成核对。决定带原 generation G1，当前运行时 generation 为 G2；队列已空、结果 1、运行时 ready 且 `queue_version` 与队列一致。页面仍因 `runtime.generation !== owner.generation` 拒绝解除，4+1 次读后输入 0，重挂后 1。 | [`reviewedElsewhere`](../src/bridge/execution.ts) 与 `confirmsReview`/`confirmsRecovery` 要求运行时当前 generation 必须等于原执行代次，没有“原执行已退休且新代合法恢复”的规则。 | Z21 |
| F50 | P2 | 保留当前步骤并进入手动暂停后，追加普通队尾任务使队列版本 +1。原生回读最后阶段从 `paused` 退回 `review`（`version_after_decision=+1`、`live=review`、`cold=review`），重挂同样；页面在后续快照后无法保持暂停。 | [`view` 的阶段修正](../src-tauri/src/storage/recovery.rs) 要求 `d["version"] == queue.version`；[`keptStep`](../src/bridge/taskProjection.ts) 也要求决定版本等于队列版本，尾追加后证据被整体丢弃。 | Z22 |
| F51 | P2 | E2 正文已保存并核对保留，随后继续产生 E3、E3 正文丢失并再次核对保留。提交行只留最后一次 `reviewDecision`（E3），E2 的旧尝试仍是 `unknown`；冷回读最后阶段仍为 `review`（`live=review`、`cold=review`）。 | 单字段保存覆盖 E2 证据；原生阶段修正只检查最新决定且只匹配其 `executionId`；[`taskHistory`](../src/bridge/taskProjection.ts) 只为当前 head 轮次设置 `phaseVersion`。 | Z22 |
| F52 | P2 | 订阅丢失且终态事件未送达时，页面已有仅本地的 E2 实时行（修订 `2,000,003`）。点击“已核对，保留当前步骤”后输入恢复，但聊天行在 2.5 秒等待后仍显示 `review`（Chromium、WebKit 与有/无静默终态均相同）；切区重挂后才为 `paused` 且不显示临时正文。 | [`paint('unknown', true)`](../src/bridge/execution.ts) 生成带本地后缀的修订；[`verifiedPhase`](../packages/chat-ui/taskEvidence.js) 只接受 `% 1_000_000 === 999_999` 且要求 `k.turn * 1_000_000 + 999_999 === a.viewRevision`，阶段补丁被拒。 | Z22 |

### 1.2 复现环境与证据边界

- 隔离副本位于 `tests/.data/chat-execution-task-flow/check-after-z19-__unlupb/`；生产源码在副本与工作树间逐字节一致，只有测试夹具和临时探针不同。副本日志：`native-2.log`（原生探针 6 失败、5 通过，含既有对照）、`native-3.log`（跨端状态与相关对照 4 通过）、`browser-1.log`（双浏览器探针 12 失败、10 通过，含 Z19 既有对照）、`f52-probe.log`（订阅中断复测 4 通过）。失败截图在 `run-1/`。这些是本轮**修复前**证据，不能当作正式验收的通过记录。
- 原生复现使用真实临时文件、真实受控 CLI 和故障点：`Fault::Replace`、`Fault::QueueSyncTwice`、`Fault::Directory`、`Fault::Full`，以及 `Gated`/共享命令夹具。F43～F46 的磁盘/队列变化均来自这些真实写入，不是内存 mock；F45 的浏览器探针只模拟 IPC 返回。
- F47～F52 的浏览器证据由 `tests/browser/executionDesktop.ts` 模拟 IPC 驱动真实页面和 iframe；其队列/决定身份先由原生 `fifo/reports.rs` 的同输入探针核实，不能写成一次生产中控联调。F50～F52 原生探针只读回 `startup.view`，页面侧另用浏览器复测。
- 临时副本和日志可能被清理。实施时先把每个反例迁入正式套件并记录相同失败断言（RED），再修改生产代码；正式测试不得依赖副本路径、本机绝对路径、固定 PID 或临时日志。不得为通过测试放松生产校验。
- 本轮明确未覆盖：真实用户历史、生产共享服务、真实收费、断电、系统读屏器、其他系统/架构与其他 CLI；这些继续按“未测”记录。F52 的复测只验证 2.5 秒内的页面阶段与重挂一致性，完整矩阵在 Z22 联合验收执行。

### 1.3 本轮共同约束

1. **只改 ZoneCode。** 扩展与中控仅作只读参照或隔离联调。使用临时项目、独立数据根、已有 CLI 和本机回环服务；不接触真实用户历史、不启用远程注册或派发、不调用收费服务、不替换扩展、不推送或发布。
2. **凭据只用安全存储。** 不把原始参数、凭据、附件内容、私有推理或真实目录写入日志和验收材料；只记录合成身份、相对源码路径、状态和计数。
3. 禁止静默切换模型、通道、权限或凭据；同一故障只提示一次；不自动重放模型、图片、工具、授权、核对或提交。重读、重连、换代和重挂只恢复观察，不自动继续或重新执行。
4. 区分“替换前失败”“新内容已经可见”“持久化已确认”：仅凭文件存在、版本变大、队首消失或进程空闲不能认定成功。恢复入口必须可达，禁止覆盖较新的有效状态。
5. 打包只在本轮所有门槛通过且有后续明确授权后，按 [DISTRIBUTION.md](../DISTRIBUTION.md) 复核并运行 `npm run package:test`；**本轮任务不执行打包。**

<a id="design"></a>
## 二、共同判据与数据模型

Z20 先统一队列持久化判定和未确认视图；Z21 在此基础上保存完整核对证明并修正换代判断；Z22 把同一证明用于阶段一致性。以下数据模型是本轮的共享契约，三个任务按顺序落地，不在任务之间引入互不兼容的临时格式。

### 2.1 持久化判定与统一写入屏障

#### 2.1.1 判定表

| 磁盘事实 | 处理 |
| --- | --- |
| 替换前失败，磁盘仍是原快照 | 不发布新状态，不置故障或 `recovery_pending`；保留原操作入口，允许用户以相同修订明确重试。 |
| 替换后目录同步失败，回读与本次预期记录指纹完全相符 | 在同一写锁内仅补同步，不再次替换、不再增队列版本；成功后返回已确认快照。 |
| 回读或补同步仍失败 | 保留原操作的 `QueueWitness` 和上一确认快照，置恢复待处理、禁发并保留可达的重试入口；不得把“能读到新文件”当作确认。 |
| 队列身份、版本、指纹或内容冲突 | 停止旧恢复，不覆盖新状态；保持只读核验和明确故障，不自动派发。 |

现有 [`save_barrier`](../src-tauri/src/storage/sessions.rs) 仅被核对决定（`ReviewCommit`）使用；`QueueAction::ClearFlow`、`Pause`、`Resume`、编辑等经 [`commit`](../src-tauri/src/runtime/queue.rs) 调用的 `save_queue` 在替换后同步失败时直接返回错误且不创建见证。F46 的根因即由此产生。

#### 2.1.2 统一屏障的适用范围

- **仍是普通内部写入：** 入队、FIFO 认领（`dispatch` 的 claim 保存）、步骤检查点后的内部推进、报告 ACK 等，继续使用 `save_queue` / 现有路径，不增加用户交互式屏障。（12 月 19 日提交写入复查将**用户 `submit_execution` 的入队与直接命令认领**移入屏障并补恢复目标，见 [Z23 完善方案](chat-execution-task-flow-prepack-consistency-followup-implementation.md)；内部普通写入仍按本条保持。）
- **必须经过屏障：** 经 `apply_queue_change` 或 `shared_edit` 的用户动作：`Begin`、`Save`、`Cancel`、`Remove`、`Pause`、`Resume`、`ClearFlow`、`Detach`，以及已有 `Review`、`RetryStep`（继续走 `ReviewCommit` 的 `save_barrier`）。`ClearFlow` 必须落在该集合中。
- **单独处理：** `ResumeFlow` 经 `dispatch_resumed` 把“继续 + 认领”合在认领写入中，保留其现有 `save_queue` 语义（以免改变 `z09_explicit_resume_rename_boundary` 的已测目录失败行为）；按 F43 增加替换前/后判别，不把它简单改成会吞掉错误的新路径。

`commit_change`（[`queue.rs:681`](../src-tauri/src/runtime/queue.rs)）需要拆成两条提交路径：有 `ReviewCommit` 时保持现有决定证明与 `save_barrier`；无决定时调用新的用户提交路径，递增一次版本后使用 `save_barrier`，只有确认成功才执行 `state.queue_version`、`invalidate_flow`、时钟暂停、活动/通知等后续副作用。不得在不确定时发布成功通知或让第二个操作基于未确认版本继续写。

#### 2.1.3 QueueWitness 的只读基线

为 F45（终态成功写入未确认）和 F46（清除/暂停等写入未确认）统一提供上一确认投影：

1. 扩展 [`QueueWitness`](../src-tauri/src/storage/sessions.rs)（当前写法只保存 `queue`、`version`、`fingerprint`、`wake`）为进程内 `writer.uncertain` 同时保存 **上一确认队列快照 `baseline`** 与其 `base_version`。baseline 只在 `publish_queue` 的 `settling=true` 写入出现 `DurabilityUncertain` 时由读取到的 `old` 捕获；只存在于当前写锁内存中，不写盘、不进日志、不返回给页面。
2. `verify_queue` 成功后同时清除 `uncertain` 与 `baseline`；指纹/身份冲突时保持见证与 baseline，不覆盖新内容；普通保存遇到 `writer.uncertain` 仍返回 `DurabilityUncertain`（现有行为）。
3. 新增只读 `Session::view_snapshot()`（不要改 `visit_complete` 使用的严格 `history_snapshot`）：在同一把 writer 锁内原子返回 `(视图队列, transcript 快照, pending)`。`pending=true` 时视图队列使用 `baseline`，否则使用磁盘当前队列；`pending` 必须和快照同次取得，不能在锁外再查一次 `queue_pending()`。
4. [`Store::view`](../src-tauri/src/storage/recovery.rs) 改用该快照计算 `results`、`queue_view`、`history::rebuild`、`bind_review`。`pending=true` 时：
   - `review_decision` 和 `review_decisions` 返回空，避免显示未确认的决定；
   - 消息阶段、最终段、清除标记只能由 baseline 队列和现有 transcript 推导；未确认写入带来的成功结果不会进入 `Results::read`。新追加但尚未确认的回复即使留在 transcript 中，也只能是未确认正文，不得出现 `Phase::Succeeded`、`finalSegments`、最终答案复制按钮或 `cleared`；
   - `QueueView` 用 baseline 的 items、paused、version 展示，不能显示已删除的队首或已清除的任务流；
   - 新增 `AreaView.queue_pending: bool`（序列化为 `queuePending`，false 时省略），作为只读提示，不是任何操作能力。
5. `prepared.queue_version` 校验应使用本次视图的 baseline/实际快照并在 pending 时仍接受不低于已准备版本；若 baseline 低于已准备版本或身份不一致，返回只读错误，不得回退写盘。
6. 确认只能由显式运行时重试/恢复路径完成：`recover_execution`（终态结算不确定）继续调用 `session.confirm_queue(&q)`；无 owner 的用户动作（F46 等）在 `Instance` 增加 `pending_queue`（保存 `queue_id`、`version`）并在 `ensure` 的 `retry` 分支调用新的 `recover_pending_queue(store)`。其步骤：读取会话队列 → 校验队列身份与 pending 记录 → `confirm_queue` 精确校验指纹并补目录同步 → 成功才更新 `state.queue_version`、清 pending；失败保持原状态，不启动新代、不派发。完成后新代启动读取已确认队列；绝不重新应用原用户动作。
7. 不把整份 baseline 写回磁盘、不把旧队列当作新建队列；恢复失败时视图继续显示 baseline，页面通过现有运行时重试入口操作。

#### 2.1.4 桥接层的未确认门控

[`AreaView` 类型](../src/bridge/storage.ts) 增加可选 `queuePending`；`loadArea` 只接受缺省或布尔值。执行桥 [`execution.ts`](../src/bridge/execution.ts) 增加与运行时状态独立的 `queuePending` 门：

- 初始化时从初始 view 读取；`owner()`、`showQueue()` 的 `canManage`、提交/队列操作都要求 `!queuePending`。输入禁用不能只依赖 1500 ms 轮询的 `runtime.recoveryPending`。
- `readStatus` 读到 `saved.queuePending === true` 时：不调用 `applySnapshot`，不执行 `confirmsTerminal`/`confirmsReview`/`confirmsRecovery` 的放行，不 `releaseReview`，不清草稿；暂停该读任务的定时器并标记等待确认（保留原 `decision`/`recovery` 目标，不重复发起队列写）。当运行时恢复（`recoveryPending` 清除、generation/queueVersion 前进）后，用原目标重新调用 `readStatus`/`refresh`，只有 `queuePending` 为 false 且版本达到要求时才提交快照。
- `applySnapshot` 入口拒绝 `snapshot.queuePending===true` 的未确认投影；另外做防御性检查：`runtime.recoveryPending || runtime.failure` 时，若快照声称比 `runtime.queueVersion` 更新的队列版本并出现新的成功/清除/最终阶段，拒绝接纳，保持当前正文与草稿，等待确认后的读取。此规则不阻止正常运行期间的追加/claim 快照，也不阻止之前已确认历史的正常展示。
- 恢复到已确认快照后，才更新 `queuePending=false`、正常刷新编辑器和输入状态；无额外 `change_queue`、无自动继续。浏览器测试必须覆盖“待确认期间无成功/最终段，重试后成功只出现一次”。

### 2.2 核对证明清单与阶段证据

#### 2.2.1 存储：每执行保留决定

[`ReviewCommit`](../src-tauri/src/runtime/queue.rs) 的证明字段保持最小只读集合：`format=1`、`action`（`review|stop|retryStep`）、`projectId`、`chatArea`、`queueId`、`generation`、`version`、`itemId`、`submissionId`、`executionId`，`retryStep` 另带 `anchorId`、`turn`、`flowDone`、`stepId`。新增存储规则：

- 在提交行的 `reviewDecision` 之外，原子写入同一个提交行的 `reviewDecisions` 数组（按 version 严格递增；每条仍为上述最小证明，不保存提交正文、共享报告或凭据）。`reviewDecision` 始终等于数组最后一条，供旧读取方兼容；旧队列只有单字段时读取为单元素列表，不写回迁移。
- `ReviewCommit::commit_change`（[`queue.rs:681`](../src-tauri/src/runtime/queue.rs)）每次被接受的决定只追加一次：校验 `d.version == increment(q.version)`、证明与提交/任务/执行身份一致后，同时更新单字段与数组；数组上限与尝试/别名上限一致（4,096），不得静默淘汰旧证明，超限明确拒绝新写入。`finish_review` / `recover_review`（[`queue.rs:724`](../src-tauri/src/runtime/queue.rs)）校验数组末尾和单字段都等于 `d.proof()`，保证幂等补同步不会重复追加。
- 共享核对经 `shared_edit` 最终调用同一 `commit_change`，自动具备相同行为。

#### 2.2.2 原生只读投影

在 [`storage/recovery/history.rs`](../src-tauri/src/storage/recovery/history.rs) 将当前单个 `review_decision(results)` 拆为两个只读步骤：

1. `verified_decisions(results) -> Vec<Value>`：按提交行收集 `reviewDecisions`（或旧单字段），逐条校验并去重，返回按 `version` 升序的**已验证**证明列表。每条必须满足：项目/区域/队列/任务/提交与唯一提交记录一致；`generation>0`、`version>提交最低版本`、`version<=queue.version`；执行/任务/提交 UUID 非 nil；身份或版本重复、数组乱序、字段多余、与 `reviewDecision` 不一致、非法条目均不授予能力。若数组存在但格式错误，不能回退为该行的旧单字段。
   - `review|stop`：对应结果必须为 `status=unknown, reviewed=true`，`itemId` 一致，且原任务不在队列 items 中。
   - `retryStep`：对应执行不得有结果；提交的 attempts 中按 `executionId` 唯一定位到 `unknown` 尝试；`turn` 为该尝试的原序号，`anchorId`、`flowDone`、`stepId`、`submissionId` 与提交/尝试一致。若它是当前 head 的有效证明，仍须满足当前 head 等待、未认领、`paused=manual`、`displayTurn` 等于 turn 等严格前置条件；历史尝试只用于阶段/退休证明，不授予任何操作入口。
2. `review_decision`：保留现有 `AreaView.reviewDecision` 语义，取最高版本的已验证活动证明（F48 中为第二次处置，F50 中为较早版本但仍匹配当前等待 head 的保留步骤证明）；`queue_pending` 时为空。
3. `AreaView` 增加 `review_decisions: Vec<Value>`（`reviewDecisions`，为空省略），包含全部已验证的按序证明。TS [`AreaView`](../src/bridge/storage.ts) 增加对应可选类型，`loadArea` 校验其为数组（可选），桥接层再做身份过滤。

#### 2.2.3 桥接层的证明匹配与换代规则

在 [`execution.ts`](../src/bridge/execution.ts) 替换单条 `scopedDecision`：

- `scopedDecisions(view)`：校验并返回 `reviewDecisions`（缺省时兼容仅 `reviewDecision` 的旧视图）的目标与队列匹配、`version` 递增且不超过 `queue.version` 的证明；按 `executionId` 与 `version` 去重。不能把其他任务/队列/代次的证明用于解除当前阻断。
- 定义共享判定 `confirmsDisposition(saved, runtime, owner, held, proof)`：证明必须绑定原 `executionId`、`itemId`、`queueId`、`projectId`、`chatArea`、`owner.generation` 和 `held.version`（`proof.version > held.version`，且决策与运行时的阶段匹配），随后按 **实际证明的 action** 检查结果：
  - `review`：原 item/execution 不在队列，无新的未解决 `unknown` head 抢占；原执行不在 `runtime.execution`；
  - `stop`：同 `review`，并要求 `proof.version < queue.version || queue.paused === 'manual'`，不能把恢复后的暂停当未暂停；
  - `retryStep`：`queue.paused === 'manual'`、head 为同 item/anchor 的未认领 waiting、`displayTurn===proof.turn`、`flowDone/step` 匹配原 held 的 `flowDone`/`stepId`；按 `keptStep` 同等校验，不授予提交/继续能力。
- 统一运行时条件 `runtimeConfirmsDecision(runtime, saved, owner, proof)`：同项目/区域/会话队列；`!runtime.recoveryPending && !runtime.failure && runtime.executionReady`；`runtime.conversationId===saved.queue.queueId`；`runtime.queueVersion===saved.queue.version`；原执行不再由 `runtime.execution` 拥有；队列中没有原 item/execution（或 `retryStep` 的合法等待 head）。**F49 换代规则：** 允许 `runtime.generation === owner.generation`，也允许 `runtime.generation > owner.generation`，但后者必须同时满足：`proof.generation === owner.generation`（核验原执行）、运行时无当前 unknown 阻断或原执行（`runtime.execution == null`，或 `runtime.execution` 已绑定当前队首的 running/dispatching 新执行）、运行时 `queueVersion` 与当前队列一致且无未确认写入。若新执行待核对、进程失败、断订阅或写入未确认，只解除旧执行匹配的阻断，绝不能打开输入；新阻断必须由同一快照处理登记。
- `reviewedElsewhere`、`confirmsReview`、`confirmsRecovery` 全部使用 `scopedDecisions` 与 `confirmsDisposition`：
  - 本地决定回包失败（`ref.action` 为本地点击值）时，只要求同一原执行存在 `version===ref.version+1` 的有效证明；**不要求证明 action 等于本地点击 action**（F47），并按其真实 action 更新界面；不能重复提交、不能把本地未执行的 action 显示为已执行。
  - 多次外部核对时，用持有执行的 `executionId` 在完整列表中找到其证明（F48），不只看最新一条；找不到就保持持有和只读重读，不能因空队列/版本变化放行。
  - 运行时换代后（F49），用原 owner 的 generation 与执行身份匹配证明，再按上面的运行时规则接受运行时的更新代。
- `keptStep(view, generation, confirmedGeneration)` 放宽版本条件为 `decision.version <= queue.version`，仍严格要求当前 `queue.paused==='manual'`、head 为同 item/anchor、未认领 waiting、`displayTurn===turn`、`flowDone`/`stepId` 匹配、generation 匹配；对已确认等待 head，历史尾追加不能撤销保留步骤证明；若 head 已被认领、已清除、已开启新执行或 `queue.paused` 不匹配则返回空。

#### 2.2.4 协议与阶段证明 `keptSteps`

F51/F52 需要证明历史轮次（如 E2）也能从 `review` 补丁到 `paused`，而快照中当前 head 可能已是 E3。扩展 `queue/snapshot` 的只读证明：

- 保持现有 `snapshot.keptStep`（单条、严格匹配当前 head 轮次）兼容；新增可选 `snapshot.keptSteps: [{format:1,executionId,generation,turn}]`，按 turn 升序、execution/turn 唯一、最多 4,096 条；每条 `generation` 为该决定原代次，须 `>0` 且 `<= snapshot.generation`（仅 `keptSteps` 允许历史代次；单条 `keptStep` 仍要求等于 `q.generation`），`turn` 在 `1..=head.displayTurn`，`head` 仍未认领 waiting（`q.paused==='manual'`）且 `head.displayAnchor` 存在，entry `executionId` 非空且不等于 head 的认领执行。所有 entry 只用于验证阶段投影，不携带提交、继续或停止能力。
- 同步修改：[`contract.json`](../packages/chat-protocol/contract.json)、[`samples.json`](../packages/chat-protocol/samples.json)（新增合法 `keptSteps` 事件与拒绝样例：非数组、重复 execution/turn、generation 为 0/大于 q.generation、turn 越界、多余字段、缺 `paused=manual`/head 非 waiting、execution 与 head 冲突）、[`index.ts`](../packages/chat-protocol/index.ts) 的队列快照校验、[`protocol.rs`](../src-tauri/src/protocol.rs) 的镜像校验、`taskEvidence.d.ts` 类型。两端协议测试必须新增相同接受/拒绝行。
- 桥接 `phaseEvidence()`（[`execution.ts:248`](../src/bridge/execution.ts)）和初始 [host 快照](../src/bridge/layoutHost.ts) 同时发送当前 `keptStep` 与 `keptSteps`；`keptSteps` 由 `scopedDecisions` 中 action 为 `retryStep`、仍满足 head 等待/手动暂停/同 item/anchor 的全部证明生成（即使 turn 小于当前 head 轮次），按 turn 升序去重；初始/后续快照来自同一 open view，不能从旧页面缓存推断。
- `taskHistory` 为每个已确认 `paused` 行附加 `phaseVersion=queue.version`：若该行自己的执行/turn 有已验证 `retryStep` 证明（F51 的 E2），即使当前 head 轮次更大也要设；若 `paused` 行是较早前缀且后一执行有证明（如 E1 行未包含后续执行别名），按现有 `phaseLink` 方式附加后继证明并设置 `phaseVersion`。不得给未验证的证据设置 `phaseVersion`。

#### 2.2.5 `verifiedPhase` 的阶段投影规则

[`packages/chat-ui/taskEvidence.js`](../packages/chat-ui/taskEvidence.js) 的 `verifiedPhase` 按下列顺序判定，且 `packages/chat-ui/legacy/main.js` 的 `mergeTaskSnapshot` 只消费它的布尔结果：

1. 基础身份仍须一致：`projectId/queueId/itemId/anchorId` 相同；`b.phaseVersion === q.version` 且 `b.phaseVersion > (a.phaseVersion ?? 0)`；`q.paused==='manual'`；`head` 为同 item/anchor 的未认领 waiting；`b.pending===false`；只允许 `paused`（以及已有协议的 `review`+`phaseLink`）阶段补丁，不接受 `succeeded/failed/cancelled/cleared` 的反转。
2. 证明必须存在于 `q.keptSteps`（或单条 `q.keptStep`）中，且满足身份：`k.format===1`、`k.generation` 与队列当前代次规则一致、`k.executionId` 与候选行的最后执行别名或 `b.phaseLink.executionId` 一致、`k.turn` 与候选行修订的轮次一致、`k.turn` 在有效范围内；缺失、重复、错误代次/轮次、与 head 不对应或来自其他队列均拒绝。
3. `b.viewRevision === a.viewRevision`：`a.phase==='review'`、`b.phase==='paused'`、本行自身执行有匹配证明（`a.executionAliases.at(-1) === k.executionId` 且 `Math.floor(a.viewRevision/1_000_000) === k.turn`）时，接受同版阶段补丁；不改变正文、别名、工具、用量、图片令牌或折叠。
4. `b.viewRevision < a.viewRevision`（F52 以及前驱行）：只允许保留缓存正文和修订，发送/合并只更新 `phase`、`pending:false`、`phaseVersion`（必要时经验证的 `phaseLink`）；要求 `b.executionAliases` 是 `a.executionAliases` 的前缀、`b.phase==='paused'`，且 `b.phaseLink` 的 `executionId/generation/turn` 与 `keptSteps` 中的 `k` 完全一致。**本地修订规则：** `a.viewRevision` 允许两种之一：正常的 `turn*1_000_000+999_999`，或由 `paint(..., true)` 生成的本地后缀 `turn*1_000_000 + r`（`1 <= r <= 999_998`，即 `localRevision` 上限）；本地后缀仅在 `a.phase==='review'`、`b.phase==='paused'`、存在匹配 `k` 时接受，且仍要求 `Math.floor(a.viewRevision/1_000_000) === k.turn` / link 轮次一致。拥有最终段、已清除或 `a.phase` 非 `review` 的本地修订不得套用该分支。
5. 已 `cleared` 的缓存行保持永久清除；任何旧快照、`session/init`、伪造 `phaseVersion`、错误/缺失证明都不能把 `cleared`、成功、失败或取消反转；不得用旧正文覆盖实时内容，也不得把本地补丁当成持久正文。
6. `main.js` 的下修订分支保持 `{...old, pending:false, taskView:{...a, phase:b.phase, phaseVersion:b.phaseVersion}}` 语义，只更新阶段证据，不替换段或正文；若带 `phaseLink`，只取经 `verifiedPhase` 验证的链接。

<a id="z20"></a>
## 三、Z20｜故障写入、恢复与未确认终态（F43～F46）

**前置：Z19（`completed`）。交付：** F43～F46 的原生修复、统一队列屏障与 baseline 视图、桥接未确认门控、正式正反例和失败复测。

### F43：继续失败必须先区分“替换前失败”与“已发布认领”

**入口：** [`queue.rs`](../src-tauri/src/runtime/queue.rs) `apply_queue_change` 的 `ResumeFlow` 分支（约 597、648-650 行）、`QueueAction::apply` 的 `ResumeFlow`（约 252-280 行）、[`task_mcp::resume`](../src-tauri/src/runtime/task_mcp.rs)（207 行，递增任务修订）；[`flow_delay.rs`](../src-tauri/src/runtime/flow_delay.rs) `dispatch_resumed`（270-285 行）、`dispatch`、`restore_hold`（479-579 行）、`recover_or_fail`（580-587 行）；[`runtime/mod.rs`](../src-tauri/src/runtime/mod.rs) `ensure`（354-432 行）、`fail`（244-277 行）。

**当前根因（要按此先写 RED）：**

1. `QueueAction::apply` 在内存副本把任务修订从 N 增至 N+1、清除暂停并写入新 epoch；`dispatch_resumed` 随后用这个**修改后的** `q` 构造 `Recovery { revision: N+1, boundary: Flow(new_epoch), proof(...) }`，再调用 `dispatch`。
2. `dispatch` 的认领保存若在替换前失败，磁盘仍是原暂停队列（版本不变、任务修订 N、旧 epoch）；错误返回后 `dispatch_resumed` 调 `recover_or_fail`，`restore_hold` 以目标 revision N+1 比较磁盘 N，返回 `StaleRevision`；`recover_or_fail` 把 `flow_recovery=Some(target)` 并调用 `fail(Preparation)`，且 `?` 使 `dispatch_resumed` 把原错误替换成 `StaleRevision`。
3. 之后 `ensure` 的每次重试都重复对同一旧目标执行 `restore_hold`，永远失败；`with_queue` 又因 `recovery_pending` 阻止再次点击继续。磁盘其实没有发生任何需要恢复的变更。

**必须满足：**

- 替换前失败：磁盘内容、版本、暂停、任务修订、用户帧、结果和通知全部不变；运行时健康（不置 `failure`/`recovery_pending`/`flow_recovery`），继续入口可用；用户以相同 version/revision 再次点击“继续”能成功一次，不自动重发、不重复派发。
- 替换后已发布（包括目录同步不确定后磁盘已有认领）：必须识别为已发布，保留 `z09_explicit_resume_rename_boundary` 的现有语义——只核实原认领并转为持久 `unknown` 手动暂停，不得再次派发、不得重复写用户帧或结果。
- 读取失败或磁盘与前后像均不符：保留只读故障与 `flow_recovery`，重试只做核对；不猜测、不覆盖、不自动继续。

**实施步骤：**

1. 在 `apply_queue_change` 中，执行 `action.apply` **之前**为 `ResumeFlow` 生成前像 `ResumePreimage`：`queue_id`、原 `version`、原 `item_id`/`revision`、以及 `digest(serde_json::to_vec(&q)?)`（复用 `crate::storage::digest`，仅进程内使用、不打印原内容）。把前像和当前 `q` 一起传给 `dispatch_resumed`。
2. `dispatch_resumed` 保留原 post `Recovery` 目标，但错误处理改为：先用同一个槽锁读取当前磁盘队列（`read_queue`/会话队列），不得在识别前写入或派发；按以下顺序分类：
   - **前像匹配：** `queue_id` 相同、`version == preimage.version`、指纹等于 `preimage.digest`。判定替换前失败：确认 `dispatch` 没有留下 `flow_ticket`/`driver`/`process`/`current` 等已发布状态（若有，只清理本分支的局部字段），不设置 `flow_recovery`、不调用 `fail`、不改 `state.queue_version`，直接返回原保存错误。后续同修订继续动作可重新尝试；不要返回 `StaleRevision` 掩盖原错误。
   - **后像匹配或可核对：** 调用现有 `restore_hold`（必要时 `recover_or_fail`）验证 posted claim；成功时保留原错误返回（调用方知道操作未确认），但运行时进入持久 `unknown` 手动暂停/只读故障，不重复 dispatch；不把失败伪报为成功。
   - **其他/读失败：** 保留 `flow_recovery=Some(post_target)` 并 `fail(Preparation)`；重试只确认/分类，仍不匹配则保持故障，不覆盖。
3. 审计 `Instance::dispatch` 在 `commit` 成功前的所有写入：claim 相关状态只写局部 `q`，`flow_ticket`、driver、process、admitted、state 只在保存确认后设置；`commit` 仍在 `save_queue` 返回 `Ok` 后更新 `state.queue_version`。避免错误分支的局部状态残留。
4. 保持 `QueueAction::Resume`（非流水线）与暂停/恢复的用户动作走第 2.1.2 节的屏障路径；`ResumeFlow` 的组合认领写入保持原路径，避免改变现有目录失败转 `unknown` 的已测行为。
5. 增加故障测试（建议 `guards/recovery.rs`）：
   - `z20_resume_before_replace`：Gated 暂停后继续，用 `queue.json` `Fault::Replace`（及 `Fault::ReplaceTwice` 连续两次失败）注入替换前失败；断言磁盘版本/items/paused/continuation 全等、`failure` 为空、`flow_recovery` 为空、`retry` 两次仍返回同一 generation、第二次点击继续成功一次、用户帧只增 1、队列版本只增 1。重复/过期继续仍被拒绝。
   - 对照 `z09_explicit_resume_rename_boundary`（`Replace`、`Directory`）、`z15_resume_after_claim`、`z09_wake_before_claim` 不得改变预期；目录失败后仍应有真实可用的 unknown 暂停入口与零重复派发。
   - 负例：磁盘内容被外部改动但队列身份仍匹配时，分类失败进入只读故障，重试不覆盖外部状态。

**验收出口：** 前像失败无故障/无重启/可重试；后像失败无二次派发、无重复用户帧；错误信息不掩盖真实原因；上述对照全部通过并写入归档。

### F44：已编辑但未认领的后继是合法恢复状态

**入口：** [`flow_delay.rs`](../src-tauri/src/runtime/flow_delay.rs) `recover_execution` 的 retired 分支（约 345-410 行，特别是 375 行）、`restore_hold` 的无 head 分支（约 557-573 行）；[`queue.rs`](../src-tauri/src/runtime/queue.rs) `Begin`/`Cancel`/`Save` 对 `editing` 的合法迁移（约 433-515 行）；[`runtime/mod.rs`](../src-tauri/src/runtime/mod.rs) `ensure` 的 `recover_execution` 调用。

**当前根因：** 旧执行结算已把结果写入磁盘、后续任务仍可编辑时，用户在旧执行结束前对后继任务调用 `Begin`，该行合法变为 `state="editing"`、有 `editorId`、无 `executionId/phase/claimedRevision`（`q.paused` 可仍为空）。随后旧执行结算的队列屏障失败，`recover_execution` 读取磁盘后看到 `q.head=None`、`q.paused=None` 和该后继，却在 375 行要求 `next["state"]=="waiting"`，直接返回 `StaleRevision`；`ensure` 永远不能完成 `unconfirmed` 收尾并换代，`with_queue` 因恢复待处理拒绝取消编辑。

**必须满足：**

- 已结算旧执行的结果、提交、步骤和通知保持不变，不重放、不二次写入；后继的 `editing` 状态、`editorId`、修订、文本、附件全部保留，不能被当成运行/认领或清掉编辑锁。
- 运行时重试成功后进入可恢复的手动暂停：后继仍是编辑中，用户可正常取消/保存；取消后进入普通暂停/继续流程，保存后也由用户明确继续，不能自动认领或启动新执行。
- 对真正冲突/不可证明的状态（已认领、unknown、任务流 head、其他项目/区域/队列、缺失或重复提交证据）继续返回 `StaleRevision`，不猜测、不覆盖。

**实施步骤：**

1. 在 `flow_delay.rs` 抽出共享判断（例如 `healthy_successor(next, record) -> bool`），用于 `recover_execution` 和 `restore_hold`：
   - 共同条件：`next["projectId/chatArea/queueId"]` 与旧提交 `record` 一致；`executionId` 和 `phase` 均为 null；无 `claimedRevision`（或为 null）；不是文件/共享占用等其他不可恢复状态；
   - `state=="waiting"`：沿用现有的任务流/连续步骤/提交身份校验（保留 `waiting` 分支全部校验，不放宽）；
   - `state=="editing"`：`taskFlow != true`（队列规则禁止任务流编辑）、`editorId` 为合法非 nil UUID、`revision>0`、`flowDone` 不存在；无任何已认领字段；不要求其为 `record` 的原提交（它是后继自己的合法记录，只要求同一队列/区域/项目）。
2. `recover_execution` 在确认 old 已 retired（已有 succeeded 结果/退休尝试、`q.head.is_none()`、`q.version == state.queue_version + 1`）后，用该判断接受 `waiting|editing` 后继，设置 `flow_recovery = Recovery::from_queue(&q)?`；不要把 `editing` 当可派发项，不创建票据。
3. `restore_hold` 的 `Boundary::Flow`/`Boundary::Waiting` 分支同样接受上述 `editing` 后继：在 `q.head.is_none()`、`q.paused.is_none()`、`executionId/phase` 均为 null 且 `waiting_proof`/目标指纹与 `Recovery` 匹配时，只写入手动暂停（`q.paused=manual`、版本 +1、`save_barrier`）；对 `editing` 不写 `failureReason=autoContinue`、不改任务文本或 editorId。任何字段在读取后变化都按冲突处理。
4. 恢复完成、新代启动后，`Begin` 已存在的编辑锁仍由 `Cancel/Save` 正常处理；`with_queue` 在确认成功后不再被 `recovery_pending` 拦截。`Cancel`/`Save` 继续走统一屏障；`advance_committed` 不会把 paused/manual 或 editing 行当 waiting 自动派发。
5. 测试：
   - `z20_editing_successor`（Plain、Legacy 各一）：旧执行运行/待结算时对 tail 调用 `Begin`，注入 `QueueSyncTwice` 使旧结算屏障失败；断言磁盘结果唯一、旧执行按待核对流程可重试；`retry` 后 generation 变化、`paused=manual`、item 仍 editing 且 editorId/revision 未变；取消编辑成功一次、无用户帧/无结果增；再从暂停明确继续一次才派发；负例覆盖 `taskFlow=true` 编辑、带 executionId 的编辑、错误 queue 身份均被拒。
   - 对照 `z18_retry_retired_waiting`、`z18_checkpoint_sync`、`z18_recovered_pause_has_its_own_barrier`、`z18_review_barriers` 通过。

**验收出口：** F44 场景用户有可达取消/保存与明确继续路径；无重复派发、无覆盖编辑内容、无丢失结果。

### F45：未确认的队列写入不得投影为成功或清除

**入口：** [`sessions.rs`](../src-tauri/src/storage/sessions.rs) `QueueWitness`（95 行起）、`publish_queue`（391-439 行）、`verify_queue`（443-463 行）、`confirm_queue`（465-474 行）、`queue_pending`（476-478 行）、`history_snapshot`（571-576 行）；[`recovery.rs`](../src-tauri/src/storage/recovery.rs) `AreaView`（39-60 行）、`view`（742-809 行）；[`history.rs`](../src-tauri/src/storage/recovery/history.rs) `Display::apply`（101-199 行，181-184 行清空最终段的条件）、`complete`（202 行起）；[`queue.rs`](../src-tauri/src/runtime/queue.rs) `settle_driver`（1129-1222 行）；[`closing.rs`](../src-tauri/src/storage/closing.rs) `settle_head`（约 299-430 行）。

**当前根因：**

1. 成功结算先 `record_text` 写 transcript，再由 `settle_head` 调 `save_with_preview` 写队列。目录同步失败后，文件已替换为新版本（含 succeeded 结果、队首已出队），`publish_queue` 保存了 `QueueWitness`，但 `verify_queue` 再次失败时仅返回 `DurabilityUncertain`；运行时 `settle_driver` 因 receipt 为空置 `unconfirmed`、失败并让 `outcome=Unknown`。
2. `view()` 读到 `queue_pending=true` 只把 `review_decision` 置空，仍用磁盘 queue 建 `Results` 和 `history::rebuild`。`Display::apply` 把成功结果视为已提交，`TaskDelta::verify` 解析为 `Phase::Succeeded`，因此保留 `finalSegments`。页面刷新或重挂接收后显示成功和最终复制按钮，与运行时 `Unknown`/故障状态矛盾。
3. 仅靠运行时失败标记不够：`view` 是只读快照、可被另一页/新挂载使用，必须自身返回已确认事实。

**必须满足：**

- `queue_pending=true` 且补同步失败期间：`AreaView` 只能呈现上一确认队列/历史的只读投影；不得出现 `succeeded/failed/cancelled` 的新终态、`finalSegments`、最终答案复制按钮、`cleared`、新队首删除或暂停解除；不得返回 `reviewDecision`；不能把新事件中的正文当作最终答案。
- 运行时侧继续禁止新提交、队列操作和推进；保留既有 `retry_runtime` 入口，重试只确认原写入屏障，不重新执行、不重复写 transcript/结果/通知/用户帧；确认成功后必须立刻呈现真实确认终态，且只呈现一次。
- 页面草稿、折叠/焦点/选区、实时正文在 pending 与重试期间保留；重试失败时不能循环提示或误报成功；确认后的状态与冷启动一致。

**实施步骤：**

1. 按 2.1.3 实现 `QueueWitness.baseline` 与 `Session::view_snapshot()`；F45 的 `save_with_preview` 本已传 `settling=true`，失败时自动保存上一确认队列；`view()` 改用 `(queue, snapshot, pending)`，pending 时隐藏决定、使用 baseline 的 `Results`/`queue_view`/`messages`，并返回 `queue_pending=true`。
2. 明确 `Display` 在 baseline 投影下的行为：新 transcript 事件若无法由 baseline 队列与尝试证明，不得由旧/新结果升级成 `Succeeded` 或保留 `finalSegments`；若事件成为普通未验证文本行，只能是只读候选正文，不能有最终标记/复制证据。测试需直接断言 `phase != succeeded` 且 `finalSegments == []`，而不是只断言输入按钮数量。
3. 在 [`runtime/mod.rs`](../src-tauri/src/runtime/mod.rs) `ensure` 的 `unconfirmed` 恢复路径维持 `recover_execution`：重试先 `session.confirm_queue(&q)` 验证指纹并补同步（现有 `flow_delay.rs:330-331`），通过后 `settle` 的 retired/unknown 收尾只执行一次并清 `unconfirmed`；未通过仍返回原状态。不要添加自动重新调用模型、工具、图片或提交的路径。
4. 桥接按 2.1.4 实现 `queuePending` 门控：pending 快照不应用、不解除持有、不触发自动重试循环；运行时恢复后重读确认快照。`loadArea` 验证字段形状；`readStatus`/`update`/`applySnapshot` 的处理要有固定单测/夹具负例。
5. 测试：
   - 原生 `z20_unconfirmed_success_baseline`：完成三步流程最后一步时注入 `queue.json` `Fault::QueueSyncTwice`；断言 `queue_pending=true`、运行时 `outcome=Unknown`/`recovery_pending`、`views` 最后阶段不是 `succeeded`、`finalSegments` 为空、`queue_view` 等于 baseline、`reviewDecision` 为空；然后 `retry` 成功（generation 变化），确认后阶段 `succeeded`、最终段 1、结果 1，用户帧/通知/结果不重复；冷启动一致。正常无故障对照必须成功且最终段 1。
   - 原生 `z20_pending_queue_view`: 同时覆盖 `Fault::Directory` 单次失败时 `save_barrier` 的同一锁内补同步（返回成功确认，不进入 pending）和双失败时 baseline 不提前显示。
   - 浏览器 `Z20 unconfirmed terminal hides final until confirmed`：夹具模拟 `runtime.recoveryPending/failed` + `load_area` 返回 `queuePending=true` 的 baseline 视图（或消极夹具返回“新成功”），断言页面无 `succeeded`、最终段/复制按钮 0、输入 0、草稿保留、无循环 toast；点击现有运行时重试后，确认快照只显示一次成功、无额外 `change_queue`；再覆盖错误/冲突快照不能解除。
   - 回归已有 `Z15 unconfirmed settlement exposes only the original runtime retry`、`Z18 reviewSync/checkpointSync` 与 `z18_review_barriers`。

**验收出口：** 任何 `queue_pending=true` 的可达页面/重挂都不会提前显示成功/清除/最终答案；重试确认后状态与持久化一致；无重放、无重复通知、无丢草稿。

### F46：清除与交互式队列写入统一使用确认屏障

**入口：** [`queue.rs`](../src-tauri/src/runtime/queue.rs) `QueueAction::ClearFlow`（281-309 行）、`apply_queue_change`（581-654 行）、`commit_change`（681-722 行）、`commit`（764-785 行）；[`sessions.rs`](../src-tauri/src/storage/sessions.rs) `save_queue`（373-375 行）与 `save_barrier`（379-381 行）；[`shared.rs`](../src-tauri/src/runtime/shared.rs) `shared_edit`（597 行起）；[`runtime/mod.rs`](../src-tauri/src/runtime/mod.rs) `ensure`。

**当前根因：** `ClearFlow` 在 `apply_queue_change` 中经过 `commit_change`，但因 `decision=None` 落入 `commit` → `save_queue`；`publish_queue` 的 `settling=false` 不记录 `QueueWitness`，替换后目录同步失败直接返回 `DurabilityUncertain`。磁盘已删除任务流并增加版本，内存 `state.queue_version` 未更新、运行时未置恢复待处理，回读却已显示“已清除”；下一个操作可在未经确认的基础上覆盖，用户也没有重试确认入口。

**必须满足：**

- 用户经 `apply_queue_change`/`shared_edit` 的队列变化在替换后同步失败时，必须保留精确见证与上一确认 baseline，进入可达的恢复/重试；单次目录失败可在同一把写锁内补同步确认；双失败必须让操作报不确定、保持可读基线视图、禁止派发和进一步写入；重试只确认原快照，不重做清除/编辑/暂停，不二次增版本。
- 替换前失败（如 `Fault::Replace`/`Fault::Full`）保持原行为：磁盘和内存状态不变，操作返回可重试错误，不创建虚假 recovery。
- 内部入队、claim、检查点推进和报告 ACK 不被误伤为交互式屏障；已有 `z10_clear_uses_a_durable_disposition_not_absence` 的清除语义、暂停/继续语义、共享核对路径保持并扩展验证。

**实施步骤：**

1. 按 2.1.2 把 `commit_change` 拆分为决定提交（`ReviewCommit` + `save_barrier`）和用户提交（递增版本后 `save_barrier`）；`Instance::commit` 保留给内部 `dispatch`/`advance`/checkpoint 等普通写入。用户提交只有在 `save_barrier` 返回已确认 `Queue` 后才设置 `state.queue_version`、`invalidate_flow`、时钟状态和活动记录；在保存前只计算局部 `q` 和 timing，不发布通知。
2. 用户提交捕获 `Error::DurabilityUncertain`：设置 `Instance.pending_queue`（`queue_id`、期望版本）和 `state.recovery_pending=true`，如当前无故障则 `fail(Failure::Preparation)`（不覆盖更早的进程诊断），返回 `DurabilityUncertain`。若 `save_barrier` 内部 `verify_queue` 成功则正常返回 `Ok`，不进入 pending。
3. 在 `ensure` 的 `retry` 分支处理 `pending_queue`（顺序在 pending review/unconfirmed/flow_recovery 之后、创建新代之前）：调用 `recover_pending_queue(store)` 读取当前队列、校验 queue_id/version、用 `confirm_queue` 精确核对指纹并补同步；成功清 pending_queue 并更新 `state.queue_version` 后继续新代启动；失败保持旧状态。若磁盘指纹/版本不匹配，不覆盖、不确认，维持只读故障与已保存 baseline。
4. `Store::view` 的 baseline 路径覆盖 pending 期间视图：`ClearFlow` 双失败时仍展示原任务流和未清除阶段、无 `reviewDecision`、`queuePending=true`；`Pause/Resume/Save` 等同理不显示未确认的新状态。重试确认后才显示清除/暂停/编辑结果。
5. 验证 `shared_edit` 通过 `commit_change` 自动获得屏障；若 `with_queue` 在恢复待处理时被调用，继续返回不确定/只读失败，不执行任何 `apply`。
6. 测试：
   - `z20_clear_flow_directory`：两个子场景：
     * `Fault::Directory` 单次：`save_barrier` 的同一锁补同步成功，操作返回成功、`queue_pending=false`、版本仅 +1、阶段 `cleared`、任务从队列删除、用户帧/结果/通知/共享报告增量为 0、无未知项。
     * `Fault::QueueSyncTwice` 双失败：操作返回 `DurabilityUncertain`、`queue_pending=true`、`recovery_pending=true`、视图仍为 baseline 且非 `cleared`、无 `reviewDecision`；在故障仍存在时 `retry` 不换代、不确认；解除后 `retry` 成功换代、版本只 +1、结果为 `cleared`、无二次清除/无额外帧或通知；再次提交原清除动作因修订/版本过期被拒。磁盘内容被篡改（如 `displayBatch.format` 改动）时重试必须拒绝且保留 barrier。
   - `z20_user_barrier_actions`：对 `Pause`/`Resume`/`Save`/`Begin`/`Cancel`/`Remove` 至少各覆盖一次 `Replace` 替换前失败（不变、可重试）与 `QueueSyncTwice` 双失败（屏障、baseline、仅重试确认、不重复应用）；`ResumeFlow` 的 `Directory` 继续走 F43 的已发布认领转 unknown 暂停对照。
   - 回归 `z10_clear_uses_a_durable_disposition_not_absence`、`z18_review_sync`、`z18_review_barriers`、`z18_recovered_pause_has_its_own_barrier`、`z18_shared_review_ack`、`z19_two_reviewed_gaps_and_cold_clear`。

**验收出口：** `ClearFlow` 及所有用户队列动作在目录双失败后不再出现“返回失败但页面已改变且无恢复入口”；单次失败确认成功；重试幂等、版本和通知不重复；基线视图与确认视图一致，冷启动一致。

<a id="z21"></a>
## 四、Z21｜跨端核对证明与运行时换代（F47～F49）

**前置：Z20（本地 `completed`）。** 复用 Z20 的 `QueueWitness`/baseline 与视图字段；交付 F47～F49 的原生决定清单、桥接匹配规则、浏览器夹具与正反例，不改变跨端写权限范围。

### F47：本地动作落败时，以另一端对同一原执行的实际处置解除阻断

**入口：** [`execution.ts`](../src/bridge/execution.ts) `scopedDecision`（136 行）、`reviewedElsewhere`（144-154 行）、`confirmsReview`（157-167 行）、`readStatus` 的 decision 分支（424-436 行）、`change` 的错误分支（574-583 行）、`applySnapshot`（481-530 行）；原生已有 [`ReviewCommit`](../src-tauri/src/runtime/queue.rs) 与 [`shared_edit`](../src-tauri/src/runtime/shared.rs) 的版本/身份校验，不需要放宽写前置条件。

**当前根因：**

1. 本地点击“核对并停止”生成 `ReviewRef { action:'stop', version:V, executionId:E1, itemId:I, generation:G }`。另一端在同一基准版本 V 以 `ReviewResume` 先提交成功，队列变为 V+1、E1 出队、结果 `unknown/reviewed=true`。
2. 本地 `change_queue` 因版本已变返回 `StaleRevision`，`readStatus` 读取到同一 E1 的合法证明，但其 `action` 为 `review`。`confirmsReview` 在 159 行要求 `proof.action === ref.action`，于是把合法退休当作未确认；后续只重试读取，4 次后转手动“重新读取”，输入仍禁用，直到切区重挂才恢复。
3. 页面不应把“本地动作没执行”与“原阻断仍未解除”混为一谈，也不能把自己的 stop 结果当成另一端的 review 结果。

**必须满足：**

- 证据必须绑定**同一原执行**：项目、区域、队列、`itemId`、`executionId`、原 generation、`proof.version === ref.version + 1`（本地请求基于 V，第一个成功提交只能是 V+1，`q.version` 可因后续操作更大）；身份任一不符、版本过期、缺失或额外字段均不解除。
- 接受实际证明的 action 后，必须验证该 action 的完整结果（见 2.2.3）：`review/stop` 要原 item/execution 已不在队列且原执行不再属于运行时；`stop` 要保留暂停（`version<q.version` 或 `paused==='manual'`）；`retryStep` 要匹配当前 paused/manual waiting head、同 item/anchor/turn/flowDone/step；运行时健康且非恢复待处理/失败/断订阅。
- 解除的是原执行持有；若快照同时存在新执行待核对、运行中执行、进程失败、未确认提交/写入或断订阅，输入仍不得打开（新阻断必须在同一快照处理中登记/保持）。不发送第二次 `change_queue`、不把实际 review/stop/retry 改名成用户点击的动作。
- 若证明存在但实际处置的后置条件不成立（如 retry 后 head 已变更、stop 的暂停又被清除且没有新结果、运行时仍待恢复），保持只读重读/明确错误，绝不释放。

**实施步骤：**

1. 按 2.2.3 在 `execution.ts` 增加 `scopedDecisions`、`confirmsDisposition`、`runtimeConfirmsDecision`，并让 `reviewedElsewhere`、`confirmsReview`、`confirmsRecovery` 共享。本地 `ref` 的请求 action 只用于构造待确认目标，不作为对另一端证明的相等条件。
2. 修改 `confirmsReview(saved, ref)`：从 `scopedDecisions(saved)` 找 `proof.executionId===ref.executionId && proof.itemId===ref.item.itemId && proof.queueId===ref.queueId && proof.generation===ref.generation && proof.version===ref.version+1` 的条目；按证明的真实 action 调 `confirmsDisposition`，并调用 `runtimeConfirmsDecision`。不再要求 `proof.action===ref.action`。`head` 存在新 unknown 时不能确认为“可打开输入”，由统一的独立阻断规则处理。
3. 修改 `readStatus` 的 decision 分支：确认时通过统一运行时条件（不要仅检查 `runtime.queueVersion <= ref.version` 或旧 generation 相等）才 `releaseReview(ref.executionId)`、清除 `readBack` 并 `applySnapshot(saved)`；证明的 action 与本地不同但已确认时不得反复 toast “队列已变化”，也不得再次写入。未确认时保持 `retryRead`/手动读取；`job.decision` 保留原请求身份用于匹配，但快照应用采用实际证明的状态。
4. `applySnapshot` 对持有阻断的处理同样使用 `confirmsDisposition`：解除旧执行前，先确认快照没有未解决的新 unknown/其他阻断；如存在新阻断，允许旧执行受控退休，但必须同时建立/保持新阻断，输入保持禁用。`showQueue` 的 `canManage`、`owner()`、`retryStep`/暂停按钮仍以当前队列与运行时状态为准，不因解除旧标记而绕过 `queue.items[0].state==='unknown'`、`recoveryPending` 等条件。
5. 测试与夹具：
   - 正式浏览器用例（`tests/browser/prepack.spec.ts`，Chromium/WebKit 各自）：`Z21 local stop vs external review`。降级流程：先 `hold` 显示，夹具在本地 `change_queue`（`reviewStop`）收到时先模拟另一端提交同 E1 的 `ReviewResume`（队列 V+1、结果 1、paused null、`reviewDecision` 带 `action:'review'`），再抛 `StaleRevision`；断言页面自动重读后输入 1、重挂 1、额外 `change_queue` 仅本地点击的一次失败调用、外部变更计数 1、无自动核对/重放；不显示本地停止成功结果。再测远端 `ReviewStop` 与本地 `retryStep`、远端 `retryStep` 与本地 `stop` 的双向动作不同组合，证明只按实际处置更新界面且按钮与阶段一致。
   - 负例：同一 E1 但 `version` 不是 V+1、generation 错、item/execution/queue 错、缺失、证据来自 E2、`q.items` 仍含 E1、`stop` 后暂停已被解除且版本相等、`retryStep` head 已被认领、运行时仍 failed/recoveryPending/断订阅——全部保持阻断或只读手动读取，输入 0。
   - 回归 `Z19 review elsewhere stop/review`、`Z19 external decision mismatch *`、`Z19 external decision and independent state`（`readFault/newHold/nextRunning/barrier/failed`）及原生 `z19_shared_review_without_successor`、`z18_shared_review_ack`。原有 Z19 用例只验证 action 相同路径；本轮不得只改测试意图而不保留这些对照。

**验收出口：** 同一原执行的跨端竞争不再造成“已明确处置但仍永久阻断”；不同 identities/action 后置条件不成立绝不释放；输入打开前所有独立阻断仍生效；无额外队列写和重放。

### F48：保存并投影每个执行的核对证明，不丢弃较早一次处置

**入口：** [`recovery/history.rs`](../src-tauri/src/storage/recovery/history.rs) `review_decision`（341-443 行）、[`recovery.rs`](../src-tauri/src/storage/recovery.rs) `AreaView.review_decision`（45、764-789 行）、[`queue.rs`](../src-tauri/src/runtime/queue.rs) `commit_change` 写入决定（694-716 行）；桥接 [`storage.ts`](../src/bridge/storage.ts) `AreaView` 类型、[`execution.ts`](../src/bridge/execution.ts) 证明查找、浏览器夹具。

**当前根因：**

1. `review_decision` 只取所有提交行中 `reviewDecision.version` 最大的一条，并用 `max_by_key` 返回；两个提交（如两次外部核对）各自有一份证明时，较早那次完全不在 `AreaView`。
2. 对于同一提交多次尝试（F51），`commit_change` 只覆盖提交行单字段，后一次决定会抹掉前一次决定；因此既无法同时证明两个执行，也无法纠正较早尝试的阶段。
3. 页面持有第一个执行 E1 时只能看到最新 E2 的证明，身份不匹配后保持阻断并转手动读取；原生虽然空队列、ready、结果均正确，页面无法证明。

**必须满足：**

- 每一次被接受且验证通过的核对决定（`review|stop|retryStep`）永久保留在同一个队列快照的提交行中，直到该队列本身被清除/归档；顺序、版本单调、执行唯一、条数有界；重复恢复/补同步不重复追加，不能静默覆盖或淘汰旧证明。
- `AreaView` 同时返回兼容的最新 `reviewDecision`（语义保持现有测试）和只读有序清单 `reviewDecisions`；每条字段与证明 schema 完全一致，不暴露提交正文、共享报告或凭证。
- 页面按持有执行的 `executionId` 在清单中查找，而不是只看最新一条；缺证明时保持阻断并给只读重读，不能从空队列/版本增加猜测；证明非法/乱序/重复或身份冲突时不授予能力，必要时 fail closed。
- 旧队列文件（仅有单条 `reviewDecision`）继续按一条可验证证明处理；旧实现中已被覆盖而丢掉的较早证明无法凭空恢复，应保持原显示（不得伪造 paused）。

**实施步骤：**

1. 按 2.2.1 在 `ReviewCommit` 提交时原子追加 `submission["reviewDecisions"]`，并保持 `submission["reviewDecision"]` 为最新一条；`commit_change` 只在 `d.version == increment(q.version)` 且全部身份校验通过后追加；`finish_review`/`recover_review` 校验数组末尾与单字段。限制 4,096 条并保留稳定的版本/执行顺序，越界拒绝新写入而非丢弃历史。
2. 将 `history::review_decision` 拆为 `verified_decisions(results)` + 活动证明选择：
   - 遍历全部 `q.submissions`，收集 `reviewDecisions`（旧队列回退为单条），对每条做 2.2.2 的逐条验证、唯一提交、执行与结果/尝试对应校验，过滤重复/非法条；结果按 `(version, executionId)` 稳定排序。
   - 输出 `AreaView.review_decisions`（空时省略）；`AreaView.review_decision` 保持为最高版本的已验证活动证明（或按当前 head 仍适用的证明），用于兼容 `keptStep` 与旧桥。
   - `queue_pending=true` 时两者均为空（与 Z20 baseline 一致）。
3. 在桥接 [`storage.ts`](../src/bridge/storage.ts) 增加 `reviewDecisions?: ReviewDecision[]` 类型（保留 `reviewDecision?` 兼容），`loadArea` 校验为数组（可为空）；`execution.ts` 的 `scopedDecisions` 统一生成两部分：兼容旧 `reviewDecision` 与数组，做目标/版本校验、去重排序；`reviewedElsewhere`/`confirmsReview`/`confirmsRecovery` 按执行 ID 查找到对应 proof，而非只取最高版本。
4. 扩展浏览器夹具 [`tests/browser/executionDesktop.ts`](../tests/browser/executionDesktop.ts) 支持 `reviewDecisions` 数组（或从两次外部核对状态生成与原生同样的有序清单），不改变生产权限：证明只在 `load_area` 返回；夹具必须包含正确身份、版本、action 及 `area`/`queue`/`generation` 字段。新增负例夹具：清单中删除较早证明、交换顺序、重复执行、伪造版本或把证明指向另一队列。
5. 正式测试：
   - 原生 `z21_two_shared_reviews_one_view`（放 [`fifo/reports.rs`](../src-tauri/src/runtime/tests/fifo/reports.rs) 或 `fifo/cross.rs`）：创建两个共享任务依次进入 `unknown`，依次核对（一个 `ReviewResume`、一个 `ReviewStop`）且中间不读取视图；`startup.view` 必须返回 `reviewDecisions` 两条、版本递增、两个 executionId 都在、`reviewDecision` 为第二条（最新）、`results=2` 均 reviewed、队列为空、运行时 ready、用户帧/结果/报告增量正确；冷重开（`recover_open`）清单相同；旧格式只含单字段的队列只返回一条；非法数组/重复版本/被篡改的字段使对应证明不可用且不改变磁盘。
   - 浏览器 `Z21 two external reviews between reads`：页面持有 E1，夹具在两次读取之间用两份证明（E1 较早、E2 最新）结束两次任务；断言页面找 E1、解除持有、输入 1、重挂 1、无额外 `change_queue`；负例（清单缺 E1、只有最新 E2、证明指向别执行/别队列/旧版本）保持手动读取与输入 0；并回归 `Z19 review elsewhere` 两个动作。
   - 协议/存储兼容：`storage/task_history` 与已有 z18/z19 对照必须继续通过；新增的 `reviewDecisions` 不得进入共享公开报告或凭据字段。

**验收出口：** 同一读取视图可验证多个已处置执行；页面只按原执行证明解除对应阻断；旧单条与非法/重复条目行为明确且安全；无额外原生命令、无重复结果或通知。

### F49：运行时换代后，原执行的有效核对仍可解除原阻断

**入口：** [`execution.ts`](../src/bridge/execution.ts) `reviewedElsewhere`（148-150 行）、`confirmsReview`（424-436 行）、`confirmsRecovery`（196-201 行）、`readStatus` 生成版本守卫（397、407、416、430、448 行）、`update` 的 `changedGeneration`/`decision`/`recovery` 逻辑（1042-1100 行）；[`taskProjection.ts`](../src/bridge/taskProjection.ts) `keptStep`（69-80 行）；协议 [`index.ts`](../packages/chat-protocol/index.ts) 与 [`protocol.rs`](../src-tauri/src/protocol.rs) 的 `keptStep(s)` 校验。

**当前根因：**

1. 原执行 E1 在 G1 生成 `unknown`；进程恢复/重试后当前运行时为 G2，队列版本与 `runtime.queueVersion` 一致、`executionReady=true`、无 `execution`，G1 原执行已退休。
2. 另一端在共享侧对 E1 落盘 `reviewDecision.generation=G1`（这是原执行真实代次）。`reviewedElsewhere` 同时要求 `d.generation===owner.generation` 且 `runtime.generation===owner.generation`；后者为假。`confirmsReview`/`confirmsRecovery` 也以当前运行时代次要求证明，导致合法处置不能解除。
3. 只简单删除 generation 检查会让旧决定解锁新代次的未知执行或错误队列；必须区分“证明所属原代次”和“当前恢复后的健康运行时”。

**必须满足：**

- 证明的 `generation` 必须等于被核对原执行 `owner.generation`，且 `executionId/itemId/queueId/projectId/chatArea` 精确匹配原持有，`version > held.version`、`<= q.version`。
- 运行时条件允许 `runtime.generation === owner.generation`，也允许 `runtime.generation > owner.generation`，后者必须满足 2.2.3：健康（非 recoveryPending/failure/断订阅，`executionReady`）、同项目/区域/会话、`runtime.queueVersion === saved.queue.queueId` 对应队列的当前版本、运行时没有原执行、没有新 unknown 阻断（`runtime.execution==null` 或绑定当前 running/dispatching head），且队列中没有待处理的新 unknown item/其他独立阻断。证明不得被用于解锁 later generation 的新任务。
- `retryStep` 的等待状态、暂停、item/anchor/turn/flowDone/step 仍须匹配；`review/stop` 的 item 退休与暂停规则同 F47。若世代更新后的快照包含新 unknown/失败/未确认写，必须保持阻断或在同一快照中登记新阻断，绝不因旧证明解除而开启输入。
- 不因换代重放任何用户提交、核对、模型、工具或图片；`readStatus`/`update` 的恢复目标保留原 `owner` 代次，而读任务绑定当前运行时 generation，不能因两者不同就永久放弃等待或重复 `change_queue`。

**实施步骤：**

1. 按 2.2.3 在 `execution.ts` 实现 `runtimeConfirmsDecision`；`reviewedElsewhere`、`confirmsReview`、`confirmsRecovery` 全部调用它。原 `owner.generation` 保存在 `held`/`ref`/`recovery` 中，`runtime.generation` 仅用于当前运行时状态与读任务生命周期；不要再要求二者严格相等。
2. 调整 `readStatus`/`retryRead` 的 generation 守卫：`job.generation` 是当前运行时代次（generation 变化时 `update` 负责重建/转移原目标，`decision.generation`/`owner.generation` 仍为原代次）；当 `runtime.generation > owner.generation` 且 `runtimeConfirmsDecision` 成立时允许完成读取并 `releaseReview`。在 `update` 的 `changedGeneration` 分支保留 `reviewing`/`readBack.decision` 中的原 owner（当前代码 `decision = readBack?.decision ?? reviewing`；需确保 `reviewing` 不会被换代清掉后再丢原 owner，且不把新 generation 当成证明 generation）。
3. `keptStep`/`keptSteps` 的 generation 绑定按 2.2.4：单条 `keptStep` 继续用于当前实际 head/同代证明；`keptSteps` 的条目保留原决定 generation 并允许 `<= snapshot.generation`，但必须同时满足 `q.paused=manual`、head 同 item/anchor/未认领 waiting、turn 合法且无冲突；`verifiedPhase` 按同规则检查，不因历史代次放宽别名/正文/最终段条件。
4. 测试：
   - 原生 `z21_review_after_retry_generation`（`fifo/reports.rs`）：用现有 `Gated`/共享发送制造 G1 的 unknown，注入 `Fault::ReplaceTwice` 使运行时进入恢复，再 `retry` 得到 G2；断言旧执行已退休、运行时 `executionReady=true`、`queueVersion == queue.version`、`execution` 为空；共享侧对原 G1 执行提交 `ReviewStop`（以及 `ReviewResume` 变体）成功，`view.reviewDecisions` 中证明 `generation=G1`，`reviewDecision` 仍带 G1 身份，结果 1、队列空、无用户帧/重放；冷视图一致。负例：错 generation、错 execution/item、旧版本、运行时仍 recoveryPending 时不产生可解除证据。
   - 浏览器 `Z21 review after runtime retry`（Chromium/WebKit）：`recoverHeld` 夹具先让运行时失败并 `retry_runtime` 到 G2；页面保留 E1 持有，另一端对 G1 提交 `ReviewStop`/`ReviewResume`；断言自动重读后输入 1、重挂 1、额外 `change_queue` 0、外部变更 1、无重放；负例覆盖运行时仍 `recoveryPending/failure`、新 head unknown、新 running head（不得误开或误关其阻断）、证明 generation 不等于 owner。
   - 回归 `Z19 external decision and independent state` 全五模式、`Z19 review elsewhere`、`Z18 reviewSync/checkpointSync`（换代后用户点击恢复只调用 `retry_runtime`，不重复 `change_queue`）。

**验收出口：** 换代后原执行仍可被精确证明并解除；原证明绝不作用于新代次未知任务；页面保持草稿、输入状态与重挂一致；无重放和额外操作。

### Z21 交付清单

- 原生：提交行 `reviewDecisions` 追加与兼容读取、`verified_decisions` + `review_decisions` 视图、错误/重复/旧格式校验。
- 桥接：`scopedDecisions`、统一处置/运行时判定、F47 动作不等价、F48 多证明、F49 换代规则；`keptStep(s)` 与协议校验同步。
- 测试：原生两例（多核对与换代）、浏览器 F47/F48/F49 正反例与夹具，Z18/Z19 对照；日志计数、失败复测、未测项入归档。

<a id="z22"></a>
## 五、Z22｜聊天阶段一致性与联合验收（F50～F52）

**前置：Z21（本地 `completed`）。** 复用 Z20 的 baseline/屏障和 Z21 的多执行决定清单；交付 F50～F52 的原生投影、桥接/渲染器阶段证明、协议 `keptSteps` 及完整联合回归，归档结果但不打包。

### F50：保留步骤后追加队尾，不得把阶段退回待核对

**入口：** [`recovery.rs`](../src-tauri/src/storage/recovery.rs) `view` 中的阶段修正（771-789 行）、`review_decision`（[`history.rs:341`](../src-tauri/src/storage/recovery/history.rs)）；[`taskProjection.ts`](../src/bridge/taskProjection.ts) `keptStep`（69-80 行）、`taskHistory`（84 行起，131-144 行）；[`taskEvidence.js`](../packages/chat-ui/taskEvidence.js) `verifiedPhase`；[`main.js`](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`；[`layoutHost.ts`](../src/bridge/layoutHost.ts) 初始快照（530 行）。

**当前根因：**

1. E2 明确保留步骤后，决定版本为 V、队列 `paused=manual`、head 为同任务 waiting；追加普通队尾后只增队列版本到 V+1，任务/锚点/轮次/步骤都不变。
2. `view` 的阶段修正仅在 `d["version"] == queue.version` 时运行，因此 transcript 中保存的 Review 阶段不再改为 Paused；冷/热视图最后阶段都回退为 `review`。`taskProjection.keptStep` 同样要求 `d.version === queue.version`，桥接因此丢弃阶段证明。

**必须满足：**

- 追加队尾、普通未触及 head 的队列版本变化后，已保留步骤的任务仍为 `paused`（不是 `review`、不是 `succeeded`、不是 `running`）；当前正文、工具、用量、临时属性、别名、折叠/焦点/滚动保持不变。
- 该证明只在当前队列仍能证明该 head 确实等待且手动暂停时有效：若 head 被认领、继续、清除、替换成新执行，或任务锚点/轮次/步骤不匹配，不得强行显示 paused。
- 重挂、切区、冷启动与实时页面阶段一致；不新增队列动作、用户帧、结果或完成通知。

**实施步骤：**

1. 原生 `view`：用 `verified_decisions` 返回的全部已验证决定，而非单个最新决定；对每条 trace 的阶段修正按 2.2.2 匹配 `executionId + itemId + anchorId + turn`，不再要求 `decision.version == queue.version`，只要求 `decision.version <= queue.version` 且该证明的结构化字段/尝试仍有效。对于 `task.phase == Cleared`、已有成功/失败/取消结果或清除标记的消息绝不覆盖；仅把匹配 `retryStep` 的 Review 改为 Paused，不改正文、工具、用量和最终段。
2. 保留 `AreaView.review_decision` 的活动证明（供现有桥接兼容）和 `review_decisions` 清单；当 head 仍等待/手动暂停且证明匹配时，`review_decision` 可继续指向较早版本的决定；队列版本变化不使其失效，只有任务/执行/认证冲突才清除。
3. 修改 [`taskProjection.ts`](../src/bridge/taskProjection.ts) `keptStep` 的版本条件：`d.version > 0 && d.version <= queue.version`（替换 `!==`），保留所有 head/paused/turn/flowDone/step 和 generation 校验；由 `scopedDecisions` 取与当前 head 身份匹配的活动证明。`taskHistory` 对 `paused` 行按证明匹配（本行执行或后继 `phaseLink`）设置 `phaseVersion=queue.version`；尾追加不改变匹配的轮次/步骤，因此仍可发送阶段补丁。
4. 更新 `verifiedPhase` 按 2.2.5 的同版/下修订与证明规则验证 `keptStep(s)`；`phaseEvidence()` 与初始 host 快照继续发送最新合法证明（加上 Z22 的 `keptSteps` 列表）。任何旧 `session/init`、旧队列版本的补丁、无证明或错身份的补丁拒绝。
5. 测试：
   - 原生 `z22_keep_then_tail`（`guards/projections/followup.rs` 或等价位置）：完成 `saved_then_keep` 后调用 `g.tail()` 追加普通队尾；断言 `queue.version` 相对决定版本 +1、`paused=manual`、head 等待；`snapshot` 最后阶段为 `paused`、`viewRevision` 不变、正文与保留前完全一致、`reviewDecisions` 保留 E2 证明；冷启动 `recover_open` 后相同；负例在 head 被认领/清除后同一证明不得把阶段改成 paused。
   - 浏览器 `Z22 keep-step across tail append`：夹具在保留后推进 queue.version 并追加等待 tail，页面实时/重挂均为 paused，无 `review` 回退、无最终段/倒计时，队列操作次数不增加；原有 `Z19 live-only E2 reviewed`、`Z19 F39 x F40 ...` 回归通过。

**验收出口：** 队尾追加不改写已确认保留步骤的阶段；证明仍受完整身份与状态约束；阶段一致且无多余副作用。

### F51：多次保留步骤各自保留证明，历史轮次不因后续处置丢失

**入口：** [`queue.rs`](../src-tauri/src/runtime/queue.rs) `commit_change` 写决定；[`history.rs`](../src-tauri/src/storage/recovery/history.rs) `review_decision`/`Display::apply`/`bind_review`；[`recovery.rs`](../src-tauri/src/storage/recovery.rs) `view`；[`taskProjection.ts`](../src/bridge/taskProjection.ts) `taskHistory`；[`execution.ts`](../src/bridge/execution.ts) `phaseEvidence`；[`packages/chat-protocol/contract.json`](../packages/chat-protocol/contract.json)/[`samples.json`](../packages/chat-protocol/samples.json)/[`index.ts`](../packages/chat-protocol/index.ts)/[`protocol.rs`](../src-tauri/src/protocol.rs)；[`packages/chat-ui/legacy/main.js`](../packages/chat-ui/legacy/main.js)；[`taskEvidence.d.ts`](../packages/chat-ui/taskEvidence.d.ts)。

**当前根因：**

1. 同一提交任务依次经历 E2 正文已保存但结算屏障失败 → 核对保留（决定 D2，版本 V2）→ 继续 E3 正文丢失 → 再次核对保留（决定 D3，版本 V3）。`commit_change` 覆盖 `submission.reviewDecision`，D2 消失；E2 的尝试状态仍为 `unknown`，`Phase::resolve(E2)` 依据当前队列解析仍是 `Review`。
2. `view` 只用最新决定（D3，`executionId=E3`），既不匹配 E2 trace，也没有 `version == queue.version` 的宽松；即使有 D2 也因版本被 V3 超过而不修正。`taskHistory` 只为当前 head 轮次设置 `phaseVersion`；渲染器没有 D2 的合法证明可补丁 E2 行，因此 E2 行回到 `review`，冷视图同样。

**必须满足：**

- 每次已验证的 `retryStep` 决定按执行/轮次保留在提交历史中，E2 与 E3 均能在同一视图中被证明；E2 已保存的正文在 E3 核对后仍为 `paused`，不被 E3 处置覆盖也不被正文重写。
- 当前队列/消息可证明 E2 的历史保留时（其尝试、锚点、轮次、步骤身份一致，决定版本不超过当前队列版本），E2 历史阶段为 `paused`；E3 仍按自身状态展示；清除/终态/取消等更高优先级结果不被旧证明反转。
- 没有 D2 证据的旧队列（旧实现已覆盖单字段）不得凭空显示 paused；能读到的旧单字段决定仍按 F48 兼容。不得把 D2 证明授予任何提交/继续/停止能力。
- 协议两端对 `keptSteps` 的接受/拒绝完全一致；渲染器仅接受已验证的阶段补丁，不改变正文或最终段。

**实施步骤：**

1. 依赖 Z21 的 `reviewDecisions` 数组持久化（D2、D3 均追加，不覆盖）与 `verified_decisions` 投影；确保早期 `retryStep` 证明在其尝试之后即使出现新的执行/队首，仍按提交/尝试/轮次结构验证为历史证明（不要求它仍是当前 head）。
2. 原生 `view` 的阶段修正遍历全部 `verified_decisions`，对每条保存的 trace 查找 `executionId/itemId/anchorId/turn/viewRevision` 匹配的 `retryStep` 证明并设为 `Paused`；`Display::apply`/`bind_review` 之后执行，保留 `Cleared`/终止结果和正文；`reviewDecision` 保持最新证明，`reviewDecisions` 包含 D2/D3。
3. 桥接/协议：
   - 按 2.2.4 在 `queue/snapshot.snapshot` 增加 `keptSteps` 并在 `phaseEvidence()`、`layoutHost.ts` 初始快照中发送；`keptSteps` 由 `reviewDecisions` 中全部验证通过且仍满足当前 head 同 item/anchor/手动暂停的 `retryStep` 证明组成，按 turn 升序，保留原代次（允许 `<= snapshot.generation`）。
   - `taskHistory` 为每个 `paused` 消息行匹配本行执行/turn 的证明并设置 `phaseVersion=queue.version`（即使当前 head 轮次更大）；为尚未保存的后继行按现有 `phaseLink` 规则设置后继证明。不得让包含较早执行别名的行丢掉其自身证明的 `phaseVersion`。
   - `index.ts` / `protocol.rs` 校验 `keptSteps`；`samples.json` 增加 `twoKept` 合法事件（两个 turn 的历史 proof）及拒绝样例（重复执行/turn、generation 越界/为 0、turn > head.displayTurn、非 manual、head 有 executionId、多余字段、非数组）；`contract.json` 记录只读阶段用途；`taskEvidence.d.ts` 更新 `verifiedPhase`/guards 类型。
4. `verifiedPhase`/当前快照：按 2.2.5 支持历史 proof：确认 `b.phaseVersion===q.version`、q.paused manual、head 同 item/anchor 且未认领 waiting、proof `k` 在 `keptSteps` 中、`k.turn` 与候选行修订或 `phaseLink` 匹配、`k.executionId` 匹配；只允许 `review→paused` 的同版/下修订阶段补丁，正文/别名/工具/用量保持；不接受旧 proof 把已清除/成功/失败行反转。
5. 测试：
   - 原生 `z22_two_kept_steps`：扩展 `inspect_keep_then_gap` 为正式用例：E2 正文保存、队列 `Replace` 失败、`RetryStep`；继续 E3、`answer` 丢失且 `messages.jsonl` `Fault::Full`、`RetryStep`；断言 `reviewDecisions` 含 E2/E3 两条且 turn/版本递增，E2 已保存 trace 最后阶段为 `paused`、正文逐段不变，E3 各自状态正确；冷启动 `recover_open` 相同；再执行清除时 `cleared` 优先、无最终段/临时正文。旧队列只有单条 `reviewDecision`（无 D2）时不得错误改为 paused。
   - 浏览器 `Z22 two kept steps phase`（Chromium/WebKit）：在 `Z19 F39 x F40` 基础上覆盖 E2 保存并保留、重挂、E3 丢失并保留后 E2/E3 阶段和别名；重挂与冷视图一致，确保 `keptSteps` 实际被桥接/渲染器使用而非只测原生。`chat-probe.spec.mjs` 增加 `verifiedPhase` 的 `keptSteps` 同版/下修订正反例（错误 turn/执行/代次、重复、缺 proof、旧初始化补丁拒绝），`Z19 only a confirmed keep-step ...` 回归。

**验收出口：** 多次保留步骤各自可证且历史阶段稳定；清除/终止优先；协议双端校验一致；实时/重挂/冷启动一致；不新增可见样式或能力。

### F52：订阅丢失后的本地修订也能接受已验证的阶段补丁

**入口：** [`execution.ts`](../src/bridge/execution.ts) `paint`（638-662 行，尤其 `localRevision` 与 651 行）、`publishTask`（290-331 行）、`phaseEvidence`（248-250 行）、`settleFrom`（773-806 行）；[`taskEvidence.js`](../packages/chat-ui/taskEvidence.js) `verifiedPhase`（44-75 行）；[`taskProjection.ts`](../src/bridge/taskProjection.ts) `taskHistory`/`keptStep`；[`main.js`](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`（6346-6383 行）；协议 [`index.ts`](../packages/chat-protocol/index.ts) 的 `validTask`/`phaseVersion`。

**当前根因：**

1. 订阅中断或终态事件未送达时，`settleFrom` 对仅本地存在的轮次调用 `paint('unknown', true)`；`paint` 用 `localRevision = Math.min(999_998, ...)` 生成 `viewRevision = turn*1_000_000 + 3`（实测 E2 为 `2,000,003`），阶段为 `review`、`pending?` 为 false，并保留临时正文。
2. 点击“保留当前步骤”后，原生快照（已保存的前驱/无正文轮次）带来 `phaseVersion` 和决定；`publishTask` 的 transition 检查以及渲染器 `mergeTaskSnapshot` 都调用 `verifiedPhase`。其 49 行要求 `a.viewRevision % 1_000_000 === 999_999`，57 行要求 `k.turn*1_000_000+999_999 === a.viewRevision`，本地后缀 3 永远不满足；因此补丁被拒，页面停在 `review`。重挂只读原生快照，不保留仅本地临时正文，所以显示 `paused`。
3. 不能简单把“下修订 = 接受”或删掉修订检查；否则任意旧补丁/旧正文可能覆盖新实时内容。需要只对“本地未确认的 review 行 + 精确匹配的已验证 `retryStep` 证据”开放阶段-only 更新。

**必须满足：**

- 订阅丢失/静默终态下，点击保留后聊天行最终（2.5 秒内并持续）变为 `paused`、`pending=false`，保留原有本地正文、修订（`2,000,003` 不改成伪持久修订）、别名、工具、用量、焦点/选区；不出现最终段/复制按钮/倒计时/旧核对按钮。
- 仅在 `a.phase==='review'`、本地后缀（严格 `1..999_998`）、`b.phase==='paused'`、`b.pending===false`、`b.phaseVersion===q.version`、匹配当前队列/head/锚点/轮次/执行和已验证 `keptStep(s)` 时接受；任何旧的 `session/init`、顺序错乱/重复/无证明、非 review 阶段、最终/清除状态、别名不前缀或修订不匹配都拒绝。
- 重挂/切区只显示原生已保存正文和确认阶段；不把临时正文写入持久化；正常收到 `terminal` 的旧路径（持久修订后缀 `999_999`）保持现有 Z19 行为。

**实施步骤：**

1. 修改 `packages/chat-ui/taskEvidence.js` 的 `verifiedPhase`：按 2.2.5 增加“本地 retained 修订”判定分支，放在现有 durable 校验之前/并列，避免放宽 durable 分支：
   - 保留字段校验；`local = a.viewRevision % 1_000_000`，允许 `local === 0` 且 `1..999_998` 为本地未确认后缀；仅当 `a.phase === 'review'`、`b.phase === 'paused'`、`b.pending === false`、`b.phaseVersion === q.version`、`q.paused === 'manual'`、`head` 同 item/anchor 未认领 waiting 时进入。
   - 对下修订快照（`b.viewRevision < a.viewRevision`，如 E1 行 `1,999,999`）：要求 `b.executionAliases` 是 `a.executionAliases` 的前缀（用 `every` 且长度更小），`b.phaseLink` 存在且其 `executionId/generation/turn` 与 `q.keptStep`/`q.keptSteps` 中一个合法证明完全一致，且 `Math.floor(a.viewRevision/1_000_000) === k.turn`；即使本地后缀也能通过。正文不改，`b` 不得携带 `final`/clear。
   - 对同修订：允许 `a.phase==='review'` 且本行最后执行别名/轮次匹配 `k`（或 `b.phaseLink` 匹配），且 `q.paused`、head、proof 规则满足；要求 `b.phase==='paused'`；不写正文。
   - 拒绝任何 `a.phase` 非 review（成功/失败/取消/清除）、本地后缀带 `finalSegments`/`final` 标记、`b.pending` 为真、proof 缺失/重复/错代次/错 turn、`b` 修订大于 `a` 的“旧补丁”、以及指向其他执行/队列/项目的证明。
2. 桥接 `execution.ts`：
   - `paint(..., true)` 的本地修订仍由 `localRevision` 保留；`publishTask` 计算 transition 时传入 `phaseEvidence()`（包含 `keptStep` 与 Z22 `keptSteps`）并让 `verifiedPhase` 决定；当 `previous > message.viewRevision` 且 transition 成功时，继续保留 cached 修订/正文，只更新 `phase/pending/phaseVersion`，发送原始较低修订的 `historyOnly` 补丁（不发送伪本地修订，避免协议校验放宽）。
   - `applySnapshot` 的 `settled` 行（包括 `live-only` 无保存行）必须把 `phaseVersion`/`keptSteps` 一起提供给渲染器，避免 E2 行因原生快照里只有前驱行而拿不到后继 proof；`phaseVersions` 在 transition 成功后更新。
   - `update`/`refresh` 后不能因 `locals` 行不在 `restored.rows` 中而跳过阶段补丁；对 `nativeHold`/`heldTurn` 的释放规则保持现有（只在确认后）。
3. 渲染器 [`main.js`](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`：保持下修订分支只在 `transition` 为真时接受，并保留 `{...old, pending:false, taskView:{...a, phase:b.phase, phaseVersion:b.phaseVersion}}`（如需合并已验证 `phaseLink`，只复制经 `host.verifiedPhase` 同意的链接）；不得用 `b` 的正文/别名/最终段替换 `a`；确保 `taskView` 的 `pending` 变 false、无最终复制/倒计时。
4. 协议：[`index.ts`](../packages/chat-protocol/index.ts) 的 `validTask` 当前要求 `phaseVersion` 配套 `viewRevision % 1_000_000 === 999_999`，桥接发送的补丁应继续使用已保存的原始修订（`...999_999`），因此不放宽此校验；若实现选择发送本地修订，必须先补严格协议校验和样例，且不得接受任意后缀。`keptSteps` 校验按 2.2.4 同步；`samples.json` 增加 `localReview` 合法样例及“本地后缀带 terminated/final、旧补丁、错 proof”的拒绝行。
5. 测试：
   - 浏览器 `Z22 missed terminal keeps local phase`（Chromium/WebKit，静默 `silentHold` 与未送达终态 `silent=false` 两种；沿用 `loss:true, gap:true, structured:true, misses:0`）：先产生 E2 仅实时正文并确认 `data-task-revision=2000003`、阶段 `review`；点击保留，等待（≤2.5 秒）`data-task-phase="paused"`、`data-pending="false"`，修订仍 `2000003`、临时正文仍在、无最终/复制/倒计时；切区重挂后阶段 `paused` 且不含临时正文；`change_queue` 仅一次 `retryStep`、错误 0。
   - 新增/扩展 `chat-probe.spec.mjs` 的 `verifiedPhase` 正反例（本地后缀接受且保留正文；无 proof/错 turn/错 exec/非 review/终态/旧补丁拒绝），`Z19 only a confirmed keep-step changes ...`、`Z19 live-only E2 reviewed`、`Z16 ...` 回归。
   - 原生侧确保 `history.rs` 计算出的前驱/后继阶段与桥接 `keptSteps` 对应（不依赖浏览器专用逻辑）；协议 `npm run test:protocol` 与 Rust 协议测试均通过。

**验收出口：** 终态丢失的本地行在不停留 `review`、不替换正文/修订的前提下接受可信阶段补丁；重挂一致；任意旧或伪造补丁无法反转；无新增最终答案/复制证据或操作能力。

### Z22 交付清单

- 原生：多决定阶段修正（F50/F51）、旧单条兼容限制与冷启动一致性。
- 桥接/渲染器/协议：`keptStep(s)` 版本与历史证明、`phaseVersion` 映射、本地修订 `verifiedPhase` 接受规则、`keptSteps` 两端校验和样例。
- 测试：三例原生/浏览器正反例、`chat-probe` 阶段单测、既有 Z19 回归、失败复测、未测项及限制。
- 联合回归、性能矩阵终态前完整性、十项隔离 CLI、第三方声明与归档按下一节执行；不打包。

<a id="checks"></a>
## 六、联合回归与交付

### 1. 先复现，再验证修改

- 正式专项统一使用 `z20_`、`z21_`、`z22_` 前缀和同名浏览器标题；把临时副本的 `inspect.rs`、`inspect_external_states`、`inspect2.spec.ts` 行为迁入正式套件并去掉副本依赖。每个 F 至少记录：改前失败断言（RED）、正常路径对照、负例（错身份/旧版本/副作用）、改后同一断言（GREEN）。
- 建议先落 RED 基线：原生 F43/F44/F45/F46 与 F47～F49 共享核对、F50/F51 阶段（例如 `z20_*`、`z21_*`、`z22_*`），浏览器 F45/F47～F49/F50～F52 双引擎；记录实际命中测试数、失败数、通过数，不允许把筛选 0 项、跳过或夹具失败写成通过。临时日志只留相对路径/计数/合成状态。
- 复跑全部既有门槛：[R01～R20](chat-execution-task-flow-implementation.md#z07)、[第一轮五组](chat-execution-task-flow-fixes-implementation.md#checks)、[第二轮五组](chat-execution-task-flow-followup-implementation.md#checks)、[第三轮六组](chat-execution-task-flow-prepack-implementation.md#checks)、[上轮 R01～R20/16+6 组](chat-execution-task-flow-prepack-recovery-implementation.md#checks)，再加下表本轮六组。

| 本轮组合 | 触发顺序与必须满足的结果 |
| --- | --- |
| F43 × F46 | 暂停后继续在替换前失败，随后任务流清除触发目录屏障双失败。替换前失败不置故障/不重试换代；清除保留 baseline 与待确认；重试只确认原清除；用户帧/结果不重复、草稿保留。 |
| F44 × F45 | 旧执行运行中用户编辑后继，旧结算成功写入遇双同步失败；重试确认结果后后继仍 editing、无自动派发，确认前不出现成功/最终段；取消/保存可用。 |
| F45 × F46 | 终态成功写入 pending 后立刻请求清除/暂停并再遇同步失败。baseline 视图不提前成功或清除；运行时重试只确认各自原快照，版本每次至多 +1，无覆盖较新状态。 |
| F47 × F48 | 本地动作与另一端动作竞争，且两次外部核对落在同一轮询间隙。页面按原执行的完整清单解除旧阻断、采用实际处置；不解除其他新阻断、不多发 `change_queue`、不重放。 |
| F49 × F50 | 运行时换代 G1→G2，外部核对原 G1 执行，随后保留步骤并追加队尾。页面以 G1 证明解除原持有，当前 G2 仍 paused/manual，阶段不回退；重挂一致。 |
| F51 × F52 | E2 已保存并保留、E3 正文丢失并保留，期间订阅丢失使本地行停在本地修订。E2/E3 各自可证、E3 本地行最终 paused 且保留实时正文/修订，重挂只剩已保存正文；清除/终止优先，无最终段。 |

### 2. 检查顺序与门槛

从 ZoneCode 根目录执行，日志按轮次分目录保存；先核实锁文件和隔离依赖，离线环境不自动下载。

| 顺序 | 检查 |
| --- | --- |
| 1 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --test-threads=1 z20_ z21_ z22_`；`npm run test:e2e -- --grep 'Z20\|Z21\|Z22' --workers=2`。核对实际命中名称，并单跑 Z14～Z19 相关对照。 |
| 2 | `npm run typecheck`、`npm test`、`CARGO_NET_OFFLINE=true npm run test:protocol`、`npm run build`。 |
| 3 | `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`；`cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets -- -D warnings`；同一 Clippy 在 `-- -D warnings` 前加 `--features lifecycle-probe` 再跑一次。 |
| 4 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1`，单列库、应用、默认忽略和新增用例；不得无筛选跑忽略集。 |
| 5 | `npm run test:e2e -- closing.spec.ts execution.spec.ts execution-process.spec.ts prepack.spec.ts fifo.spec.ts queue-batch.spec.ts shortcuts.spec.ts --workers=2`；`npm run test:e2e -- task-history.spec.ts conversations.spec.ts composer.spec.ts chat-probe.spec.mjs languages.spec.ts system.spec.ts --workers=2`；最后 `npm run test:e2e -- --workers=3`。 |
| 6 | 按[原十项 CLI 白名单](chat-execution-task-flow-followup-implementation.md#checks)逐项核实忽略说明，核对 `ZONECODE_TEST_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 的来源、大小和完整 SHA-256 与[固定清单](../src-tauri/src/runtime/environment/packages.rs)一致；精确列出十项后单线程离线仅回环运行，禁止更换 CLI 或无筛选执行忽略集。 |
| 7 | `python3 -I scripts/notices.py --check`；核对日志计数、截图、协议样例与文档链接。此步骤不执行打包。 |

- 性能矩阵（[`execution-process.spec.ts`](../tests/browser/execution-process.spec.ts)）应把终态前检查正式化：在追加 `terminal` 前记录 `chars=1000`、`tools=50`、`complete=50`、`final=false`、`patches`，再推送终态并断言最终补丁/字节/溢出门槛；上一轮探针观察为每引擎 28 组、最大 `patches=2`、`bytes=35,260`、`overflow=0`，实施后以正式轮次实测为准，不沿用旧数。不得把只读探针性能数据当作原生 stdin 证据。
- 预期关键计数按上轮口径单列：三步流程用户帧、模型 HTTP、工具/Read/更新次数、最终结果 1；二次失败不增用户帧/结果且额外尝试上限；图片受理与授权消费分别计数；队列版本、pending、恢复待处理、恢复换代、结果、通知和共享 ACK 分项记录。未接入的计数写“未测”，不填 0。

### 3. 浏览器、样式与归档

- 本轮为逻辑/数据修复，**不改既有外观、布局或主题**；若实现中需要新增可见提示，只沿用同端已有失败行/恢复弹窗与七语言文案，不新增视觉组件、不重排无关页面。
- 在本地实际打开目标页面和既有参照页（项目失败行、关闭确认/核对弹窗、队列核对行、聊天折叠区、独立待办/诊断行），通过真实按钮、订阅和快照触发状态：F45 pending/确认成功、F47 动作竞争、F48 多核对、F49 换代、F50 尾追加、F51 多保留、F52 静默终态；Chromium、WebKit 各测实际聊天容器 320 / 760 px × 浅/深 × 简中/繁中/英/日/韩/法/德（每引擎 28 组），另补两个引擎的单个场景截图。记录参照对象与实际结果（阶段、按钮、正文、溢出、焦点/选区/草稿、复制/最终段 0）。长文本、长标题、长待办与错误提示横向溢出 ≤1 px；窄容器操作可见；键盘、Tab/Shift+Tab、Space、Enter、Esc、焦点归还、IME 与支持环境的强制高对比按上轮口径复查。
- 证据报告写入 `docs/verification/chat-execution-task-flow-prepack-consistency.md`，截图放 `docs/verification/chat-execution-task-flow-prepack-consistency/`，临时日志放 `tests/.data/chat-execution-task-flow/`。逐项记录平台/工具链、正式用例、改前实测、改后同一断言、负例、失败原因与复测、未测限制；分别记录用户帧、控制请求/应答、模型 HTTP、工具/授权/图片受理、队列版本、pending、结果、通知和共享 ACK。所有日志脱敏，只留合成身份、相对路径和计数；不写入原始参数、凭据、附件、私有推理或真实目录。
- 实施完成后同时更新本文件顶部状态、各任务摘要状态和验证报告链接（仅在实际通过后写 `completed`/通过结论）；未测项和限制不得省略。

<a id="release"></a>
## 七、试用包放行与回退

**放行条件：** F43～F52 全部正式正反例通过；R01～R20、前三轮 16 组、上轮 6 组和本轮 6 组无退化；`queue_pending` 不投影成功/清除、任何原发起动作失败后无永久无入口故障、跨端只解除精确匹配的原阻断、换代后不误开新阻断、阶段在追加/多次保留/订阅丢失时一致；双端协议、类型与构建、离线 Rust、两套严格 Clippy、双浏览器七语言矩阵与性能终态前内容、十项隔离 CLI 白名单、第三方声明全部有可核查记录；无重放、无重复结果/通知、无丢草稿、无跨会话串写。任一关键检查未测、出现误消费/重复执行/无入口卡死/跨会话串写/成功提前显示，均列明阻断项并暂缓打包。

**回退：** 先暂停受影响队列，撤销未消费授权和未认领票据。优先停用本次新增的自动解除、多证明阶段补丁或基线展示分支，退回只读人工核对与明确恢复入口；保留 `QueueWitness`/baseline（进程内）、核对决定清单、关闭令牌、未确认写入依据、原认领、尝试、提交、报告、历史、草稿和待办计数文件。不得清空队列、删除坏文件、批量补签、伪造确认或重新执行原任务来验证恢复；不得为回退放宽写权限或覆盖新状态。

**本文不自动打包。** 本轮任务完成也不得代替后续放行。后续获准且满足放行条件后，按 [DISTRIBUTION.md](../DISTRIBUTION.md) 复核候选源码、锁文件、第三方声明、工具链、版本、架构和签名配置，再运行 `npm run package:test`；报告实际产物路径、版本、摘要、签名与未公证限制，不以旧包或开发探针替代。

<a id="tasks"></a>
## 八、供后续建流使用的任务摘要

仅在明确要求实施时，按下表顺序建流；`Z20`～`Z22` 是任务 ID，`F43`～`F52` 是问题编号，不重复创建 Z01～Z19。建流后实际完成时按原样 taskId 回写状态（只允许 `pending`、`in_progress`、`completed`）；无法完成时按任务流约定记录简要错误到 `.LLSOAI/task_error.md` 并继续流程，不能以文档或部分测试标为完成。

| taskId | 本地实施与验收状态（非扩展回执） | 标题 | 依赖与交付 |
| --- | --- | --- | --- |
| `Z20` | `completed` | [故障写入、恢复与未确认终态](verification/chat-execution-task-flow-prepack-consistency.md#z20) | 依赖 Z19。修复 F43～F46：统一用户队列写入屏障与同锁确认，保留上一确认 baseline；继续失败区分替换前/后；接受未认领 editing 后继恢复；未确认终态/清除不得投影为成功；桥接 queuePending 门控。新增正式正反例、失败复测、未测项并归档，不打包。 |
| `Z21` | `completed` | [跨端核对证明与运行时换代](verification/chat-execution-task-flow-prepack-consistency.md#z21) | 依赖 Z20。修复 F47～F49：提交行按执行追加并投影核对证明清单；本地与另一端不同处置按实际证明解除原阻断；一次读取支持多次核对；换代后仅按原执行与健康运行时解除而不打开新阻断。同步原生、视图、桥、夹具与相关协议校验，归档证据，不打包。 |
| `Z22` | `completed` | [聊天阶段一致性与联合验收](verification/chat-execution-task-flow-prepack-consistency.md#z22) | 依赖 Z21。修复 F50～F52：尾追加保留步骤、多次保留步骤历史证明、订阅丢失本地修订的阶段补丁；同步原生、桥、渲染器与 `keptSteps` 协议两端校验。执行全量联合回归、双浏览器七语言矩阵与性能终态前完整性、十项隔离 CLI、第三方声明；归档失败复测、未测项、回退与放行判断，不打包。 |

