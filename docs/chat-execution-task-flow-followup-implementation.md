# ZoneCode 聊天执行与任务队列第二轮修复实施方案（Z11～Z13）

**状态：Z11、Z12、Z13 均已完成。** 2026-12-17 初次复查发现 10 项问题：8 项已在隔离环境复现，2 项需先验证。Z11 已在本机回环复现并修复 F12～F14；Z12 已修复 F15～F18；Z13 已修复 F19～F21，完成 R01～R20、十组交叉故障、双浏览器及隔离 CLI 联合回归。见[第二轮修复验收记录](verification/chat-execution-task-flow-followup.md)、[Z12 恢复验收](verification/chat-execution-task-flow-followup.md#z12)和 [Z13 联合验收](verification/chat-execution-task-flow-followup.md#z13)。本文接续 [Z08～Z10 实施方案](chat-execution-task-flow-fixes-implementation.md)和[上轮验收记录](verification/chat-execution-task-flow-fixes.md)，下表保留实施前证据。

**实施顺序：Z11 授权与结算 → Z12 故障恢复 → Z13 展示一致性与联合回归。** 先保证不会误执行或重复收费，再让用户能安全恢复操作，最后保证当前页面与重新打开后的状态一致。

[问题与证据](#issues) · [Z11](#z11) · [Z12](#z12) · [Z13](#z13) · [联合验收](#checks) · [回退](#rollback) · [建流摘要](#tasks)

<a id="issues"></a>
## 一、问题与证据

| 编号 | 优先级 | 触发条件与复查结果 | 证据 | 任务 |
| --- | --- | --- | --- | --- |
| F12 | P0 | 图片 MCP 回调未复用任务工具的来源检查，外来回调可能消费当前付费授权 | 源码审查，待验证 | Z11 |
| F13 | P0 | 父、子请求同时匹配同一组工具结果 ID，中继优先选择主请求，可能误判归属 | 源码审查，待验证 | Z11 |
| F14 | P0 | 普通任务已有副作用标记，断流后收到取消，队首被移除，结果为 `cancelled`，没有暂停 | 原生故障注入 | Z11 |
| F15 | P1 | 等待续推时取消关闭，暂停保存失败；原票据已撤销，同一关闭令牌无法重试，既未暂停也无运行时故障 | 原生故障注入 | Z12 |
| F16 | P1 | 步骤提交后连续两次读取失败；磁盘尝试为 `succeeded`，订阅却收到 `Unknown` | 原生故障注入 | Z12 |
| F17 | P1 | E1 断订阅后已退休，E2 已进入 `unknown`；页面只有重连按钮，没有 E2 的核对入口 | 双浏览器桌面夹具 | Z12 |
| F18 | P1 | 成功终态后的首次刷新失败，第二次读到成功且队列为空，输入仍禁用，核对和重连入口均为 0 | 双浏览器桌面夹具 | Z12 |
| F19 | P2 | 人工核对无正文尝试后清除，旧页面因执行别名变短拒绝补丁，仍显示 `review` | 双浏览器共享探针 | Z13 |
| F20 | P2 | 续推失败后队列已手动暂停，页面出现暂停提示，但聊天仍为 `betweenSteps` | 双浏览器桌面夹具 | Z13 |
| F21 | P2 | 待办文件摘要损坏后，连续两次新的合法 TodoWrite 成功，面板仍为空 | 原生故障注入 | Z13 |

### 证据边界

- 复查日志位于 `tests/.data/chat-execution-task-flow/`：`extra-review-native-final.log`（F14～F16、F21）、`extra-review-desktop.log`（F17、F18、F20）、`extra-review-cleared.log`（F19）。这是**修复前**证据，不能当作修复后的通过记录。
- 原生复查使用临时副本。F14 注入副作用和断流标记，并非真实扣费；F16 在检查点提交后注入两次读取失败，单次投递终态。浏览器使用模拟 IPC 或受控补丁，不代表真实进程崩溃。F12、F13 尚无运行时反例，不能写成已发生越权或扣费。
- 实施时把临时反例移入正式测试套件，不依赖临时副本。新增独立的“保存后连续读失败”故障点，保留原 `ReadAfterSave` 的单次失败语义。先保存失败断言和正常对照，再改生产代码。若 F12、F13 被现有上游约束可靠拦截，保留可重复的反证和回归用例，不为满足编号强改协议。

### 共同约束

1. 只改 ZoneCode。扩展与中控只作只读参照或隔离联调。使用临时项目、独立数据根、已有 CLI 和本机回环服务；不接触真实用户历史、不启用远程注册或派发、不调用收费服务、不替换扩展、不推送或发布。
2. `queue.json` 决定能否派发。区分 CLI 物理结果、队列已提交处置、后继调度故障和页面读取故障。聊天文字、标题、队首消失、计时器或单独的 `idle` 不能证明成功。
3. 核对项目、区域、会话队列、进程代次、任务、执行、修订和版本；工具还须核对模型请求、来源、调用及授权。切区、切会话、重挂和换代后，旧观察者、旧授权、旧计时器及异步回包一律不得控制新视图。
4. 重读、重连和重挂只恢复观察，不能自动提交、继续、授权、生成图片或重放工具。禁止静默切换模型、通道或凭据。一次故障只提示一次；凭据只用安全存储，不把原始参数、凭据、附件内容、私有推理或真实目录写入日志和验收材料。

<a id="z11"></a>
## 二、Z11｜工具授权、父子请求归属与副作用防重

**前置：Z10。交付：** 三项原生防护、正反例、授权消费次数及回环请求计数。任何不确定的付费或写入结果都不能靠自动再执行来确认。

### F12：在消费图片授权前核验回调来源

**入口：** [进程分发](../src-tauri/src/runtime/process.rs) `Instance::apply`、[MCP 入口](../src-tauri/src/runtime/image_mcp.rs) `sdk_mcp`、[授权登记与消费](../src-tauri/src/runtime/stream.rs)、[权限应答](../src-tauri/src/runtime/stream/controls.rs)。MCP 消息当前早于普通执行事件的身份检查分发；不能只改后面的通用分支。

1. 在[图片工具测试](../src-tauri/src/runtime/tests/image_mcp.rs)通过实际 `apply → sdk_mcp` 路径验证生成和编辑，覆盖受限授权与全权模式。以本地计数服务替代真实图片服务。先登记一份合法授权，再分别送入来源不符、执行已过期、重复或参数不符的回调，最后送入正确回调。
2. 将任务与图片 `tools/call` 的共同来源检查放到消费前。核验当前槽位、会话、执行及外层和请求层的父调用字段；显式身份冲突直接拒绝，不得降级为字段缺省。保留 `initialize`、`tools/list` 和合法只读查询，不因收紧付费校验破坏握手。
3. 付费授权绑定主请求、执行、调用、工具及已批准参数。受限模式仅在用户批准确实写出后生效；全权模式仍须有相同主请求的真实模型调用。旧 SDK 缺少调用 ID 时仅允许已有兼容规则能唯一确认的情形，存在歧义则拒绝。取消、换代、断流、请求退休后撤销未消费授权，已消费记录不复活。

**通过条件：** 错误回调的图片受理数及授权消费数均为 0；同一授权仍有效时，正确回调恰好成功一次，重复回调新增 0。已撤销授权即便参数相同也不可复用。不得为验证授权额外调用模型。

### F13：先判定唯一归属，再消费续轮资格

**入口：** [中继](../src-tauri/src/runtime/relay.rs) `dispatch`、`Child::accepts`；[请求匹配](../src-tauri/src/providers/cli.rs) `BoundRequest::accepts_cli`。注意主请求分支会清空子请求登记和工具授权，不能在完成匹配前修改这些状态。

1. 在[中继测试](../src-tauri/src/runtime/tests/streaming/relay_write.rs)和[请求追踪](../src-tauri/src/runtime/tests/streaming/request_trace.rs)中固定父子同 ID、不同 ID、两个子请求同 ID、相同提示和迟到结果。用屏障控制先后，验证请求实际归属，而非只看最终文字。
2. 在原槽位锁内只读计算主请求与所有有效子请求候选。仅有一个候选时消费对应资格；多个候选须由原生已绑定的独立证据消歧，不能按主请求优先、数组顺序、最近时间或同名工具猜测。无可靠证据时，拒绝该次转发，不把子请求升级为主请求。
3. 匹配失败不能提前清空其他候选、消耗授权或触发额外 HTTP。若已有副作用且结果不可核实，转入 F14 的核对路径。正常子请求不能获得主请求的任务回写、图片或写入权限。网络读写不持槽位锁。

**通过条件：** 歧义输入不发上游请求、不创建或消费付费授权；正常父子续轮各归其主，父请求仍能在合法时机继续。保留不同请求复用 ID 的正常解析能力，以及同一响应内重复 ID 的原有拒绝规则。

### F14：取消不能覆盖断流后未确认的副作用

**入口：** [进程终态](../src-tauri/src/runtime/process.rs) `result`、[副作用判断](../src-tauri/src/runtime/task_mcp.rs) `needs_review`、[队列驱动](../src-tauri/src/runtime/queue.rs) `settle_driver`、[持久结算](../src-tauri/src/storage/closing.rs) `settle_head`。

| 输入证据 | 应有处置 |
| --- | --- |
| 正常取消，执行归属确定，无待核实副作用 | 保留现有正常取消行为，不把所有停止都降为未知 |
| 已写入、图片已受理或存在未确认副作用，断流后收到 `cancelled`、`interrupted` 或停止 ACK 后的通用错误 | 保留原认领，逻辑状态 `unknown`，暂停并要求人工核对；取消只作物理证据 |
| 同一执行已经可靠提交，随后迟到取消或关窗 | 读取原提交，不改写结果，不重发通知，不影响后继执行 |

- 在写入结果、晋升最终答复或启动后继前，统一判断断流、拒绝、执行中断与副作用证据。不要只交换两个 `match` 分支，也不要让 CC 特有判断覆盖普通任务已确定的核对要求。
- 在[结算矩阵](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)覆盖普通任务、旧逐行工作流、CC，分别带普通队尾、关闭和重启。除标记注入外，再用本地图片受理或临时文件写入验证真实事件顺序。

**通过条件：** 未决场景原 `executionId` 不变，成功或确定取消的整项结果均为 0，步骤不推进，后继用户帧和额外图片请求均为 0；通知开启时只发一次 `Unknown`，关闭时为 0。共享处置、回执及 ACK 维持原一致性，人工核对前不能绕过暂停。

<a id="z12"></a>
## 三、Z12｜取消关窗、续推容错与断流恢复

**前置：Z11。交付：** 原生故障恢复与桌面只读恢复。用户必须能区分“重新读取”“核对原执行”“确认继续”，三者不得互相代替。

### F15：取消关闭时，两区都必须有明确归宿

**入口：** [运行时关窗](../src-tauri/src/runtime/closing.rs) `Registry::begin/cancel`、[项目关闭标记](../src-tauri/src/storage/closing.rs) `finish_gate`、[延时续推](../src-tauri/src/runtime/flow_delay.rs) `hold_cancelled_flow`。现有顺序先释放项目关闭标记并删除内存登记，再逐区尝试暂停，任一区失败都会提前返回。

1. 复现约 4 秒等待期间打开关闭确认，再取消；分别注入主区或并行区读取失败、暂停替换失败、替换后目录同步不确定。另测确认框打开期间任务刚结算、两区同时等待、原有手动暂停和应用退出撤销。
2. 以项目关闭令牌记录取消进度。释放磁盘关闭标记前的失败应能持原令牌重试；若磁盘已释放，不再盲用已失效令牌调用 `finish_gate`。在原有锁顺序下逐区完成恢复或登记可重试故障，不因第一处错误遗留另一区 `flow_closing=true`。不得绕过 `active_queue` 的生命周期检查。
3. 对已撤销票据的等待项，核对原队列、任务、修订与续推身份，确认未认领才保存手动暂停。读写仍不可用时保留恢复目标并暴露运行时重试，不显示假暂停。对已认领项沿用核对要求。保留普通队尾原有的延后推进语义，不重建旧 CC 票据。

**通过条件：** 取消后每区均为正常、已暂停、待核对或有明确恢复入口的故障之一。不得出现“有 continuation、无票据、未暂停、无故障入口”。重复操作及旧票据唤醒不多发帧；恢复存储后无需关闭项目即可继续处理。用[原生关窗测试](../src-tauri/src/runtime/tests/closing.rs)及[桌面关闭测试](../tests/browser/closing.spec.ts)共同验证。

### F16：已提交检查点与后继调度失败分别处理

**入口：** [队列提交](../src-tauri/src/runtime/queue.rs) `publish_commit`、[恢复](../src-tauri/src/runtime/flow_delay.rs) `hold_unscheduled/recover_or_fail`、[进程故障](../src-tauri/src/runtime/mod.rs) `fail`、[流结束](../src-tauri/src/runtime/stream.rs) `finish`。

1. 在[存储故障夹具](../src-tauri/src/storage/tests.rs)新增独立故障点，在[续推恢复测试](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery.rs)分别覆盖提交后连续两次读失败、建票失败再暂停写失败。先用单次终态验证订阅，再单独测重复终态和故障后迟到事件。
2. 将“本轮提交和唯一终态发布”与“后继调度和进程清理”分开。建议让后继准备返回明确的调度结果，由外层统一处理。禁止外层已取走 `driver` 后，内层 `fail()` 再递归调用 `settle_driver(Unknown)` 抢先结束原流。不能简单忽略所有无 `driver` 的流。
3. 已提交检查点按原处置发布一次，不改写为整项成功或未知。后继无法启动时独立保留 `flow_recovery`，运行时重试先核磁盘，确认未认领才恢复为手动暂停；原有重试次数、任务和步骤不变。

**通过条件：** 同一执行只有一个终态，订阅与已提交尝试一致，整项结果和完成通知为 0。故障恢复后能看到手动暂停及继续入口，无虚假 `unknown` 阻断。重新读取不发用户帧，明确继续仅新增 1 帧。

### F17、F18：恢复观察时先区分阻断原因

**入口：** [执行桥](../src/bridge/execution.ts) `retire/refresh/applySnapshot/settleFrom/update`、[原生阶段判断](../src-tauri/src/runtime/presentation/task.rs) `Phase::resolve`、[桌面夹具](../tests/browser/executionDesktop.ts)、[执行过程测试](../tests/browser/execution-process.spec.ts)。

| 场景 | 现有失效点 | 修复要求 |
| --- | --- | --- |
| F17：E1 订阅丢失，E1 已提交检查点，同一任务 E2 为 `unknown` | E1 被投影为 `review`，既不属于 E1 自己的待核对队首，也不满足旧确认条件，整份快照被丢弃 | 验证同一任务、锚点、有序尝试和当前队首身份；只退休 E1 的观察，展示 E2 的核对入口，不宣布 E1 整项成功 |
| F18：已收到可靠终态，首次 `load_area` 失败 | `retire` 已移除观察者，`catch(review)` 又设置永久阻断，后续成功读取没有对应解除路径 | 独立记录终态后只读刷新失败，保留原任务和执行身份、最低可信版本；允许无活动观察者时重新读取，确认后只解除这个临时阻断 |

1. 区分临时订阅丢失、终态后快照待刷新、原生待核对、提交结果不确定和进程不可用。不要用一次成功读取清空所有 `blocked`，也不能让过期 `outcome=unknown` 重新覆盖已核对的新版本。同步检查提交、队列修改及版本轮询后的 `refresh` 调用点。
2. F17 若现有快照缺少足以证明 E1 已退休、E2 承接的证据，增加最小只读关联字段，原生从唯一提交回执校验生成。前端不得仅根据 `review`、同标题、队首变化或版本提高推定归属；不得外发完整 `submissions`。允许 E2 没有助手消息。
3. F18 沿用有界只读重试：首次刷新失败后按 250 / 750 / 1500 ms 最多再试 3 次，同一时刻只有一次读取；耗尽保留可点击的重新读取入口，即使队列为空也能操作。用挂载实例、区域、队列、代次及请求序号丢弃旧结果。重试不消耗工作流额度，不重新订阅已结束的执行。
4. 核对入口只能引用当前原生 `unknown` 队首；后继运行时只跟随一次，后继授权必须由当前执行重新确认。恢复输入须同时满足原生可用、身份相符且无其他阻断。验证切区、换代、读取乱序、连续失败、草稿已修改、无结果证据和重复点击。

**通过条件：** 两引擎中 F17 显示 E2 核对入口 1 个，E1 旧操作不可用，未核对前输入关闭；F18 成功回读后输入恢复，原答复 1 份、原提交 1 次，随后能手动发送新任务。观察恢复期间新增用户帧、模型请求、图片受理和自动应答均为 0。`fast=missing` 仍不得冒充成功。

<a id="z13"></a>
## 四、Z13｜清除、暂停、待办恢复与联合回归

**前置：Z11、Z12。交付：** 让当前页面、切区返回和重启后的投影一致，不以降低历史证明或允许任意同版覆盖换取显示正确。

### F19：清除时允许有证明的尾部缺口

**入口：** [原生任务投影](../src-tauri/src/runtime/presentation/task.rs)、[核对证据](../src-tauri/src/runtime/workflow.rs) `reviewed_gap`、[任务合并](../src/bridge/taskProjection.ts)、[渲染器](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`。

1. E1 已保存，E2 在当前页面产生实时过程但聊天追加失败。人工核对并保留步骤后直接清除。此时页面别名 `[E1,E2]`，持久回复只含 `[E1]`；旧修订 `2,999,999`，清除修订 `3,000,000`。同时保留无缺口对照。
2. 保留正常别名前缀规则。仅在同项目、队列、任务、锚点，且更高修订的显式清除回执能证明缺失尾段全部为已核对无正文尝试时，允许以该投影结束旧行。不可把 `historyOnly` 或单独 `phase=cleared` 当作证明。若需扩展协议，传最小的、按原序号排列的缺口标识，不伪造助手行或挪用其他执行的正文。
3. 明确区分已保存内容与仅实时可见的片段：保留所有已验证回复；未保存片段不得变为可复制的最终答案或冒充历史。拒绝无证明缩短、改序、跨锚点、删去已保存回复及迟到回包。同步更新桥缓存与 DOM，不能只改标题。

**通过条件：** 清除后当前页立刻 `cleared`、`pending=false`，无需重挂；没有最终段、重试按钮、完成通知或新结果。切区、重挂、重启一致。保留 Z09 的缺口、旧证明和篡改负例。

### F20：正文版本不变时，允许权威暂停生效

**入口：** [执行桥](../src/bridge/execution.ts) `publishTask`、[任务投影](../src/bridge/taskProjection.ts)、[渲染器](../packages/chat-ui/legacy/main.js) `mergeTaskSnapshot`。当前同一 `viewRevision` 只合并用量，忽略后续队列阶段变化。

- 将正文修订、阶段依据和用量修订分开比较。建议以同一执行最后一次已接受的队列版本作为阶段依据；从已验证的原生快照取得，不能让实时普通补丁自行声明更高版本。需要透传时使用可选、经双方校验的展示元数据，不改变 Z10 清除专用修订。
- 同一正文修订、相同身份和别名，且更新的队列事实确认任务仍在等待并已暂停时，只更新阶段和 `pending`。保留原正文、图片令牌、工具卡、用量、折叠选择和滚动。明确继续后按真实新认领进入运行，不靠页面倒计时转换。
- 旧队列版本、重复补丁、迟到用量、旧 `session/init` 不得反向恢复交接。成功、失败、取消、清除等已确认终态不可被普通阶段更新覆盖。

**通过条件：** 延时认领失败、手动暂停和取消关闭后，队列与聊天均显示暂停，`pending=false`，无倒计时；原文和统计未丢失，确认继续前新增派发 0。人工继续期间再次到达的旧暂停不覆盖新执行。

### F21：坏待办文件不应永久阻止可信更新

**入口：** [会话读写](../src-tauri/src/storage/sessions.rs) `todos/save_todos`、[待办来源](../src-tauri/src/runtime/todos.rs) `observe_todos`、[区域恢复](../src-tauri/src/storage/recovery.rs)、[专项用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs)。当前读取可安全降级，但写入时读取旧文件的错误会一直中止新提交。

| 旧文件状态 | 只读打开 | 收到新的、已核实成功的 TodoWrite |
| --- | --- | --- |
| 无文件、有效同作用域、有效旧上下文 | 无文件或旧上下文不显示；同作用域恢复 | 正常创建、递增或按新上下文初始化 |
| 当前支持格式的内容损坏或摘要不匹配，且能确认是本会话管理的普通文件 | 不显示，不改写 | 在原区域写锁下复核当前认领和路径，只用本次过滤结果原子替换，不沿用损坏正文或未经验证的修订 |
| 未知未来格式、外来归属、可疑路径、权限或瞬时 I/O 错误 | 不展示，不修改队列 | 不覆盖未知或外来数据，不把读失败当作不存在；保留安全诊断，存储恢复后允许后续可信更新 |

1. 将缺失、可恢复内容损坏、格式不支持、身份冲突和 I/O 故障分开。不要用 `unwrap_or_default()` 吞掉所有错误。只读历史、切区和普通重挂不能创建、删除、隔离或修复文件。
2. 处理旧视图已见高修订的场景：恢复后的快照不能因修订从 1 开始而永久被丢弃，也不能允许旧高修订回包复活。建议为**待办展示**增加可验证的重建代次，或使用等价的持久单调版本；新代次只能由可信原生提交建立，不能通过重置整个聊天上下文解决。同步检查桥的 `todoRevision`、面板缓存和重挂恢复。
3. 继续要求可信主请求、完整参数匹配和成功工具结果。保留 100 项、单字段 500 个 Unicode 字符、路径和敏感内容过滤；有效空列表也是一次更新。不得修改 CC、队列版本、聊天、草稿、共享结果或 ACK。

**通过条件：** 有效快照 → 摘要损坏 → 只读打开为空且文件字节不变 → 下一次合法成功立即恢复 → 再更新及清空均生效。验证旧高修订迟到、上下文重置、会话切换、写失败、未知格式、外来文件与重启。待办存储失败不重复调用模型或工具。

<a id="checks"></a>
## 五、验证与交付

### 1. 把复现变成持久回归

- 每项保留修复前断言、正常对照、修复后同一断言；中间失败和最终通过日志分开保存。测试名称建议含 `z11_`、`z12_`、`z13_` 或浏览器标题 `Z12`、`Z13`。筛选命中 0 项不算通过。
- 原生用[受控 CLI](../tests/fixtures/runtime-cli.mjs)、真实文件边界和可控时钟。浏览器把注入点放进[桌面夹具](../tests/browser/executionDesktop.ts)，通过 [execution-process](../tests/browser/execution-process.spec.ts) 和 [chat-probe](../tests/browser/chat-probe.spec.mjs) 同时验证桌面宿主及共享渲染。不要修改生产逻辑来制造测试条件。
- 如增加展示字段，先扩展[新旧样例](../packages/chat-protocol/samples.json)，再同步[清单](../packages/chat-protocol/contract.json)、[TS 校验](../packages/chat-protocol/index.ts)、[Rust 校验](../src-tauri/src/protocol.rs)、[桥类型](../src/bridge/storage.ts)和[桌面宿主](../src/bridge/layoutHost.ts)。缺字段保留旧规则；未知展示版本安全降级；核心归属错误拒绝。不得向远程结果、ACK 或普通配置透传私有字段。

### 2. 联合故障矩阵

除 [R01～R20](chat-execution-task-flow-implementation.md#z07) 和[上轮五组交叉故障](chat-execution-task-flow-fixes-implementation.md#checks)外，新增以下组合：

| 组合 | 联合通过条件 |
| --- | --- |
| F12 × F13 × F14 | 父子来源冲突不消费主请求授权；合法图片受理后断流再取消仍要求核对，不重复计费 |
| F15 × F16 | 等待期关闭、取消及双区读写故障后，已提交检查点不回退，两区均可恢复，无旧票据复活 |
| F16 × F17 × F18 | 已提交步骤、后继待核对和页面读取失败交错；只显示当前核对对象，恢复观察不执行任务 |
| F17 × F19 × F20 | 断流、暂停、核对缺口再清除；当前页和重挂一致，旧回包不能复活交接或覆盖新执行 |
| F19 × F21 | 清除 CC 与待办文件损坏同时发生；独立待办可由新成功更新恢复，CC 始终已清除 |

### 3. 浏览器与样式

先在本地打开改前桌面任务行、队列核对按钮、恢复弹窗、历史缺口及独立待办面板作为参照。复用现有组件和主题，只补必要提示，不重排工具栏。只改逻辑时保留原外观。

Chromium / WebKit 各测实际聊天容器 320、760 px，浅色、深色，简中、繁中、英、日、韩、法、德。检查长文、55 行队列、悬停、键盘往返、Space、Enter、Esc、焦点归还、输入法合成、选区、草稿、授权弹窗、切区和重挂；记录 macOS WebKit 普通 Tab 与 Option+Tab 差异。检查图标名称、计时器不逐秒播报及支持环境的强制高对比。受测区域横向溢出不超过 1 px。记录实际操作、参照对象和截图，不能以构建通过替代。

### 4. 从 ZoneCode 根目录执行

以下是**实施后必须执行的检查**，不是本文的运行结果。先核对锁定依赖、浏览器和本地夹具，缺少时记录未测原因，不自动下载或连接真实服务。

```sh
npm run typecheck
npm test
CARGO_NET_OFFLINE=true npm run test:protocol
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets -- -D warnings
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets --features lifecycle-probe -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1
npm run build
npm run test:e2e -- closing.spec.ts execution.spec.ts execution-process.spec.ts fifo.spec.ts queue-batch.spec.ts shortcuts.spec.ts --workers=2
npm run test:e2e -- task-history.spec.ts conversations.spec.ts composer.spec.ts chat-probe.spec.mjs languages.spec.ts --workers=2
npm run test:e2e -- --workers=3
```

真实 CLI 仅在确认 `ZONECODE_TEST_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 指向已有隔离夹具，并核对每项 `#[ignore]` 说明后，执行以下十项白名单。禁止无筛选执行忽略集。

```sh
cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --ignored --test-threads=1 installed_three_step_projection installed_no_progress_budget installed_cc_paid_call_never_repeats installed_workflow_and_compaction installed_toolbar installed_relay_failures installed_read_image installed_image_server installed_responses_cache installed_conversation_handoff
```

### 5. 结果门槛与归档

上轮基线为 Rust 库 256、应用 6、默认忽略 30、隔离 CLI 10、浏览器 372。新增测试后按场景核对，不用总数替代覆盖。专项与全量有重叠，不重复统计。

| 固定样本 | 必验指标 |
| --- | --- |
| 三步投影 | 提交 1、用户帧 4、模型 HTTP 9、Read 1、建流 1、更新 3、整项结果 1；最终仅 `3` |
| 第二步无进展 | 用户帧 6、模型 HTTP 8、整项结果 0，额外尝试最多 3 次；重连或关窗故障不重置额度 |
| 图片受理后未确认 | 受理 1 次，核对期间额外模型和图片请求均为 0，仅 `Unknown` 通知 |
| 流式压力 | 55 行队列、1,000 个正文增量、50 对工具事件；最多 3 个补丁、累计小于 100,000 字节，终态前数据齐全；正常观察窗额外 `load_area`、队列版本、输入帧增量均为 0 |

- 验收报告写入 `docs/verification/chat-execution-task-flow-followup.md`，截图放同名目录，临时日志放 `tests/.data/chat-execution-task-flow/`，按任务、用例及轮次命名。报告逐项记录平台版本、故障点、预期与实测、失败复测、未测项、兼容和回退结论。
- 分别统计用户帧、控制请求、控制应答、只读查询、模型 HTTP、图片受理、授权消费、队列版本、整项结果和通知。原生以管道刷新点及本地服务计数为准，浏览器不推算真实 HTTP；未接入计数写“未测”，不填 0。

<a id="rollback"></a>
## 六、发布限制与回退

- F12、F13 未完成验证或反证，以及任何仍可能误收费、越权、误结算、丢草稿、跨会话串写、无法核对的路径，均阻止发布。测试通过不是安装或发布授权。
- 回退前暂停相关队列并撤销未认领票据；保留原认领、待核对要求、关闭令牌、提交回执、历史证明、聊天和草稿。先停用有问题的展示或自动续推，保留能读新格式、阻止未决重发和验证授权的原生层。
- 不直接降级至拒绝 `displayBatch` 的旧严格读者，不删除坏文件试探，不批量补签历史，不通过清空队列或再次执行来验证恢复。其他平台、CLI 版本、系统读屏器和安装包未实测时单列，不扩大验收结论。

<a id="tasks"></a>
## 七、供后续建流使用的任务摘要

仅在明确要求实施时，按下表顺序创建三项任务。`F12～F21` 为问题编号，不是任务 ID；不重复建立或回写 Z01～Z10。

| taskId | 标题 | 交付要求 |
| --- | --- | --- |
| `Z11` | 工具授权、父子请求归属与副作用防重 | 依赖 Z10。先验证 F12、F13，保护图片回调来源、唯一请求归属及单次授权，保留旧 SDK 合法兼容。修复 F14 断流后取消误结算。以普通、旧逐行、CC 三类任务验证已受理副作用不重发、关窗重启不误报，归档反例、正常对照及回环计数。 |
| `Z12` | 取消关窗、续推容错与断流恢复 | 依赖 Z11。修复 F15～F18：两区取消关闭故障均可恢复；已提交检查点只发布一次，后继故障独立处理；后继待核对可达；可靠终态刷新失败可只读恢复输入。验证存储故障、旧回包、切区换代、重试额度、草稿和授权，禁止自动重发。 |
| `Z13` | 清除与暂停展示、待办恢复及联合回归 | 依赖 Z11、Z12。修复 F19～F21：有证明的尾部缺口不阻止清除，权威暂停可更新同版正文的阶段，损坏待办可由新可信提交恢复。同步原生、TS、共享协议和桌面，复跑 R01～R20、前后两轮交叉故障、类型构建、离线 Rust、两组严格 Clippy、双浏览器矩阵和隔离 CLI 白名单，归档报告、截图、失败复测、未测项与回退结论。 |
