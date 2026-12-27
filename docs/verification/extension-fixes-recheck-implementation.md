# ZoneCode 扩展修补复查实施验收（Z54～Z69）

[实施方案与约束](../extension-fixes-recheck-implementation.md#rules) · [任务清单](../extension-fixes-recheck-implementation.md#tasks) · [原复查与评审批注](../extension-fixes-recheck.md) · [上一轮验收](extension-fixes-gap-implementation.md#z53)

本文按完成项追加本地证据。未记录的任务不代表已实施；专项与联跑有重叠，不能累加。工作流回执与技术验收分开。

<a id="z54"></a>
## Z54｜排空期缓冲输出与取消终态（F-H1）

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z54](../extension-fixes-recheck-implementation.md#z54)和[复查 F-H1](../extension-fixes-recheck.md#L68-L78)。**已复现并修复：停止已获确认时，原回合的中断标记落入排空期不再被丢弃；工具结果恢复原有归属与去重检查。** 未延长 350 ms 排空期，也未授予新操作权限。

### 改前与首次失败

- 先冻结 231 个原生源码、夹具及配置等候选文件的相对路径和摘要，保留涉及文件的改前副本。按路径排序的 SHA-256 清单摘要前 16 位 `2517e66040c3a5e9`。锁定离线列出 Rust 库 671 项；按全名串行运行相邻基线 **25/25**（17.78 s）：Z39 组长先退 5、Z29 原执行停止 1、控制与文件 3、FIFO 2、图片调用归属 4、写入预检 2、Z17 工具结果 8。
- 只改测试夹具和测试条件编译的闸门后，新专项首次 **4/8**（9.96 s，退出码 101）。`z54_ack_then_buffered_marker` 已确认停止，检测退出后 15 ms 收到 `Failed`，预期 `Cancelled`；`z54_missing_ack_is_not_consent` 最终为 `Failed` 符合预期，但有效标记未被读取，`interrupted=false`。两组工具测试各收到 0 条结果、0 条文件记录，预期 3 条结果、1 条记录。标记先于组长退出的对照已通过。

### 时序与修复

[组长与独立持管道者](../../tests/fixtures/leader-exit.mjs)只用临时项目、合成帧和本机回环。组长通过独立连接报告实际读到的用户帧和中断帧，按原请求号回复 ACK；另行确认脚本输出已写入 stdout。[读线程闸门](../../src-tauri/src/runtime/process.rs#L317-L345)在解码指定帧后释放槽锁等待，恢复时重验原管道。测试确认闸门已取走、组长自行退出、持有者仍存活、`exit_seen` 已设置且尚无终态，再放行。超窗组等槽位失效后才放行。未用固定睡眠制造交错。

[输出范围](../../src-tauri/src/runtime/image_mcp.rs#L86-L109)使用 `owns_turn` 和原项目、区域、执行状态，保留队列、CLI 会话及模型请求信息。[读端](../../src-tauri/src/runtime/process.rs#L531-L555)仍先验完整信封，再在[消费结果](../../src-tauri/src/runtime/process.rs#L651-L666)时逐项核对来源。原代与截止仍由 [receive](../../src-tauri/src/runtime/mod.rs#L341-L356) 检查。`owns_callback` 另须通过 [matches](../../src-tauri/src/runtime/stream.rs#L1282-L1293)，排空期不能取得新授权。未改取消判定、控制写入、工具预授权、文件捕获或队列结算规则。

### 相同输入复测

新增 [8 项专项](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit/buffered.rs) **8/8**（10.03 s），共 12 个独立场景。表内省略 `z54_` 前缀；耗时从观察线程检测退出到原停止调用返回，不是新设超时。

| 用例 | 首次修复后实测 |
| --- | --- |
| `marker_before_exit` | 标记先到、终态排空，`Cancelled`，14 ms。 |
| `ack_then_buffered_marker` | 同请求 ACK 已处理，标记和通用错误均在排空期消费，`Cancelled`，18 ms；重复结果不重复结算。 |
| `missing_ack_is_not_consent` | 已停止但未获 ACK，标记已记录，通用错误仍为 `Failed`，16 ms。 |
| `missing_or_foreign_marker_and_transport_loss` | 缺标记、错代信封分别 `Failed`（14 / 14 ms）；缺有效标记并报告传输丢失时 `Unknown`（15 ms），保留待核对首行。 |
| `late_marker_and_result_cannot_replace_review` | 原截止后释放标记及终态，`Unknown`，373 ms；无终态结果行，旧回调未改变队列。 |
| `without_stop_only_explicit_cancellation_wins` | 无中断请求时标记无效。通用错误 `Failed`；明确 `cancelled` 和 `interrupted` 各为 `Cancelled`。 |
| `buffered_user_preserves_verified_capture`、`buffered_standalone_and_mixed_tool_results` | 分别从聚合帧、独立结果帧开始暂停。每组 3 条归属原请求的唯一结果（成功 2、失败 1），只有聚合帧内匹配预捕获的成功写入生成 1 条可撤销记录。错会话、错队列、错模型、错执行、子调用、重复及结算后结果不新增记录。 |

**按阶段核对。** [原始受理及交接](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit/buffered.rs#L33-L109)使用原生提交、运行时绑定、CLI 收帧、`written` 队首和 `request_queue()` 确认视图分别取证。每组原用户帧 1，后继保持等待、没有执行号，后继帧 0。停止组实际中断 1，未停止组 0；控制请求计数还包含 1 次初始化，控制响应写出 0。工具组注入排空期权限请求和 MCP 请求，未弹出新问题或授权。原模型请求及工具捕获在本地绑定，文件写入只在临时项目中模拟，核验 `can_undo`，未执行用户文件撤销。

[终态与回收](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit/buffered.rs#L111-L169)逐组核实原执行仅 1 个 `Terminal`；确定结果只落 1 条，`Unknown` 保留原执行且确定结果 0。组长退出后的故障槽仍持有回收句柄。释放独立持有者后确认两条连接及工作线程结束，显式关停成功，无遗留待回收句柄，回收前后队列指纹相同。回收超时与原决定重试沿用 [Z39 对照](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit.rs)。

### 回归、限制与回退

重新列名 679 项，旧 671 项全部保留，新增恰为上述 8 项。全名串行联跑 **78/78**（65.85 s，失败 0、忽略 0、未选 601）：原基线 25、本项 8、模拟图片授权回调 15、请求追踪 8、Z42 取消关闭 9、文件存储 6，另 7 项覆盖原生清单更新、失败暂停与移除、双区控制、同组持管道、空闲换代、隔离后观察和组外回收重试。脚本语法、Rust 格式、默认与 `lifecycle-probe` 双配置全目标严格 Clippy 通过，所改源码及夹具编辑器诊断 0。两份锁摘要未变。

仅本机受控 CLI 和库测试；未用已安装 CLI、真实模型或图片服务，未测 Windows 原生，未改页面，未执行 Z69 联合全量。若出现外来结果被接收、授权重新开放或重复派发，停止相应路径，保留原队列及句柄归属，只撤回本项输出范围与调用点的变更，保留故障反例；不重放中断、工具或用户帧。

<a id="z55"></a>
## Z55｜换槽期间图片完成事件等待（F-H2）

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z55](../extension-fixes-recheck-implementation.md#z55)和[复查 F-H2](../extension-fixes-recheck.md#L82-L91)。**已复现并修复：尚未认领的完成事件遇到有效换槽不再被误报失败；已消费的事件不会因恢复或解除关闭而重新投递。** 修的是一次自动投递机会，不是图片文件丢失。

### 改前与故障定位

- 冻结原生源码、夹具、配置与既有验收等 233 个文件的相对路径及摘要，清单摘要前 16 位 `f4905c3c6b08d1ec`。锁定离线列名：库 679、应用 9、文档 0。原 Z38、切会话、预留及关停基线库 **27/27**（16.89 s）、应用 **1/1**（0.00 s）。
- [测试闸门](../../src-tauri/src/runtime/tests/reservations.rs#L32-L92)增加已复制图片目标和旧槽进入恢复两个观测点。先把原有留队判断等价提取为库与应用共用的 `keep_image`，未改投递决策；[单次轮询](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L10-L87)对同一事件执行 `deliver_image` 和留队判断，不以等待 400 ms 或耗满优雅期制造交错。
- 首次编译夹具报 `E0596`（切换闭包需要可变绑定），修正后首次运行库专项 **3/8**（4.53 s，退出码 101）。切出、回环完成后切回、重置及重试分别命中 `UnknownProject`，待投递事件 1 → 0、失败回调 0 → 1；已取旧槽随后退休时为 `ProjectBusy`。另补关闭反例 **0/1**（0.52 s）：已取到另一会话的槽，项目关闭确认开始后仍返回 `Ok(false)`，未按关闭规则消费。

### 修改与复测

[目标查找与投递](../../src-tauri/src/runtime/image_delivery.rs#L15-L69)在注册表锁内区分已发布槽、仍可发布的 `Retire` / `Recover` / `Prepare` / `Spawn`、只待回收的 `Draining` 和真正缺槽。已取的槽退休时先释放槽锁，再查一次注册表；仅在仍有有效预留或不同的替代槽时留待下次轮询，不在本次调用改投新槽。关闭标志优先于会话不符和运行中等待。保留[原目的核对、任务去重与完整前像](../../src-tauri/src/runtime/image_delivery.rs#L84-L126)、[受保护认领](../../src-tauri/src/runtime/queue.rs#L1224-L1269)及[通知积压上限](../../src-tauri/src/workspace/notifications.rs#L240-L286)，不扫描历史，不补发图片。

首修 **8/9**（6.95 s）：回环用例已正确留队，但测试用普通项目文件入口读取受保护的图片目录，返回 `Unavailable`。改用[已有任务预览](../../src-tauri/src/providers/images/mod.rs#L275-L318)按范围、任务号和文件号核对合成图片，未放宽读取权限，定向 **1/1**（0.73 s）。加入应用通知测试后库 9/9、应用 1/1；再补同会话新槽已就绪的交错，最终重新列名并跑 **库 10/10（7.97 s）、应用 1/1（0.00 s）**。下表省略 `z55_`。

| 用例 | 命中点及实际结果 |
| --- | --- |
| [switch_away_and_return_only_to_original_chat](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L131-L162) | A → B 旧槽移除、B 已就绪、B → A 优雅等待均保留原事件；B 无索引、气泡或用户帧。 |
| [worker_finishes_in_b_then_waits_for_a](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L164-L233) | A 发起本机回环请求，B 就绪后才返回合成 PNG；B 和切回 A 的私有槽已接管但未发布时均留队。原任务 1、图片 1，投递前后预览字节与合成原件一致；回环 POST 1，无第二次连接或完成事件。 |
| [retry_waits_through_recovery_and_prepare](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L235-L256) | 同区显式重试分别停在恢复与准备阶段；均未提前消费，原会话新代就绪后仅投递一次。 |
| [copied_slot_retires_before_claim、copied_slot_does_not_dispatch_on_ready_replacement](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L258-L321) | 先复制旧槽再换代，覆盖替代槽未发布、已发布为其他会话、已就绪且仍为同会话。旧调用只返回等待，后一次轮询才可认领。 |
| [reset_rejects_old_context_once](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L323-L347) | 预留时等待；同会话新上下文发布后 `StaleRevision`，只提示一次，认领、气泡及用户帧均为 0。 |
| [revoked_start_never_waits_after_exit_timeout](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L349-L371) | 出现 `Spawn → Draining`；退出超时且 `exiting` 已解除，仍拒绝留队。迟到启动未发布进程，显式关停完成。 |
| [close_exit_and_missing_slot_consume_only_once、copied_other_chat_cannot_outlive_close](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L373-L426) | 项目关闭、退出、已关停及复制后进入关闭均拒绝；无预留缺槽为 `UnknownProject`。各事件仅失败一次，取消关闭或切回原目标不重投。 |
| [claim_failure_is_not_a_pending_notification](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L428-L465) | 认领已替换、目录确认失败，只提示一次。恢复仅把原执行转为 `unknown`，索引 1、气泡 0、帧 0；重建运行时后指纹不变。独立冷启动和同版前像冲突另由 [Z38](../../src-tauri/src/runtime/tests/image_mcp/delivery.rs) 覆盖。 |
| [waiting_image_reports_only_a_terminal_delivery_error](../../src-tauri/src/workspace/notifications.rs#L390-L418) | 应用 `Routes` 在连续等待及成功时无失败信号；最终忙、缺槽或上下文冲突各产生 1 个 `ImageDeliveryFailed`，后续轮询无新增。 |

**分阶段证据。** [成功路径](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L89-L129)核对等待期间失败回调、认领、气泡和用户帧均增量 0。就绪后用写端闸门分开观察：确认视图仅增一版，条目与唯一索引均绑定原任务；管道已受理，当前执行与索引一致；释放后 CLI 刷新及受控子进程实收各 1 帧、目标气泡 1、终态 1。合成重复事件未增版，另一工作区没有投递。

**回归与限制。** 补最后一项同会话对照前，按全名串行联跑库 **93/93**（88.72 s）与应用 **3/3**（0.00 s），覆盖基线、本项、Z54、关停、图片冷启动、报告 ACK、并行区、模拟图片授权、快照和通知；与最终专项有重叠，不累加。最终格式、默认及 `lifecycle-probe` 两套全目标严格 Clippy 通过。重新列名库 689、应用 10、文档 0，原清单全部保留，新增 11 项与记录逐名一致。两份锁摘要和 Z54 原记录未变，编辑器诊断 0；三份本轮材料分别脱敏检查通过，110 篇文档、3604 条链接通过。仅使用本地受控进程、临时存储和无凭据回环替身，未测系统通知实际送达、Windows 原生、真实 CLI 或外部图片服务。无界面变更，非 Z69 全量。如有跨会话投递或重复受理，停止直投，保留任务文件、历史与认领见证，撤回本项查槽和留队改动，禁止重新生图或回放完成事件。

<a id="z56"></a>
## Z56｜再次关闭与退出回滚后的恢复标志（F-H3）

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z56](../extension-fixes-recheck-implementation.md#z56)与[复查 F-H3](../extension-fixes-recheck.md#L95-L104)。**已复现并修复：关闭盘点已确认旧结算或已保存手动暂停时，不再因残留的 `recovery_pending` 拒绝队列操作。原 CLI 故障和仍未确认的执行不因此解除。**

### 改前与定位

- 冻结 234 个原生源码、夹具、配置及既有验收文件的相对路径和摘要，清单摘要前 16 位 `53bfbf72137a02e6`。锁定离线列名库 689、应用 10、文档 0。按全名串行跑 Z54 排空 8、Z42 取消关闭 9、原关闭 10、Z18 持久化 18、FIFO 暂存后继 1，基线 **46/46**（42.54 s）。
- 只新增测试，首跑 **2/8**（4.37 s，退出码 101）。五项已观察到恢复依据清空、`pending=true` 且 `with_queue` 返回 `DurabilityUncertain`；健康冻结和未确认执行对照通过。第六个失败是新用例将补同步错误预期为 `Io`，而[目录见证复核](../../src-tauri/src/storage/sessions.rs#L592-L631)明确映射为 `DurabilityUncertain`。修正该新断言，生产代码仍未修改，定向 **0/1**（0.73 s）：补确认成功后同样误报，预期可读版本 7，实际仍被阻断。
- [关闭盘点](../../src-tauri/src/runtime/closing.rs#L185-L232)按槽恢复。`pending_queue`、`pending_review` 和未受理的 `Claim` 仍在入口拒绝；[原执行核对](../../src-tauri/src/runtime/flow_delay.rs#L433-L508)及[暂停恢复](../../src-tauri/src/runtime/flow_delay.rs#L524-L603)成功后、尝试后续刷新或下一槽之前，只对原来处于恢复中的槽按剩余 `unconfirmed` 和 `flow_recovery` 同步标志。故障提前返回时保留所到阶段。未改锁序、持久化格式、失败诊断、[取消分流](../../src-tauri/src/runtime/flow_delay.rs#L634-L672)或派发许可。

### 专项复测

同一组反例 **8/8**（4.59 s）。使用独立临时数据根、受控子进程和原生队列；[Prompt](../../src-tauri/src/runtime/tests/closing/ownership/deferred.rs)以真实管道和独立连接确认前驱及组长退出，[Gated](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs)在写入确认后注入原执行的合成终态。下表省略 `z56_`。

| 用例 | 命中点与实际结果 |
| --- | --- |
| [cancel_twice_then_retry_and_resume](../../src-tauri/src/runtime/tests/closing/ownership/deferred/repeated.rs#L46-L142) | 前驱成功、CLI 退出、首次取消后保留原 `Waiting`，未点重试即再关闭。第二次确认只列并行区，门内队列仍报 `ProjectBusy`。取消后手动暂停仅增 1 版，重复盘点不改指纹，旧令牌拒绝。原 `Exited`、前驱结果与并行区执行、指纹和帧数保持。 |
| [second_slot_rejects_after_main_repair](../../src-tauri/src/runtime/tests/closing/ownership/deferred/repeated.rs#L144-L202) | 并行区暂停发布后两次目录同步失败。主区先完成暂停，第二槽拒绝盘点，未建立关闭决定。主区可读，故障槽的 `pending_queue`、目录见证和拒写状态仍在。 |
| [later_project_rolls_back_exit_not_repair](../../src-tauri/src/runtime/tests/closing/ownership/deferred/repeated.rs#L204-L236) | 用置顶固定两个同名临时项目的盘点顺序。后项目未确认导致 [begin_exit 回滚](../../src-tauri/src/runtime/closing.rs#L544-L572)；磁盘关闭标记、临时计划及退出重试均为空，前项目已确认暂停保持，运行中的并行区未被中断。 |
| [hold_conflict_and_sync_only_pause](../../src-tauri/src/runtime/tests/closing/ownership/deferred/repeated.rs#L238-L306) | 同版修改提交修订或暂停原因均拒写。替换前失败保留 `Waiting`；已替换但同步失败保留 `Pause` 指纹和旧确认视图。再次同步失败仍阻断，补确认成功后文件字节不变、版本增量 0；原故障槽允许明确移除该等待项，未派发。 |
| [confirmed_terminal_without_tail_clears_pending、retired_execution_is_replaced_by_pause_proof](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/inventory.rs#L21-L95) | 已发布成功但目录未确认，首次补同步失败保留原执行。确认后无队尾不增版；有队尾而写暂停失败，仅保留新的等待依据并继续阻断。成功补暂停只增 1 版，原结果和执行退役证据不变，均未再写用户帧。 |
| [unconfirmed_owner_survives_unknown_and_cancel](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/inventory.rs#L97-L123) | 原结算及回退均替换失败。两次盘点均列同一待核对执行，仅首次写 `unknown` 增 1 版。取消后仍保留 `unconfirmed` 和恢复标志，队列拒写，不伪造结果。 |
| [healthy_frozen_ticket_is_not_failed_recovery](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/inventory.rs#L125-L146) | 健康计时票据在确认期冻结而不标故障；取消后转手动暂停，旧唤醒无效，不增加用户帧。原 Z42 健康普通取消仍只推进一次。 |

**受理与写入。** 主区原队列确认、恢复标志及进程就绪分开核对。二次取消后显式重试得到新代，暂停内容及版本保持，管道用户帧和子进程实收均为 0。旧代继续被拒；按新代和原暂停版本明确继续后只受理一个新执行，管道刷新与子进程实收各 1，终态对应同一执行和原后继条目；重复继续被拒。清除恢复标志不等于复活旧 CLI，也不放宽故障态的提交回执查证。

**回归与限制。** 重新列名库 697、应用 10、文档 0，原用例均在，新增恰为以上 8 项。逐名串行联跑库 **159/159**（147.41 s）、应用 **3/3**（0.00 s），失败及忽略均 0：含原基线 46、本项 8、其余结算 35、恢复 17、Z55 11、Z41 14、队列一致性 23 和其他相邻对照 8，不与前轮相加。Rust 格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，源码编辑器诊断 0，两份锁摘要未变。无页面变更；未测 Windows、真实 CLI 或系统确认框，不替代 Z69。若未确认状态出现误解锁或自动派发，停止对应路径，仅回退本项盘点标志同步，保留原队列、见证、关闭决定及故障反例，不重发前驱或后继。

<a id="z57"></a>
## Z57｜共享快照与逻辑停止一致性（F-H6②）

2026-12-20～21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z57](../extension-fixes-recheck-implementation.md#z57)与[复查 F-H6②](../extension-fixes-recheck.md#L143)。**已复现并修复：56 组同版冲突中，改前实际改动队列 36 组，改后 0 组。** 其余 20 组原本就拒写，但快照仍会给出不该有的条目或整队权限。上述数字来自定向注入，不是线上发生率。

### 改前、凭据与写入分测

- 冻结 236 个文件的相对路径与摘要，清单摘要前 16 位 `194eadaa3c0dbcce`。离线锁定列名库 697、应用 10、文档 0。原共享读写、核对、报告、登记及原生提交基线 **39/39**（19.72 s）。仅用[本机登记替身](../../src-tauri/src/remote/registration/tests/waits.rs#L139-L235)、隔离存储及[受控进程](../../src-tauri/src/runtime/shared.rs#L934-L982)。
- 先加测试和只在测试中编译的凭据观察点。首跑 **3/12**（17.80 s，退出码 101）。其中整队测试误以为读一个合法占位不签发条目凭据、暂停或继续会消费该凭据；改正这两项新断言后，生产代码未变，定向 **0/2**（4.05 s）。另补 **1/3**（0.97 s）：私有尾行隔离通过，同版整体换执行后旧凭据竟获成功；附件暂停不可继续却给出 `canControl`，无认领首行索引重复仍可暂停。
- [同版矩阵](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L39-L224)共 28 种故障与操作组合，每种两份独立数据根。一份先注入再分别读原生和登记快照，观察签发后直接走 `shared_change`；另一份先读健康快照，再同版注入，只用原生读取复核新权限，不覆盖原浏览端凭据，随后由登记入口消费原凭据。逐次比较版本、整队指纹、结果、待报、通知唤醒和三类刷新计数。整队两项采用纠正后数据，不重复计算首次中途失败的组。异常在读前即存在的 28 组，误签条目凭据从 25 组降至 0。

| 操作 | 改前真实写入 / 注入数 | 写入与原有拒绝分界 |
| --- | ---: | --- |
| `stopItem` | 20 / 30 | 尾行冒执行、重复提交号、复用执行或客户端号、未来代或零代、同条目异执行结果各会新增一版、一个 `unknown` 和一个待报。已有终态时异范围、重复索引或待报状态冲突仍会移除队首。错头、无头、移除证明冲突、无终态时同条目重复索引、同执行重复结果原本即拒写。 |
| `reviewStop` / `reviewResume` | 2 / 10、4 / 4 | 未来代能核对停止；其他索引占用执行或尾行冒执行能核对继续。重复结果、无效决定历史、已核对或异范围结果原本即拒写。 |
| `pause` / `resume` | 6 / 6、4 / 6 | 错头、未来代、尾行冒执行仍能暂停；重复索引、同条目冲突结果能继续。移除证明冲突被发布层拦截。 |

### 修复与复测

[共享控制判定](../../src-tauri/src/runtime/shared/controls.rs)在同一次 `with_queue` 的确认视图中复用[原生提交与结果归属](../../src-tauri/src/runtime/submission.rs#L228-L329)、[范围、客户端原号及指纹](../../src-tauri/src/runtime/shared.rs#L128-L199)、[报告校验](../../src-tauri/src/storage/reports.rs#L114-L151)、核对决定和[普通继续规则](../../src-tauri/src/runtime/queue.rs#L286-L296)。区分提交代、认领代和当前槽代，允许新槽核对合法旧代。仅空闲的已写占位可带唯一同属终态，不放宽普通回执对运行中结果的拒绝。保留 `hold_stranded`、`record_shared`、原发布层移除证明与目录屏障。

[快照](../../src-tauri/src/runtime/shared.rs#L538-L626)和[原生凭据](../../src-tauri/src/runtime/shared.rs#L704-L734)在同一槽内取证，逻辑停止不对外给出 `runId`。[浏览端](../../src-tauri/src/remote/registration/operations.rs#L666-L758)仍按原区域、查看端、时限、版本、条目、修订及操作类型一次性消费，另在本机绑定提交及完整执行身份。[写前](../../src-tauri/src/runtime/shared.rs#L831-L916)重新核对当前证据和原凭据，不嵌套取槽。仅 ACK 删除待报不改变原执行身份。未改实际中断、账号时钟或网络协议。

- 首修 **15/15**（22.80 s），补仅 ACK 见证对照后最终 **16/16**（22.87 s）。前后逐组核对同一 56 组，改后全部 `QUEUE_CONFLICT`，无依赖冲突证据的权限，指纹不变、结果与待报不变、版本及帧数增量 0，无报告唤醒。旧条目凭据拒绝后不留用；暂停、继续独立验权，不消费条目凭据。
- [真实运行与同版换执行](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L226-L273)：真实运行进入受控提问，原用户帧 1、初始化控制请求 1。错代、重复索引、已有结果原本即拒绝物理停止，现也不再展示 `canStop` 和运行号。空闲占位的条目、版本与修订不变但执行整体替换时，旧凭据被拒，新快照可独立签发，执行号不外露。
- [整队与私有尾行](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L275-L329)：手动暂停可控，附件暂停与重复索引不能整队操作。混合队列保留私有占位，不返回私有条目号或正文；只允许针对共享首行核对停止，核对继续被拒。
- [两类见证](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L331-L411)：用户队列已替换但目录未确认时，读和旧凭据写均报 `QUEUE_OUTCOME_UNKNOWN`，补确认后可重新读取。仅报告 ACK 未确认时，实际待报已移除、确认报告视图仍保留原条目，`reviewId` 可读；同版篡改暂停原因即拒绝读写。恢复精确后像、补确认不增版，不产生核对决定。
- [合法终态与明确核对](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L413-L494)：成功、失败、取消三组仅移除首行、手动暂停、版本各增 1，不增结果或待报。无结果明确停止只写一次 `unknown` 和一次待报；普通继续仍报 `REVIEW_REQUIRED`。待报及已 ACK 各测核对停止与核对继续，原结果仅标记已核对，前者手动暂停、后者解除暂停。ACK 不增版、不替用户决定。占位由夹具注入，未模拟原输入已实际发送；本次逻辑处置无新管道受理、用户帧或中断，计数保持 `[0,1,0]`（含初始化）。有后继的合法继续另由[原 FIFO 对照](../../src-tauri/src/runtime/tests/fifo/cross.rs#L540-L704)验证。

**回归与限制。** 补最后一项 ACK 对照前按全名串行联跑 **175/175**（143.75 s，忽略 0）：原登记 61、本项 15、FIFO 37、提交及投影一致性 50、存储恢复 12。最终列名库 713、应用 10、文档 0，旧名均保留，新增仅以上 16 项。格式、默认与 `lifecycle-probe` 两配置全目标严格 Clippy 通过，编辑器诊断 0，锁摘要未变。未改页面，未接真实中控、账号或模型，未测 Windows，不替代 Z69。若合法核对受阻或冲突获权，先停用相关共享控制，保留队列、结果与确认见证，成对撤回本项判定及原生凭据传递，不重放停止、核对或用户帧。

<a id="z58"></a>
## Z58｜转义链接原始偏移和未闭合保护（F-H4）

2026-12-21 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。对应[方案 Z58](../extension-fixes-recheck-implementation.md#z58)和[复查 F-H4](../extension-fixes-recheck.md#L108-L118)。**已复现并修复：字面感叹号后的未完成网址不再提前可点，闭合后仅原标签可激活。** 改前观察到的是裸链接节点，不是自动外发。

### 冻结与实测

- 冻结 183 个相关源码、模板、配置、夹具和记录的相对文件摘要，清单摘要前 16 位 `2362469e5a3d42f1`。列出每引擎 562 项、重点 384 项。先打开同端 Z28、Z45 的正文、列表、长代码与展开 Read 作为参照，再在相同 iframe 和模拟端口新增反例。各轮按发现 ID 核对，未筛空、不用自动重试。下表时间为双引擎合计，各轮有重叠。

| 轮次 | Chromium 通过 / 实跑 | WebKit 通过 / 实跑 | 耗时与首次失败 |
| --- | ---: | ---: | --- |
| 改前相邻基线 | 28/28 | 28/28 | 50.18 s，失败各 0。 |
| 只加反例 | 0/17 | 0/17 | 59.51 s，失败各 17。两引擎均在网址中段及完整网址未闭合时多出裸链，闭合后缺原标签。 |
| 首修 | 16/17 | 17/17 | 42.99 s，失败 1 / 0。Chromium 非队列简中窄栏工具参照读到常态色且无下划线，目标已悬停并有下划线。 |
| 最终专项 | 18/18 | 18/18 | 46.35 s，失败各 0。简化匹配、补非队列分片，先聚焦后悬停并核实 `:hover:focus` 和下划线，未改样式或放宽断言。 |

[原文偏移记录](../../tests/browser/chat-content.spec.ts#L665-L701)让同一标签、同一目标分别经过普通链接、图片、感叹号前 1 / 2 / 3 个反斜杠五组。含代理对的相同前缀长 5 个 UTF-16 单元，[扫描器](../../packages/chat-ui/legacy/markdownLinks.js#L74-L92)给出的起点依次为 5、5、7、7、9。到左括号、网址中段、完整网址但未闭合三个 `message/patch` 阶段，每行 `unfinished` 均为 1，完成记录均为 0。改前奇数转义组的可点节点依次为 0、1、1，闭合时虽有目标却无标签；改后前 3 阶段五组都为 0，闭合后节点数为 **1、0、1、0、1**，标签、精确地址和相邻文字逐一相符。

[行内匹配](../../packages/chat-ui/legacy/main.js#L3367-L3408)只在 `!` 紧邻 `[` 时前瞻，不预先消费 `[`。图片仍从 `!` 整体消费，字面前缀保留在正文中，随后的 `[` 自然命中扫描器记录的完成或未完成起点。一次顺序前进，无删字拼接、整行回扫或第二套奇偶判定。未改[导出转义](../../src-tauri/src/runtime/context.rs#L134-L148)、[网页与项目文件白名单](../../packages/chat-ui/legacy/main.js#L3040-L3109)、宿主协议、模板或 CSS。

### 交互与同端视觉

- [真实桌面桥加模拟 IPC](../../tests/browser/chat-content.spec.ts#L703-L748)：经输入框提交后订阅一次，按顺序送入增量；完成、切至并行区再回主区，网页和文件标签始终各 1，无裸链。逐阶段键盘回车各触发 1 次网页默认动作、1 次精确项目相对文件请求（第 2～4 行）。网页保留括号、查询、独立窗口和隔离属性。选区复制 1 次，返回可见文字且保留选区；未用系统剪贴板。
- [一次性追加及展开工具](../../tests/browser/chat-content.spec.ts#L750-L784)：两处各 9 行图片、拒绝协议、越界文件、嵌套和未闭合样本均保持原文、可操作节点 0。点击拒绝样本无动作，行内代码只展示可复制的字面量；同一列表中下一行合法目标仍可用。标题中的右括号不提前闭合。[非队列模拟端口](../../tests/browser/chat-adapter.spec.mjs#L660-L699)独立验证三次未闭合、跨行及回车仅 1 次网页动作。网页激活在计数后取消，未打开外部站点、未读项目文件，未授权取图、预览和外部请求均为 0。
- [布局夹具](../../tests/browser/inlineLinks.ts)分别挂载在[桌面历史](../../tests/browser/chat-content.spec.ts#L786-L795)和[非队列面板](../../tests/browser/chat-adapter.spec.mjs#L701-L717)。每引擎每宿主均为简中、繁中、英、日、韩、法、德 × 实宽 320 / 760 px × 浅深主题 = 28 组；每组分别核对正文和展开工具，共 224 对同端观测。悬停、键盘展开与折叠、焦点、换行草稿和选区均检查。改前改后段落左边缘对齐，正文 13 / 约 24.05 px，工具 12 / 约 22.2 px，段距 12 px；链接悬停颜色、下划线、边框、内距和轮廓与各自相邻普通链接一致。页面及容器横溢最大 0 px，长标签与未完成目标折行，长代码仅自身滚动。
- 目检相对本轮临时目录 `z58-D77VWY/` 的 `before/` 与 `final-special/` 日文浅色窄栏、深色宽栏样本（两引擎各自的 `body`、`tool` 截图）。焦点框从整段网址收至标签，未闭合行从链接色还原为正文色；窄栏正文及工具样本高度分别减少 96、89 px，宽栏分别减少 24、22 px。未改动其他页面。

### 回归与边界

[联跑](../../tests/browser/chat-probe.spec.mjs#L380-L416)每引擎选中正文 37、适配器 44、双宿主工具字段 2、长会话 1，包含上述专项。首次 Chromium **83/84**、WebKit **84/84**（112.29 s）。Chromium 非队列韩语在首个宽度取值时触发 `link lost hover or focus`，没有取得该例的布局数据。该夹具未像同端[阅读位置用例](../../tests/browser/chat-adapter.spec.mjs#L76-L94)那样结束[历史贴底回调](../../packages/chat-ui/legacy/main.js#L3711-L3736)。仅在夹具补齐历史加载后的[草稿交接](../../packages/chat-ui/legacy/main.js#L7693-L7703)，宽度改变后跨两帧让[布局观察器](../../packages/chat-ui/layout.js#L93-L121)执行，再实测悬停和焦点。保留原状态断言与超时，未更改生产滚动逻辑。

同一清单复测 Chromium **84/84**、WebKit **84/84**（108.42 s），首次失败各 0；上述各轮跳过、自动重试、Playwright 偶发分类均为 0。最终 `confirmed/` 的 16 张专项图与已目检的 `final-special/` 像素相同。对照 `baseline-run/` 原 Z28、Z45 正文与展开工具 10 张，9 张像素相同；Chromium 日文窄栏 282 × 640 图仅 2 个像素的单通道差值至多 1，目检排版与焦点框不变。最终列名每引擎 580 项、重点 402 项，既有 ID 全保留，新增各 18 项均在重点内。

[双适配器探针](../../tests/chat-probe/browser.js#L24-L104)重建后比对 17 个聊天资源，另在两引擎的模拟 Tauri 和 VS Code 端口各做一次「未闭合 → 完成 → 再截断」，可点数均为 0 → 1 → 0，回车网页动作 1，宿主写入、外部请求、弹窗及页面错误 0。两份脚本语法、前端和聊天类型检查、编辑器诊断通过；Node 资源、夹具、协议、语言与验证器 **41/41**，[原生导出相邻对照](../../src-tauri/src/runtime/tests/attachments.rs#L675-L735) **1/1**。隔离 Web 构建资源核验 21 项通过，保留大于 500 kB 分块提示，两份依赖锁摘要未变。未测真实扩展、系统 WebView、外部网站或 Windows，未执行 Z69 全量。若出现提前起链、裸链或越权动作，停止对应激活路径，仅撤回 `appendInline` 的匹配变更，保留测试和原始白名单，不重发消息或自动取图。

<a id="z59"></a>
## Z59｜语言重放与压缩动态文案（F-M5①）

2026-12-21 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。对应[方案 Z59](../extension-fixes-recheck-implementation.md#z59)与[复查 F-M5①](../extension-fixes-recheck.md#L206-L210)。**已复现并修复：重放同一语言不再把停止名称改成发送，也不再覆盖压缩和模型提示。切语不产生业务请求。** 未改队列权限、取消协议、模型选择、模板或样式。

### 改前对照与复测

冻结 183 个相关文件的相对路径和摘要，清单摘要前 16 位 `03a4eccc569d9866`。改前每引擎列名 580 项，重点 402 项。先看同端发送、停止、模型芯片、用量计、快捷栏和缓存说明，再用[同一真实 iframe 及模拟宿主](../../tests/browser/chat-adapter.spec.mjs#L474-L528)分别测试桌面队列和非队列模式。表内为各引擎通过 / 实跑，时间是双引擎合计，重叠项不相加。

| 轮次 | Chromium | WebKit | 耗时与命中点 |
| --- | ---: | ---: | --- |
| 原 Z46、R-L1 | 22/22 | 22/22 | 25.61 s，首次失败各 0。 |
| 仅加反例 | 0/21 | 0/21 | 45.63 s，各失败 21。含队列初始化测试误对隐藏按钮断言可访问名称，不能全部算产品失败。 |
| 初始化修正，仍未改产品 | 1/2 | 1/2 | 5.86 s。隐藏期核对属性，输入开放后检查可访问名称。队列通过；非队列在未知语言重复回退英文时仍把停止读成发送。 |
| 首修同组 | 21/21 | 21/21 | 22.51 s，首次失败各 0。 |
| 增补焦点和新提示对照 | 2/4 | 2/4 | 7.08 s，各失败 2。新提示保留；两类宿主的独立恢复按钮在重放和切语时都丢失焦点，已点击待回复的按钮也重新可用。 |
| 最终专项 | 25/25 | 25/25 | 25.83 s。修复恢复按钮并加强可访问名称断言，首次失败各 0。 |

[逐属性观察](../../tests/browser/composerLocale.mjs#L10-L82)只统计发送、输入、模型芯片、用量计和队列停止等受测元素的直接子节点及指定属性，不是页面总写入数。每引擎每宿主 10 次重放，队列每次 **7 → 0** 次写入，非队列 **9 → 0**。修前普通和任务流模型标题都退回通用选择提示；非队列仍显示方块却被读成发送，压缩期间也失去压缩标题。英切法时输入框和临时提示仍是英文，队列用量计显示压缩但名称仍为百分比；策略消息会覆盖工作态，无已知用量时非队列压缩结束仍显示工作态。

### 实现与交互

- [启动](../../packages/chat-ui/legacy/main.js#L7459-L7461)先建快捷栏再统一翻译默认英文。快捷栏不再二次刷新全页。[语言入口](../../packages/chat-ui/legacy/main.js#L886-L919)归一化后同语直接返回；真切语按当前状态重绘模型、发送、停止和用量提示。[切区重挂](../../tests/browser/chat-adapter.spec.mjs#L722-L767)主区 → 并行区 → 主区就绪 3 次、销毁 2 次；旧端口迟到的压缩和切语无效，主区换行草稿及反向选区保持。未知语言按英文回退，快捷栏始终 1 个。
- [运行和停止](../../tests/browser/chat-adapter.spec.mjs#L769-L787)：队列输入区保留发送箭头，原队列行承担停止；非队列按钮保持停止模式、标题和无障碍名称。压缩中输入、附件及发送按钮禁用，标题显示当前语言的工作提示，名称保留对应动作。结束后输入框清除专属标题，仍运行时恢复相应动作；每宿主仅明确回车发 1 次 `user/cancel`，模拟结束后回到发送。未实发进程中断。
- [用量计与临时提示](../../tests/browser/chat-adapter.spec.mjs#L814-L862)：切语、策略刷新和用量到达后，[工作态](../../packages/chat-ui/legacy/main.js#L7306-L7391)及可访问名称一致。完成时队列按原规则恢复 25%，非队列恢复压缩期间收到的 30%；无快照时隐藏并清空，失败提示不被抹掉。[临时提示](../../packages/chat-ui/legacy/main.js#L2381-L2407)仅在仍属本次压缩时更新或清除，较新的提示保留。额外时钟探针首次误投静态 Tauri 契约外事件，未捕获回调（`expires is not a function`），不计通过。改用[已有组件入口](../../tests/browser/chat-probe.spec.mjs#L328-L335)，两引擎 × 两静态宿主各捕获原 5000 ms 回调 1 次，切语不续期，触发后再切语不复活，外部请求和业务动作 0；仅为组件级证据。
- [恢复按钮](../../packages/chat-ui/legacy/main.js#L6473-L6512)仅切语时原地更新文字，不替换已绑定按钮。[独立反例](../../tests/browser/chat-adapter.spec.mjs#L789-L812)在模拟端口显式回车产生 1 次重试请求；重放、英法德切换不重试，保留焦点和待回复禁用态，原生新状态到达才替换。未接真实恢复引擎。
- [浏览器确认弹窗](../../tests/browser/chat-adapter.spec.mjs#L882-L913)：只读核实原扩展侧栏 `src/activation/browserToolsGate.ts` 和就绪处理有能力声明；独立编辑器声明不支持，ZoneCode 桌面桥未找到对应推送。仅在模拟 VS Code 适配器按已有 `supported=true, enabled=false` 消息打开。改前取消后已选模型标题退回通用提示；[改为弹窗内翻译](../../packages/chat-ui/legacy/main.js#L1478-L1495)后 Escape 和取消按钮回车均回焦原入口，模型提示保持，启用请求 0。未点启用、未修改权限，不代表真实桌面可达。

### 同端视觉

[布局实测](../../tests/browser/composerLocale.mjs#L84-L121)与[缓存说明回焦](../../tests/browser/chat-adapter.spec.mjs#L864-L879)覆盖简中、繁中、英、日、韩、法、德，实际宽度 320 / 760 px、浅深主题，每引擎每宿主 28 组，共 112 组。逐项比对改前与改后，字号、内距、边框、高度、对齐、长模型省略和禁用均不变。输入框 13 px，发送按钮高 29 px，模型与用量计字号均 11 px、边框 1 px，高分别 25 / 24 px；队列停止高 24 px。页面和可见控件横溢 0；非队列内部最多 29 px 来自原有不可见且 `aria-hidden` 的用量弹层。缓存说明打开后同语重放仍聚焦关闭按钮，Escape 回到对应回复入口。

目检本轮相对临时目录 `z59-Iwbq3b/` 下 `reference/` 的同端缓存说明及 `before/`、`final/` 成对截图：德语窄栏浅色和简中宽栏深色 `busy`、英文 `running` 与侧栏 `confirm`。长模型仅截断可见名称，完整提示可读；快捷栏按原方式换行，按钮与用量计不重叠。WebKit 7 对像素一致；Chromium 3 对一致，另 4 对每图 20～72 个像素变化、单通道最大差 2，尺寸一致。

**回归与限制。** 最终按 ID 联跑 Chromium **158/158**、WebKit **158/158**（166.34 s），首次失败各 0。每引擎含适配器 69、双宿主探针 37、桌面语言 17、执行 13、快捷操作 11、语言 8、输入 3；覆盖原基线和本项全部专项。所有轮次跳过、自动重试及 Playwright 偶发分类均为 0。联跑与最终专项各项记录一致，原 Z46 缓存说明 8 张对照图像素未变。每引擎最终列名 605 项、重点 427 项，既有 ID 全保留，新增 25 项均在重点内。脚本语法、两套类型检查、编辑器诊断及 Node 五组 **41/41** 通过。双宿主探针 17 份资源一致，隔离 Web 构建资源 21 项通过，保留大于 500 kB 分块提示。锁摘要未变；本项无原生代码变更，未跑 Rust 全量、Windows、真实扩展或系统读屏器，不替代 Z69。若重放再改动业务状态，先停止该重放路径，保留草稿和原执行归属，仅回退本项语言与提示更新，禁止补发取消、重试或授权。

<a id="z60"></a>
## Z60｜桌面切代与退出审批交接（F-M1、F-M2 对照）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z60](../extension-fixes-recheck-implementation.md#z60)、[复查 F-M1](../extension-fixes-recheck.md#L158-L164)与[F-M2 对照](../extension-fixes-recheck.md#L168-L174)。**两个命令均复现并修复当次退出被缓存写锁提前拒绝的问题。** 这不是死锁。未缩短正常优雅期，也没有将单槽故障提升为全局清理授权。

### 改前与首轮证据

- 冻结 242 个文件的相对路径和摘要，清单摘要前 16 位 `75f258075481c688`。锁定离线列名库 713、应用 10、文档 0；排除 30 项有额外前提的忽略用例。按全名串行跑原 Z40、Z41、预留、会话、重置、Z55 与 Z56 相邻基线，库 **49/49**（34.05 s）、应用 **3/3**（0.00 s）。
- 先把[两个桌面命令](../../src-tauri/src/workspace/execution.rs#L115-L159)中原来跨越整个调用的缓存写锁等价提取到共用原生入口，再驱动该入口和[实际退出审批](../../src-tauri/src/runtime/exit.rs#L35-L76)，每个场景使用同一个 `RwLock<Result<Startup>>`、同一个运行时注册表和同一个临时存储。只替代外层 WebView 参数注入和系统确认框，不用直接 `begin_exit` 代表桌面审批。
- 首轮 **1/5**（10.40 s）。原子替换对照通过；正常切换等至准备点 1213 ms，等待中缓存不可写，第二个区域也被同一锁挡住。另两个场景误等了寿命探针模式[刻意不写的输入日志](../../tests/fixtures/runtime-cli.mjs#L139-L144)，未到达退出分支。改用受控子进程对原执行返回的提问证明实收，持锁行为仍未变，定向 **0/2**（1.31 s）：切会话和重置均在 stdin EOF 后测得 `cache_free=false`、未进入持柄等待、`settle_exit=Err(ProjectBusy)`，无确认回调。
- 首次拆锁后 **5/5**（5.32 s）。新增迟到启动等对照 **4/5**（4.21 s）：测试把启动失败标记放在旧会话专属目录，换会话后未命中。移到同一临时项目目录，定向 **1/1**（0.98 s）；未更改启动器的生产行为。
- 补测 **0/2**（1.02 s）：拆锁后并行区能在主区旧子进程仍刷新时提前接管原会话；另一个用例在新目录草稿同步失败时，磁盘索引未切换，缓存和旧代却失效。队列目录待确认反例首次 **0/1**（0.39 s），首个断言挡住重置分支；改成两份数据根分别收集后断言，**0/1**（0.80 s）：切会话误撤销旧代，重置误接受物理后像。增加原会话占用检查、区分选择索引发布阶段、改用确认视图后，相关 **4/4**（2.73 s）。

### 锁序与归属

[共用入口](../../src-tauri/src/runtime/conversations.rs#L7-L46)在缓存写锁内按注册表 → 原槽核验目标，完成磁盘操作、缓存更新、撤销旧代及[新代登记](../../src-tauri/src/runtime/mod.rs#L626-L667)。返回的私有交接对象只持有本区准备结果、程序、原进程、撤销通道、守卫和发布结果，不持缓存引用。[锁外完成](../../src-tauri/src/runtime/mod.rs#L669-L753)先核对预留，再等待、回收、准备、启动及发布；[原守卫](../../src-tauri/src/runtime/reservation.rs#L147-L202)继续按代次阻断迟到发布及回滚。没有释放锁后再补登记，也不回写旧缓存副本。

[会话索引发布](../../src-tauri/src/storage/conversations.rs#L193-L296)单独返回最终指针是否已经替换但目录未确认，之前的失败直接返回。已可见的未确认切换保留错误，禁用旧代；[重置](../../src-tauri/src/runtime/context.rs#L23-L97)使用 `request_queue`，检查恢复标志、版本和上下文后才写入，已可见的上下文更新沿用原同步错误和新代语义。[原目录占用检查](../../src-tauri/src/runtime/conversations.rs#L95-L131)同时检查在途预留和未回收进程的原队列号，撤销等待信号不等于释放目录。未改磁盘格式、上线授权和[审批门禁](../../src-tauri/src/runtime/shutdown.rs#L46-L72)。

### 最终专项

共 **14/14**（13.70 s）。使用可释放闸门、真实 EOF、受控回环连接、注册表持柄计数及退出确认回调。`IDLE_GRACE` 保持 1200 ms，`REAP_LIMIT` 保持 1000 ms；各自为[原等待和回收预算](../../src-tauri/src/runtime/process.rs#L469-L503)，不是命令总耗时。

| 场景 | 实测 |
| --- | --- |
| [切会话、重置与退出竞争](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L61-L219) | EOF 后缓存均可写，退出盘点取得原预留，`Retire → Draining`，撤销发送端已移除。释放闸门后至取消审批返回并核验旧句柄结束，分别 34 / 36 ms。确认只列健康并行区；取消后无关闭标记，旧代失效，新代留下可重试失败槽。 |
| [正常等待、提前结束与双区交接](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L221-L361) | 正常切换放行到准备点 1218 ms（含回收及准备），重置组长早退 15 ms。缓存中的另一项目新状态未被旧副本覆盖。同一缓存上主区切会话、并行区重置同时到达 EOF，持柄者 2 → 1 → 0，共用原截止，38 ms 完成交接，第一个交接完成不提前批准。 |
| [磁盘前后边界](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L363-L406)与[未选目录、待确认队列](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L362-L433) | 替换前失败、新目录初始化未结束、旧队列未确认均不切代。最终索引或上下文已替换但同步失败仍报 `DurabilityUncertain`，旧命令不可复用。仅重置更新原队列的上下文代，增量 1。 |
| [迟到启动、取消与显式重试](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L19-L204) | 已附着但未发布时人为通知未延长截止；约 1008 ms 观测到审批超时且保留 1 个持柄者。无审批、无临时关闭标记。迟到子进程不可发布，交接后显式重试才得到可用新代。准备期取消后即使重试先发布，原调用也不能覆盖。启动失败保留切换的失败状态与重置的 `Io` 返回约定。 |
| [跨区目录和回收失败](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L244-L360) | 旧进程未结束时抢占原会话返回 `InUse`，并行区绑定不变。macOS 组外持管道者令回收超时，原句柄仍在 `reap_retry`；禁止复用原目录，但允许并行区独立切换。释放后重试清空句柄，原目录可重新选择，每区仅 1 个有效实例。 |
| [缓存与恢复忙](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L206-L242)、[单槽中毒](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L435-L461) | 正常写锁占用及 `Recover` 均拒绝审批。单槽中毒、健康项目已另行关闭，仍返回 `Io`，不弹本机清理确认；同项目健康区继续运行。注册表隔离仍按原 [Z41](../../src-tauri/src/runtime/tests/poison/isolated_exit.rs) 另行确认。 |

**分阶段证据。** 并行区用原生提交取得执行号，持久队首为 `written`，管道刷新用户帧 1，受控子进程返回对应提问。盘点前、确认中和取消后均为 `[1,1,0]`（控制请求仅初始化），无中断或终态。再次请求并明确确认后变为 `[1,2,0]`，仅原执行落 1 个 `cancelled` 结果；切代和重试没有补发原输入。

**回归与限制。** 首次联跑 Cargo 库 **198/198**（157.38 s），临时逐名脚本启用 `--nocapture` 后，部分用例输出插入结果行，名称比对报 `ERR_ASSERTION`，应用步骤未执行。改为默认捕获后，使用相同清单重新串行核对：库 **198/198**（157.46 s）、应用 **3/3**（0.00 s），失败及忽略均 0。含全部基线和专项、退出盘点与原决定重试、跨区准备、隔离、图片切换、FIFO 与存储恢复，不与前轮累加。最终列名库 727、应用 10、文档 0，旧名均在；新增仅上述 14 项。Rust 格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，锁文件摘要未变。未改页面；未实测系统退出框、Windows 或真实 CLI，不代替 Z69。若出现同目录双重占用、提前批准或旧代发布，停止相关交接，保留原进程句柄、磁盘指针和未确认依据；成对回退命令拆锁和预留传递，保持隔离审批门禁，不重放切换、重置或中断。

<a id="z61"></a>
## Z61｜共享停止失败出口与登记失效（F-H6①、F-L1 对照）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z61](../extension-fixes-recheck-implementation.md#z61)、[复查批注](../extension-fixes-recheck.md#L141)、[时钟顺序](../extension-fixes-recheck.md#L222)，沿用 [Z57](#z57) 的真实执行与逻辑停止区分。**复现并修复两个拒绝出口清理登记过晚的问题。** 改前请求已经拒绝，主区旧租约已不可用；残留的传输确认不等于仍能写入。

### 改前基线与命中点

- 冻结 244 个文件，清单摘要前 16 位 `1fd6312e84fb318f`。锁定离线列名库 727、应用 10、文档 0。排除 30 项额外前提用例（CLI 16、归档 6、网络 2、中控 4、平台 2）。按全名串行跑 Z50、Z52、Z57、`rm4_`、原生撤权、图片等待期间停止、心跳与回执等相邻对照，**50/50**（63.76 s）。
- [隔离夹具](../../src-tauri/src/remote/registration/tests/waits.rs#L139-L208)只用临时项目、独立存储、模拟账号、本机回环和[受控子进程](../../src-tauri/src/runtime/shared.rs#L950-L1001)。先建立并行区原编辑权、重放标记和另一份独立登记，再令主区提交并取得真实提问。首次登录已成功且释放会话锁后，测试专用暂停点才允许占用连接锁或跨过原截止，确认实际进入 `stop_deadline() == None`。其余用例令会话锁忙至外层 `timeout_at` 明确返回超时，不把内部拒绝或同码回复算作命中。[阶段探针和队列核验](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries/registration.rs#L43-L195)不发第二次停止。
- 首轮 `z61_` **3/11**（16.79 s）。两个局部对照组及独立时钟测试通过。全局失效的 **8** 例（无截止 3、外层超时 5）均返回 `STALE_TARGET`、无队列正文；在任何下一帧、心跳或主动清理前，`checked`、原 socket、hello、停止请求标记均仍在，序号 3、探测 2。主区旧租约均已失效，但未同时过期的单区探测仍可能显示已确认。首轮止于登记断言，未把后续旧路由拒绝算作已验证。

### 两处复核与同输入结果

[取不到停止截止](../../src-tauri/src/remote/registration/operations.rs#L469-L493)与[外层超时](../../src-tauri/src/remote/registration/operations.rs#L494-L517)分别补一次同步 [can_publish](../../src-tauri/src/remote/registration.rs#L330-L340)，仅原登记账号过期或授权代失效才[清空瞬时证据](../../src-tauri/src/remote/registration.rs#L227-L242)。两处沿用原拒绝回复，不等待登录锁、不从局部失败推出全局失效、不增加成功路径或重试。正常返回仍执行[原登录和目标复核](../../src-tauri/src/remote/registration/operations.rs#L569-L599)。

同一批 [10 个停止测试](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries/registration.rs#L194-L249)覆盖 18 份独立场景，加时钟对照 **11/11**（16.69 s）。逐组核对前后输入和实际出口。沿用 350 ms 短窗口，表中时间从设定窗口至返回取证，含调度，不是进程预算。

| 实际分支 | 场景与观测耗时 | 清理登记 / 场景数 | 每份中断写入 / 终态 |
| --- | --- | --- | --- |
| 连接锁忙，无截止 | 单独锁忙、同时换授权代；均不足 1 ms | 1 / 2 | 0 / 0 |
| 取截止前已过期 | 请求、单区探测、两者、账号、三者；351～353 ms | 2 / 5 | 0 / 0 |
| 外层超时，管道已排队但写端未受理 | 请求、探测、请求叠加换代；352～353 ms | 1 / 3 | 0 / 0 |
| 外层超时，中断已刷新、终态暂扣 | 请求、探测、账号、探测叠加换代；352～355 ms | 2 / 4 | 1 / 1，回复后放行 |
| 外层超时，取消已保存、最终只读核对等待 | 请求、探测、三者同时到期、请求叠加换代；352～354 ms | 2 / 4 | 1 / 1，回复前已结算 |

- **隔离。** 10 份局部失败保留原连接、序号、双区探测和请求标记。仅请求过期或锁忙仍能读主区；探测过期则主区旧租约和已确认状态均失效。[并行区](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L105-L176)原编辑权、原确认窗口和队列指纹不变，重复编辑帧仍被拒绝，新只读请求成功。8 份全局失效在下一帧前即为无连接、无问候、未检查、序号和探测均 0，原请求与编辑证据清空；[双区旧租约和旧路由](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L439-L468)均拒绝，不能重发状态。18 份[独立登记](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L200-L228)原租约及只读验证均通过，队列、管道不变。
- **写入和结算。** 主区队首 `written`、目录无待确认，初始刷新计数 `[1,1,0]`（控制帧仅初始化）。无截止未进入授权；排队组看见[预留未受理](../../src-tauri/src/runtime/stream.rs#L1542-L1550)，返回后释放写端，预留消失且未置中断。已写组为 `[1,2,0]`，无第三次升级授权；暂扣终态时仍为原执行且无故障。放行后或原已保存时均只有 1 个 `cancelled` 结果、1 份匹配的待报记录和 1 个原执行终态。最终只读等待只遇忙一次，等待期间队列指纹、目录确认和报告通知均未变化。无补发，未将请求截止升级为进程超时。
- **F-L1 不换序。** [原换算提取为可注入时钟的同一函数](../../src-tauri/src/runtime/shared.rs#L66-L94)，先单调钟再墙钟。[时钟替身](../../src-tauri/src/runtime/shared/stop_probe.rs#L12-L45)令账号初始余量为 500 ms，两次采样间抢占 0 / 1 / 17 / 499 ms，换算截止相对首次采样为 500 / 499 / 483 / 1 ms，500 或 501 ms 无预算。请求或连接还剩 90 ms 时取更早者，已过期不重置。保持[写端非阻塞授权](../../src-tauri/src/runtime/shared.rs#L461-L514)、[最早截止](../../src-tauri/src/runtime/stream.rs#L1608-L1644)和 [Z52 一次有界只读复核](../../src-tauri/src/runtime/shared.rs#L1115-L1159)。

**联跑与限制。** 离线串行按全名核对库 **135/135**（128.78 s），失败和忽略 0，含原基线 50 项及新增 11 项，不与前轮累加。登记 87、时钟 1、关闭归属 13、控制 4、跨区 FIFO 5、报告 15、隔离退出 10。最终列名库 738、应用 10、文档 0，原名均保留；本项未运行应用测试。格式、默认和 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁文件摘要未变。未改存储、协议、界面或生产远程开关，未测真实中控、账号、CLI、Windows 或完整 Z69。若发生旧授权成功、健康区误撤销或重复中断，停止共享停止入口，保留原执行、队列及报告，隔离旧连接，回退本次出口改动；不恢复旧凭据、不重放请求。

<a id="z62"></a>
## Z62｜共享结算作用域与私有化去重（F-H6③）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z62](../extension-fixes-recheck-implementation.md#z62)、[复查批注](../extension-fixes-recheck.md#L145)及 [Z57](#z57)。**复现的是矛盾结算仍返回原收据，不是重复派发。** 共享查证、带图预检及最终去重现已拒绝明确矛盾；桌面改写产生的私有结果不会因此丢掉原提交的去重依据。

### 改前与首轮

- 冻结 245 个文件，清单摘要前 16 位 `f7e0b5b5141dcbad`。锁定离线列名库 738、应用 10、文档 0，按原配置排除 30 项（CLI 16、归档 6、网络 2、中控 4、平台 2）。原共享收据、Z51、Z57、Z53 图片等待、跨区、撤权及 Z61 相邻基线按全名串行 **37/37**（32.78 s）。仅用隔离存储、回环登记与 JPEG 替身、受控 Node 子进程。
- 新 `z62_` 首跑 **4/7**（5.39 s）。以同版已结算队列逐个改变证据，分别观察原号查询、原生图片预检、控制帧回复和独立调用最终写入器。文本与带图均复现：ACK 后显式异范围、空串、`null`、数组、对象、数字共 **12/12** 误返回成功；仍有待报记录时结果或报告绑定矛盾 **14/14** 误成功；普通共享索引被改成直接命令 `written` **2/2** 误成功。上述误判均无额外下载和写入。真实私有结算、合法共享、旧格式正例及缺失原绑定对照通过。
- 改前补测 **2/4**（2.23 s）。只剩 `runId` 指向原执行的冲突也未拒绝，扩充后待报组 **16/16** 误成功。第二个 GET 已抵达后，另一个本地写入器才完成同号执行并结算；合法与随后注入异范围的请求都收到了成功。另范围同号、用户发布待确认和报告 ACK 见证对照通过。首修后 **10/10**（6.79 s）；再通过本机回答覆盖成功和失败，新增定向 **1/1**（2.60 s，8 组组合）。各轮有重叠，不相加。

### 判定与兼容边界

[原号查证](../../src-tauri/src/runtime/shared.rs#L773-L789)、[图片预检](../../src-tauri/src/runtime/shared/images.rs#L321-L353)与[最终入队](../../src-tauri/src/runtime/submission.rs#L505-L545)均走 [Access::receipt](../../src-tauri/src/runtime/shared.rs#L145-L233)。每次在[原槽](../../src-tauri/src/runtime/queue.rs#L586-L622)内读取一次[确认视图](../../src-tauri/src/storage/sessions.rs#L682-L697)，复用[原生唯一性、代次与处置](../../src-tauri/src/runtime/submission.rs#L234-L389)，不跨下载持锁或缓存查无结果。保留原范围、客户端号、本机映射、提交与执行绑定、首版指纹和重试载荷检查。共享提交不允许直接命令，只接受 `saved` 或原有缺省值。

对已离队且有执行的收据，在同一快照核对匹配结果。`sharedScope` **存在**就必须等于已验证的原提交范围，显式 `null` 不当缺失处理。[待报核验](../../src-tauri/src/runtime/shared.rs#L235-L255)与[逻辑控制](../../src-tauri/src/runtime/shared/controls.rs#L57-L80)共用；条目号、执行号或 `runId` 任一指向该执行时，都要通过 [Report::checked](../../src-tauri/src/storage/reports.rs#L114-L151)。不要求 ACK 后仍保留报告，也不以无关条目的报告否定本条收据。

[桌面保存](../../src-tauri/src/runtime/queue.rs#L700-L728)会撤掉条目的共享字段，[私有结算](../../src-tauri/src/storage/closing.rs#L396-L417)本来就不写共享范围。无范围且无矛盾待报记录时，只要能独立证明原提交、唯一执行及处置，就仅投影[原收据四字段](../../src-tauri/src/runtime/shared.rs#L287-L289)：客户端提交号、条目号、草稿修订、原队列版本。**兼容限制：** 仅凭无范围结果不能区分旧格式、合法私有改写和字段遗失，不根据时间戳或展示元数据推断来源，不认定该结果可共享，不补写、不迁移。原绑定或处置无法证明时返回 `QUEUE_OUTCOME_UNKNOWN`，不降为查无；证据完整但重试载荷不同仍为 `SUBMISSION_CONFLICT`。不改变本机处置、持久格式、IPC、报告投递或权限开关。

### 取证方式与结果

[原始提交及私有改写](../../src-tauri/src/remote/registration/tests/waits/receipts/settled.rs#L26-L260)先暂停，文本初次 GET 0、两张图片初次 GET 2；追加确认版本 +1、条目 1，尚无用户帧。桌面实际 `Begin → Save`，修订 1 → 2 → 3，带图保留一张原 JPEG，原提交号与指纹未动。改写后及执行中仅见私有占位，原预览句柄无效，不提供文本、图片、编辑、停止、运行号或核对权。显式恢复后管道刷新 1 个用户帧，队首 `written`，子进程实收并提问；[本机回答或中断](../../src-tauri/src/runtime/shared.rs#L990-L1046)后，成功、失败、取消均各有唯一原执行结果，目录无待确认。共享报告 1、私有报告 0，成功与失败不发中断，取消只发 1 次。

[逐入口比较](../../src-tauri/src/remote/registration/tests/waits/receipts/settled.rs#L262-L327)检查完整回复、队列指纹、提交数、附件文件数、管道刷新、待报和确认视图计数及报告通知。下表增量从对照样本就绪开始，不含首次提交或明示的竞争写入；最后一列按新增入队 / CLI 帧 / 报告计。

| 场景 | 判定 | GET | 增量 |
| --- | --- | ---: | --- |
| [共享完成、ACK 前后与私有结算](../../src-tauri/src/remote/registration/tests/waits/receipts/settled.rs#L329-L405) | 同号同载荷只返原收据；改正文、图片顺序或把文本改为带图，原号可查但提交冲突 | 0 | 0 / 0 / 0 |
| [结果范围、待报记录、原绑定与缺字段](../../src-tauri/src/remote/registration/tests/waits/receipts/settled/evidence_cases.rs#L4-L167) | 12 + 16 + 22 + 22 组反例均拒绝，包括重复结果、重复索引、错误代次、格式损坏与绑定缺失；无成功载荷 | 0 | 0 / 0 / 0 |
| [同客户端号不同范围](../../src-tauri/src/remote/registration/tests/waits/receipts/settled/evidence_cases.rs#L169-L224) | 另范围查无原收据、无原报告，预检不命中；独立授权并显式新增后，两范围各查各自的不同条目。表中仅计查证与预检 | 0 | 0 / 0 / 0 |
| [确认见证与旧格式](../../src-tauri/src/remote/registration/tests/waits/receipts/settled/evidence_cases.rs#L226-L308) | 用户写待确认及 ACK 后像不符拒绝；仅 ACK 待确认且后像精确匹配时允许去重，报告读者仍见原基线。缺 `kind`、无范围、仅保留终态必要字段但原号可证时不新增权限 | 0 | 0 / 0 / 0 |
| [第二次 GET 期间才出现结算](../../src-tauri/src/remote/registration/tests/waits/receipts/settled.rs#L407-L471) | 合法重复返回先完成者的原收据；异范围拒绝。两份独立夹具均只保留竞争方的 1 个提交、1 个结果、1 份报告和 2 张附件，返回后指纹不变 | 各 2 | 0 / 0 / 0 |

**最终回归与限制。** 离线按全名串行 `z62_` **12/12**（10.10 s），四组共 72 份反例误判 0。联跑库 **198/198**（168.52 s，登记 99、运行时 87、存储 12），失败和忽略 0；含全部 37 项基线、12 项新增、Z57、Z61、原生提交、图片、FIFO 及报告恢复，不重复计数。最终列名库 750、应用 10、文档 0，原名均保留；本项未运行应用测试。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁摘要未变。未改界面，未实测真实账号、中控、图片服务、CLI 或 Windows，不代替 Z69。若出现矛盾收据获准、私有数据暴露或重复写入，停止相关共享提交及查证，保留原索引、队列、结果、报告与确认见证；成对回退共享判定和报告校验提取，不补写范围、不重放提交或下载。

<a id="z63"></a>
## Z63｜压缩终态的分片一致性（F-H5②）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z63](../extension-fixes-recheck-implementation.md#z63)、[复查批注](../extension-fixes-recheck.md#L124)、[Z47](extension-fixes-gap-implementation.md#z47)、[Z48](extension-fixes-gap-implementation.md#z48)。**三协议均复现并修复：终态后的非法内容在同一读取块内被拒，换到下一块却被提前放行。** 下面的块指 `reqwest::Response::chunk()` 实际返回，不是 TCP 包或 socket 写入次数。

### 改前证据

- 冻结 247 个文件，清单摘要前 16 位 `dd77ac482a6c388d`。锁定离线列名库 750、应用 10、文档 0，排除 30 项额外前提（CLI 16、归档 6、网络 2、中控 4、平台 2）。原 Z47、Z48、三协议终态与 Z53 跨区串行基线 **37/37**（22.37 s）。独立临时数据根、合成输入、回环监听器与受控子进程；不读取真实配置、历史或网关。
- 新夹具首次编译 `E0277`：写入观察器引用的 `Cell` 不满足 `Send`，未进入测试。换为原子计数，未改生产签名。首跑 **0/4**（4.80 s）：[纯解码](../../src-tauri/src/providers/tail_tests.rs#L183-L224) 45,976 次中与整块不同 120 次，与规定判定不符 6,567 次（含原来不接受合法注释）；原生整段复核首先在注释失败。回环固定长度 480 次，312 次失败于判定或缺少体结束证据，其中 264 次在尚有未读尾部时成功。保活与异常响应 24 组中 12 组不符。
- [预先发完两个 HTTP 块](../../src-tauri/src/providers/tail_tests/relay.rs#L359-L387)及真实认领补测 **0/3**（4.85 s）。两个块与结束块一起写完，以实际读取偏移确认：12 份均只消费第一块。真实认领 10 组均在第二阶段放行前提前成功，故改前未触发后续取消、超限等操作。下表错误尾帧使用相同 LF 字节流；分隔组在观察到终态所在块后才允许发尾部，另列已发完两块的 CRLF + BOM 对照。数字为已读取字节 / 完整实体字节。

| 协议 | 改前整块 | 改前分隔 | 修后分隔 | 已发完两块，改前 → 修后 |
| --- | --- | --- | --- | --- |
| Messages | 409/409 拒绝 | 386/409 成功 | 409/409 拒绝 | 401/427 → 427/427 |
| Chat Completions | 169/169 拒绝 | 146/169 成功 | 169/169 拒绝 | 155/181 → 181/181 |
| Responses | 498/498 拒绝 | 475/498 成功 | 498/498 拒绝 | 486/512 → 512/512 |

### 修复和兼容性

1. **协议正文。** [专用解码](../../src-tauri/src/providers/decode.rs#L537-L617)只在首次协议完成时报告转换，不将该信号当成 HTTP EOF。Messages 仍要求文本块闭合、合法停止原因及 `message_stop`。Chat 必须有正文与 `finish_reason=stop`，可带停止后用量帧，首个 `[DONE]` 才是终止标记。Responses 仍要成功的 `response.completed` 和一致的流式、分项、聚合证据；额外 `[DONE]` 没有本地兼容依据，不能代替完成事件或作为额外终态放行。未改 Z64 的字段准入。
2. **响应体尾部。** 仅[已绑定压缩角色](../../src-tauri/src/providers/cli.rs#L456-L484)继续[读到 HTTP 消息体结束](../../src-tauri/src/providers/cli.rs#L490-L567)。[尾行检查](../../src-tauri/src/providers/decode/summary.rs#L13-L34)跨块复用行缓冲，允许 ASCII 空白及行首冒号、LF 或 CRLF 结束的完整 UTF-8 注释。注释不进入正文。重复终态、第二条消息、错误、拒绝、调用、额外内容、裸 CR 隐藏字段、二次 BOM 和非注释数据起始均按 `Upstream` 拒绝；缺终态、终止分隔符截断、未闭合或非法编码注释为 `Invalid`。无效正文已可判定时立即拒绝，不为它等待无关的剩余响应体。
3. **实际下发。** HTTP 体结束后仍须通过 [finish](../../src-tauri/src/providers/decode.rs#L606-L665)、[实际 Messages 重解](../../src-tauri/src/providers/decode/summary.rs#L36-L46)及[编码总量和链接检查](../../src-tauri/src/providers/cli/output.rs#L5-L61)，才[发布完成和写入](../../src-tauri/src/providers/cli.rs#L600-L612)。保留[禁重试、10 s 连接与 90 s 总请求超时](../../src-tauri/src/providers/mod.rs#L189-L198)、[原取消和下游断开竞争](../../src-tauri/src/runtime/relay.rs#L381-L428)、上游 16 MiB、编码后含头与末帧 32 MiB，不增加等待窗口。普通请求和工具轮不等 HTTP 尾部。

### 边界补测

- 首轮修复后专项 **7/7**（10.87 s），原基线 **37/37**（22.44 s）。[真实上限同流反例](../../src-tauri/src/providers/tail_tests/limit.rs#L6-L118)首测 **0/1**（1.62 s）：第 16,777,216 字节已非法，若下一个超限字节同块返回则为 `TooLarge`，分块则为 `Upstream`。仅压缩在超限块中先检查剩余预算内的前缀，不解析超限字节。复测 **1/1**（1.73 s）：恰满成功，首个非法字节在预算内两种均 `Upstream`，在预算外均 `TooLarge`，失败无成功前缀。
- [提前拒绝](../../src-tauri/src/providers/tail_tests/relay.rs#L389-L422)和损坏注释补测 **1/2**（1.79 s）。Messages 与 Chat 已收到停止原因但正文全空白或声明工具停止，若后续终止符一直不来，4 组仍等到网络超时。改为第一次停止原因封闭正文时核验，合法正文仍需协议终态和完整 HTTP 体。复测 **2/2**（0.60 s），4 组在无终止符、无 EOF 时即 `Upstream`；损坏注释在各切点保持 `Invalid`。

### 最终专项

`z63_` **10/10**（13.03 s）。[同源样本](../../src-tauri/src/providers/tail_tests.rs#L16-L181)采用 LF 和带绝对流首 BOM 的 CRLF 两版。纯解码逐一试整块、逐字节及每个二分点（含中间空块）。[回环读取](../../src-tauri/src/providers/tail_tests/relay.rs#L119-L315)实跑 `relay_checked`，固定长度按整块、终态边界、多个关键点及逐字节四组切分；观察器只记每次实际读到的累计偏移、首次协议完成所在块末端和 HTTP 体结束，不把一次写入假定为一次读取。已确定拒绝的流可提前终止，不要求读完余部。

| 协议 | 纯解码次数 | 与整块不一致（前 → 后） | 固定长度 POST | 逐字节组实读块 | 尾部未读却成功（前 → 后） |
| --- | ---: | ---: | ---: | ---: | ---: |
| Messages | 16,953 | 40 → 0 | 152 | 14,847 | 84 → 0 |
| Chat Completions | 7,138 | 44 → 0 | 160 | 5,878 | 90 → 0 |
| Responses | 21,885 | 36 → 0 | 168 | 19,519 | 90 → 0 |

- [判定与下发](../../src-tauri/src/providers/tail_tests/relay.rs#L273-L357)：纯解码 45,976 次、固定长度回环 480 次，预期分类不符均为 0。每协议 4 类合法输入（无尾部、空白、多行注释、含标记字样的注释）× 两版 × 四种切分，共 96 份成功；都读到 HTTP 体结束，完成前实际成功字节 0，正文、完成通知及下游 `message_stop` 各 1，无调用。其余 384 份无下游头或正文。原生[整段复核和坏注释切分](../../src-tauri/src/providers/tail_tests.rs#L226-L253)仍拒绝拼接第二条消息。
- [长连接、截断与超时](../../src-tauri/src/providers/tail_tests/relay.rs#L424-L466)：保持 TCP 连接，合法 `Content-Length` 或 chunked 结束块均足以结束压缩。已发完双块的 12 份均观测到两次正文读取；空白及注释通过，重复和错误拒绝。声明长度多 1 字节而断流，三协议均 `Network`。不发送 HTTP 结束块时，有、无协议终态共 6 份均因请求超时返回 `Network`（[仅测试缩短单次请求](../../src-tauri/src/providers/cli.rs#L450-L456)至 350 ms，实测 353～354 ms），未扩充生产预算。已明确空白或错误的未结束响应 0～2 ms 内拒绝；普通请求收到协议终态则不必等 HTTP 体结束。
- [实际认领](../../src-tauri/src/runtime/tests/streaming/compaction/trailing.rs#L14-L128)：三协议终态已读、HTTP 未结束时仍处于 `Response / Open`，分别放行无语义尾部、取消、追加非法数据。成功仅 1 份；拒绝和取消各只返回一个 422，无 200 前缀。Messages 终态后续传空白，读到 16,777,217 字节报 `TooLarge`。10 组每次认领 1 个 POST、1 条请求记录、1 个原用户帧，再次访问无增量。编码后 32 MiB 上限和跨帧链接保护沿用 [Z48 的真实写入器与缩小边界对照](../../src-tauri/src/providers/cli/output.rs#L70-L119)，未把缩小边界写作全尺寸传输。
- **联跑首轮 99/100**（71.68 s）。`z48_peer_stream_and_explicit_resume` 在 `run.as_mut().poll(cx).is_pending()` 失败：Chat 测试的首段已送完整空白停止帧，新增的立即拒绝使其不能再作为挂起请求。仅将[该夹具](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L627-L658)暂停点移到首帧最后一个分隔字节前，放行时补回该字节，字节流、原断言、时限及普通区均未改。与 `z63_impossible_stop_does_not_wait_for_a_marker_or_close` 配对 **2/2**（1.98 s）：三协议并行区均在终态前收到普通正文、追踪仍为 `Open`；主区原认领重复 POST 增量 0，只有明确继续才增加一次。

**最终回归与限制。** 同一份逐名清单重验库 **100/100**（71.21 s），失败和忽略 0；含全部基线和专项、原生与转换工具轮、连接断开、[单次消费](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L684-L746)、[CLI 独立边界](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L381-L406)及[步骤预算](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L205-L258)，不累加。最终列名库 760、应用 10、文档 0，原名保留，仅新增 10 项；应用测试未运行。补测后格式检查曾报 `check_summary` 一处换行，串联的 Clippy 当次未执行；修正后格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁摘要未变。未改页面；未实等生产 90 s，未测真实网关、已安装 CLI、Windows 或 Z69 全量。可结束 HTTP 消息体的保活连接未阻塞；持续发送且不结束消息体的网关不作为已完成摘要，仍受取消、请求超时和大小上限约束。若受支持的完整响应体阻塞、出现提前释放或重复 POST，暂停专用压缩，保留原认领及失败阶段，成对回退读取与尾部校验改动，不重试、不放行未复核内容。

<a id="z64"></a>
## Z64｜Responses 可选字段与推理事件（F-H5①③）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z64](../extension-fixes-recheck-implementation.md#z64)、[评审批注](../extension-fixes-recheck.md#L126)及 [Z63](#z63)。**不采纳把显式 `null` 当缺省或放行 `content_part` 中 `reasoning_text` 的兼容建议。** 本地能证明这些输入会被拒绝，不能证明它们是受支持网关的合法摘要。另行复现了相反的问题：部分明确未完成、拒绝、调用或归属矛盾的项被放行。只收紧专用压缩的 Responses 分支。

### 依据与改前证据

- [Z48 约定](../extension-fixes-gap-implementation.md#L173-L181)要求完成、非空白正文、无拒绝或调用且流式与最终正文一致。[模型设置](model-settings.md#L29-L30)及[回环样本](../../src-tauri/src/providers/model_tests.rs#L346-L405)支持公开摘要与正文分开，允许推理项缺省状态；[终态对照](../../src-tauri/src/providers/terminal_tests.rs#L272-L316)支持聚合正文及消息状态缺省。没有本地契约证明空值可代替缺省，或可将任意推理内容事件作为正文、公开摘要或可忽略的合法网关变体。未依据外部服务作推断。
- 冻结 253 个文件，清单摘要前 16 位 `57915a54c845801f`。锁定离线列名库 760、应用 10、文档 0；排除额外前提 30 项（CLI 16、归档 6、网络 2、中控 4、平台 2）。三协议终态、公开摘要、工具、压缩、Z63 和请求归属相邻基线按全名串行 **38/38**（36.07 s）。
- 新专项首跑 **3/9**（1.87 s）。97 格中有 35 格误放：字段 18、内容事件 3、归属 11、拒绝或调用 3。另补等聚合错项、索引与推理事件后 **0/2**（1.10 s），25 格中 17 格误放。整块、逐字节及本机 `relay_checked` 结果一致，不能归因于 Z63 的读取切点。
- 首修 **11/11**（3.09 s）。补测 **1/2**（2.42 s）：5 份真实认领通过；12 格额外对照中，初始正文冲突 2、无归属双推理项 1、畸形容器 2、不完整详情 1、公开摘要片段带拒绝 1、无效最终 ID 1，仍会误放。补齐后定向 **2/2**（2.41 s）。以上轮次不累加。

### 字段 × 事件判定

[字段矩阵](../../src-tauri/src/providers/tail_tests/responses.rs#L134-L239)每行 7 格，顺序固定为 **缺省 / 显式 `null` / 合法值 / 数字 / 矛盾值 / `in_progress` / `failed`**。状态的合法值为 `completed`、矛盾值为 `incomplete`；`output_text` 的合法值与正文相等，末三格均为不相等的字符串。`Y` 通过、`U` 为 `Upstream`、`I` 为 `Invalid`。普通列是同样输入在通用流式解码器上的实测，不是压缩准入条件。

| 位置 | 压缩预期 | 改前 | 改后 | 普通改前 / 改后 |
| --- | --- | --- | --- | --- |
| `response.completed` 顶层 `status` | `UUYUUUU` | `UUYUUUU` | `UUYUUUU` | `UUYUUUU` / `UUYUUUU` |
| `response.completed` 的 `output_text` | `YUYUUUU` | `YUYUUUU` | `YUYUUUU` | `YYYYYYY` / `YYYYYYY` |
| 最终 `message.status` | `YUYUUUU` | `YUYUUUU` | `YUYUUUU` | `YUYUUUU` / `YUYUUUU` |
| 最终 `reasoning.status` | `YUYUUUU` | `YYYYYYY` | `YUYUUUU` | `YYYYYYY` / `YYYYYYY` |
| `output_item.done` 消息状态 | `YUYUUUU` | `YUYUUUU` | `YUYUUUU` | `YYYYYYY` / `YYYYYYY` |
| `output_item.done` 推理状态 | `YUYUUUU` | `YYYYYYY` | `YUYUUUU` | `YYYYYYY` / `YYYYYYY` |
| `output_item.added` 消息状态 | `YUYUUYU` | `YYYYYYY` | `YUYUUYU` | `YYYYYYY` / `YYYYYYY` |
| `output_item.added` 推理状态 | `YUYUUYU` | `YYYYYYY` | `YUYUUYU` | `YYYYYYY` / `YYYYYYY` |

| 事件与样本 | 专用压缩预期 | 首测实际 | 修后实际 |
| --- | --- | --- | --- |
| [内容分片 added / done](../../src-tauri/src/providers/tail_tests/events.rs#L29-L58)，各 8 格 | 正确消息的 `output_text` 各 1 Y；推理项、消息项或无归属的 `reasoning_text`、拒绝、调用、错误类型归属或 ID 均 U | added 多放 2，done 多放 1；`reasoning_text` 未误放 | 各 1 Y、7 U |
| [输出归属](../../src-tauri/src/providers/tail_tests/events.rs#L60-L109)，12 格 | 同项一致 1 Y；错项、丢项、歧义、ID 或索引矛盾 11 U | 12 Y | 1 Y、11 U |
| [完成与拒绝](../../src-tauri/src/providers/tail_tests/events.rs#L158-L219)，13 格 | 缺完成 1 I；仅推理、拒绝、调用、错误、未完成或正文矛盾 12 U | 1 I、9 U、3 Y | 1 I、12 U |
| [部分文本和嵌套类型](../../src-tauri/src/providers/tail_tests/events.rs#L221-L276)，10 格 | 正确正文与项内非可见内容 2 Y；聚合相等但正文错项、越界、畸形索引或摘要片段矛盾 8 U | 9 Y、1 U | 2 Y、8 U |
| [独立推理事件](../../src-tauri/src/providers/tail_tests/events.rs#L278-L315)，5 类 × 3 | `reasoning_text.delta/done`、`reasoning_summary_part.added/done`、`reasoning_summary_text.done` 各按正确推理项 / 消息项 / 不存在项判 `YUU`，均另有合法正文 | 各 `YYY` | 各 `YUU` |
| [初始内容与歧义](../../src-tauri/src/providers/tail_tests/events.rs#L317-L368)，12 格 | 空初值、正确前缀、旧式唯一归属、双项显式定位 4 Y；其余 8 U | 12 Y | 4 Y、8 U |

### 改动和边界

- [项检查](../../src-tauri/src/providers/decode/summary.rs#L149-L182)不再遇到推理项就跳过状态和拒绝检查。只有临时 `added` 允许 `in_progress`，它不提供终态证明。`done` 及完成数组内的显式状态必须为 `completed`。顶层仍要求明确成功，不接受缺省。没有放宽 [通用完成解析](../../src-tauri/src/providers/decode.rs#L243-L311)。
- [专用事件](../../src-tauri/src/providers/decode/summary.rs#L248-L327)只保留定位证据和可见正文；[完成核验](../../src-tauri/src/providers/decode/summary.rs#L184-L246)按输出位置、类型及提供的原 ID 对照，检查初始前缀、分项增量与完成正文。旧式无定位正文仍按整体比对，不能因为推理项排在前面就把正文当成推理。无定位的公开摘要沿用已有首项规则，但多个推理候选时拒绝。独立 `reasoning_text.*` 仅核对归属，不新增读取、展示或记录推理正文的路径；这不等于允许 `content_part.*` 中的同名类型。
- [公开摘要开关](../../src-tauri/src/providers/tail_tests/events.rs#L111-L156)在显式定位及原有缺省样本各跑两档，公开摘要转换为 1 / 0 块，正文始终 1 份。[非公开片段与工具续轮](../../src-tauri/src/providers/tail_tests/events.rs#L370-L432)以无语义标记和两段可见增量验证，两档公开块均 0，最终重解正文相同。普通已声明工具调用 1，原号续轮通过，异号或无绑定拒绝，同流不得当作压缩摘要。只保留合成场景名称和计数，无请求、消息或推理原文。

**实际下发与结算。** [矩阵取证](../../src-tauri/src/providers/tail_tests/responses.rs#L32-L132)共 134 格（字段 56、事件 78），每格独立比较纯解码整块、逐字节及回环 `relay_checked`。31 格通过、102 格 `Upstream`、1 格 `Invalid`，与预期差异 0。每次 1 个本机 POST，校验前成功字节 0；通过时下游整段重解与可见正文一致、消息起止各 1，无工具调用；拒绝时未写出成功响应。另用[真实压缩认领](../../src-tauri/src/runtime/tests/streaming/compaction/responses.rs#L4-L65)分测合法摘要、聚合空值、未完成推理项、错误归属及不支持的内容类型。均确认原队首已写、无目录待确认；中继未改变持久队列，原用户帧 1、POST 1、重复访问增量 0。合法样本附独立 CLI 压缩边界后成功，另外 4 份各仅返回一个 422，未先写 200。受控注入同一执行的终态两次，均只结算 1 次，报告 0。

**回归与限制。** `z64_` 最终 **14/14**（5.99 s）；离线逐名联跑库 **114/114**（78.30 s），失败和忽略 0，包含基线 38、Z63 全部 10 项、新增 14 项、[普通主子工具续轮及不重试](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs#L472-L662)，不累加。最终列名库 774、应用 10、文档 0；原名保留，应用测试未运行。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0。通用解码、中继、原终态测试、工具归属及两份锁文件与冻结版本相同。未改页面；未验证真实网关、已安装 CLI、Windows 或 Z69 全量。若受支持的合法样本发生误拒，保留原执行、失败阶段及脱敏判定，暂停相关压缩，仅回退对应专用校验，不全局忽略空值，不补发或切换模型。

<a id="z65"></a>
## Z65｜压缩首写取消与短写回归（F-L2）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z65](../extension-fixes-recheck-implementation.md#z65)、[复查批注](../extension-fixes-recheck.md#L224)与 [Z63](#z63)。**复现并修复两个问题：写端尚未接受完整 HTTP 头就追加了 SSE 错误；摘要尚在交付时，过早的 CLI 边界和结果可以确认压缩成功。** 未观察到改前已有两条状态行，不能据此把标志简单移到整段写完后。

### 改前取证

- 冻结 256 个文件，清单摘要前 16 位 `f3b48133f286de49`。锁定离线列名库 774、应用 10、文档 0。按原规则排除需额外前提的 30 项（CLI 16、归档 6、网络 2、中控 4、平台 2）。压缩、流首、原生与合成输出、链接、请求追踪和中继相邻基线 **49/49**（40.51 s）。使用独立临时数据根、本机回环、受控进程、内存链接替身，不访问外部网关或对象服务。
- 在[原写入观察器](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L53-L94)外加[可暂停写端](../../src-tauri/src/runtime/tests/streaming/compaction/delivery.rs#L12-L187)。每次正写最多 7 字节直至指定偏移；`Pending` 实际登记 waker，以通知确认暂停，恢复后每次最多 11 字节。另测一次 `Ok(0)` 后可写、读端 EOF 后写端可写、持续 `BrokenPipe`。以写端实收字节核验完整头、正文、错误数和状态行，模型完成信号只用于定位校验阶段。
- 首轮 `z65_` **2/6**（16.22 s）。Messages 的 7 个偏移 × 5 种动作共 35 组，15 组错误：0 字节时取消收到 105 字节裸 SSE，零写或读端关闭均收到 103 字节裸 SSE；在 1、9、17、95 字节暂停时同样各追加了 105 或 103 字节。持续断连不增加字节；恢复可写完整交付对照通过。另在 0、9、96、108 字节暂停时注入原执行的合法边界及成功结果，4/4 错误发布了 `Compacted`、更新上下文并写入成功结果。
- 首修后原输入 **6/6**（16.80 s）。扩展夹具首次编译 `E0499`，`Events` 和异步块重复可变借用写端，未进入测试。将缓冲器构造放到异步块内，扩展 **4/4**（7.98 s）。再将取消与错误写端恢复拆开，定向 **1/1**（1.70 s）。

### 实际写入与交付判定

[写入进度](../../src-tauri/src/providers/cli/output.rs#L10-L54)归[外层取消竞争](../../src-tauri/src/runtime/relay.rs#L389-L399)持有，每次 `poll_write` 返回 `Ready(Ok(n))` 时同步累计，记到固定成功头长度即止。`Pending`、零写、写失败和内存缓冲都不增加进度。[流式首段](../../src-tauri/src/providers/cli.rs#L472-L493)和[校验后的整段](../../src-tauri/src/providers/cli.rs#L612-L620)使用同一写端；取消丢弃内部 future 后进度仍可见。错误回复不重新进入成功写端。

[错误出口](../../src-tauri/src/runtime/relay.rs#L20-L42)按实际进度分流：0 字节可写时只发原 422 JSON；已开始但头未完时不再写，已处理的连接返回后由[监听任务关闭](../../src-tauri/src/runtime/relay.rs#L112-L120)；完整 SSE 头后只尝试一次既有流错误。`Completed` 仍表示上游及待发内容通过校验，[整段交付结束](../../src-tauri/src/runtime/relay.rs#L456-L486)才进入 `Boundary`。现在[压缩确认](../../src-tauri/src/runtime/relay.rs#L571-L591)不再接受 `Delivery`，也仍要求无失败、[有效本机边界](../../src-tauri/src/runtime/stream.rs#L1177-L1195)和[原执行结果](../../src-tauri/src/runtime/process.rs#L733-L785)。未改变普通工具授权时机、取消优先级、原超时或压缩预算。

### 实收字节与隔离

[主矩阵](../../src-tauri/src/runtime/tests/streaming/compaction/delivery.rs#L203-L372)的成功头 96 字节，其中状态行 17 字节。表内数字为最终实收总长度，非写入调用次数；每格均按完整错误或原始前缀检查。

| 暂停时已收成功字节 | 取消后可写 | `Ok(0)` 后可写 / 读端 EOF 后可写 | 持续断连 | 恢复继续原成功写入 |
| --- | ---: | ---: | ---: | ---: |
| 0 | 190，单条 422 | 188 / 188，单条 422 | 0 | 516 |
| 1、9、17、95 | 分别保留原长度 | 两种均仅保留原长度 | 仅保留原长度 | 各 516 |
| 96，完整头 | 201 | 199 / 199 | 96 | 516 |
| 108，部分正文 | 213 | 211 / 211 | 108 | 516 |

- [错误本身阻塞](../../src-tauri/src/runtime/tests/streaming/compaction/delivery/isolation.rs#L95-L128)：取消先胜出，再观察错误帧的 `Pending`。0、96、108 字节恢复后只收到一次对应错误；9 字节未放行写端也能结束，实收 9，无追加。`BrokenPipe` 时不以尝试次数推断已送达。所有分组至多一条 HTTP 状态行、无裸 SSE 或重复错误。
- [转换与末字节](../../src-tauri/src/runtime/tests/streaming/compaction/delivery/isolation.rs#L130-L199)：Chat、Responses 各 6 组，恢复后各实收 813、796 字节。Messages 已写 515/516 字节时取消，仍不确认成功；若恢复，最终正文逐字节相同，写完前的边界不会沿用。恢复后无新边界仍失败，另给新的有效边界才成功。[暂停期早到终态](../../src-tauri/src/runtime/tests/streaming/compaction/delivery.rs#L373-L393)四个点均未发布压缩、未记成功、未更新上下文。
- [双区](../../src-tauri/src/runtime/tests/streaming/compaction/delivery/isolation.rs#L6-L93)：三协议主区自动压缩已完成校验但首字节仍阻塞，另一区普通请求在协议终态前已读到首片，状态为 `Open`，随后正常结束。每区 1 个 POST、1 个用户帧；取消主区后只保留一次失败维护尝试，原条目等待、未新增结果或报告。[四模式内存通道](../../src-tauri/src/providers/cli/output.rs#L154-L204)对普通 / 压缩 × 内联 / 链接，分别验证容量 1、95、96、104 的实收前缀，未把缓冲算作已发。保留[链接命中拒绝](../../src-tauri/src/providers/cli/output.rs#L119-L152)和[校验前取消](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L506-L552)对照。

**分阶段与最终回归。** [原始认领](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L143-L171)核对项目区、原执行、压缩角色、管道受理、队首 `written`、用户帧刷新 1 和替身返回压缩状态。最终逐字节出口核对 48 组（主矩阵 35、转换 12、末字节取消 1）均符合预期。每份独立认领上游 POST 1，同号重复访问增量 0；交付前后队列指纹不变、无目录待确认。另向原执行注入边界并重复同一终态，未交付组不记成功、不改为新用量、无报告增量。`z65_` **11/11**（25.35 s）；离线串行联跑库 **137/137**（110.29 s，失败和忽略 0），逐名包含原基线 49、Z63 全部 10、Z64 全部 14、本项 11 和 7 项本地链接中继对照，集合重叠不累加。最终列名库 785、应用 10、文档 0，旧名保留；应用测试未运行。Rust 格式、默认和 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，依赖锁摘要未变。

**限制与回退。** 实测对象为本机回环与可控 `AsyncWrite`，正写证明写端接受字节，不证明对端已解析或上游计费。未测真实网关、已安装 CLI、系统 TCP 缓冲耗尽、Windows 或 Z69 全量，未改页面。若出现重复状态行、未经校验下发或提前结算，暂停对应交付路径，保留原执行、确认队列及失败阶段；成对回退写入进度和错误出口，保持未完整交付不得成功的门禁，不重放请求。

<a id="z66"></a>
## Z66｜空历史系统占位与三协议出站对照（F-L3）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。对应[方案 Z66](../extension-fixes-recheck-implementation.md#z66)、[复查批注](../extension-fixes-recheck.md#L226-L230)及 [Z49 布局决定](extension-fixes-gap-implementation.md#z49)。**仅有空系统行时没有合法末条，上游始终为 0。补上匹配的用户末条后才复现：Chat 和透传 Responses 多出空系统行，Messages 改写顶层字段，非透传 Responses 出站无变化。**

### 改前依据与修复范围

- 冻结 258 项，清单摘要前 16 位 `d6c45bec00b2a215`。锁定离线列名库 785、应用 10、文档 0；按原规则排除 CLI 16、归档 6、网络 2、中控 4、平台 2。模型设置、布局、归属、工具、压缩及中继相邻基线 **52/52**（48.42 s）。
- 新增转换首跑 **1/3**，其中 Messages 关闭缓存的无占位对照漏计[原有断点剥离](../../src-tauri/src/providers/cli.rs#L171-L190)。只纠正该夹具后仍为 **1/3**，跑完三协议。回环首跑 **0/1**，新夹具把最后一个 HTTP 400 的请求失败误当作队列可直接结算失败；[Agent 不在只读集合](../../src-tauri/src/runtime/task_mcp.rs#L162-L167)，应保留[原执行待复核](../../src-tauri/src/storage/closing.rs#L346-L380)。纠正新夹具并分别断言请求和队首，未改旧断言。生产代码仍冻结时完整反例 **1/4**（14.54 s），仅显式文本和非法类型对照通过。
- [唯一生产改动](../../src-tauri/src/runtime/relay.rs#L243-L283)：逐行验证历史系统块并移除系统行后，只有在累积块数为 0 时直接校验顶层类型，不取走或重写字段。缺省仍缺省，`null`、字符串及显式数组保持原样，其他类型仍拒绝。字符串即使为空或全空白也贡献一个文本块，不以 `trim` 删除；有块时仍按原顺序合并。未绕过[末条与工具绑定](../../src-tauri/src/providers/cli.rs#L209-L288)，未改[协议转换及缓存](../../src-tauri/src/providers/cli.rs#L313-L395)，未启用 `developer` 候选。

### 无占位 / 有占位的实收差异

[四模式转换](../../src-tauri/src/providers/system_slot_tests.rs#L4-L114)为自动、透传、关闭、显式优先于透传。三协议 × 四模式 × 七种顶层形状（缺省、`null`、空数组、非空字符串、空字符串、带断点文本块、带断点空文本块）× 单个或三个空数组占位，共 **168 对**。归一化视图不等 **96 → 0**，出站 JSON 不等 **60 → 0**；其中新增系统行 **20 → 0**（Chat 16、Responses 透传 4），Messages 新增空数组字段 **16 → 0**。另有顶层字符串被转为块数组的差异，未把它计作新增行。

[独立回环](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L12-L47)每组用两个独立临时根，五次合法请求依次为主请求（缺省）、子请求（`null`）、子续轮（显式空数组）、主续轮（顶层块、中段和尾随提醒）、主再续轮（原字符串）。下表为接收端 `messages` 或 `input` 数组长度，末列同时适用于无占位对照及修后有占位组。

| 协议 / 模式 | 修前有占位 | 无占位及修后 | 系统字段核对 |
| --- | --- | --- | --- |
| Messages / 四模式 | 1、1、1、2、1 | 1、1、1、2、1 | 前两次原被写为 `[]`，现分别缺省、`null`；末次保留字符串 |
| Chat / 四模式 | 2、2、2、3、2 | 1、1、2、3、2 | 前两次不再合成系统行；第三次原显式空数组仍按旧布局占一行 |
| Responses / 透传 | 2、2、2、3、2 | 1、1、2、3、2 | 前两次去掉新增行，第三次保留原显式行，末次保留字符串 |
| Responses / 自动、关闭、显式 | 1、1、1、2、1 | 1、1、1、2、1 | 前三次没有 `instructions`；非空指令仍在顶层，不插入角色行 |

- [字段和键](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L126-L204)：逐请求核对工具 ID、顺序、断点及显式键。原会话键及 explicit / 30m 选项验证通过后，才将两根不同的会话号映射到同一比较标记；其他字段直接比较。**60 对实际 POST 中不等 24 → 0**。[显式文本](../../src-tauri/src/providers/system_slot_tests.rs#L117-L187)保留首尾空白、换行、空块和块级缓存；[附件与双工具](../../src-tauri/src/providers/system_slot_tests.rs#L190-L267)另测 24 对，出站不等 **18 → 0**，图文图顺序和调用 / 结果 ID 一致，换序及重复结果准入 0，未做对象 I/O。
- [非法历史](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L49-L83)及[实际派发](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L275-L353)：每个独立认领先拒绝 12 个空历史、错末条、非法系统块或非法顶层类型反例，主请求引用未消费；子续轮再拒绝错代和外来 ID。24 个认领共 336 次拒绝，含仅一条或两条空系统行的 48 次，**上游 0**。主 → 子 → 子 → 主 → 主，子请求只带 Read；每次合法输入只产生一次 POST，共 120 次，逐次重复访问新增 0。保留 [Z49 主子同 ID 拒绝](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs#L579-L660)。
- [管道及终态](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L244-L269)：先确认原队首、提交号和执行、`written`、目录无待确认、用户帧刷新 1、替身发回待答事件。五次派发期间队列指纹不变、未发布结果。再[释放原应答](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L355-L396)，替身实收用户帧各 1；重复终态下，自动与透传共 12 个认领各结算成功 1 次。关闭与显式共 12 个认领末次 HTTP 400，追踪失败、队首原号 `unknown`、结果 0，未改布局重发。两组报告增量均为 0。

**复测与限制。** 四个专项相关测试文件摘要清单 `f7a830042a29f9f8` 修前修后一致。`z66_` **4/4**（14.27 s），含[三协议回环逐对比较](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs#L398-L445)。离线串行联跑库 **141/141**（118.06 s，失败和忽略 0），逐名包含基线 52、Z49 全部 7、Z63～Z66 分别 10、14、11、4 及本机链接中继 7，不累加。最终列名库 789、应用 10、文档 0，旧名保留，应用未运行。Rust 格式、默认和 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份依赖锁未变。

**回退。** 本项只验证本地合成历史和回环接收，不代表真实 CLI、网关兼容或缓存命中；未测 Windows 或 Z69 全量，未改页面。若出现指令丢失、重复发送或错误归属，暂停相关派发，保留队首、原执行及脱敏差异；只回退归一化的空块分支，不绕开原准入、不切换布局或重放请求。

<a id="z67"></a>
## Z67｜跨代恢复菜单与实际操作同步（F-M5②）

2026-12-21 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1 · Chromium 149.0.7827.55、WebKit 26.5。对应[方案 Z67](../extension-fixes-recheck-implementation.md#z67)、[复查批注](../extension-fixes-recheck.md#L210-L216)与 [Z43 原约定](extension-fixes-gap-implementation.md#z43)。**复现并修复：队列先到时提前消耗原号查询、开窗后权限失效仍显示可执行、桌面旧版失败行显示无权执行的移除。** 没有把按钮错配记成原生已执行，也没有用自动重查掩盖查询失败。

### 基线、顺序与可达性

- 冻结 418 项，清单摘要前 16 位 `6bb3777d5af9cded`。改前离线列名库 789、应用 10、文档 0；按原规则排除 CLI 16、归档 6、网络 2、中控 4、平台 2。Z43、Z56 原生基线 **14/14**（12.99 s）；浏览器改前每引擎 605 项，原页、提交换代和证据判定三份基线 Chromium、WebKit **各 41/41**（合计 104.90 s）。
- [原生顺序对照](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/flow_generation.rs#L269-L335)在独立根内形成真实暂停，旧进程退出后显式重试，先取新代空闲快照，再经原提交入口追加普通尾行，随后读队列、原号和运行态。`stopped` 实测 **12 → 13 → 13**，`noProgress` **18 → 19 → 19**。首行与原索引不变、没有当前执行、上下文代未变。旧版清除和继续都被拒，目录已确认、指纹不变、用户帧增量 0。说明[运行态与队列分开采样](../../src-tauri/src/workspace.rs#L241-L328)确可产生版本差；并非页面自己追加尾行或推断轮询必然撞上。
- [真实桌面窗口与 iframe](../../tests/browser/flowAuthority.ts#L8-L65)复用原轮询回调，分别暂停[运行态、换代、队列与原号回包](../../tests/browser/flowAuthority.ts#L118-L166)。只在本机测试服务的模块响应附只读观察函数，读取 `owner`、`canManageQueue`、`canManageWaiting`，另计 `queue/snapshot`、实际 DOM 与 IPC；不替代判定，不主动调用刷新。原稿发出后、旧回包前加入新换行稿与本地 File，任务流本身仍为纯文本。新代就绪回包先行，迟到 `starting` 不回退；同一窗口、同一原号、会话和首行不变。[闸门与检查](../../tests/browser/flowAuthority.ts#L169-L235)不靠睡眠或扩大超时。
- 改前定向追平各 **0/1**；首组 Chromium、WebKit 各 **9/16**（32.19 s），失败分别为两种暂停 × 两种选择、两种开窗换版及一项失败行。扩充后各 **14/26**（57.17 s），另含四个隔离注错和一次落后时错误提前查询。切语后换代、等待解除后失败行各引擎 **0/2**；旧移除意图单列各 **0/1**。这些是重叠筛选，不累加。首次类型检查为测试时钟的 `clearTimeout` 重载不匹配，修正测试类型后通过。上述各次浏览器执行跳过、重试、偶发失败均 0。追平组改前断言在授权前失败，之后的选择未执行。

### 判定和局部改动

1. [查证入口](../../src/bridge/execution.ts#L423-L478)原先在轮询版本落后时已查询一次，虽然回执和队列同版，[跨代判定](../../src/bridge/submissionEvidence.ts#L131-L149)仍拒绝，`checked` 已用，追平后仍只显示重新读取。现在仅对跨代工作流的 `stopped` / `noProgress` 等待首行，在同版前不占用查询；[由落后追平](../../src/bridge/execution.ts#L1427-L1448)时走原去重入口。已有证明则只在即时权限改变时重绘，不按每个执行 ID、时间样本或轮询强制重读。失败和超时不重置同一代、同一版本的查证键，仍需[明确手动重读](../../src/bridge/execution.ts#L1483-L1489)。未改变 `submissionEvidence` 或目录确认门禁。
2. [打开和选择](../../src/bridge/execution.ts#L1312-L1362)共用原项、修订、版本、代、步骤和即时权限检查。旧弹窗原先在按钮栏已撤下时仍允许点击，实际选择被桥拒绝。现在[失效时销毁旧选择](../../src/bridge/execution.ts#L541-L549)，沿用原提示将两个动作禁用，不把已打开的窗口换绑到后来同名的步骤。新证明只恢复队列入口，须重新打开。旧选择不再额外读队列。
3. [原生旧数据对照](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/flow_generation.rs#L337-L377)：在隔离存储构造旧版未结算 `failed` 尾行，冷开确实可显示且可查原等待首行，但[原生移除](../../src-tauri/src/runtime/queue.rs#L496-L538)只接受非任务流的等待行。此为兼容输入，不是当前执行失败生成的普通结果。原号待决时旧按钮点击被桥拒绝；解除等待后旧按钮及旧消息均会多发一次无效 IPC。现[桌面行](../../packages/chat-ui/legacy/taskQueue.js#L519-L536)保留复制、不显示该移除，[桥写前](../../src/bridge/execution.ts#L757-L794)也拒绝旧意图。普通等待首行移除、批次终态详情和非历史宿主不变。
4. [附件首行与复核](../../tests/browser/flow-authority.spec.ts#L81-L98)：普通附件暂停允许移除原首行，不允许继续或编辑；后排任务流不是原首行，打开仅可取消。`unknown` 有原执行凭据时保留独立核对按钮，恢复弹窗无授权。原生[建流拒绝附件](../../src-tauri/src/runtime/submission.rs#L476-L495)，[复核位由 unknown 状态生成](../../src-tauri/src/runtime/task_mcp.rs#L513-L539)。不把虚构的带附件 CC 首行或 `waiting` 强加复核位当成正常故障，不全局禁用处置。

### 浏览器动作与原生帧分列

下表为**每个独立序列的累计 IPC**，依次为 `load_area`（提交后主区）/ `lookup_submission` / `change_queue` / `submit_execution` / `watch_execution`。两种暂停各自运行，不把重试进程、设置保存、复制或 UI 刷新算成提交。单跑与联跑的每端 89 条阶段及布局记录一致。

| 序列、按钮与即时权限 | Chromium | WebKit |
| --- | --- | --- |
| [落后 → 追平 → 迟到旧提交](../../tests/browser/flow-authority.spec.ts#L7-L27)：无权且不查 → 同版各查一次、显示入口 → 新稿与原证明不动 | 2/0/0/1/0 → 2/1/0/1/0 | 2/0/0/1/0 → 2/1/0/1/0 |
| 两种暂停各显式清除一次；另组各显式继续一次，只有继续订阅原项的新执行 | 清除 3/2/1/1/0；继续 3/2/1/1/1 | 清除 3/2/1/1/0；继续 3/2/1/1/1 |
| [同版 → 领先 → 队列到达 → 原号到达](../../tests/browser/flow-authority.spec.ts#L29-L45)：旧选择禁用，读中无授权，新版重新打开后才可选；迟到旧选择无写入 | 2/1/0/1/0 → 3/1/0/1/0 → 3/2/0/1/0 | 2/1/0/1/0 → 3/1/0/1/0 → 3/2/0/1/0 |
| [明确失败](../../tests/browser/flow-authority.spec.ts#L47-L58)、[超时迟到和追平后失败](../../tests/browser/flow-authority.spec.ts#L113-L141)：轮询无新增读，只有手动才再查，恢复入口不执行 | 2/1/0/1/0 → 3/2/0/1/0 | 2/1/0/1/0 → 3/2/0/1/0 |
| [旧代查询迟到](../../tests/browser/flow-authority.spec.ts#L60-L69)或旧版本查询迟到：每个新代或新版只配一次当前查证 | 3/2/0/1/0 | 3/2/0/1/0 |
| [开窗切德语、再次换代、旧回执和旧清除、切区再返回](../../tests/browser/flow-authority.spec.ts#L143-L161)：不自动提交；重新挂载后单独查证，主区稿与附件保留，另一区为空 | 2/1/0/1/0 → 3/2/0/1/0 → 4/3/0/1/0 | 2/1/0/1/0 → 3/2/0/1/0 → 4/3/0/1/0 |
| 附件首行明确移除；待复核仅查看、取消；[旧失败尾行](../../tests/browser/flow-authority.spec.ts#L71-L79)仅复制一次 | 移除 3/2/1/1/0；后两组各 2/1/0/1/0 | 移除 3/2/1/1/0；后两组各 2/1/0/1/0 |
| [隔离控制](../../tests/browser/flow-authority.spec.ts#L99-L111)：只变上下文代、未知结果、执行身份或回退一版再恢复；权限撤销 / 恢复均只重绘，旧弹窗不复活 | 各 2/1/0/1/0 不变 | 各 2/1/0/1/0 不变 |

隔离控制改前入口仍在而即时权限已无，点击旧选择只额外读一次；恢复同版证明后则权限已回而入口缺失。单字段变更是防御对照，**不主张正常原生轮询会逆行、独立重置上下文或无认领改变执行**。修复比较已持有的实际管理权限，不新增任何授权。另在[解除待决后](../../tests/browser/flow-authority.spec.ts#L163-L173)两端各明确清除 1、复制 1，旧失败行移除增量 0。

**原生。** [原步骤与重试预算](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/flow_generation.rs#L74-L191)用受控管道独立验证：建流中停止、步骤停止、耗尽，原用户帧分别 1、3、5。前两者最近尝试取消，耗尽为未推进的成功终态。查证、错代、旧步骤或旧修订、新代显式重试、清除新增帧均 0；明确继续分别只产生一个新执行，认领后 `written`、写端刷新、子进程实收各 1，已用预算分别 0、1、0（仅明确重启耗尽步骤才从 3 归 0）。旧尝试不改，重复操作拒绝，不把新认领计作终态成功。新增 `z67_` **2/2**（1.96 s），附旧版尾行及追加后查证无增帧、无未确认目录；原生联跑 **54/54**（50.75 s），失败和忽略 0。最终列名库 791、应用 10、文档 0，应用未执行。

### 同端视觉、回归与限制

- [视觉矩阵](../../tests/browser/flow-authority.spec.ts#L175-L213)对照原桌面 [Z43 队列行与弹窗](../../tests/browser/flow-generation.spec.ts#L245-L286)和同参数冻结版本。两引擎各 320 / 760 px × 浅 / 深 × 七语言 **28 组**，长任务名、长模型名、长链接换行稿、本地附件；折叠展开、悬停、键盘打开、取消、焦点回原触发器及反向选区均通过。行字 12、边框 1、上留白 5 px、居中；弹窗按钮高 30、字 12、边框 1、左内距 12 px，内容左内距 16、间隔 12 px，页和面板最大横溢 **0 px**。窄德语按钮按原样换行，宽简中右对齐，长标题省略且进度可见。两端德语窄浅、简中宽深的正常队列与弹窗共 8 对截图字节相同。
- 另用两个回环端口分别打开冻结参照及修改目标，目检 `z67-0MSuwg/isolated` 下同端 `reference` / `target`。窄版 Chromium 旧菜单、WebKit 失败行目标图摘要 `6c07eb32b745`、`4b43cd6f3905`；宽版 WebKit 旧菜单、Chromium 失败行 `8d34e0048767`、`7697bb05d451`。失效时清除和继续由可点变为原样式禁用（透明度 0.5），取消仍可用；失败行只余复制，未裁切。旧入口已被替换时 Escape 不把焦点交给新版本的继续按钮；重新打开再取消正常返回当前入口。首次独立参照缺根许可文件，未到页面；补入本机许可后目标预扫未在原时限完成。将两个独立服务预扫限定为桌面入口后完成，未加时、未改产品配置。
- 修前最终输入清单摘要 `85a84a9b5967fc75`。专项 Chromium **28/28**、WebKit **28/28**（合计 53.81 s）；联跑 Chromium **221/221**、WebKit **221/221**（合计 353.99 s），各端均为首次成功、失败 0、跳过 0、重试 0、偶发失败 0。包含基线 41、Z43 23、Z59 25、Z67 28，不累加；最终每端列名 633、重点 455。双类型检查、Rust 格式与双配置全目标严格 Clippy 通过。锁摘要未变，未改 CSS、原生生产逻辑、协议或旧断言。
- 仅本机合成场景，未用真实账号、网关、已安装 CLI、原生 WebView 或 Windows，未代替 Z69 全量。若发现旧选择获权、草稿丢失或重复写入，停止对应操作并保留原项、执行、确认记录、草稿附件和预算；仅回退本项桥与桌面失败行变动，沿用原生写前验证和人工查证，不补发。

<a id="z68"></a>
## Z68｜纯文本反引号与裸链边界（F-M4）

2026-12-21 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1 · Chromium 149.0.7827.55、WebKit 26.5。对应[方案 Z68](../extension-fixes-recheck-implementation.md#z68)、[复查 F-M4](../extension-fixes-recheck.md#L193-L202)、[Z45 原约定](extension-fixes-gap-implementation.md#z45)和 [Z58](#z58)。**已修纯文本孤立反引号后漏链，补齐六种右标点的裸网址起点。未把 Markdown 双反引号或反斜杠改成新语法。**

### 改前、实现与反例

- 冻结 183 项，清单摘要前 16 位 `8533e544764b556a`。改前每引擎列名 633、重点 455。先以本地原 iframe 的用户气泡、助手正文及展开的 Read 为参照；相邻 Z28 16、Z45 11、Z58 18，Chromium、WebKit **各 45/45**（合计 78.95 s）。首次新增专项两端各 **0/21**（58.36 s），其中 14 个布局用例均实际完成四种尺寸主题检查，因预期链接缺失失败，并非溢出。再加空对与转义各 **0/1**、扩充保护目标各 **0/3**。两端改前独立网址行仅 17/30，成对内容之外原本可点；目标未闭合没有提前起链，但闭合后的独立网址也被吞掉。缺节点时未执行相应键盘激活。
- [纯文本入口](../../packages/chat-ui/legacy/main.js#L5474-L5485)仍按原行传 `false`。[行内渲染](../../packages/chat-ui/legacy/main.js#L3381-L3422)把模式交给[扫描器](../../packages/chat-ui/legacy/markdownLinks.js#L9-L60)。纯文本单个未配对反引号只占原位置一个单元，不再跳过本行；闭合单对仍按排他终点跳过，不生成样式或复制控件。保留原始偏移、反斜杠奇偶、括号、标题、未完成标记和被拒目标整体消费。首修两端 **各 22/22**（48.51 s）。
- 新增[反引号跨标签与目标](../../tests/browser/chat-content.spec.ts#L909-L956)后发现首修仍不够：前面的反引号若与目标内部符号配对，原来跳过整个跨度会漏记目标起点，又可能把后半段当裸链。第一批 29 行有 26 行错。分别增加前置括号与嵌套、标题后另一个目标、紧邻文字、目标内空格和越界文件，矩阵依次为 44、56、68、77、95 行，追加后首次错行分别为 10、9、12、9、6。各轮双引擎该项均先 **0/1**，再与相邻样本分别各 **7/7、6/6、6/6、7/7、7/7、7/7**。这些是不同阶段，不累加。辅助 DOM 探索两次因缺少图标或文件节点接口中止，未用作浏览器通过依据。
- [交叉处理](../../packages/chat-ui/legacy/markdownLinks.js#L61-L145)仅对纯文本记录反引号内标签的原偏移。已在目标内的成对括号示例不提前闭合目标；目标跨出反引号时覆盖到真正的右边界，尚无终点时保留保护。成对字面示例内未写完的相对文件片段只在通过既有 `relativeFileTarget` 时保留示例外网址，不由扩展名猜授权，也不给示例生成文件操作。未改[网页和文件白名单](../../packages/chat-ui/legacy/main.js#L3054-L3123)、宿主能力、模板、CSS 或导出逻辑。冻结版与最终版对同一 95 行做本地函数对照：内部网址节点涉及 36 → 0 行，外部独立网址 6 → 8；最终两端真实 DOM 均为 87 个保护行无内部动作、8 个外部对照各 1 个准确目标。

### 修复、兼容和暂缓

| 入口 | Chromium、WebKit 分别实测，以下为每引擎结果 |
| --- | --- |
| [已修：用户原文与回读](../../tests/browser/chat-content.spec.ts#L799-L821) | 孤立反引号、前置 1～4、31、32 个反斜杠、非空单对及其后独立网址。直接原文、历史分段、切区再回原区各 102 行，逐行核对文字、标签、实际 `href`、`_blank` 和 `noopener noreferrer`，29 → 54 个合法节点；字面量不变，无多余样式。 |
| [保护：目标分段](../../tests/browser/chat-content.spec.ts#L823-L837) | 三种前缀 × 五种普通、图片或转义起点。到左括号、网址中段、完整网址未闭合，15 行各阶段均 0；闭合后仅后续独立网址 15。另 75 行含未完成、拒绝、嵌套、图片、错误协议和路径，节点与点击动作 0。 |
| [兼容增强：右标点](../../tests/browser/tickLinks.ts#L107-L144) | `】）”」』》` 各测紧邻和有空格的 HTTP(S) / `www.`。紧邻组原每行 0、有空格 2，现均为 2。只增加裸链前导，未将标点并入地址或裁剪显式目标。 |
| [助手增量、终态、历史与工具](../../tests/browser/chat-content.spec.ts#L839-L866) | 未闭合代码 0 链；闭合的单对内部混合示例不解析网页或文件，外侧网页与项目文件各 1 个准确标签，括号与查询保留。四次 25 行对照一致。展开工具、历史中分别按回车：网页默认动作 1、精确项目相对文件请求 1（第 2～4 行，无浏览器目标）；行内示例复制一次。模拟提交与订阅各 1，不代表 CLI 写入。 |
| [暂缓：双反引号与 Markdown 转义](../../tests/browser/chat-content.spec.ts#L889-L907) | 空对、双反引号包裹、双符号未闭合按既有行末字面量处理，均 0 链；Markdown 前置反斜杠不另立转义语法。保留原有[仅网址单代码段](../../tests/browser/chat-content.spec.ts#L189-L220)特例。不能在不改变旧空对、未闭合字面量或代码保护的情况下推断完整 CommonMark 语义，本次不扩展。 |
| [复制与切语](../../tests/browser/chat-content.spec.ts#L868-L887)、[非队列重发框](../../tests/browser/chat-adapter.spec.mjs#L916-L942) | 用户选区与模拟剪贴板逐字一致，切语保留换行草稿，回车激活独立网址 1 次。非队列原文和取消编辑后各 30 链，回读保护行 0、重发 0。默认导航在计数后拦截；无外部访问、私有文件读取或图片预览。 |

**扫描与长行。** [扫描对照](../../tests/browser/tickLinks.ts#L79-L105)覆盖 0、1、2、3、4、511、512 个反斜杠及代理对；7 种起止偏移、标签转义、图片判定均相符。2048 行 CRLF 实收 2048 个完整目标、2048 个未完成起点，默认 Markdown 独立对照仍为 0。另以固定种子比较冻结与最终默认扫描器的 10,000 组混合分隔符，目标、未完成集合和跨度一致。[单行观察](../../tests/browser/tickLinks.ts#L146-L178)22,590 / 90,174 / 360,510 个 UTF-16 单元，索引访问 32,868 / 131,172 / 524,388，反引号匹配调用 1,025 / 4,097 / 16,385。原文不变，只有末尾独立网址 1 个。指针正向推进、配对切片不反复扫行；此计数支持扫描随输入线性增长，不把 DOM 布局耗时当作扫描复杂度。

### 同端视觉与验收

- [桌面](../../tests/browser/chat-content.spec.ts#L963-L970)和[非队列适配器](../../tests/browser/chat-adapter.spec.mjs#L944-L957)各自对照[同一参数矩阵](../../tests/browser/tickLinks.ts#L180-L230)和相邻普通链接。每引擎每宿主简中、繁中、英、日、韩、法、德 × 实宽 320 / 760 px × 浅深 **28 组**，每组检查用户、正文、展开工具共 3 处。两端共 336 对改前 / 改后实测，最大横溢 **0 px**。各区域目标数从 1 / 2 / 2 变为 3 / 3 / 3；均未激活保护行。聚焦再悬停，颜色、下划线、内距、边框与轮廓跟随各自参照。气泡 13 / 23.4 px、边框 1 px，正文 13 / 约 24.05 px、工具 12 / 约 22.2 px，段距 12 px。高度、对齐与留白未变。长网址折行，长代码只在自身滚动；键盘展开、折叠、焦点返回、换行草稿和反向选区通过。
- 本轮 `z68-lmMl9A/` 中 `before`、`final` 及两引擎同端对照图：目检日文窄浅和宽深，原文反引号保留，新增链接使用相邻链接样式，未闭合图片仍为正文色。例：Chromium 桌面窄气泡 `6b0febc2bc50 → 1a2ad7f1e02c`，WebKit 非队列宽工具 `9f8e8da76def → f76ca3cd07c9`。未跨端套用主题或改动其他区域。
- 最终输入清单摘要 `2fd93431b693c20c`。专项 Chromium **23/23**、WebKit **23/23**（合计 47.79 s）；联跑 Chromium **133/133**、WebKit **133/133**（合计 179.88 s）。每引擎正文 52、适配器 77、[静态双宿主与长回复滚动](../../tests/browser/chat-probe.spec.mjs#L380-L471) 3、[长会话热返回](../../tests/browser/long-conversation.spec.ts#L5-L58) 1，覆盖基线与专项，不累加。最终两轮首跑失败 0；所有轮次跳过、自动重试和偶发失败均 0。最终每端列名 656、重点 478，旧 ID 及断言保留。两脚本语法、两套类型检查、Node 单测 27/27、探针 17 份聊天资源逐字节校验、隔离 Web 构建 21 项文件及模板检查通过，保留大于 500 kB 分块提示。两份锁文件未变。

**限制与回退。** 本机合成消息、模拟 IPC 和剪贴板，无真实账号、扩展、模型、外站导航、原生 WebView 或 Windows 验收；未执行 Z69 全量。未推断任意嵌套或多重反引号的完整 Markdown 语义。若出现目标内新增动作、越界文件请求或偏移错位，停止对应起链，保留原文和脱敏偏移对照；成对回退扫描和行内消费变更，保留 Z58 原子保护与原白名单，不重发消息。

<a id="z69"></a>
## Z69｜联合验收与本机非打包回归（含 F-M3 对照）

2026-12-21 · [交叉场景与停止条件](../extension-fixes-recheck-implementation.md#checks) · [本机规程](../verification-ci.md#准备)。本项只改测试、材料检查和文档；未调整运行时、页面样式、输入法窗口、缓存键或生产布局。以下为本机证据，不作为发行结论。

### 基线、首次与专项复测

- macOS 27.2.1 arm64，Apple clang 21.0.0、SDK 27.3，Rust / Cargo 1.99.1、rustfmt 1.10.0、Clippy 0.1.99，Node 25.8.1、npm 11.11.0、Python 3.14.3。已有离线缓存，Playwright 1.61.1、Chromium 149.0.7827.55、WebKit 26.5。独占回环 1421；本轮隔离根 `tests/.data/project-evaluation/z69-4akBfV/`，只用合成会话、受控子进程、回环和模拟端口。
- 冻结 608 项，清单摘要前 16 位 `4d9c1a80512c5fce`；改前库 / 应用 / 文档列名 791 / 10 / 0，每引擎 656、重点 478。按全名串行选中 Z54～Z68 原生 120 项和 macOS 组外管道 R-L5 1 项，**121/121**（186.33 s）。每引擎按 ID 对照 Z44、Z58、Z59、Z67、Z68 各 28、18、25、28、23 项，Chromium **122/122**、WebKit **122/122**（181.32 s）。
- 首次检查已有 Web 产物时，`dist/chat/markdownLinks.js` 与源文件摘要不符（`20b6f045` / `deefea61`）；这是重建前的旧产物，不能作为本轮资源通过证据。首次格式预检报 3 个新增 Rust 测试文件换行差异；仅按 rustfmt 调整新增代码，格式及两套类型检查复测通过。
- 新增原生 `z69_` **5/5**（7.95 s），重列名后库 / 应用 / 文档 796 / 10 / 0，保留原名，含相邻对照串行 **126/126**（168.64 s），失败、忽略均 0。`native-joint.json` 保存逐名选择；Z54、55、56、57、60、61、62、63、64、65、66、67、69 分别 8、10、8、16、14、11、12、10、14、11、4、2、5 项，另有 R-L5。
- 新增浏览器 `Z69 ` 首次 Chromium **6/6**、WebKit **6/6**（10.08 s），含每框两项、每宿主一项。含相邻对照联跑 Chromium **128/128**、WebKit **128/128**（171.98 s），上述浏览器各轮各端首跑失败、跳过、自动重试和偶发失败均为 0。旧用例 ID 与原有断言保留。各轮有重叠，不相加。

### 六组交叉

| 组合与复测入口 | 观测结果 |
| --- | --- |
| [排空、取消、再关闭](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit/buffered.rs#L438-L483) | 先确认中断、卡住原读回调，观察组长退出后释放。标记与错误终态同到为 `Cancelled`，后续成功不覆写；只有标记则 `Unknown`，保留原队首。两路各再关闭并取消 2 次，旧令牌拒绝，指纹不变，用户 / 控制 / 其他帧为 1 / 2 / 0（含初始化及一次中断），后继 0，释放持管道进程后收完。 |
| [图片、换槽、退出](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff.rs#L467-L506) | 子进程挂接未发布时待投 1。正常交接后原目标认领 / 气泡 / 写入 / 结果各 1，重复通知无增量；退出撤销时不批准退出，待投消费一次、认领 0。两路关停后预留和待回收均 0。[切走再返回、重置和认领失败](#z55)分别只投原会话、旧上下文拒绝、恢复不重放。 |
| [双区恢复与退出回滚](../../src-tauri/src/runtime/tests/closing/ownership/deferred/repeated.rs#L308-L358) | 主区先完成手动暂停，后续项目未确认，连续两次退出均回滚，分区各自保留证据；主区只增 1 版，旧令牌拒绝，局部取消不重置后续项目。并行区原执行仍运行、帧 1 / 1 / 0；另有[第二槽拒绝](#z56)对照。 |
| [共享同版换绑](../../src-tauri/src/remote/registration/tests/waits/receipts/logical.rs#L497-L525) | 健康快照后同版改执行，旧操作和无新凭据选择均冲突，队列、报告和帧增量 0；重新读取后显式逻辑停止只为当前执行新增 1 条待核对和 1 条报告。另测[写后撤权](#z61)，旧请求被拒、仅原执行结算一次；[已结算带图原号](#z62)查证和预检去重 GET 0，不把传输中才出现的重复算作零下载。 |
| [压缩尾帧、首写及并行普通请求](../../src-tauri/src/runtime/tests/streaming/compaction/delivery/isolation.rs#L210-L292) | 同一 246 字节响应体，连续供给 / 5 段回调确认 × 首写挂起取消 / 9 字节处恢复短写。标记后仍等 HTTP 消息体结束，校验前成功字节 0；取消只有一次 HTTP 错误，成功仅一份摘要。每组上游 1+1，重复认领无新 POST。并行请求首、中、尾插入空系统占位，[实收指令和三条历史](../../src-tauri/src/runtime/tests/streaming/compaction/crossed.rs#L6-L28)不变，在主区写端仍挂起且自身终态未送时已读到首片。 |
| [语言重放与未闭合目标](../../tests/browser/chat-adapter.spec.mjs#L959-L989)、[开窗后换代](../../tests/browser/flow-authority.spec.ts#L143-L161) | 两宿主在未闭合和压缩切语后可点数均 0，闭合后只出现 1 个原标签、精确目标，拒绝图片无动作；重放动态控件写入与业务消息均 0。桌面弹窗切语、轮询换代后旧操作不可用，旧回执到达、切区再返回均保留新稿及附件；含原提交 1、原号查询 3、队列变更和订阅 0。 |

### F-M3｜两个输入框分列

[事件矩阵](../../tests/browser/ime-enter.spec.ts#L357-L441)模拟 Mac 平台、合成状态及时间戳，以真实 iframe 的取消、发送端口和换行事件为准。每引擎每框 18 行，另用浏览器键盘真实移动一次再触边；[原守卫](../../packages/chat-ui/legacy/main.js#L2492-L2536)未改。

| 条件 | 主输入框 | 重发框 |
| --- | --- | --- |
| ① 合成结束→方向键，或方向键→Enter；另一段 1 ms | 各 999 / 1000 / 1001 ms 提交 0 / 1 / 1，不关闭 | 同样 0 / 1 / 1，仅提交时关闭 |
| ① 连按两次方向键，末次距合成结束同上 | 0 / 1 / 1，不续期 | 0 / 1 / 1，仅提交时关闭 |
| ② 合成中 / 结束后 / 结束且方向键未移动时 Escape | 均未阻止默认，关闭、发送 0 | 合成中不阻止、不关闭；后两者阻止并关闭，发送 0 |
| ③ 改选区首端或末端；四种修饰方向键且选区不变；先移动再触边 | 两种选区变动各发 1；Ctrl、Meta、Alt、Shift 及触边各 0，均不关闭 | 发送数相同，只在提交时关闭；真实光标 3→4→4 后回车保持编辑 |

Chromium、WebKit 结果相同。合成矩阵每框 15 个 Enter 均阻止默认，主框 / 重发框共阻止默认 15 / 17 次、关闭 0 / 10 次、发送 8 / 8 次、换行 0 / 0 次。另测真实键盘触边，默认已阻止，关闭、发送、换行均 0；Z44 的真实左移发送 1 次、Shift+Enter 换行 1 次。① 符合两段分别小于 1000 ms；②③ 只确认事件行为。**未实测系统输入法候选窗**，不推断用户意图，不改变取消、修饰键和窗口规则。

### 浏览器同端对照

- 使用本地真实 iframe，按宿主、引擎、语言、实宽、主题和区域配对。简中、繁中、英、日、韩、法、德 × 320 / 760 px × 浅 / 深，**Chromium 28 组、WebKit 28 组**。`browser-origin` 对 `browser-joint`：桌面与非队列各有 Z58 正文和展开工具、Z68 气泡 / 正文 / 工具，Z59 两宿主控制区，Z67 桌面队列和菜单。每引擎 13 类 × 28 = 364 对量测，差异均 0；不将区域数计作额外语言组合。
- 页面与可见控件横溢最大 0 px。长网址折行，代码只在自身滚动；正文 13 / 约 24.05 px，工具 12 / 约 22.2 px，段距 12 px；用户气泡 13 / 23.4 px、边框 1 px。发送、队列停止、模型芯片高度 29 / 24 / 25 px，长模型与任务标题省略，菜单按钮 12 px 字、30 px 高、1 px 边框，窄栏按钮换行靠右。非队列窄栏法 / 德内部宽度多 21 / 29 px，前后均精确对应原隐藏用量弹层，不是页面横滚。悬停、焦点、键盘展开与取消、切语切区、换行草稿、反向选区、禁用和回焦均按原对照通过。
- `pairs/` 目检两端日文链接和工具、德语窄浅及简中宽深的输入和队列、长标题恢复菜单、重发及运行态差异裁片。35 对同尺寸截图中 Chromium 30 对、WebKit 32 对像素一致；其余分别 5、3 对，最大单通道差 14、46，见边缘、按钮和临时提示明暗，未见控件移位、文字截断变化或遮挡。另有两宿主 `cache-busy` 专项对联跑，各引擎两对像素一致。例：Chromium 桌面窄用户气泡 `1a2ad7f1e02c`、WebKit 窄恢复菜单 `393922f04244`。不把跨引擎字形和滚动条差异当作同端变化。

- 补充独立对照 `compare-bjYwX6/`：按冻结摘要重建参照，两个回环端口分别打开参照和目标。临时夹具第一次缺根许可，随后两次在窄栏找不到已收起的设置和重试入口，均中止，未计作通过。补入冻结的许可及配置，改在桌面宽度操作侧栏、恢复目标实宽后量测；未延长超时、未修改应用或旧断言。每引擎队列缓存说明、非队列缓存说明、重发编辑框各 28 对，另核对旧回执到达后的失效弹窗 2 对。**172 对**样式、尺寸和状态相同，最大横溢 0 px。目检两引擎 `paired-*`：长模型在各自弹窗内折行，重发框字 13 px、内距 12 px、图标高 22 px，选区保留；失效菜单只可取消，重开后回焦。16 对裁图中 WebKit 8 对、Chromium 7 对像素一致，Chromium 另一对仅浅色窄栏边缘 2 个像素差 1 级。原图、对照图均留在隔离根，未上传。

### 文档与原问题判定

- 改前链接自测 **2/2**，110 份 Markdown、3,903 处本地链接。三份原件分别直接检查均未命中禁用标记，但在内存注入同一测试标记时，原验证器放行复查报告、实施方案和本验收记录，架构索引则能拦截。故将三份精确路径加入[当前材料规则](../../tests/verify-inventory.mjs#L155-L197)，不扩展到近似旧名。[新增对照](../../tests/verify.test.mjs#L176-L190)及原自测 **3/3**；上述四份材料各自注入测试标记、未允许路径、错误锚点、私有目录链接，**16/16** 拒绝。原件未注入；历史文档仍检查链接，不改变其材料分类。
- 校正[实施方案](../extension-fixes-recheck-implementation.md#checks)和[架构索引](../ARCHITECTURE.md#topics)中已偏离函数的行号，包括导出转义、重发守卫、切语及回焦、队首与停止复核、尾帧写出。16 个稳定编号与分项锚点一一对应。独立报告按评审时定位保留，旧编号、初始任务表、原截图及 Z54～Z68 记录不改写；行号可解析不代表旧评审描述仍是当前行为。
- **F-H1～H4**：[排空归属](#z54)、[未认领图片等待](#z55)、[按剩余证据恢复](#z56)、[未闭合目标抑制](#z58)均有反例和修复；提前起链不等于已经外发。**F-H5**：② [三协议读完并验尾](#z63)；①③ [仅收紧能证实的归属和完成条件](#z64)，不把显式空值或无依据的内容类型当兼容。**F-H6**：① [两个拒绝出口复核登记](#z61)，② [同版队首与一次性权限](#z57)，③ [矛盾收据拒绝、私有化原号去重](#z62)，均不增加重发权。
- **F-M1 / M2**：[缩小恢复缓存锁范围](#z60)，单槽异常仍不足以授权全局清理。**F-M3** 见上，三项均未改产品。**F-M4**：[纯文本漏链与六种右标点](#z68)已补，歧义双反引号等维持既有解释。**F-M5**：① [动态提示与焦点](#z59)、② [追平查询与旧菜单失效](#z67)已修。**F-L1**：[不颠倒时钟采样](#z61)；**F-L2**：[按实际写入选择错误出口](#z65)；**F-L3**：[空系统占位保留原字段](#z66)。Z49 候选布局仍仅供测试，不承诺缓存命中率。
- 旧记录中部分定位随实现移动。当前对应：[共享快照](../../src-tauri/src/runtime/shared.rs#L594-L684)、[逻辑凭据与落盘复核](../../src-tauri/src/runtime/shared.rs#L946-L985)、[受控子进程](../../src-tauri/src/runtime/shared.rs#L990-L1046)、[停止后的有界只读复核](../../src-tauri/src/runtime/shared.rs#L1160-L1205)、[草稿交接](../../packages/chat-ui/legacy/main.js#L7705-L7725)、[单次请求超时夹具](../../src-tauri/src/providers/cli.rs#L457-L465)、[取消竞争](../../src-tauri/src/runtime/relay.rs#L397-L415)和[校验后写出](../../src-tauri/src/providers/cli.rs#L612-L620)。原报告及早期实测中的范围按当时版本理解。

### 非打包门槛与范围

- `npm run verify -- --plan` 只列六组、22 步，均为 `not-run`、`complete=false`；确认锁、步骤顺序和回环端口后调用 `npm run verify`。按实际名称另跑的专项不并入正式入口计数。原生清单核对 33 个模块、216 个必保留名称；浏览器清单含 47 份文件、重点 19 份。
- 冻结清单与本项修改后均为 608 个候选：根目录 17、文档目录 103、共享组件 31、脚本 7、原生 251、前端 83、测试 116。相对冻结仅 6 个 Rust 测试文件、2 个浏览器测试文件、验证器及清单与自测、3 份文档变化。前两轮 498 个非 Markdown 受测输入清单摘要前 16 位 `8b03794ebc5a71f0`。两锁 SHA-256 与[原始基线](project-evaluation-implementation.md#L5)一致，npm / Cargo 前 16 位分别 `3feb13b0c0cbb662`、`6b32fe7cc6b77579`。
- Web 重建后资源闭集 21 项，扫描脚本与源码均为 `deefea619793650d`。额外对照首次误用探针子目录，命中 0，不计通过；按[真实输出](../../tests/chat-probe/build.mjs#L19-L27)从探针根读取并使用渲染后的模板，源码、桌面 Web 和探针 **18/18** 逐字节一致。
- 补录时本地链接检查拦截了上条末行越界（28 → 27）；临时反向替换脚本又漏列一处用户文本锚点，不能还原方案摘要。改用与冻结摘要相同的原文直接对比，方案只改了 22 个数字范围。复查报告、方案、验收记录及架构索引分别 82、56、320、53 个行范围均有内容，原报告与 Z54～Z68 前缀逐字节不变。链接复测 110 份 Markdown、3,991 个本地链接，材料专项 3/3。工作区诊断 0 错误、0 警告。标记筛查不能证明材料适合公开。

- 正式首次 `verify-L6fVDM` 的第 1～4 组：清单与专项 8/8，Z24 / Z25 / Z26 原生分别 2 / 6 / 3 项全过，验证器自测 15/15，浏览器 Z26（215.87 s）Chromium、WebKit 各首过 73/73，首败、跳过、自动重试、偶发均 0。前端与协议 5/5，类型检查两套、Node 27/27、协议 Node 7/7 与 Rust 8/8，Web 构建保留 Vite 分块体积告警。格式、默认和 `lifecycle-probe` 全目标严格 Clippy 3/3。原生单线程全量（551.61 s）库 796 项中 766 通过、0 失败、30 忽略，应用 10/10，文档 0 项；共 776 通过。

- **正式首轮未通过**：第 5 组重点 2 workers，1,098.54 s，Chromium、WebKit 各首过 484/484，各首败、跳过、自动重试、偶发均 0。全量 3 workers，591.71 s 后 `command-failed`，退出 1；未得到可核对的各端报告，662 项是每端发现数，不能据此推算通过、失败、重试或剩余数。第 6 组许可、资源、文档三步均未执行。首轮共 18 步通过、1 步失败、3 步未执行，`complete=false`、`locksUnchanged=true`，不以另做的检查代替正式通过。
- 同期终端无法创建输出文件，报告 `ENOSPC`；浏览器步骤结束后卷剩余约 208 MiB。首轮汇总未保存子进程原始错误，不能断言具体失败用例或唯一原因。核对构建时段、测试目标、文件类型和引用数后，仅清理本轮已完成链接的单链接 Rust 测试对象缓存，释放约 3.56 GiB。测试可执行文件摘要保持，未清理锁、依赖、截图或原始证据。复测原因是磁盘空间恢复，不改用例、并发度、时限或验证器判据。

- **正式完整复测 `verify-KPqqNR` 仍未通过**：可用空间 3,901 MiB，重新列计划，22 步、两锁、候选清单与非文档输入均相同。第 1～3 组 16 步通过；Z26 双引擎 206.84 s，Chromium 和 WebKit 各首过 73、首败 / 跳过 / 重试 / 偶发各 0。第 4 组 542.27 s 后原生库退出 101，765 通过、1 失败、30 忽略；汇总没有失败用例名，不能归因为磁盘或某个修补项。应用、文档、两项浏览器和第 6 组均未到达。`complete=false`、`locksUnchanged=true`，入口退出 1。两次正式结果分开保留。

- **单独定位，不算正式通过**：`diagnostic-pySlbk` 对照原发现身份与受测摘要，按原命令和相同判据串行诊断两处失败。原生库 766 通过、30 忽略，应用 10 通过、文档 0（544.62 s），未复现此前 1 项失败，无法倒推名称。全量 Chromium、WebKit 各首过 662/662，各首败、跳过、重试、偶发均 0（956.86 s）。独立校验许可、Web 资源 21 项、110 份 Markdown 与 3,991 处链接和当前材料通过；两锁与受测输入不变。这些结果不填补前两轮的未执行步骤。
- **补齐失败定位**：原验证器自测 15/15，但 Cargo 提前停止时失败汇总缺少可定位的身份。[合成反例](../../tests/verify.test.mjs#L284-L306)首次 0/1，`failures` 缺失；仅为[原生全量失败汇总](../../tests/verify.mjs#L55-L76)补入与本轮发现清单匹配的套件及从 1 开始的序号，不写测试名、路径、断言或原始日志。未列名、跨套件或数量不符时不记位置。退出码、执行命令、通过条件和超时均不变。定向复验 1/1，完整自测 16/16。仅此次验证器与自测变化后，非文档输入摘要 `884a602950426b10`。

### 最终正式回执

**`verify-NWCdiZ` 六组 22/22 步通过，退出 0**（2,828.61 s）。因验证器新增脱敏失败定位，重新核对同一计划、端口、清单、锁及受测版本后执行完整入口。`complete=true`、`locksUnchanged=true`，未执行步骤 0。本轮汇总摘要前 16 位 `11ae2069c2cc2e18`。三次正式执行使用不同隔离根；末轮不覆盖前两次失败，尤其不能据此认定前次原生失败已定位或已修复。

| 组 | 实测 |
| --- | --- |
| 1 发现与专项 8/8 | 核对 608 个候选和两类测试清单。库 Z24 / Z25 / Z26 分别 2/2、6/6、3/3，验证器 16/16；浏览器 Z26 见下。 |
| 2 前端与协议 5/5 | 全局与聊天类型检查、Node 27/27、协议 Node 7/7 和 Rust 8/8、Web 构建通过，保留 Vite 分块体积提示。 |
| 3 格式与静态检查 3/3 | rustfmt、默认与 `lifecycle-probe` 全目标严格 Clippy 均通过。 |
| 4 原生全量 1/1 | 546.79 s；库发现 796，766 通过、30 忽略；应用 10/10、忽略 0；文档 0 项。合计通过 776、失败 0。 |
| 5 重点与全量 2/2 | 对照实际发现 ID，重点 2 workers、全量 3 workers；各筛选独立，不累加。 |
| 6 许可、资源和文档 3/3 | 离线许可一致，Web 资源 21 项，110 份 Markdown、3,993 处本地链接及当前材料脱敏通过。正式执行期间候选未改动，结束后仅补本记录。 |

| 末轮浏览器筛选（双端合计耗时） | Chromium 首过 / 首败 | WebKit 首过 / 首败 | Chromium 跳过 / 自动重试 / 偶发 | WebKit 跳过 / 自动重试 / 偶发 |
| --- | ---: | ---: | ---: | ---: |
| Z26（233.94 s） | 73 / 0 | 73 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| 重点（998.64 s） | 484 / 0 | 484 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| 全量（1,005.64 s） | 662 / 0 | 662 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |

### 忽略、未测与回退

- 默认忽略的 30 个库测试按名称核对：本机 CLI 16、固定归档 6、联网 2、外部中控 4、平台与 CLI 组合 2。未运行忽略集，不把空文档套件或未编入本机的 Windows 条件项记作通过。
- 本机未测 Windows 原生、真实系统输入法与 WebView、系统弹窗和通知送达、已安装 CLI、真实账号、图片服务、付费模型、网关变体、生产中控或远程归属、托管 CI、干净克隆、签名、公证、安装、升级与发行。不下载依赖，不打包、安装、替换扩展、上传、提交、推送或发布。
- 如出现重复写入、串会话或代、未确认数据获权、旧授权成功、确认前中断健康任务、未收完已批准退出、未经校验下发摘要、误清稿或自动重发，立即停用对应路径，保留队列、前后像见证、原执行与句柄、报告、草稿及历史，固定反例后只撤回引入问题的本轮改动。禁止删锁、覆盖旧盘、重放请求、扩大进程清理或修改旧断言。此处为回退条件，未进行发行回退演练。
