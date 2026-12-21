# ZoneCode 聊天执行与任务队列第二轮打包前修复方案（Z17～Z19）

2026-12-18 · **Z17～Z19 联合验收通过，可进入内部试用包候选复核，未打包。** [本轮验收记录](verification/chat-execution-task-flow-prepack-recovery.md#z19) · [放行边界与回退](verification/chat-execution-task-flow-prepack-recovery.md#decision) · [上轮实施方案](chat-execution-task-flow-prepack-implementation.md) · [Z14～Z16 验收记录](verification/chat-execution-task-flow-prepack.md)

上轮 F22～F32 的通过记录保留。之后的隔离复查又发现 10 个反例，涉及授权误用、项目或任务无法恢复，以及聊天与队列不一致。**在本轮重新验收前，不沿用上轮的试用包放行结论。** 本文是修改计划，不是修复结果，也不授权安装或打包。

[问题与证据](#evidence) · [Z17 授权与工具结果](#z17) · [Z18 关闭与持久化](#z18) · [Z19 聊天与跨端核对](#z19) · [联合验收](#checks) · [放行与回退](#release) · [建流摘要](#tasks)

<a id="evidence"></a>
## 一、修复前基线

| 编号 | 触发条件 | 已观察到的错误 | 任务 |
| --- | --- | --- | --- |
| F33 | 同一模型请求内两次同参图片调用，A 被拒绝移出授权表，B 仍可用。迟到回调只标明模型请求、不含调用 ID | 歧义回调消费成功，精确 B 反而失败。A 仅被消费而未移出时对照正常 | Z17 |
| F34 | 关闭确认已冻结 E1，CLI 意外退出，结算与核对兜底连续替换失败 | 确认、核对关闭、取消均报 `StaleRevision`，运行时重试也不可用 | Z18 |
| F35 | 进程失败并持久化 `unknown`，用户核对停止，队列替换后目录同步失败 | 回读有 `reviewDecision.action=stop`，磁盘队列已空；运行时仍有 `current`，重试未换代 | Z18 |
| F36 | CC 步骤已保存，目录同步与补同步均失败，用户重试运行时 | 已换代且为 `Idle`，有 `continuation`、无 `flow_ticket`、未暂停，专用继续被拒，用户帧停在 2 | Z18 |
| F37 | 首次写关闭意图已替换，目录同步与补同步均失败 | 磁盘已有令牌，重试关闭和取消均 `StaleRevision`，核对关闭为 `ProjectBusy` | Z18 |
| F38 | 页面已收到 E1 的 `unknown`，另一端核对后本页收到新快照 | 队列已更新，当前页面可用输入入口 0，切区重挂后为 1 | Z19 |
| F39 | 本页收到 E2 实时内容和终态，但 E2 正文未保存，人工核对保留步骤 | 队列已暂停，聊天仍为 `review`，修订 `2,999,999` | Z19 |
| F40 | E1 已保存，E2 缺失并核对，重挂后 E3 再缺失并核对，随后清除 | 原生尾证明为 `[E2,E3]`，当前别名为 `[E1,E3]`，清除被拒，E3 临时内容仍在 | Z19 |
| F41 | 可信 TodoWrite 先收到 `is_error` 类型错误的结果，再收到合法聚合结果 | 工具先被标为成功，合法回包被去重，待办未更新 | Z17 |
| F42 | 同一 `user` 聚合消息同时包含合法主结果和子来源结果 | 整帧被忽略，合法待办也没有更新 | Z17 |

### 复现范围与证据强度

- 临时副本位于 `tests/.data/chat-execution-task-flow/check-after-z16-o4rxctlo/`。`native-1.log` 为 6 失败、5 通过，`native-2.log` 为 1 失败；`browser-1.log` 为 Chromium、WebKit 各 3 失败、1 通过。相同场景跨引擎只计一个问题。测试中的失败是预期行为断言未满足，不是正式套件已有测试失败。
- F33 在内存授权表中模拟移除 A，验证的是消费顺序，**未发生真实付费或扣款**。F36 的副本测试让第二次故障命中父目录，正式用例需明确区分两个同步点。F38 用模拟 IPC 提供另一端处置后的快照，未连接生产共享服务。F40 已验证渲染合并，仍需补齐原生连续两次核对到桌面的完整链路。
- 首先把反例迁进正式套件并复现，再改生产代码。临时副本仅供比对，不从副本覆盖现有源码；临时目录被清理时按本表和下文重建。正式用例不得依赖本机绝对路径、固定 PID、用户目录或特定旧日志。

### 本轮共同约束

1. 只修改 ZoneCode。使用临时项目、独立数据根、已核实的本地 CLI 和本机回环夹具。不读真实历史，不接生产中控，不启用真实远程注册、派发或收费服务，不替换扩展，不推送或发布。
2. 区分“替换前失败”“新内容已经可见”“持久化已确认”。仅凭文件存在、版本变大、队首消失或进程空闲不能认定操作成功。恢复过程中不得自动重放模型、图片、工具、许可、核对或用户提交。
3. 核验项目、区域、稳定会话队列、代次、任务、提交、执行和相关修订。过期操作不能解除新阻断；同一故障只提示一次。严禁静默切换模型、通道、权限或凭据。
4. 凭据仅使用安全存储。测试和报告只记录合成身份、相对源码路径、状态和计数，禁止收集原始工具参数、附件内容、凭据、私有推理或真实工作路径。

<a id="z17"></a>
## 二、Z17｜图片授权与工具结果归属

**前置：Z16。范围：F33、F41、F42。** 先把候选身份和结果有效性判定放到消费之前，再验证正常旧格式仍能工作。

### F33：同一模型请求不等于同一次工具调用

**入口：** [流内授权](../src-tauri/src/runtime/stream.rs) `ImageHistory / bind_calls / consume_scoped_image`、[图片入口](../src-tauri/src/runtime/image_mcp.rs) `owns_callback / invoke_image_tool`、[控制处理](../src-tauri/src/runtime/stream/controls.rs) `receive_control / prepare_control_write`。

1. 分开记录“曾出现的候选”和“当前允许消费的授权”。按主模型请求、工具名及规范化参数摘要判断同轮是否存在多个调用。拒绝、撤销、消费或移除授权不得抹去这个事实。保留现有跨请求、跨执行及容量耗尽保护，不长期保存原始参数。
2. `modelRequestId` 仅缩小请求范围，不能跳过同轮唯一性检查。没有调用 ID 时，必须能唯一定位到当前可信调用；有调用 ID 时精确匹配该调用的来源、参数、许可及未消费状态。非法类型、冲突字段、旧执行和子来源不得降级为兼容请求。
3. 保持检查和消费在同一受保护的状态中完成。A 的拒绝只撤销 A；B 仍需独立满足许可条件。不要通过拒绝所有旧 SDK 请求或额外调用模型来消除歧义。

**验收：** 在[授权单测](../src-tauri/src/runtime/tests/image_mcp.rs)和[控制管道](../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)覆盖生成、编辑 × 受限、全权。A 已拒绝、已撤销、已消费三种情况分别测试；补一条真实关窗拒绝 A → 取消关闭 → 同轮迟到回调 → 精确 B 的管道用例。歧义回调授权消费和图片受理均 +0；已独立获准的 B 精确回调恰好成功 1 次，重放 +0。唯一旧格式、不同参数、跨轮同参和容量上限作对照。

### F41、F42：先逐条验证，再去重和提交

**入口：** [进程分发](../src-tauri/src/runtime/process.rs) `Instance::apply`、[流解析](../src-tauri/src/runtime/stream.rs) `ingest / block`、[待办提交](../src-tauri/src/runtime/todos.rs) `observe_todos`、[持久工具摘要](../src-tauri/src/runtime/presentation/task.rs) `TaskDelta::capture`。

| 输入 | 应有处置 |
| --- | --- |
| 外层执行、会话、代次或来源冲突 | 整帧拒绝，不能占用当前调用 ID。 |
| 外层合法，部分结果归属冲突 | 仅跳过该结果；按原顺序处理其他合法结果，保留非结果块及中断语义，不重排分段。 |
| 成功标记类型错误、结果内容格式不合法、半包 | 不插入结果去重表，不丢弃仍有效的候选，不发布成功结果。缺省字段按已支持的 SDK 语义单独测试。 |
| 合法明确失败 | 记录失败一次，不更新待办，不接受同一调用迟到的成功覆盖失败。 |
| 首个合法成功 | 校验可信主请求、完整参数、分段、当前认领与上下文后仅提交一次。重复独立或聚合回包不增修订。 |

- 将相同校验用于独立结果和聚合结果。不要因过滤错误子项而把模型输出、嵌套流事件或其他外层消息变成工具执行回执；不要扩大文件修改、图片或工作流授权的触发范围。
- [正式投影用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs)增加畸形先到再合法、合法先到再畸形、混合结果正反顺序、同 ID 错归属先到、同帧多个合法调用、失败后迟到成功。分别核对实时卡片、保存摘要、重挂数据和待办修订，不能只断言 `nativeTodos` 存在。
- 保留[待办重建](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs)对旧高修订、坏文件、未知格式、空列表、100 项、500 字符和 `TodoSkipped` 序号的约束。更新待办不得额外改变队列、草稿、CC 步骤、共享报告、ACK 或用户帧。

**交付：** 正式正反例、授权消费与受理计数、工具结果首帧和重挂对照。任一误授权、重复受理或伪成功均不得放行。

<a id="z18"></a>
## 三、Z18｜关闭意图、人工核对与后继恢复

**前置：Z17。范围：F34～F37。** 按首次关窗、关闭中断、核对提交、后继恢复的顺序实施。每个故障点都要说明磁盘最后可确认的状态、内存保留的身份及用户下一步可执行的动作。

### 先固定持久化判定规则

[原子替换](../src-tauri/src/storage/atomic.rs)、[会话写锁](../src-tauri/src/storage/sessions.rs)与[存储故障点](../src-tauri/src/storage/tests.rs)应能独立覆盖以下边界：

| 证据 | 实施要求 |
| --- | --- |
| 替换前失败，原内容未变 | 不发布新状态，保留原决定或原核对入口，允许明确重试。 |
| 替换后同步失败，回读与本次预期记录完全相符 | 在同一写锁内仅补同步，不再次替换、不再增版本。比对最终写入的内容，包括保存时生成的展示数据。 |
| 回读或补同步仍失败 | 保留原操作的最小恢复依据，禁止派发，提供可达的重试入口。不得把“能读到文件”当成持久化确认。 |
| 换令牌、换执行、换队首、版本或内容冲突 | 停止旧恢复，不覆盖新状态；转入只读核验或明确人工处置。 |

正式注入须区分项目文件、队列文件、父目录补同步及回读失败，断言每一个指定故障点确实命中。保留既有单次 `Directory` 语义。不得为测试把生产写入逻辑改成无条件成功。

### F37：首次关闭意图写入不确定时仍可恢复

**入口：** [项目关闭存储](../src-tauri/src/storage/closing.rs) `gate / write_lifecycle / cancel_gate`、[运行时关闭](../src-tauri/src/runtime/closing.rs) `Registry::begin / cancel / begin_exit`、[桌面命令](../src-tauri/src/workspace.rs) `resolve_close` 及发起关闭入口。

- 在首次写入前保留本次项目、意图、令牌和预期记录的内部依据。替换后不确定时，不能只把错误返回给页面并丢失计划。保留可恢复计划或在同一锁内完成精确复核；不得重新生成令牌覆盖磁盘记录。
- 未确认期间两区均不得新派发。复核后仅恢复原确认或原取消流程，不能替用户确认关闭。保持注册表、区域和存储写锁顺序，不在持锁期间等待 CLI 或界面操作。
- 验证关闭、归档、移除、多项目退出；包含首次替换前失败、双同步失败、替换后读失败、再次失败、重复点击及冷启动。不能出现磁盘有关闭标记、当前进程却没有可操作入口的状态。

### F34：关闭计划必须识别双写失败留下的原执行

**入口：** [进程故障](../src-tauri/src/runtime/mod.rs) `fail / ensure`、[队列结算](../src-tauri/src/runtime/queue.rs) `settle_driver`、[关闭计划](../src-tauri/src/runtime/closing.rs) `affected / settle_turns / finish / review_close / retry_exit`。

- 不用 `current` 是否为空推断冻结执行已失效。只有 `unconfirmed`、冻结计划、原认领、代次和队列身份一致，且旧进程与写入已停止时，才允许处理该执行。不得借机放宽其他 `StaleRevision` 检查。
- 若原执行已有可信结果或已退休，沿用其处置；仍是原认领且结算不明时，只建立对应核对暂停。无证据继续保留故障。禁止再次发布原流终态、写第二份结果或启动队尾。
- 进入 `stopping` 后不能靠开放任意取消来解除限制。原令牌必须仍能走明确的核对关闭或退出重试；需要核对时不能显示正常成功。未进入停止阶段的取消保留既有语义。

**验收：** 在[结算夹具](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)固定先打开确认窗 → EOF/进程错误 → 原结算和兜底替换都失败 → 确认 → 核对或重试。另测反向顺序、双区其中一区失败、旧令牌和新执行。原执行恢复用户帧 +0，已确认结果不变，未确认时成功通知 0；两区均有可达处置路径。

### F35：核对决定落盘后，运行时和页面必须一致

**入口：** [队列操作](../src-tauri/src/runtime/queue.rs) `apply_queue_change / commit`、[共享操作](../src-tauri/src/runtime/shared.rs) `shared_edit`、[决策投影](../src-tauri/src/storage/recovery/history.rs) `review_decision`、[桌面桥](../src/bridge/execution.ts) `change / readStatus`。

- 分离“决定已确认”“清理原执行”“推进下一项”。让正常保存与精确复核成功走同一条幂等收尾路径，核实原执行后再清理对应 `current`、`outcome`、`execution`、等待及中断状态，同步队列版本。不得清掉新执行或其他进程故障。
- 若补同步仍不确定，保留可重试原决定和禁发状态；桌面不能只因读到了 `reviewDecision` 就认定运行时可用。用户重试只核对和收尾，不重复执行 `change_queue`。无健康进程时仍需明确重试运行时。
- 覆盖 `Review` 的继续和停止、`RetryStep`、共享核对；分别测试无队尾、有队尾、进程健康或已退出、应答丢失与旧回包。已保存的决定只增一次决定版本，核对回执和共享 ACK 不重复，继续后新认领独立计数。

### F36：已退休的执行不代表后继已被安排

**入口：** [运行时恢复](../src-tauri/src/runtime/flow_delay.rs) `recover_execution / restore_hold / hold_unscheduled`、[后继调度](../src-tauri/src/runtime/queue.rs) `prepare_successor / advance_committed`、[进程重试](../src-tauri/src/runtime/mod.rs) `ensure / start`。

1. 对已确认的旧结果或退休尝试，不再结算原执行；另核对本次检查点的队列版本、任务、提交、修订、步骤、后继身份及 `continuation`。空队列、已有暂停、已切换队首分别处理。
2. 同一等待项未认领且没有可用票据时，先持久化手动暂停并显示继续入口，不能返回一个无票据的空闲运行时。已认领而写出不明时只核对原认领；无法验证时保留明确故障与重试入口，不猜测应派发哪项。
3. 保留自动续推额度和完成步骤。旧票据、延迟唤醒、再次重试与关窗不能补发；只有用户明确继续且证据仍匹配时才能新增一次合法派发。同步检查普通 FIFO、旧逐行、维护和共享租约，不绕过权限与附件限制。

**验收：** 原 CC 例重试后必须有真实可用的暂停恢复或明确故障入口；恢复用户帧 +0，仍为 2；已证实未认领且明确继续一次后为 3。原步骤结果、次数和通知保持不变，过期唤醒 +0。复跑[双区恢复](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)、[共享回执](../src-tauri/src/runtime/tests/fifo/reports.rs)及[桌面关闭](../tests/browser/closing.spec.ts)对照。

<a id="z19"></a>
## 四、Z19｜跨端核对、实时阶段和连续缺口

**前置：Z17、Z18。范围：F38～F40，负责联合验收。** 队列处置、正文修订和用量修订分别判断，所有新增展示证据只读，不授予提交、停止、核对或授权能力。

### F38：其他端核对后，本页只解除匹配的旧阻断

**入口：** [共享核对](../src-tauri/src/runtime/shared.rs) `shared_edit`、[历史回读](../src-tauri/src/storage/recovery/history.rs)、[执行桥](../src/bridge/execution.ts) `nativeHold / releaseReview / applySnapshot / update / owner`。

- 与 F35 共用原生核对收尾和最小只读证明。共享核对也要能证明哪个项目、区域、队列、任务和执行已被明确处置。不要假设共享写入已有本地 `reviewDecision`，不要暴露整份提交记录、共享凭据或原始报告。
- 建立阻断时保存原作用域、代次与基准版本。轮询或重新订阅收到有效新快照时，先确认原生持久化和当前运行时状态，再退休精确匹配的旧阻断，忽略旧执行迟到的 `unknown`。仅空队列、`idle`、版本上涨或相同标题不足以解锁。
- `ReviewStop` 保留暂停语义，`ReviewResume` 保留新队首权限。若新执行也待核对、进程失败、断订阅或提交未确认，不能因 E1 已退休就开启输入。没有证明时只允许有界只读重查。

**验收：** [共享夹具](../src-tauri/src/runtime/tests/fifo/cross.rs)与[桌面夹具](../tests/browser/executionDesktop.ts)逐字段对齐。健康且无其他阻断时，本页和重挂可用输入入口均为 1；有独立阻断时均为 0。另一端核对只发生一次，本页额外核对、提交或自动许可均为 0。另测错代次、错队列、读失败、旧订阅、新 E2 核对及草稿保留。

### F39：较旧正文可以携带新的阶段事实，但不得覆盖新正文

**入口：** [原生后继与决定](../src-tauri/src/storage/recovery/history.rs) `bind_review / review_decision`、[历史投影](../src/bridge/taskProjection.ts)、[桥缓存](../src/bridge/execution.ts) `publishTask`、[共用证据函数](../packages/chat-ui/taskEvidence.js) `verifiedPhase`、[渲染器](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`。

- 原例：E1 持久修订 `1,999,999`，E2 实时修订 `2,999,999`。E2 追加失败后用户保留步骤，新快照只带 E1 正文和 E2 处置。当前路径先比较正文修订，尚未核对决定就返回。
- 将阶段核验从全文替换中分离。仅当已接受的更高版本暂停队列、等待且未认领的同任务队首、保留步骤决定、执行 ID、锚点、轮次与缓存中待核对的 E2 全部相符时，在现有消息上只更新阶段与 `pending`。不得把旧正文伪装成新修订、无条件允许低版本补丁或要求 E2 是自己的后继。
- 保留缓存正文修订、实时内容的临时属性、图片令牌、工具卡、用量、折叠、焦点与滚动。未保存片段不得成为最终答案或持久化正文。已有成功、失败、取消、清除和后续 E3 不接受此类降级。继续兼容本页从未见过 E2 的 Z16 后继关联。

**验收：** 用[打包前页面用例](../tests/browser/prepack.spec.ts)覆盖 E2 实时已见/未见、正文已保存/缺失、正常回包/丢回包、首次读成功/失败。核对前 `review,false`，保留后 `paused,false`，无倒计时、无旧核对按钮，无需重挂；旧补丁及 `session/init` 不能反转。重挂只展示已保存正文，阶段一致。

### F40：纯尾缺口也要支持重挂后只看见部分临时轮次

**入口：** [原生清除凭证](../src-tauri/src/runtime/presentation/task.rs) `clear_attempts`、[原序号校验](../src-tauri/src/runtime/workflow.rs) `reviewed_gap`、[冻结前缀](../src-tauri/src/storage/recovery/history.rs)、[别名对齐](../packages/chat-ui/taskEvidence.js) `alignedClear / verifiedClear`、[桥投影](../src/bridge/taskProjection.ts) `acceptsTask / taskHistory`。

1. 固定序列：E1 已存 → E2 仅实时、核对保留 → 重挂只剩 E1 → E3 仅实时、再次核对 → 明确清除。清除修订 `4,000,000`，持久别名 `[E1]`，尾证明 `[E2,E3]`。当前别名 `[E1,E3]` 是合法状态。
2. 优先复用有序 `clearGaps` 对齐逻辑。旧 `clearTail` 仅在能由清除修订、已存别名数和尾证明长度唯一还原起始轮和原序号时转换；或让原生对多尾缺口发送已核实的有序证明，同时保留旧格式读取。两套证明互斥，不改变普通更新的别名前缀要求。
3. 已存轮次必须完整、同序、正文与归属一致；仅已验证缺口可以在本页缺席。禁止把集合包含、总长度、任意子序列当作清除依据。重复、错序、跨锚点、少已存正文、旧清除、伪造缺口及无证据缩短均拒绝。核对[历史详情](../src-tauri/src/storage/task_history/detail.rs)与聊天使用同一缺口判据。

**验收：** 测 `[E1]`、`[E1,E2]`、`[E1,E3]`、`[E1,E2,E3]` 四种合法挂载状态，以及中间与尾部混合缺口、非 1 起始轮、旧格式和上述负例。清除当下、切区和冷启动均 `cleared,false`，只剩 E1，临时内容、最终复制和倒计时不存在；清除不新增用户帧、结果或完成通知。

**协议与样式：** 如需新增字段，先在[协议样例](../packages/chat-protocol/samples.json)固定正反例，同步[清单](../packages/chat-protocol/contract.json)、[TS 校验](../packages/chat-protocol/index.ts)、[Rust 校验](../src-tauri/src/protocol.rs)、[桥类型](../src/bridge/storage.ts)、[宿主](../src/bridge/layoutHost.ts)、[共享类型](../packages/chat-ui/taskEvidence.d.ts)和渲染器。缺省或未知证据不授予新能力。只改逻辑时不改外观；若有新提示，沿用同端失败行和恢复弹窗，补齐七语言。

<a id="checks"></a>
## 五、联合回归与交付

### 1. 先复现，再验证修改

- 正式专项建议使用 `z17_`、`z18_`、`z19_` 和同名浏览器标题。迁入 `inspect_same_turn_denied`、`inspect_exit_during_close`、`inspect_review_sync`、`inspect_checkpoint_sync`、`inspect_begin_sync`、`inspect_invalid_then_valid`、`inspect_mixed_results`；保留 `inspect_same_turn_duplicate` 已消费对照。浏览器迁入 `inspect review elsewhere`、`inspect live-only E2 reviewed`、`inspect partial tail after remount`。
- 先记录旧实现上的失败断言和正常对照，再在同一输入顺序下复跑。每个任务至少记录一个正常路径、一个原反例和一个错误归属或旧版本负例。筛选 0 项、跳过、夹具故障或缺少环境不能写成通过。
- 复跑 [R01～R20](chat-execution-task-flow-implementation.md#z07)、[第一轮五组](chat-execution-task-flow-fixes-implementation.md#checks)、[第二轮五组](chat-execution-task-flow-followup-implementation.md#checks)和[第三轮六组](chat-execution-task-flow-prepack-implementation.md#checks)，再加以下六组。分层夹具要标明，不能写成同一次真实端到端事故。

| 本轮组合 | 触发顺序与必须满足的结果 |
| --- | --- |
| F33 × F37 | 关窗意图首次同步不确定，原令牌恢复或取消后收到同轮迟到回调。许可有明确处置，B 不被误用。 |
| F34 × F37 | 首次关窗故障恢复后冻结执行，CLI 退出且双写失败。仍可核对或重试退出，两区不悬空。 |
| F34 × F35 | 关闭与进程故障交错后进行人工处置，核对替换可见但同步失败。状态可恢复，旧决定只收尾一次。 |
| F35 × F36 × F38 | 核对已提交但回包或同步失败，后继未安排，另一端刷新。本页只解除已确认的旧阻断，不放开新故障。 |
| F39 × F40 | E2 实时核对后暂停、重挂、E3 再核对并清除。各阶段和按钮一致，无临时内容复活。 |
| F41 × F42 | 畸形结果先到，随后同帧收到合法与外来结果，再重复独立回包。合法更新 1 次、错误成功卡 0、待办修订只增 1。 |

### 2. 检查顺序与门槛

以下为本轮检查清单，从 ZoneCode 根目录执行。[实测结果](verification/chat-execution-task-flow-prepack-recovery.md#z19)另行归档。先核实锁文件和已有隔离依赖。日志、浏览器输出按轮次分目录，保留首次失败与最终复测。

| 顺序 | 检查 |
| --- | --- |
| 1 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --test-threads=1 z17_ z18_ z19_`；浏览器 `npm run test:e2e -- --grep 'Z17\|Z18\|Z19' --workers=2`。核对实际命中名称，并单跑 Z14～Z16 相关对照。 |
| 2 | `npm run typecheck`、`npm test`、`CARGO_NET_OFFLINE=true npm run test:protocol`、`npm run build`。 |
| 3 | `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`；`cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets -- -D warnings`；同一 Clippy 命令在 `-- -D warnings` 前加 `--features lifecycle-probe` 再跑一次。 |
| 4 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1`，单列库、应用、默认忽略和新增用例。 |
| 5 | `npm run test:e2e -- closing.spec.ts execution.spec.ts execution-process.spec.ts prepack.spec.ts fifo.spec.ts queue-batch.spec.ts shortcuts.spec.ts --workers=2`；`npm run test:e2e -- task-history.spec.ts conversations.spec.ts composer.spec.ts chat-probe.spec.mjs languages.spec.ts system.spec.ts --workers=2`；最后 `npm run test:e2e -- --workers=3`。 |
| 6 | 按[原十项 CLI 白名单](chat-execution-task-flow-followup-implementation.md#checks)逐项核实忽略说明，核对 `ZONECODE_TEST_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 的来源、大小及完整 SHA-256 与[固定清单](../src-tauri/src/runtime/environment/packages.rs)一致。精确列出十项后单线程、离线、仅回环运行；禁止无筛选执行忽略集或更换 CLI。 |
| 7 | `python3 -I scripts/notices.py --check`；核验日志计数、截图和文档链接。此步骤不执行打包。 |

上轮对照：前端单测 19、协议两端各 7、Rust 库 301、应用 6、默认忽略 30、浏览器 440、隔离 CLI 10。按用例核对增减，不能拿旧数字替代本轮实测，专项与全量不累计。

- 三步流程：提交 1、用户帧 4、模型 HTTP 9、Read 1、建流 1、更新 3、整项结果 1，最终仅 `3`。第二步无进展：用户帧 6、模型 HTTP 8、整项结果 0，额外尝试最多 3 次。重试、关窗和重挂不得重置额度。
- 图片已受理而结果未确认：受理 1，核对期间额外模型和图片请求 0，通知开启仅一次 `Unknown`。另记录 F33 每个授权的实际消费数，不以总帧数代替。
- 55 行队列、1,000 个正文增量、50 对工具事件：终态前内容齐全，补丁 ≤3、累计 <100,000 字节；正常观察窗口额外 `load_area`、队列版本和用户帧增量均为 0。

### 3. 浏览器与归档

先在本地浏览器打开改前的项目失败行、关闭确认与核对弹窗、队列核对行、聊天折叠区、独立待办和诊断行作参照。改后使用实际按钮、订阅和快照触发状态，不直接篡改 DOM。Chromium、WebKit 各测实际聊天容器 320 / 760 px × 浅色 / 深色 × 简中 / 繁中 / 英 / 日 / 韩 / 法 / 德，每引擎 28 组。长标题、长待办及错误提示横溢 ≤1 px，操作可见。检查悬停、展开、Tab 往返、WebKit Option+Tab、Space、Enter、Esc、焦点归还、选区、输入法、草稿、授权、切区、重挂、可访问名称、倒计时不逐秒播报和支持环境的强制高对比。

实施时将报告写入 `docs/verification/chat-execution-task-flow-prepack-recovery.md`，截图放同名目录；临时日志放 `tests/.data/chat-execution-task-flow/`。逐项记录平台、正式用例、改前实测、改后同一断言、负例、失败原因与复测、未测限制。分别记录用户帧、控制请求/应答、只读查询、模型 HTTP、授权消费、图片受理、队列版本、结果、通知和共享 ACK。未接入计数写“未测”，不填 0。截图说明写明参照对象及实际结果。

<a id="release"></a>
## 六、放行与回退

**放行条件：** F33～F42 全部通过正式正反例，R01～R20、前三轮 16 组和本轮 6 组交叉故障无退化；两区均有可达恢复入口，未误授权、未重放、未丢草稿，当前页与重挂的持久处置一致，必测项有可核查记录。任一关键检查未测、出现误消费、重复执行、无入口卡死或跨会话串写，均应列明阻断项并暂缓打包。

**回退：** 先暂停受影响队列，撤销未消费授权和未认领票据。优先停用有歧义的兼容入口或自动推进，保留明确核对、只读恢复和新格式读取能力。保留关闭令牌、待确认写入依据、原认领、尝试、提交、共享报告、历史、草稿和待办计数文件。不得清空队列、删除坏文件、批量补签或重新执行原任务来验证恢复。

**本文不自动打包。** 后续获准且满足放行条件后，按 [DISTRIBUTION.md](../DISTRIBUTION.md) 复核候选源码、锁文件、第三方声明、工具链、版本、架构和签名配置，再运行 `npm run package:test`。构建及审计均通过后再报告实际产物路径、版本、摘要、签名与未公证限制。不得以旧包或开发探针替代本次产物。

<a id="tasks"></a>
## 七、供后续建流使用的任务摘要

仅在明确要求实施时，按下表顺序建流。`Z17`～`Z19` 是任务 ID，`F33`～`F42` 是问题编号。不要重复创建 Z01～Z16。开始实施后按实际进展维护状态与验收记录，不能把撰写本文当作修复完成。

| taskId | 当前状态 | 标题 | 依赖与交付 |
| --- | --- | --- | --- |
| `Z17` | `completed` | 图片授权与工具结果归属 | 依赖既有 Z16。修复 F33、F41、F42：同轮显式模型请求仍须核实调用唯一性；合法结果先校验再去重，混合消息逐条处理。迁入正式反例，验证生成/编辑、两权限、实时与重挂、待办提交及副作用计数，归档结果。 |
| `Z18` | `completed` | 关闭、核对提交与后继恢复 | 依赖 Z17。修复 F34～F37：首次关闭写入不确定可按原令牌恢复；关闭中进程退出且结算双写失败仍能核对；核对落盘后的运行时收尾幂等；已退休但未安排的后继有安全暂停或故障入口。验证双区、退出、共享回执、故障重试与不重放，归档结果。 |
| `Z19` | `completed` | 跨端核对、聊天阶段、连续缺口与联合验收 | 依赖 Z17、Z18。修复 F38～F40：其他端已核对只解除原阻断；低正文修订携带的新处置只更新匹配阶段；连续尾缺口支持重挂子集。同步原生、协议、桥及渲染器。执行本文全部联合回归、双浏览器七语言矩阵与十项隔离 CLI 白名单，归档证据、失败复测、未测项、回退及试用包放行判断，不自动打包。 |
