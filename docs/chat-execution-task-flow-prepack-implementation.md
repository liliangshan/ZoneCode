# ZoneCode 聊天执行与任务队列打包前修复实施方案（Z14～Z16）

**本地任务流：Z14 `completed` → Z15 `completed` → Z16 `completed`。本机试用包构建前回归通过，未打包。** [实施记录](verification/chat-execution-task-flow-prepack.md) 2026-12-17 打包前复查在隔离环境复现 11 个问题。先阻止授权误用和请求误归属，再让队列故障可以在原项目内恢复，最后核对聊天、历史与待办的一致性。本文是实施计划，不是修复后的验收报告。

[问题与证据](#issues) · [Z14 授权与请求归属](#z14) · [Z15 关窗与队列恢复](#z15) · [Z16 展示与待办](#z16) · [联合回归](#checks) · [试用包放行与回退](#release) · [建流摘要](#tasks)

接续 [Z11～Z13 实施方案](chat-execution-task-flow-followup-implementation.md)和 [Z13 验收基线](verification/chat-execution-task-flow-followup.md#z13)。本轮不重开旧任务，不用上轮通过数替代新增反例。

<a id="issues"></a>
## 一、问题与修复前证据

| 编号 | 复查时触发条件与实测 | 影响 | 任务 |
| --- | --- | --- | --- |
| F22 | 同一执行内两轮图片调用参数相同、ID 不同。前次已消费，迟到的无 ID 回调被接受，当前精确 ID 反而被拒 | 可能误用付费授权 | Z14 |
| F23 | 父 Agent 与子 Read 复用调用 ID。子响应尾帧尚未写完时提交结果，回环请求归属为 `[Main, Child, Main]`，HTTP 3 次 | 子续轮被当作主请求 | Z14 |
| F24 | 关闭确认期间收到合法图片许可请求，取消关闭后仍为 `Running`，无等待项、无控制应答、图片受理 0 | CLI 等待不可见的决定 | Z14 |
| F25 | 取消关闭已替换项目文件，目录同步和补同步均失败。磁盘关闭标记已清，原令牌重试报 `StaleRevision`，内存仍处于关闭中 | 项目无法恢复操作 | Z15 |
| F26 | 普通队列手动继续，后继认领落盘后中断。队首 `dispatching/claimed`，运行时 `Idle`，无故障和恢复目标 | 队列停在未写入的认领上 | Z15 |
| F27 | 原结算与兜底核对连续替换失败。磁盘仍为 `running`，运行时禁发但不报故障，重试没有换代 | 无需关项目的恢复路径缺失 | Z15 |
| F28 | 核对已保存，后续操作报错。回读为手动暂停，但输入不可用，“继续”“清除并新建”均不可用 | 旧执行阻断未解除 | Z15 |
| F29 | E2 核对后继续，E3 已保存，再清除。当前页仍为 `paused`、3 个别名并保留 E2 临时内容；重挂后为 `cleared`、2 个别名 | 已核对的中间缺口阻止清除 | Z16 |
| F30 | 主区清除后释放会话，再从并行区打开。切换成功，但此前已清除的回复阶段为空 | 历史展示随查看区域改变 | Z16 |
| F31 | E1 交接终态已到，首次读失败，E2 已待核对且无正文。核对前、保留步骤后聊天均为 `betweenSteps`、`pending=true` | 聊天与队列状态矛盾 | Z16 |
| F32 | 可信 TodoWrite 先收到顶层 `tool_result`，再收到相同 `user` 聚合结果；两次读取均无待办 | 合法更新被去重后丢失 | Z16 |

### 证据边界

- 临时复查目录：`tests/.data/chat-execution-task-flow/prepack-gnn8Wa1Q/`。`check-1.log` 是副本缺打包资源导致的编译失败；`check-2.log` 是早期子集。以 `check-3.log`（原生 8 个新增反例失败、8 个既有对照通过）和 `check-browser.log`（Chromium、WebKit 各 3 个反例失败、1 个对照通过）为基线。两个引擎的同一场景只计一个问题。
- F22 验证的是授权消费顺序，不代表发生了真实扣费。F23 使用本机中继和受控回环服务。F25 使用测试专用同步故障点，F26 使用 `Cut::Claimed`。F28、F29、F31 使用模拟 IPC 驱动实际桌面页面，尚需与原生快照逐字段核对。
- 临时文件可能被清理。先把有用的反例迁入正式套件，固定故障点、输入顺序、错误断言和正常对照，记录修复前结果，再修改生产代码。不得让正式测试依赖临时副本、机器绝对路径或固定 PID。

### 共同约束

1. 只改 ZoneCode。用临时项目、独立数据根、受控 CLI 和本机回环服务；不读真实用户历史，不连生产中控，不启用远程注册或派发，不调用收费服务。不得静默切换模型、通道或凭据。
2. 区分模型请求、CLI 物理执行、持久提交、后继调度和页面观察。`queue.json` 与原生已验证回执决定处置；界面文案、单独的 `idle`、队首消失或版本增加都不能证明成功。
3. 恢复只核实原决定。禁止自动重放模型、图片、工具、授权、核对或提交。原本已获用户确认且尚未执行的正常推进保持一次；不确定是否已认领或产生副作用时先暂停核对。
4. 凭据只使用安全存储。日志和验收材料仅保留脱敏状态、计数、相对源码路径及合成样例，不收集原始工具参数、凭据、附件内容、私有推理或真实目录。一次故障只提示一次。

<a id="z14"></a>
## 二、Z14｜图片授权与父子请求交接

**前置：Z13。交付：** F22～F24 的原生修复、正式正反例、授权消费与回环请求计数。

### F22：无 ID 的兼容匹配必须覆盖尚可能迟到的旧调用

**入口：** [图片 MCP](../src-tauri/src/runtime/image_mcp.rs) `owns_callback / invoke_image_tool`、[流内授权](../src-tauri/src/runtime/stream.rs) `bind_calls / consume_image_call`、[请求追踪](../src-tauri/src/runtime/presentation.rs)。

1. 分开保存“当前可消费授权”和“旧调用产生的歧义”。切换模型请求可以撤销旧授权，不能同时忘记足以混淆无 ID 回调的历史。歧义记录只需工具、规范化参数摘要和必要身份，不持久化原始参数。
2. 带调用 ID 时精确核验当前主请求、项目、区域、会话、代次、执行、工具、参数和许可。显式冲突或非法类型必须拒绝，不能降级为缺省。无调用 ID 时，先按所有可验证来源缩小范围，只有能唯一指向当前有效调用才兼容；不得先剔除已消费或已退休的旧候选再判断唯一。
3. 核查同一 CLI 进程跨执行迟到的情况。若回调缺少足以区分执行的身份，保护范围不能只靠换 `Stream` 重置。历史记录达到容量上限时，对无法证明唯一的无 ID 请求拒绝处理，不能通过淘汰记录恢复歧义授权。

**验收：** 在[授权单测](../src-tauri/src/runtime/tests/image_mcp.rs)和[真实控制管道夹具](../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)分别跑生成、编辑、受限与全权。A 已消费、B 同参不同 ID：迟到裸回调消费 0、图片新增 0；精确 B 恰好成功一次，重放新增 0。另测 A 未消费已退休、同轮重复参数、不同参数、唯一旧 SDK 回调、错误来源及撤回许可。不能为验证授权额外请求模型。

### F23：子响应对 SDK 可见前登记待交付归属

**入口：** [中继](../src-tauri/src/runtime/relay.rs) `dispatch / Child::accepts`、[CLI 转换](../src-tauri/src/providers/cli.rs) `relay_checked / accepts_cli`。当前 `Completed` 早于尾帧写出，而子续轮候选在写完后才登记。

1. 在已验证完整模型响应、尚未把工具帧交给 SDK 时，于原槽位锁内登记子请求的待交付候选。绑定执行、父调用、所属主请求、子模型请求和结果 ID 集合。待交付候选参与冲突判断，但不等于已获转发资格。
2. 主、子候选在同一次判定中只读匹配，确认唯一后才消费。若与待交付子候选冲突，不得退回主请求。对唯一早到的合法子结果，等交付确认后重新核验或按现有受控失败路径处理；不能在持锁状态等待网络或管道。
3. 写完仅确认本次登记；写失败、父轮已换、取消或换代只撤销原登记，不得复活旧子候选或删除新授权。已有副作用且无法确认时沿用原生核对。保留不同 ID 的正常父续轮，不用全局串行化规避竞态。

**验收：** 在[归属夹具](../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs)用单字节管道固定 `content_block_stop` 已到、`message_stop` 未到的顺序。冲突路径 HTTP 恰为 2、归属仅 `[Main, Child]`，没有第三次转发；正常序列为 `[Main, Child, Child, Main]`。再测两子冲突、不同 ID 的父先完成、断流和迟到尾帧，不能多消费授权。

### F24：关闭期间的合法权限请求必须得到明确处置

**入口：** [控制处理](../src-tauri/src/runtime/stream/controls.rs) `receive_control / may_write_control / control_written`、[进程入口](../src-tauri/src/runtime/process.rs) `apply`、[关闭流程](../src-tauri/src/runtime/closing.rs)。

- 将“来源属于当前执行”和“此刻允许产生副作用”分开。外来或过期控制仍不得占用合法请求 ID。关闭中不得放行图片调用，不得直接删除 `flow_closing` 防护。
- 优先复用现有明确拒绝应答：合法请求遇到关闭限制时，按原执行和请求 ID 登记一次拒绝，确认控制帧实际写出；写失败进入可见故障。若采用暂存方案，取消关闭后只恢复仍有效的原请求，重新等待用户决定。两种方案不能同时应答和弹窗。
- 覆盖许可先到、关闭先到、许可已入写队列、撤回、确认关闭、取消退出及换代。已经结束的请求不得在重挂时重新弹出。

**验收：** 取消后不存在“仍在运行、无等待项、无应答且无故障入口”的路径。关闭阶段新增图片受理和授权消费为 0；合法请求只有一次明确处置，未授权时无允许应答。保留 Z11 的外来许可、旧请求与正常许可对照。

<a id="z15"></a>
## 三、Z15｜关闭令牌、队列恢复与人工核对

**前置：Z14。交付：** F25～F28 的原生恢复、核对回执、桌面解锁及故障矩阵。每次失败都要回答两个问题：磁盘上最后确定的状态是什么，用户下一步能安全做什么。

### F25：区分未替换、替换已可见与持久化已确认

**入口：** [原子替换](../src-tauri/src/storage/atomic.rs) `finish / sync_dir`、[项目标记](../src-tauri/src/storage/closing.rs) `write_lifecycle / finish_gate`、[运行时关窗](../src-tauri/src/runtime/closing.rs) `Registry::cancel / resolve_exit / retry_exit`。

| 重试时的证据 | 允许动作 |
| --- | --- |
| 原项目仍打开，磁盘保留完全相同的关闭意图 | 保留原令牌，按原取消决定重试。 |
| 本次取消曾返回持久化不确定，磁盘与本次预期的取消后项目记录完全一致 | 在项目写锁内复核并补同步目录，不重复替换；确认后仅完成一次内存解除与双区恢复。 |
| 读取或同步仍失败 | 保留原决定及明确重试入口，禁止派发，不提前宣布取消成功。 |
| 新令牌、不同项目状态、不同内容，或没有本次取消证据 | 拒绝旧操作，不以 `closing == None` 直接判成功，不覆盖其他决定。 |

在原关闭计划内保存最小的取消进度和预期记录依据，不向前端开放伪造该依据的入口。维持注册表、区域锁和项目写锁现有顺序。应用退出批次只重试未完成项目；冷启动没有内存证据时按磁盘恢复规则处理，不重放关窗决定。

**验收：** 在[存储故障夹具](../src-tauri/src/storage/tests.rs)新增独立双同步失败及替换后回读失败点，保留原 `Directory` 单次语义。用[双区恢复用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)验证：原令牌恢复一次，重复点击不能再次推进；两区均解除关闭限制或有独立故障入口，手动暂停不丢、旧票据唤醒新增 0 帧。覆盖关闭、归档、移除的取消及多项目退出撤销。

### F26：普通继续与核对后的推进也要保留恢复身份

**入口：** [队列操作](../src-tauri/src/runtime/queue.rs) `apply_queue_change / advance / advance_successor / dispatch`、[恢复目标](../src-tauri/src/runtime/flow_delay.rs) `Recovery / restore_hold`。

1. 将用户决定是否已提交与后继是否已派发分开。对于 `RetryStep`、保持暂停的 `Review`、空队列等无需推进的处置，成功保存后不要再为一次必然无效的 `advance` 引入读取错误。
2. 对需要推进的普通 `Resume`、允许继续的 `Review` 及相同的队首释放路径，使用已提交队列和预分配执行 ID 构造精确恢复目标，复用 Z12 的后继复核机制。核查共享租约、编辑释放和旧逐行路径；不要绕过专用 `ResumeFlow`、命令或图片投递限制。
3. 失败后只核对原目标。未认领且队列、版本、提交、修订及内容一致时恢复手动暂停；本次认领已可见但写出不明时保留同一执行并转 `unknown`。若存储仍不可用，保留目标并显示运行时重试。新队首、另一执行或更新版本不得被旧恢复覆盖。

**验收：** 在[结算用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)分别注入解除暂停后读失败、认领替换前失败、替换后目录同步失败、`Cut::Claimed` 及恢复再失败。恢复用户帧 +0；只有已核实未认领且用户再次明确继续才 +1。已认领不能普通继续；正常队尾不漏发、不插队，重复点击无效。

### F27：结算和兜底写入都失败时允许原地恢复

**入口：** [队列结算](../src-tauri/src/runtime/queue.rs) `settle_driver / finish_turn`、[进程故障与重试](../src-tauri/src/runtime/mod.rs) `fail / ensure`、[持久结算](../src-tauri/src/storage/closing.rs) `settle_head`。

- 两次写入均未得到可靠回执时，保留原项目、区域、队列、代次、任务、提交、执行与认领修订。该目标代表“待核实的原执行”，不是等待派发的后继，不能套用只接受 `claimed` 的等待项逻辑。
- 原流只结束一次，不提升最终段，不递归结算。将运行时置为可重试的明确故障；检查 `current`、`driver`、进程清理与 `ensure` 的重试条件，既不能卡在 `Idle + execution_ready=false`，也不能放行仍有活动写入的执行。
- 用户重试先读盘：已有同执行持久结果或已退休尝试则沿用，已有核对则保留；仍为原认领且没有可靠结果时只写核对暂停。无法核实则保留故障，不能重写聊天、追加第二份结果、启动队尾或重复发共享回执。

**验收：** 同时保留 `z08_both_writes_fail_then_close_only_holds` 和**不关窗直接重试**的新用例。覆盖普通、旧逐行、CC、共享任务及重复终态。未持久确认时完成通知 0；成功保存核对后按开关最多一次 `Unknown`。再失败仍可重试；恢复不消耗续推额度、不多发 stdin、模型或图片请求，ACK 只影响匹配回执。

### F28：核对已提交但回包失败时，只解除原执行的阻断

**入口：** [桌面命令](../src-tauri/src/workspace/execution.rs) `change_queue`、[区域回读](../src-tauri/src/storage/recovery/history.rs)、[执行桥](../src/bridge/execution.ts) `change / refresh / applySnapshot / owner / update`。

1. 优先让原生返回明确的操作处置，后继故障单独报告。即使响应丢失，也必须能通过只读回查确认本次 `review` 或 `retryStep`，不得自动再提交一次核对。
2. 发起操作时冻结挂载、项目、区域、队列、代次、任务、执行、操作类型和原版本。若现有视图不足，增加最小只读确认信息。普通核对核实对应 `reviewed` 结果；保留步骤核实对应已退休尝试、原步骤和暂停处置，区分有正文与无正文，不要求每次都存在 `reviewGap`。不外发完整 `submissions`。
3. 证据一致后只退休匹配的 `nativeHold`，忽略该执行迟到的旧 `unknown`。新队首核对、进程故障、提交不明、断订阅和读失败各自保留。证据缺失时沿用有界只读重试及手动重读，不能通过 `catch` 直接解锁。

**验收：** 在[桌面夹具](../tests/browser/executionDesktop.ts)固定“落盘后报错”与“落盘前失败”两类。前者与正常对照均为一次 `change_queue`，健康进程回读后 `cliInput=1`、可继续、可清除；后者保留原核对入口。测旧回包、重复点击、切区、换代、草稿和新授权；无自动应答或重发。

<a id="z16"></a>
## 四、Z16｜历史缺口、阶段同步、待办与联合验收

**前置：Z14、Z15。交付：** F29～F32 的原生、协议、桥及渲染修复；完成联合回归并给出试用包放行结论。

### F29：按原序号验证中间缺口，不放宽普通别名前缀

**入口：** [清除投影](../src-tauri/src/runtime/presentation/task.rs) `record_clear / reviewed_tail / TaskDelta::verify`、[缺口验证](../src-tauri/src/runtime/workflow.rs) `reviewed_gap`、[历史重建](../src-tauri/src/storage/recovery/history.rs)、[任务合并](../src/bridge/taskProjection.ts) `acceptsTask` 与[渲染器](../packages/chat-ui/legacy/main.js) `verifiedClear / mergeTaskSnapshot`。

- 固定样例：E1 已保存；E2 有实时过程但追加失败，人工核对保留步骤；明确继续到 E3，正文已保存并暂停。旧页面 `[E1,E2,E3]`、修订 `3,999,999`；清除回执对应第三轮，持久别名 `[E1,E3]`、清除修订 `4,000,000`。现有 `clearTail` 只能解释末尾，不能把 E2 当成 E3 之后的缺口。
- 仅对同项目、同会话队列、同任务、同锚点且更高修订的显式清除，按完整有序尝试检查每个缺口。可新增可选、带版本的 `clearGaps`，只传已核实的原序号与执行 ID，必要时带结构化展示起始序号；兼容旧 `clearTail`，不接受两套冲突证明。字段名为建议，不是现有协议。
- 原生必须确认缺口确属当次人工核对、没有聊天事件或结果。以冻结聊天前缀和唯一提交记录核验，不为缺口造助手行。桥和渲染器按序对齐，考虑 `displayStartTurn`、已重挂而不含缺口的旧视图及多个不连续缺口。只能移除被证明缺失的实时片段，保留所有已验证正文的内容、归属和顺序。不得仅比较 ID 集合、标题或总长度。
- 验证 Z13 尾缺口、无缺口、已保存 E2、混合缺口、错序、重复、篡改、跨锚点、旧清除、缺少已存正文和迟到补丁。遇到证据不足保留安全旧视图，不能把临时内容变成最终答案。

**验收：** 无需重挂即可 `cleared`、`pending=false`，只显示 E1、E3；无 E2 临时片段、最终复制按钮、倒计时、额外结果或完成通知。桥缓存、DOM、切区、冷重启和[历史详情](../src-tauri/src/storage/task_history/detail.rs)的证据要求一致。

### F30：区分历史提交区域与当前查看区域

**入口：** [会话选择](../src-tauri/src/storage/conversations.rs) `choose_conversation`、[区域恢复](../src-tauri/src/storage/recovery.rs) `Results::read / view`、`reviewed_tail` 与历史重建。

- 会话可在空闲且原区域已释放时由另一区打开。已退休记录按原项目、稳定会话队列、原始提交区域及锚点验证；当前区域只决定谁有权查看该会话。先核实会话索引及唯一归属，再验证原始记录内部各项身份一致。不能简单移除所有 `chatArea` 检查，也不改写旧回执或批量补签历史。
- 单独核查普通结果、带缺口的清除、多轮与旧记录。仍在执行、队列非空、待发共享回执未清、会话被占用或项目不符时保持原有限制。历史读取不得产生执行、停止、授权或核对权限。

**验收：** 主区清除 → 切到新会话 → 并行区打开原会话，反向再测。阶段、回复顺序、别名和已验证缺口不变，读操作不写原队列或聊天，重启后仍为已清除。外来队列、伪造区域及旧订阅不得取得控制权。

### F31：同版交接可转为后继核对及核对后暂停

**入口：** [原生后继关联](../src-tauri/src/storage/recovery/history.rs) `bind_review`、[执行桥](../src/bridge/execution.ts) `checkpoint / publishTask / applySnapshot`、[历史投影](../src/bridge/taskProjection.ts)及 `mergeTaskSnapshot`。

| 旧阶段 → 新阶段 | 必需事实 | 页面结果 |
| --- | --- | --- |
| `betweenSteps → review` | 更新的已暂停队列，E2 为该任务当前 `unknown` 队首；已验证的 `reviewSuccessor` 把已退休 E1 与 E2 关联 | 结束交接，只有 E2 核对入口，`pending=false`。 |
| `review → paused` | 更高版本确认用户核对的是这个 E2、已保留步骤、当前等待且无认领；以 F28 的处置证据关联 E1 和 E2 | 显示暂停，`pending=false`，无倒计时，明确继续前不派发。 |
| `betweenSteps → paused` | 原 Z13 的同轮等待队首及更新的暂停版本 | 保持原行为，不要求额外缺口。 |
| 已暂停或已核对 → 新执行 | 真实新认领和相符的新执行身份 | 仅跟随一次，旧暂停或核对不覆盖新执行。 |

正文、阶段和用量分开比较。E2 无助手行时不能要求 E1 的正文轮次等于 E2 的 `displayTurn`，也不能直接忽略轮次。由原生提供最小关联依据，桌面先接受队列事实再合并阶段。不得仅让普通补丁自报更大版本。已确认的成功、失败、取消、清除不被同版阶段覆盖。

**验收：** 同时测 E1 终态已收到和已丢失、首次读失败和正常回读。核对前后分别断言 `['review', false]`、`['paused', false]`，不能只测按钮。保留正文、图片令牌、工具卡、用量、折叠、焦点和滚动；迟到包、旧 `session/init`、错误代次及无证明的高版本均不反转状态。

### F32：按已解析的工具结果观察待办

**入口：** [进程分发](../src-tauri/src/runtime/process.rs) `Instance::apply`、[流解析](../src-tauri/src/runtime/stream.rs) `ingest / block / observe_view`、[待办提交](../src-tauri/src/runtime/todos.rs) `observe_todos`、[会话存储](../src-tauri/src/storage/sessions.rs)及[待办文件判别](../src-tauri/src/storage/sessions/todo_file.rs)。

1. 在去重消费前拒绝错误执行和子来源，尤其是顶层 `tool_result`，防止外来结果抢占合法调用 ID。对受支持的合法外层消息，按本帧解析新增的 `Output::ToolResult` 区间统一触发待办观察，不依赖 `event.type === 'user'`。不要顺带扩大文件修改或图片授权范围。
2. 保留主请求、完整参数、调用、分段、成功标记、当前认领及上下文校验。独立结果、聚合结果及两种先后顺序只提交一次；重复、失败、畸形、半包、外来、已撤销或子请求结果不得保存。存储失败不重放工具，下一次新的可信成功仍可恢复。
3. 保留 Z13 的重建代次、同代修订递增、空列表、100 项与每字段 500 个 Unicode 字符限制、敏感内容过滤和 `TodoSkipped` 连续序号。未知格式、错误归属、可疑路径及瞬时 I/O 失败不得被当作可覆盖的损坏文件。

**验收：** 在[原生投影用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs)及[重建用例](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs)验证独立结果当帧即显示且落盘，后续聚合不增修订；损坏文件只读不变，新成功恢复一次。队列版本、聊天、草稿、CC 步骤、共享结果、ACK、用户帧及额外服务请求均无变化。

<a id="checks"></a>
## 五、联合回归与交付

### 1. 把临时反例变成正式回归

- 原生保留八项场景：`prepack_identical_image_grants_across_requests`、`prepack_child_tail_same_id`、`prepack_close_permission`、`prepack_gate_late_sync_failure`、`prepack_resume_after_claim`、`prepack_two_failed_writes_without_reopening`、`prepack_cleared_history_other_area`、`prepack_standalone_todo_result`。迁入后使用对应的 `z14_ / z15_ / z16_` 前缀并保留正常对照。F30 正常迁移若被拒应判失败，不能提前返回算通过。
- 桌面用[执行过程](../tests/browser/execution-process.spec.ts)、[关闭](../tests/browser/closing.spec.ts)、[会话](../tests/browser/conversations.spec.ts)和[共享探针](../tests/browser/chat-probe.spec.mjs)覆盖 F28、F29、F31。用真实按钮、订阅及快照顺序复现，不直接改 DOM。F28 正常和异常各一组，F29 比较清除当下与重挂结果，F31 逐阶段断言。
- 新增可选展示字段时，先写[协议正反样例](../packages/chat-protocol/samples.json)，同步[清单](../packages/chat-protocol/contract.json)、[TS 校验](../packages/chat-protocol/index.ts)、[Rust 校验](../src-tauri/src/protocol.rs)、[桥类型](../src/bridge/storage.ts)、[桌面宿主](../src/bridge/layoutHost.ts)及渲染器。旧字段缺省沿用原规则，未知可选证据不授予新能力；核心身份冲突直接拒绝。不得向共享结果、ACK 或普通配置透传本地证据。

### 2. 交叉故障与界面验收

复跑 [R01～R20](chat-execution-task-flow-implementation.md#z07)、[第一轮五组交叉故障](chat-execution-task-flow-fixes-implementation.md#checks)和[第二轮五组交叉故障](chat-execution-task-flow-followup-implementation.md#checks)，再增加以下六组。每组记录事件顺序、原生持久状态、前端状态和副作用计数。

| 组合 | 必须满足 |
| --- | --- |
| F22 × F23 × F24 | 父子尾帧交错和同参迟到均不消费新图片授权；关窗期间不出现不可见等待。 |
| F24 × F25 | 权限待决时取消关闭，替换后同步再失败；重试后原许可仅有一次明确处置，两个区域均可操作或重试。 |
| F26 × F27 | 原结算双写失败、恢复核对后再遇后继认领异常；分别绑定各自执行，原结果不重写、队尾不重发。 |
| F26 × F28 × F31 | 核对已保存，推进或回读失败；只解除原阻断，当前队首决定按钮和阶段，不能误解锁新故障。 |
| F29 × F30 × F31 | 无正文核对后继续、再暂停和清除，换区查看并冷重启；已存回复不丢、临时片段不复活。 |
| F29 × F32 | 清除有缺口的任务，同时以独立成功结果恢复待办；两份状态各自更新，重挂无重复写入。 |

先在本地浏览器打开改前的队列核对行、任务折叠区、恢复弹窗、独立待办和诊断行作参照。复用现有组件和样式，只改逻辑时不改外观。Chromium、WebKit 各验实际聊天容器 320 / 760 px、浅色 / 深色、简中 / 繁中 / 英 / 日 / 韩 / 法 / 德，每引擎 28 组。检查长文本、55 行队列、悬停、展开、Tab 往返、Space、Enter、Esc、焦点归还、选区、输入法合成、草稿、授权、切区、重挂。记录 WebKit 普通 Tab 与 Option+Tab 差异、可访问名称、倒计时不逐秒播报及支持环境的强制高对比。横向溢出 ≤1 px，留存参照对象、实际结果及截图。

### 3. 执行顺序与最低门槛

下列为**实施后待执行**的检查。从 ZoneCode 根目录按顺序运行；先核实锁文件、已有本地依赖和隔离夹具。筛选为 0、跳过或缺少前置条件均不能写作通过。

| 顺序 | 检查 |
| --- | --- |
| 1 | 对每项先跑修复前断言和正常对照，再复跑相同用例。原生可用 `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --test-threads=1 z14_ z15_ z16_`；浏览器可用 `npm run test:e2e -- --grep 'Z14\|Z15\|Z16' --workers=2`。逐项核对命中名称。 |
| 2 | `npm run typecheck`、`npm test`、`CARGO_NET_OFFLINE=true npm run test:protocol`、`npm run build`。 |
| 3 | `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`；`cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets -- -D warnings`；`cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets --features lifecycle-probe -- -D warnings`。 |
| 4 | `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1`。单列默认忽略项和新增测试。 |
| 5 | `npm run test:e2e -- closing.spec.ts execution.spec.ts execution-process.spec.ts fifo.spec.ts queue-batch.spec.ts shortcuts.spec.ts --workers=2`；`npm run test:e2e -- task-history.spec.ts conversations.spec.ts composer.spec.ts chat-probe.spec.mjs languages.spec.ts system.spec.ts --workers=2`；最终 `npm run test:e2e -- --workers=3`。不同轮次分别指定输出目录。 |
| 6 | 按[隔离 CLI 白名单](chat-execution-task-flow-followup-implementation.md#checks)核实 `ZONECODE_TEST_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 的路径、大小和摘要，逐项核对忽略说明及名单，精确命中原十项后单线程离线运行。禁止不带筛选运行忽略集、替换 CLI 或连接真实服务。 |

上轮参考：前端单测 19，协议两端各 7，Rust 库 286、应用 6、默认忽略 30，浏览器 412，隔离 CLI 10。按场景对比增减，专项不重复累计。保持以下固定样本：

- 三步工作流：提交 1、用户帧 4、模型 HTTP 9、Read 1、建流 1、更新 3、整项结果 1，最终仅 `3`。
- 第二步无进展：用户帧 6、模型 HTTP 8、整项结果 0，额外尝试最多 3 次；重读、重试进程及关窗不能重置额度。
- 图片已受理但结果未确认：受理 1，核对期间额外模型和图片请求 0，通知开启时仅一次 `Unknown`。
- 55 行队列、1,000 个正文增量、50 对工具事件：终态前展示完整，补丁 ≤3、总量 <100,000 字节；正常观察窗口额外 `load_area`、队列版本和用户帧增量均为 0。

### 4. 归档要求

验收报告写入 `docs/verification/chat-execution-task-flow-prepack.md`，截图放同名目录，临时日志放 `tests/.data/chat-execution-task-flow/`，以任务和轮次命名。每项列平台版本、触发条件、预期、修复前实测、修复后同一断言、负对照、失败复测及未测限制。分别记录用户帧、控制请求与应答、只读查询、模型 HTTP、授权消费、图片受理、队列版本、结果、通知与共享 ACK。未接入计数写“未测”，不填 0。报告引用正式测试，不依赖临时副本仍存在。

<a id="release"></a>
## 六、试用包放行与回退

**放行判断：** F22～F32 全部通过正式回归，原有场景无退化，授权与重发计数符合预期，两区恢复有明确入口，当前页与重挂一致，必测项有记录，才可给出“可打本机试用包”。有误授权、重复受理、认领悬空、无法核对、丢草稿、跨会话串写或关键检查未测时，列明阻断项，暂停打包。

- 本文不自动执行打包。后续获准且满足放行条件时，按 [DISTRIBUTION.md](../DISTRIBUTION.md) 核对候选源码、锁文件、版本、第三方声明、工具链、架构及签名配置；先通过 `python3 -I scripts/notices.py --check`，再执行 `npm run package:test`，检查构建与审计均成功。交付实际包路径、版本、架构、摘要、签名及未公证等限制，不将开发探针或旧包冒充本次产物。不自动安装、替换扩展、推送或发布。
- 回退前暂停受影响队列，撤销未消费授权和未认领票据。保留有效关闭令牌、原认领、已核对尝试、提交及共享回执、历史、草稿、待办快照和计数文件。优先停用有歧义的兼容入口或自动推进，保留只读核验、手动恢复和新格式读取能力。不得清空队列、删除坏文件、批量补签或再次执行任务来验证恢复。

<a id="tasks"></a>
## 七、供后续建流使用的任务摘要

仅在明确要求实施时按表顺序建流。`Z14`、`Z15`、`Z16` 是任务 ID；`F22～F32` 是问题编号。每项完成后更新本方案状态及对应验收记录，不重复创建或回写 Z01～Z13。

| taskId | 标题 | 交付要求 |
| --- | --- | --- |
| `Z14` | 图片授权、父子请求交接与关窗许可 | 依赖 Z13。修复 F22～F24：跨轮无 ID 图片回调只允许可证明的唯一匹配；工具帧可见前登记子请求归属，拦截尾帧交错下的歧义转发；合法关窗许可明确处置，禁止隐形等待和自动放行。通过原生管道、受控尾帧与回环计数验证正反例，归档结果。 |
| `Z15` | 关闭令牌、队列故障与人工核对恢复 | 依赖 Z14。修复 F25～F28：取消关闭替换后同步不确定可按原决定恢复；普通继续与核对后推进保留原认领证据；结算及兜底双写失败可在原项目重试；核对落盘后回包失败只解除对应阻断。原生与双浏览器验证双区、退出、重复操作、换代、通知、共享 ACK 与恢复不重发，归档结果。 |
| `Z16` | 清除缺口、跨区历史、阶段与待办联合验收 | 依赖 Z14、Z15。修复 F29～F32：仅按有序核对证据处理中间缺口；会话跨区查看保留历史处置；同版正文按可信后继事实同步核对和暂停；独立与聚合 TodoWrite 结果只提交一次。同步原生、协议、桥和渲染器。复跑 R01～R20、前两轮十组和本轮六组交叉故障、类型与构建、离线 Rust、两套严格 Clippy、双浏览器七语言矩阵和十项隔离 CLI 白名单。归档证据、限制、回退及试用包放行结论。 |
