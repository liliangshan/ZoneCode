# ZoneCode 第二轮打包前修复验收

2026-12-18 · [实施方案与门槛](../chat-execution-task-flow-prepack-recovery-implementation.md#checks) · [上轮记录](chat-execution-task-flow-prepack.md#z16)

**本轮功能验收通过，可进入内部试用包候选复核；未打包，不放行对外分发。** [Z17 授权与结果](#z17) · [Z18 关闭与恢复](#z18) · [Z19 联合验收](#z19) · [试用包判断与回退](#decision)。

环境：ZoneCode 0.1.0，macOS 27.2.1 arm64，Rust / Cargo 1.99.1，Tauri 2.13.1，开发 Node 25.8.1，Chromium 149.0.7827.55、WebKit 26.5。使用临时项目、独立数据根、一次性配置和本机回环。原生单测、受控 CLI 管道、固定 CLI 和模拟 IPC 的真实页面是分层证据，不是一次生产端到端运行。

日志位于 `tests/.data/chat-execution-task-flow/`；下文 Z17 轮次名均省略 `z17-` 前缀和 `.log` 后缀。帧为 `[用户输入, 控制请求, 控制应答]`，含初始化和协议应答；不能从帧数推算图片受理。不同轮次有重叠，不累计。

<a id="z17"></a>
## Z17｜图片授权与工具结果归属

### 原反例与同一断言复测

先将反例迁入[授权单测](../../src-tauri/src/runtime/tests/image_mcp/scoped_calls.rs)、[回环管道](../../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)和[结果投影测试](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/tool_results.rs)。旧实现 `baseline` 6 失败、6 通过，`pipe-red` 1 失败、3 通过。扩展检查 `withdraw-red` 1 失败、1 通过；`envelope-red` 2 失败、1 通过。均先观察失败再改对应逻辑。

| 场景 | 改前实测 | 改后实测 |
| --- | --- | --- |
| F33 同一请求、同参 A/B | 移除 A 后，仅有模型请求 ID 的回调成功，精确 B 失败。管道关窗拒绝 A → 取消关窗 → 迟到回调，错误受理 1 次。已消费 A 的对照原本正常。 | `z17_same_turn_denied`、`z17_same_turn_duplicate` 和 `z17_close_then_same_request_callback`：模型 ID 不再消除同轮歧义；无 ID 的迟到回调被拒，精确 B 成功一次，重放失败。 |
| F33 写前撤回 | 全权自动同意还未写出，撤回后精确 A 仍能消费，`!callback` 断言失败。 | `z17_withdraw_before_automatic_write`、`z17_denied_withdrawn_and_spent_callbacks`：撤回先取得锁时不写同意，A 不能复用；外来子来源取消不能撤掉 B 的正常许可。 |
| F41 畸形先到 | `is_error` 为字符串时，提前出现成功卡 1 张，后到合法回执被去重，修订 0→0。参数半包也能提前结算。 | `z17_invalid_then_valid`、`z17_incomplete_echo_cannot_finish_tool`：提前结果 0，补齐后首个合法结果生效，修订 0→1。`z17_result_orders_and_legacy` 覆盖 8 个畸形变体，合法旧格式成功 4、明确失败 4、晚到覆盖 0。 |
| F42 主结果和子结果混合 | 合法结果在前时整帧丢弃，修订仍为 0。 | `z17_mixed_results`：主结果在前修订到 1，同 ID 的外来失败在前、主结果在后修订到 2；重复独立回包不增加。`z17_mixed_results_preserve_interrupt_text` 保留原中断文本语义，不写待办。 |
| F41/F42 外层冲突和跨请求 | `user` 内层声明为助手仍被接受；新请求的 ID 能结算旧调用。 | `z17_receipt_envelope_cannot_override_source`、`z17_current_request_cannot_settle_an_older_call`：冲突角色、父来源、会话、代次或模型身份拒绝整帧；新请求下混入旧调用仅跳过旧项。无显式模型 ID 的合法迟到回执仍归原分段，不能覆盖最新待办。`envelope-green` 5/5。 |

[流解析](../../src-tauri/src/runtime/stream.rs)把有限的归属摘要和当前授权分开；规范化摘要记录同请求、同执行与跨执行的重复事实。旧 SDK 唯一调用、不同参数仍可用；同参跨轮须有足够归属证据，超过 4,096 个摘要后不靠淘汰记录恢复兼容资格。模型请求加精确调用 ID 仍需匹配当前未消费许可、工具名和参数；[解码器](../../src-tauri/src/providers/decode.rs)拒绝同一回答内重复 ID。[控制处理](../../src-tauri/src/runtime/stream/controls.rs)只撤销对应授权，不删歧义事实。

[进程入口](../../src-tauri/src/runtime/process.rs)与[回调核验](../../src-tauri/src/runtime/image_mcp.rs)校验外层，再在原索引逐项核对。工具参数未完成或 ID 歧义不能结算；内容按现有文本或文本/图片块形状判定，`is_error` 仅兼容缺省成功或布尔值。先验证再占用去重位。模型消息、嵌套流事件不作为回执；文件变更仍只观察原 `user` 路径。[待办](../../src-tauri/src/runtime/todos.rs)仍需主请求、参数摘要、分段、上下文与原认领匹配。

### F33 管道实测

`owned-focus` 中每行组合分别执行生成、编辑各一次。每次模型回环 HTTP 1 次，同一回答内两个独立 ID；精确 A 的迟到回调、外层仅模型 ID、内层模型 ID 加外层执行 ID、精确 B 后重放均未增加受理。关闭期间同一许可发两次，仅刷出 1 份拒绝。受限模式的 B 需另行同意。

| A 的处置 | 权限 | 每次 A / B 消费 | 每次图片受理 | 每次帧 |
| --- | --- | --- | --- | --- |
| 关闭拒绝后取消关闭 | 全权 | 0 / 1 | 1 | `[1,1,6]` |
| 关闭拒绝后取消关闭 | 受限 | 0 / 1 | 1 | `[1,1,7]` |
| 人工拒绝 | 受限 | 0 / 1 | 1 | `[1,1,7]` |
| 写前撤回 | 全权 | 0 / 1 | 1 | `[1,1,5]` |
| 撤回 | 受限 | 0 / 1 | 1 | `[1,1,6]` |
| 已消费 | 全权 | 1 / 1 | 2 | `[1,1,6]` |
| 已消费 | 受限 | 1 / 1 | 2 | `[1,1,8]` |

14 组总计：模型 HTTP 14，A 消费 4、B 消费 14，合计消费 18、回环图片受理 18；歧义回调额外消费和受理均为 0。总帧 `[14,14,90]`。许可处置完成至回调结束，各组队列版本增量 0，剩余等待项 0，模型和图片监听器均无额外连接。未把受限模式的许可持久化写入算作回调增量；全权模式不模拟不存在的人工拒绝入口。

### F41 × F42：实时、保存和重挂

`z17_mixed_after_malformed_and_restored_summary`：先畸形、错区整帧，再同帧混入错误执行、合法成功、错误 ID 和合法失败。第一条合法成功只提交一次，修订到 1，重复独立回执及第二条失败后的迟到成功均不增加。第三条错模型后合法成功，最终修订 2。实时与保存分段 0、1、2 均为 **成功、失败、成功**；冷启动读到相同工具摘要及最后一份待办，未保存私有回执正文。原始待办事件 2；重挂保留最新 1，旧项转为 `TodoSkipped` 1，序列长度不变。

仅观察待办写入窗口：帧 `[1,1,0]`，增量 `[0,0,0]`；队列完整对象不变，版本、整项结果、待发报告增量均 0，消息和草稿不变，通知 0。随后另行结束任务验证保存。相邻对照覆盖空列表、100 项和 500 字符截断、旧高修订、坏文件、未知格式、普通与 CC 任务、独立/聚合互相重放。未对本例单独接入共享 ACK、模型 HTTP 或图片计数。

[桌面用例](../../tests/browser/execution-process.spec.ts)使用[模拟 IPC](../../tests/browser/executionDesktop.ts)提供已验证的原生包；原始坏帧由原生测试检查。参照同页 Read 交付区、Z10 独立待办和 Z13 重建用例。两引擎实测三条运行中 → 成功/失败/成功，失败不改待办，末次显示 `1/1`。切到并行区再返回，摘要和草稿保留。悬停、Space 收起、Enter 展开，焦点框可见，长文本换行。未改产品样式。

早期复测曾在状态栏轮询完成前截图；后一次 WebKit 截图又在窄屏侧栏收起前采集，**不作验收依据**。补等空闲、双侧栏关闭、实际 iframe 宽 320 px 后再悬停截图。`verified-desktop` 双引擎各 3 次，共 6/6，单引擎三次图片与归档逐字节一致。每次 `load_area` 共 5 次（包含初始化和切区），提交 1、订阅 1、页面错误 0、待办横溢 0 px。深色简中 320×800：[Chromium](chat-execution-task-flow-prepack-recovery/z17-chromium-summary.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z17-webkit-summary.png)。

### 执行记录及限制

- `first` 16/16；撤回及相邻对照 `scoped-final` 43 通过、1 默认忽略；最终仅 `z17_` 的 `owned-focus` 15/15（授权 4、管道 3、结果 8）。`owned-fmt`、默认与 `lifecycle-probe` 两套全目标 Clippy `-D warnings` 通过。
- `verified-types` 类型检查通过，`owned-front` 19/19。`desktop-first` 10/10，`desktop-all`、`after-withdraw-desktop` 两轮执行、聊天过程和打包前页面各 132/132。`owned-desktop` 8/8，截图时序另按上节复测。
- `owned-packages` 对照[固定清单](../../src-tauri/src/runtime/environment/packages.rs)核实已有 CLI 2.1.141、Node 22.22.0、npm 10.9.4，大小 207,076,896 / 49,923,798 / 2,714,849 字节，完整 SHA-256 逐项相符。逐项核对忽略说明后，`owned-allowlist` 精确匹配[原十项](../chat-execution-task-flow-followup-implementation.md#checks)，`owned-cli` 单线程离线、私有配置、仅回环 10/10。其余 20 个默认忽略项未执行。
- 原生全量首轮 `rust` 311 通过、1 失败：Z16 交叉测试 `tail.contains("message_stop")`。原 `hold` 子进程收到控制应答会退出，[测试](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs)改用可接收应答的 SDK 夹具，另断言尾帧后进程仍存活。`tail-control` 3/3；`rust-final` 库 312、应用 6 通过，忽略 30。
- 增加写前撤回后 `after-withdraw-rust` 312 通过、1 失败：本机 stdio 工具连接 `Timeout`，未修改连接超时，`stdio-standalone-1` 至 `-3` 单独三次均通过。新增消息归属检查后 `owned-rust` 315 通过、1 失败：`checkpoints::after_write` 立即重开临时根返回 `InUse`。[冷启动夹具](../../src-tauri/src/runtime/tests/checkpoints.rs)只对退出后短暂持有的独占锁设置 2 秒上限，其他错误或超时仍失败，不重复执行恢复、提交或结算。未修改生产锁。

- 最终 `verified-cold-1` 至 `-3` 每轮 6/6，包含冷启动四个边界、stdio 退出和 Z16 交叉尾帧。`verified-fmt`、`verified-clippy`、`verified-clippy-probe` 均通过。`verified-rust` 锁定依赖离线串行全量：**库 316 通过、0 失败、30 默认忽略，应用 6/6，文档测试 0 项**。其中 Z17 新增 15 项，Z14～Z16 前缀命中 15 项。最终 `verified-neighbours` 双引擎 132/132。

**Z17 结论：F33、F41、F42 正反例通过。** 本项未发现剩余误消费、重复受理或伪成功；不代表 Z18、Z19 或试用包已放行。

未测：本节未单独接入的只读查询、模型 HTTP、图片、通知、队列结果与共享 ACK 计数，外部收费服务、真实用户历史、生产中控、其他平台、其他 CLI 和真实断电。双浏览器七语言矩阵、全部交叉故障及试用包放行判断属于 Z19。未安装、替换扩展、打包、推送或发布。

兼容与回退：无持久格式迁移。若再出现归属冲突，先暂停受影响队列、撤销未消费授权，停用有歧义的兼容入口；保留认领、待办和历史，允许只读核对，不重发模型、图片、工具、许可、核对或用户提交。

<a id="z18"></a>
## Z18｜关闭、核对提交与后继恢复

环境与隔离范围同页首。以下轮次均省略 `z18-` 和 `.log`。[正式故障用例](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/durability.rs)使用真实临时项目文件、队列和受控子进程；由夹具注入 EOF、终态、存储故障及旧唤醒。浏览器用模拟 IPC 驱动实际页面，不从页面请求推算原生帧。

### 同一输入下的改前与改后

`baseline` 先跑 8 项：以下四项原反例失败；单次目录同步、健康进程核对、已发布取消的重试、先双写失败再重试的四项对照通过。修复后 `first` 11/11。下表记录同名测试的最终行为。

| 故障点 | 改前实测 | 改后磁盘、运行时与下一步 |
| --- | --- | --- |
| F37 `z18_begin_sync` | 首次关闭双同步失败，磁盘可见令牌，但原操作重试、取消均失败。 | 关闭、归档、移除 × 双同步失败或同步后读失败共 6 组。注册表保留原计划，两区禁发；显式复核返回原令牌，不替用户确认。原令牌可取消一次，重复取消拒绝，帧不变。 |
| F34 `z18_exit_during_close` | 先开确认窗，再 EOF，结算和兜底均未替换。确认、取消和核对均为 `StaleRevision`。 | 双写失败时版本不变。按原执行建立 `unknown` 暂停后版本 +1，确认返回 `InvalidReference` 而非成功；停止后取消拒绝，原令牌核对可关闭。原头和尾项保留，结果 0，终态 1，仅 `Unknown` 通知 1，帧增量 `[0,0,0]`。 |
| F35 `z18_review_sync` | 可见 `stop` 和空队列，操作失败，`current` 仍在，运行时未换代。 | 精确回读与补同步成功，决定版本 +1，清理匹配执行后 `current` 为空；原进程故障仍须手动重试，换代成功。旧决定再点被拒；结果 1、用户帧仍为 1。 |
| F36 `z18_checkpoint_sync` | 已换代但 `paused=None`、无票据，专用继续失败，用户帧 2。 | 先确认原检查点，再独立写 `manual` 暂停，各增 1 版。完成步骤 1，尝试、续推依据和额度不变。重试和旧唤醒后用户帧仍为 2，明确继续一次才到 3，旧唤醒仍为 3，旧退休凭证移除，通知 0。 |

### 持久化与重试的判据

- **替换前失败**：[故障注入](../../src-tauri/src/storage/tests.rs)在每次操作结束时断言故障已耗尽。`Replace` 不发布新令牌或新决定，保留原核对入口；`ReplaceTwice` 分别命中结算和原认领兜底。没有把双写失败等同于任务失败或成功。
- **可见不等于确认**：[项目写入](../../src-tauri/src/storage/closing.rs)核实完整预期项目；[队列写锁](../../src-tauri/src/storage/sessions.rs)保存正式展示批次生成后的队列指纹、身份、版本和报告唤醒标记。`Directory` 单次同步失败只在原锁内精确回读、补同步；`QueueSyncTwice` 分别命中 `queue.json` 发布和所属区目录，`QueueSyncThenRead` 命中发布和回读。复核仍失败则保留依据，阻止后续写入、ACK、派发和决定投影。只读查询不会解除限制。
- **确认之后**：[核对提交](../../src-tauri/src/runtime/queue.rs)与[共享核对](../../src-tauri/src/runtime/shared.rs)共用收尾逻辑。项目、区域、队列、提交、任务、物理执行、代次和认领修订必须相符。仅清理对应的当前执行、结果标记、等待和中断；不替用户重发 `change_queue`。原进程已退出或暂停写入不确定时保留运行时重试。[后继恢复](../../src-tauri/src/runtime/flow_delay.rs)区分已退休、原认领仍在和未认领的等待项；只读证据不是派发票据。
- **冲突负例**：`claim-red` 曾接受外来项目。`z18_wrong_claim_cannot_retire_a_live_hold` 改动原提交的项目、区域、代次均被拒，字节和 `current` 不变，恢复正确记录后才可核对。`z18_visible_decision_mismatch_keeps_barrier` 仅改 `displayBatch` 格式、保持版本不变，仍不放行。`claim-green` 21/21，含相邻对照。

### 双区、退出与共享实测

| 正式场景 | 结果 |
| --- | --- |
| [关闭和退出](../../src-tauri/src/runtime/closing.rs)的 `z18_gate_retry_cancel_and_restart`、`z18_partial_exit_gate_is_only_cancelled` | 两区提交、换意图、错令牌均拒绝；多次读或同步失败仍可按原令牌处置。新运行时没有旧确认计划时只能按盘上原意图核对，旧令牌无效，用户帧 +0。两项目四槽部分冻结失败后，只允许重试撤销，不能转成同意退出，重复退出重试为空，原观察队列版本和用户帧 +0。 |
| F34 × F37、双区对照 | `z18_uncertain_gate_then_eof_and_hold_retry`：恢复原令牌后 EOF 双写失败，核对暂停又双同步失败；再次补同步失败仍保留令牌，最终仅暂停 1、结果 0，帧 `[1,1,0]` 不变。`z18_dual_eof_retry_exit_and_old_owner`：关项目、退出各测，外来执行不能覆盖冻结头；两区用户帧 1/1，主区待核对 1，并行区已确认结果 1 不变，均已回收，退出保留待核对标记。反向顺序由 `z08_both_writes_fail_then_close_only_holds` 覆盖。 |
| F34 × F35 | `z18_cancel_before_stop_then_review_after_failed_exit`：停止前取消，运行时重试恢复原认领，核对决定已替换但回读失败。原暂停和决定各 +1 版，已核对结果 1，旧令牌和旧决定无效，用户帧 1，无重发。 |
| F35 × F36 | `z18_review_barriers` 五组：普通停止/继续、旧逐行和 CC 保留步骤，覆盖进程健康/已退出、有尾/无尾。决定仅 +1 版，恢复用户帧 +0，普通结果 1，逐行和 CC 整项结果 0。两组队尾均手动暂停，显式继续各 +1 帧。`z18_recovered_pause_has_its_own_barrier`：决定或检查点确认后暂停本身再双同步失败，继续被拒；再试只确认该暂停，暂停版本共 +1，用户帧 +0。 |
| 已退休、附件与延迟唤醒 | `z18_retry_retired_waiting`：普通 / 逐行 / CC 已有结果 1/0/0，用户帧 1/1/2。补同步和暂停替换分别再失败，最终暂停 +1 版，重试 +0 帧。`z18_close_retired_main_then_peer_fails`：主区检查点不重写，并行区原执行待核对，用户帧 2/1。[自动维护](../../src-tauri/src/runtime/tests/attachments.rs)：附件清单不变、维护尝试保留，用户帧 1。[双区旧票据](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)不重启定时器。 |
| [共享回执](../../src-tauri/src/runtime/tests/fifo/reports.rs) `z18_shared_review_ack` | `ReviewStop` / `ReviewResume` 各测单次同步失败，再分别测双同步失败和回读失败。每组原帧 `[1,1,0]`，恢复 +0；结果 1、决定 1、原报告 1、有效 ACK 1。未确认时 ACK 被拒；确认后重复核对、重复 ACK 被拒，ACK 版本增量 0，无第二次报告唤醒。 |
| F33 × F37 [回环许可管道](../../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs) | 首次关窗双同步失败、拒绝 A、取消、同轮迟到回调、精确 B。生成/编辑 × 全权/受限，四组各模型 HTTP 1，A 消费 0、B 消费 1、图片受理 1，迟到与重放额外受理 0。全权每组 `[1,1,6]`，受限 `[1,1,7]`，合计 `[4,4,26]`。 |

### 追加故障：关闭最后一次写入

`release-before` 3/3 失败：取消后重载丢失原令牌，确认退出后 `retry_exit` 报 `StaleRevision`，核对关闭保存暂停漏掉父目录补同步。改为在原项目写锁内保留本次释放前后记录及决定，直到完整记录匹配且补同步成功。列表投影保持原关闭标记，不会提前开放取消中的项目或隐藏移除中的项目；冷启动没有进程内依据时仍按实际文件恢复。核对关闭的队列暂停也必须通过同一队列写锁。`release-first` 6/6，含 Z15 两个原对照；旧磁盘断言改为直接读物理文件，另断言页面仍受阻。

`z18_gate_release_survives_reload` 覆盖首次意图不确定后再次取消、归档或移除，错误决定和旧令牌均拒绝；补同步再次失败后可重试，不改已写入内容，队列不变、用户帧仍为 1。`z18_review_close_requires_durable_hold_and_release` 核对关闭跨队列与项目两次故障，暂停只增一次，无结果。`z18_exit_final_barrier_only_syncs_original_decision` 退出只恢复未完成的原决定，第二次重试为空。

### 执行记录、失败复测和限制

- `extended` 9 通过、1 失败：测试在项目关闭后再请求 CLI 配置目录，按设计被 `InvalidReference` 拒绝。改为在关闭前取得原夹具日志位置，关后只查帧数，`native-first` 50/50。`release-red` 为夹具编译错误（队列未实现 `PartialEq` / `Debug`），改为比较序列化值，不计为故障复现；实际失败见 `release-before`。
- `complete-focus` 23/23，含 21 个 Z18 原生测试及 2 个 Z15 取消对照。`complete-desktop` 关闭、执行、聊天过程、打包前、FIFO、批次、快捷键合计 216/216，双引擎各 108，含 Z18 各 18。上文 12 张截图均已与该轮文件逐字节核对，专项和回归不相加。
- `complete-types`、`complete-front` 19/19、`complete-protocol` TS 和 Rust 各 7/7、`complete-build` 通过。Vite 报出压缩后有分块大于 500 kB 的提示，未改变分块或阈值。`complete-notices` 校验 69 个 npm 包、318 个 Rust crate、222 份去重声明文本及 Rust 库声明。
- `complete-packages` 按[固定清单](../../src-tauri/src/runtime/environment/packages.rs)重新核对本机 CLI 2.1.141 和隔离的 Node 22.22.0、npm 10.9.4，大小依次为 207,076,896 / 49,923,798 / 2,714,849 字节，完整 SHA-256 全部匹配。逐项核对忽略条件，`complete-allowlist` 精确列出[十项白名单](../chat-execution-task-flow-followup-implementation.md#checks)，`complete-cli` 单线程离线、私有配置、仅回环 10/10，其余 20 项未执行。
- 全量 `final-rust` 首次出现 `http_round_trip_and_disconnect` 失败（333 通过、1 失败）。`http-1`～`http-3` 单测和 `rust-rerun`、`verified-rust` 两轮全量（各库 334、应用 6）通过。加末次写入三项后，`complete-rust` 再次失败（库 336 通过、1 失败、30 忽略，未进入应用测试）。本次记录到读请求头 `WouldBlock`，客户端 `Offline`。在[回环夹具](../../src-tauri/src/tools/tests.rs)中仅保留非阻塞接收连接，已接收的套接字显式切回阻塞读取；保留 3 秒读超时和拒绝、授权、断连不重发断言，未改生产 HTTP 客户端。

- `transport-http-1`～`transport-http-10` 十轮均通过。每轮正常返回和断连各一次，每种情形拒绝发送 0、获准调用 1、重放 0。`transport-fmt` 和全目标 `transport-clippy` / `transport-probe`（`-D warnings`）通过。最终 `transport-rust` 锁定依赖、离线串行：**库 337 通过、0 失败、30 默认忽略；应用 6/6；文档测试 0 项**。库内 Z18 命中 21 项，Z17 命中 15 项，Z14～Z16 前缀命中 15 项。
- 额外回归 `shell-compatibility` 43 通过、1 失败：WebKit 窄屏项目抽屉按 Enter、下箭头后找不到改名菜单项。未改菜单实现或放宽断言；`drawer-recheck` 原例单线程 5/5，`shell-recheck` 项目、恢复、运行时和语言四组 44/44。未稳定复现，根因未确认，Z19 全量仍需关注。

**Z18 结论：F34～F37 的原反例、正常对照和错误归属负例通过。** 无须迁移项目或队列文件；新增的运行时与关闭重试信息只用于桌面核对。若再次发现不一致，先暂停受影响队列，撤销未认领票据和未消费授权，保留关闭令牌、写入依据、原认领、提交、回执、草稿及历史。只做原决定复核，不清队列、不重签、不重放。

未测：各夹具未单独接入的控制帧、只读查询、模型 HTTP、图片、授权、通知、结果或共享 ACK 均不计为 0。未测试真实断电、生产共享服务、收费端点、真实用户数据、其他平台或其他 CLI。F38～F40、完整联合回归与试用包判定留给 Z19；未替换扩展、打包、推送或发布。

### 桌面交互及截图

参照 `desktop-before`（36/36）的同端双区归档确认、核对关闭弹窗、Z12 失败行、Z15 恢复弹窗与德语窄屏。沿用原组件、字号、间距与按钮样式，未改 CSS。以下均为 Chromium / WebKit 实际操作，不直接修改 DOM。

- [关闭页面](../../tests/browser/closing.spec.ts)：`gate-reload-red` 重载错误地变成无清单的崩溃核对，两引擎均为 0 行；复测恢复 2 行，不自动决定。关窗首次同步错误显示 1 条，悬停后“停止任务并继续”可用，Esc 按原令牌取消一次，主区仅查 1 次，草稿保留。320×760：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-gate.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-gate.png)。
- 末次写入可见时 `release-desktop-red` 4 失败：取消后仍可选停止、重载后提示丢失。修复后 Esc 仅收起，不提交相反决定；重新打开并按 Enter，只重试相同令牌和决定。取消：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-release-cancel.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-release-cancel.png)。停止：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-release-stop.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-release-stop.png)。
- `release-desktop-first` 18 通过、2 失败：测试在窄屏收起的侧栏中查找项目菜单。改为点击“展开左栏”再确认项目可操作。`release-desktop-i18n` 34/34，含 320×650 下七语言 × 两主题 × 两引擎共 28 组取消恢复。长项目名、路径和提示换行，重试按钮全可见，焦点、悬停、Space 正常，横溢均为 0 px。德语浅色：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-de-light.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-de-light.png)。这是关窗专项，不替代 Z19 聊天容器矩阵。
- [运行时重试](../../tests/browser/prepack.spec.ts)：`desktop-red` 两引擎各 2 失败，重试后输入仍为 0。`remount-red` 4 失败，切区后核对回读停在 9 次或输入仍为 0。修复后 `remount-green` 20/20。核对 / 检查点两例首次手动重试失败时仍不可提交，再次手动重试后输入 1、无倒计时、草稿不丢，`load_area` 共 8/4，提交各 1、`change_queue` 分别 1/0。先切区再恢复各只读 +1，额外提交和核对均 0。错误代次、错误队列或旧版本均只允许有界回读，人工重读 +1，仍不能提交。
- [执行桥](../../src/bridge/execution.ts)先验证决定或退休凭证、运行时已释放原执行和队列版本，不凭 `idle` 解锁。实际聊天容器 320×800，打开恢复弹窗、悬停“继续”并关闭，横溢 0 px。检查点已暂停：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-checkpointSync.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-checkpointSync.png)。核对保留步骤：[Chromium](chat-execution-task-flow-prepack-recovery/z18-chromium-reviewSync.png) · [WebKit](chat-execution-task-flow-prepack-recovery/z18-webkit-reviewSync.png)。后者仅证明可恢复，实时 E2 正文未保存时，背景聊天仍可能显示“待核对”，属 **F39，未计通过**。

<a id="z19"></a>
## Z19｜跨端处置、实时阶段、连续缺口与联合验收

范围同页首。下文日志省略 `tests/.data/chat-execution-task-flow/z19-` 与 `.log`，截图保存在本文同名目录。原生用一次性项目、独立数据根与受控子进程，浏览器用 [IPC 夹具](../../tests/browser/executionDesktop.ts) 驱动真实页面和 [聊天探针](../../tests/browser/chat-probe.spec.mjs)。共享命令走本地原生入口，**没有连接生产共享服务**。原生、页面、协议、固定 CLI 的计数分别记录，不把分层用例拼作一次端到端运行。

### 反例、修复和边界

先迁入正式测试。`baseline` 两引擎合计 **8 失败、16 通过**；同名同输入 `first` **24/24**。原生 `native-red` 2 失败、2 通过，`native-first` 连同有队尾、旧缺口与协议对照 **9/9**。

| 场景 | 改前 | 改后同一断言 |
| --- | --- | --- |
| F38，另一端停止或继续 | 本页输入 0，重挂才为 1；原生投影缺少显式项目、区域和队列 | 两动作、两引擎均为 1 → 1，原草稿不变。外端决定 1，本地仅原提交和原订阅各 1，追加提交、核对、许可应答均 0。 |
| F39，E2 未追加 | [队列已暂停但聊天仍为待核对](chat-execution-task-flow-prepack-recovery/z19-before-chromium-live-only.png) | 本页 `review,false` → `paused,false`，保留实时 E2 与修订 2,999,999；重挂仅 E1，1,999,999，仍为暂停。 |
| F39，追加成功但队列替换失败 | `z19_saved_review_keeps_body_and_phase` 在保留步骤后读到 `review` | `paused`，2,999,999，正文与核对前相同；只读恢复和冷启动不把临时状态变成最终答案。 |
| F40，E2、E3 连续缺口 | 已挂载 `[E1,E3]`，收到 `[E2,E3]` 尾证明仍留在 `review`，临时内容可见 | `cleared,false`，4,000,000，只余 E1。原生改前已能产出完整尾证明，问题在别名对齐。 |

**F38。** [共享入口](../../src-tauri/src/runtime/shared.rs)与[队列写入](../../src-tauri/src/runtime/queue.rs)沿用 Z18 的同一 `ReviewCommit` 收尾，不依赖本页发过核对。未确认写入不投影决定。[原生读侧](../../src-tauri/src/storage/recovery/history.rs)验证唯一提交、处置及对应结果或尝试，只补充作用域，不转交共享凭据、提交或报告。[执行桥](../../src/bridge/execution.ts)记住旧执行和版本，匹配项目、区域、队列、任务、代次、物理执行、较新处置及运行时队列版本，确认运行时不再占用旧执行才解除该阻断。失败、断订阅、提交不确定和新核对保持独立；晚到旧通道不能再次挂起。

- [原生共享测试](../../src-tauri/src/runtime/tests/fifo/cross.rs)无尾两例实测：决定各 +1 版，已核对的未知结果各 1，用户帧 0，健康运行时不再持有该执行；停止保留手动暂停，继续无暂停。有尾对照停止时不发送，显式继续后才发送；直接继续也只发后继一次。错执行拒绝。[共享 ACK](../../src-tauri/src/runtime/tests/fifo/reports.rs)四例各 `[1,1,0]`，报告和 ACK 各 1，ACK +0 版。
- [桌面测试](../../tests/browser/prepack.spec.ts) `expanded`：错代次、队列、区域、项目、任务、执行、版本、无证明共八类，每次读 4 次后停在“重新读取”，输入 0；恢复正确证据后人工只读 +1，输入 1。单次读错含重挂共读 3 次，额外核对 0。新 E2 待核对、独立进程失败在本页和重挂均为 0；新运行头只订阅新执行，许可未自动作答。决定可见但同步不确定时，重挂仍为 0，手动重试一次才恢复为 1，未安排后继仍手动暂停。Z18 核对双同步失败再次重试也断言聊天已暂停。

**F39。** [持久历史](../../src-tauri/src/storage/recovery.rs)在决定已确认且最后尝试匹配时修正有正文的待核对行，不改物理结果。[投影](../../src/bridge/taskProjection.ts)核实 `retryStep` 决定、同项未认领队首、锚点、轮次、步骤和进度，给当前暂停队列附最小只读 `keptStep`；[宿主](../../src/bridge/layoutHost.ts)初始快照同规则。跨代次只能在原决定与新运行时各自核实后关联。桥与[渲染器](../../packages/chat-ui/legacy/main.js)分别调用[共用证据函数](../../packages/chat-ui/taskEvidence.js)，按已接受队列验证阶段。较低修订的补丁仍标原修订，不携正文，缓存只改阶段、阶段版本与 pending。未见过 E2 仍用 Z16 后继关联，未放松通常的别名前缀检查。

- 见过实时 E2 与否 × 已保存与否 × 核对应答正常/丢失 × 处置后首次读取成功/失败，每引擎 16 组。`expanded` 中含初始化及切区的 `load_area`：已见 7～10，未见 6～9；每个故障组读错 1 次，均只核对一次，无倒计时、旧按钮或最终复制。未保存的正文重挂不出现，已保存的第二轮保留。
- `merge` 14/14：无队列证明、错版本、错代次、执行、轮次、任务或非历史补丁均不生效；正确处置保留图片和用量节点、折叠与焦点。旧补丁及 `session/init` 不反转。`evidence-boundaries` 另测共用函数 1 正例、23 反例，含成功、失败、取消、清除和后续 E3。该项是额外函数核验，不计入浏览器数量。
- [契约](../../packages/chat-protocol/contract.json)保持 v1，[样例](../../packages/chat-protocol/samples.json)由 [TS](../../packages/chat-protocol/index.ts) 与 [Rust](../../src-tauri/src/protocol.rs) 共读：初始 5、事件 34、请求 16、拒绝 76。新增 `keptStep`、`multiTail` 与错代次、已有认领、未知格式、重复和越界负例。无新增请求类型、发送权限、持久格式或样式。

**F40。** 原生沿用[冻结尝试](../../src-tauri/src/runtime/presentation/task.rs)与[原序号核验](../../src-tauri/src/runtime/workflow.rs)，[历史详情](../../src-tauri/src/storage/task_history/detail.rs)和聊天共用 `reviewed_gap`。旧尾证明按 `起始轮 = 清除修订 / 1,000,000 − 已存数 − 尾缺口数` 展开，与 `clearGaps` 互斥。逐轮消费全部保存别名，只允许已验证缺口缺席，再比最后可见轮、已存正文、请求和归属。不能仅按集合、长度或任意子序列清除。

- 双引擎分别验证起始轮 1、4 × `[E1]`、`[E1,E2]`、`[E1,E3]`、`[E1,E2,E3]`；另测混合中间和尾缺口、失序、跨锚点、伪造、少正文、无证据缩短、旧初始化。函数补测起始轮 1、2、37、999,993 与 2～8 轮，旧尾和有序证明等价 1,976 组，拒绝 11,828 次错误对齐及 4 种已终结状态。`z09_gap_claimed/written` 对照验证详情缺口、篡改及只读边界；清除不制造历史成功条目。
- [原生连续缺口](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs)两次真实注入追加失败，两次明确保留各 +1 版；E1 始终 1,999,999。明确继续后累计帧 `[3,1,0]`。清除 +1 版，帧、结果、通知及报告增量均 0；主 → 并行 → 主、冷启动消息相同，伪造第三轮原序号拒绝。
- `expanded` **66 通过、2 失败**：E3 保留后仍 `review`。夹具用“无终态”代替“E3 尚在运行”，清理终态后误投运行头。改为另查已记录的第三轮缺口，不放宽产品校验。`chain` 10/10（含已保存 E3 对照及部分性能组），两引擎各 `load_area` 13 次，原提交 1、订阅 3、保留 2、显式继续 1、清除 1，无额外动作。

### 页面与截图

参照改前 `baseline` 同页 Z16 核对行、Z15 故障行、Z17 待办与上节关窗和恢复弹窗。实际操作本地页面，不改 DOM 样式。以下图片来自 `controls`、`chain`、`desktop`、`history` 和基线目录；已打开比对并逐字节核实。未调整 CSS 或增加文案。

| 状态 | Chromium | WebKit | 实际观察 |
| --- | --- | --- | --- |
| 简中深色，聊天宽 760 | [核对](chat-execution-task-flow-prepack-recovery/z19-chromium-zh-cn-review.png) | [核对](chat-execution-task-flow-prepack-recovery/z19-webkit-zh-cn-review.png) | 三项操作并列；诊断一条，输入草稿保留。 |
| 德语浅色，聊天宽 320 | [核对](chat-execution-task-flow-prepack-recovery/z19-chromium-de-review.png) | [核对](chat-execution-task-flow-prepack-recovery/z19-webkit-de-review.png) | 长诊断换行，标题省略，三项操作分行可见，焦点框可辨。 |
| 同宽，保留步骤 | [恢复](chat-execution-task-flow-prepack-recovery/z19-chromium-de-paused.png) | [恢复](chat-execution-task-flow-prepack-recovery/z19-webkit-de-paused.png) | 恢复按钮完整，Esc 返回队列按钮，不自动继续。 |
| F39 原输入，核对后 | [暂停](chat-execution-task-flow-prepack-recovery/z19-chromium-live-only.png) | [暂停](chat-execution-task-flow-prepack-recovery/z19-webkit-live-only.png) | 折叠区及队列均暂停，只有同一行的实时内容。图在动作后立即采集，侧栏轮询可能仍显示上一状态，不用作进程结论。 |
| 重挂后第二次核对 | [暂停](chat-execution-task-flow-prepack-recovery/z19-chromium-third.png) | [暂停](chat-execution-task-flow-prepack-recovery/z19-webkit-third.png) | 实时 E3 和保存的 E1 同组，E2 未复活，已暂停。 |
| 明确清除 | [清除](chat-execution-task-flow-prepack-recovery/z19-chromium-tail-cleared.png) | [清除](chat-execution-task-flow-prepack-recovery/z19-webkit-tail-cleared.png) | 只留 E1，临时片段、倒计时、最终复制均不存在。 |

### 两引擎交互与性能

`focus`、`desktop` 分别跑了[七语言核对与恢复](../../tests/browser/prepack.spec.ts)和[性能组](../../tests/browser/execution-process.spec.ts)。同轮同引擎按实际聊天容器 **320、760 px × 浅、深 × 简中、繁中、英、日、韩、法、德** 去重，各 28 组。下表为 `desktop` 单轮数据，耗时仅供本机比对，不用墙钟代替内容断言。

| 引擎 | 组合 | 回调渲染累计 / 两帧观察窗口 | 每组补丁 / 累计字节 | 最大横溢 | 额外读取 / 命令 / 模拟版本 / 提交 |
| --- | ---: | --- | --- | ---: | --- |
| Chromium | 28 | 4～5 / 8～19 ms | 2 / 35,260 | 0 px | 0 / 0 / 0 / 0 |
| WebKit | 28 | 6～9 / 17～28 ms | 2 / 35,260 | 0 px | 0 / 0 / 0 / 0 |

- 每组 55 行、1,000 个正文增量、50 对工具事件，队列节点稳定、时间节点更新 1 次，50 个工具及最终段齐全，展开后正文完整，低于 3 补丁上限和 100,000 字节门槛。[原生计时回归](../../src-tauri/src/runtime/tests/fifo/timing.rs)另验 1,100 个流事件、用户帧仍为 1，三类帧、文件和版本均不变。浏览器数据不当作原生 stdin。
- 每组检查核对和暂停两状态、长标题与诊断、操作可访问名称、悬停、正反 Tab（WebKit 为 Option+Tab）、Space 保留、Enter 打开、Esc 关闭及焦点归还，草稿不丢；授权浮层过期不自动回答。性能组还核对合成期间选区 `[1,3]`、焦点和正文折叠。`history` 的长待办、55 行滚动分别覆盖同样 28 组/引擎，横溢 0；重建后滚动仍为 48 px，三种状态图标有名称。普通 Tab 在 Chromium 落到按钮，在 WebKit 落到文本框。
- 切区与重挂、工具权限拒绝、旧订阅、输入法回车、搜索与复制分场景验证。计时控件 `aria-live=off`，4 秒到 2 秒，语言切换和重复快照不重置，超时无自动动作。[长队列](chat-execution-task-flow-prepack-recovery/z19-chromium-batch-long.png)的末行及操作完整；[强制高对比](chat-execution-task-flow-prepack-recovery/z19-chromium-todos-contrast.png)中长待办换行、焦点框可见。只在 Chromium 模拟，未以普通深色代替 WebKit 强制高对比。

### 联合回归索引

以下根据本次 `rust`、`neighbours`、`native-focus`、`cli`、`focus`、`prior`、`desktop` 和 `history` 实测归并。对照[原始二十项](../chat-execution-task-flow-implementation.md#z07)与[上一轮交叉定义](../chat-execution-task-flow-prepack-implementation.md#checks)。每行引用的是测试名、模块或文件名；各层复用同一用例，不累加。

| 编号 | 用例及结果 |
| --- | --- |
| R01、R02 | `execution-process` 直接答复无空过程、用量不重复；`request_trace` 三种协议的多请求、同文、交错工具和迟到统计不串归属。 |
| R03、R04 | `request_trace_child_calls`、`installed_toolbar` 区分父子请求；过程区手动折叠、更新、成功再展开仍可检索和复制。 |
| R05、R06 | `terminal_tests`、`installed_relay_failures` 与页面失败、取消、未知各保持单一原因；`fifo::timing` 和时间探针覆盖静默、双区、跨时及迟到活动，不多写输入。 |
| R07、R08 | `fifo::batch`、`queue-batch`、`chat-probe` 删除后保留 #1、#3、#4；批次边界取决于末次结算顺序，拒写不清草稿。 |
| R09、R10 | `attachments`、`failure_pause_cancel_and_remove` 损坏附件与暂停均阻止推进；`z09_gap_claimed`、`z09_gap_written` 重启需核对，不猜成功。 |
| R11、R12 | `settlement`、`fifo::reports` 追加后替换失败与丢通知不重写；`installed_three_step_projection`、`installed_workflow_and_compaction`、FIFO 保持同项，最终仅 `3`。 |
| R13、R14 | `installed_no_progress_budget`、`budget_wrong_id_tail_and_manual_resume`、`guards::recovery`、`closing` 的无进展最多再试 3 次，关窗和手动继续不复活旧票据。 |
| R15、R16 | `image_mcp`、`installed_cc_paid_call_never_repeats`、`installed_read_image`、`execution` 的长工具、授权、投递、缺图、SVG、切区不重复受理或按旧路径重读。 |
| R17、R18 | `storage::task_history`、`task-history` 拒错尾、跨项目、少正文；`composer`、`languages`、`chat-probe` 核对搜索、复制、选区、滚动和焦点。 |
| R19、R20 | `fifo::reports`、订阅 A→B→A、双端协议和 `batch_bad_display_only`：ACK 不增版本，旧订阅不授权，旧展示兼容，损坏核心记录不自动重建。 |

| 前三轮 16 组 | 本轮命中及断言 |
| --- | --- |
| F01 × F05 | `z08_close_before_result`、`z08_review_notifies_once`，保存失败与关窗交错，核对及通知不重复。 |
| F02 × F07 | `z10_early_callback_and_reused_id`、`request_trace`，早到或重用 ID 不借用授权和结果。 |
| F03 × F04 | `Z10 missed watch and lost ticket`，恢复观察不补发，丢票据暂停可清除。 |
| F08 × F09 | `z10_compaction_edit_interruption_and_gap`，压缩、编辑、中断、继续只认实际负载。 |
| F10 × F11 | `z10_clear_keeps_todos_and_reset_discards_them`、`Z10 desktop`，清除与独立待办互不覆盖。 |
| F12 × F13 × F14 | `z11_parent_child_collision`、`z11_real_admission_then_lost_cancel` 分层验证冲突不转发，已受理后断流取消不重发。 |
| F15 × F16 | `z13_checkpoint_and_both_cancel_writes_fail`，原检查点保留，两区可恢复。 |
| F16 × F17 × F18 | `z12_checkpoint_read_twice`、`z12_waiting_*`、`Z12 missed checkpoint`，后继核对只绑定当前执行。 |
| F17 × F19 × F20 | `Z13 verified checkpoint` 和同版暂停探针，清除、重挂后旧包不能反转。 |
| F19 × F21 | `z13_clear_lost_append_and_restore_todos`，坏文件只读保留，下一次可信结果重建，原清除不撤销。 |
| F22 × F23 × F24 | `z16_ambiguous_paid_callback_and_close_at_child_tail`，子尾帧阻塞时歧义回调拒绝，关窗无遗留许可。 |
| F24 × F25 | `z16_close_permission_and_cancel_sync`，原令牌恢复，许可拒绝一次，图片不受理。 |
| F26 × F27 | `z16_double_write_review_then_claim_cut`，后继认领故障独立处置，原结果不重写。 |
| F26 × F28 × F31 | `z15_resume_after_claim`、`Z15 decision evidence`、`Z16 E1 handoff` 分层验证丢回包、读失败、只解除原阻断。 |
| F29 × F30 × F31 | `z16_middle_gap_move_and_standalone_rebuild`、`Z16 reviewed gap`，保存 E3 后清除只保留 E1、E3，两区往返和冷启动一致。 |
| F29 × F32 | 同一原生用例，独立合法结果重建待办，重复聚合不增加修订，清除不改待办。 |

| 本轮 6 组 | `native-focus` 与双端桌面结果 |
| --- | --- |
| F33 × F37 | `z18_uncertain_close_then_same_request_callback`，生成/编辑 × 全权/受限共 4 组，模型 HTTP 各 1，A/B 消费各 0/1，图片各 1，迟到和重放 +0，总帧 `[4,4,26]`。另 14 组 Z17 授权对照模型 HTTP 14，A/B 共 4/14，图片 18，总帧 `[14,14,90]`。 |
| F34 × F37 | `z18_uncertain_gate_then_eof_and_hold_retry`，恢复关窗后 EOF、双写失败、暂停再失败；最终核对暂停 1、结果 0，帧 `[1,1,0]` 不变。双区与退出另由 `z18_dual_eof_retry_exit_and_old_owner` 覆盖。 |
| F34 × F35 | `z18_cancel_before_stop_then_review_after_failed_exit`，关闭与退出交错，暂停和决定各 +1 版，结果 1，帧 `[1,1,0]` 不重放。 |
| F35 × F36 × F38 | `z18_review_barriers`、`z18_recovered_pause_has_its_own_barrier`、`z18_shared_review_ack`、`Z19 external decision` 分层验证。确认决定、手动暂停各 +1 版，恢复新增用户帧 0；明确继续才 +1。后继待核对、独立进程失败与未确认替换均不开放输入。 |
| F39 × F40 | `z19_two_reviewed_gaps_and_cold_clear` 与 `Z19 F39 x F40`，按真实操作顺序核对 E2、重挂、继续、核对 E3、清除，计数见上。 |
| F41 × F42 | `z17_mixed_after_malformed_and_restored_summary`，畸形和外来结果不抢占，首个合法提交到 1，独立重复 +0，另一合法项到 2；实时与冷启动成功/失败/成功，帧 `[1,1,0]` 不变，版本及通知 +0。 |

### 工具链与隔离白名单

- `types`、`front` 19/19、`protocol` 两端各 7/7、`build` 通过。Vite 仍有压缩后分块大于 500 kB 的提示，未修改阈值。`fmt`、`clippy`、`probe` 均通过；后两者是默认和 `lifecycle-probe` 的全目标 `-D warnings`。`notices` 离线核对 69 npm、318 Rust crate、222 份去重文本及 Rust 库声明。
- `native-focus` 39/39（Z17 15、Z18 21、Z19 3），`neighbours` 15/15（Z14 4、Z15 5、Z16 6）。`rust` 锁定、离线、单线程全量：库 **340 通过，0 失败，30 默认忽略**，应用 **6/6**，文档测试 0 项。较上轮 301 增加 39，较 Z18 增加 3。原传输回环例也通过。
- `focus` **138/138**，每引擎 Z17 1、Z18 18、Z19 50；`prior` **28/28**，每引擎 Z15 7、Z16 7，未命中以 Z14 命名的浏览器例，Z14 由原生四项覆盖。`desktop` 七文件 **310/310**，`history` 六文件 **106/106**。不同筛选与全量不相加。
- `full` 三工作进程，33 个测试文件，**578/578**（Chromium、WebKit 各 289），无失败、跳过或重试通过。较上轮 440 增加 138，即双引擎 Z17 2、Z18 36、Z19 100。Z18 曾失败的 WebKit 窄屏项目抽屉键盘原例本轮通过。两引擎各 28 个性能组合均再次命中，补丁、字节、横溢和副作用计数同表；本轮 Chromium 渲染 4～7 ms、观察 9～17 ms，WebKit 渲染 6～17 ms、观察 17～49 ms。
- `packages` 对照[固定清单](../../src-tauri/src/runtime/environment/packages.rs)复核开发机已有 CLI 和隔离缓存归档；`allowlist` 对照[原清单](../chat-execution-task-flow-followup-implementation.md#checks)和各 `ignore` 说明，仅十个完整名称匹配。启动前再次核实全部摘要，`cli` 锁定、离线、单线程、私有配置、仅回环 **10/10**。没有运行其余 20 个忽略项。

| 环境输入 | 版本 / 字节 | SHA-256 |
| --- | --- | --- |
| `ZONECODE_TEST_CLI` | 2.1.141 / 207,076,896 | `31ac95bb19a33b1d0cddd3f3ff594bf8bfd2be5051cd2af7867109641cab705e` |
| `ZONECODE_TEST_NODE_ARCHIVE` | 22.22.0 / 49,923,798 | `5ed4db0fcf1eaf84d91ad12462631d73bf4576c1377e192d222e48026a902640` |
| `ZONECODE_TEST_NPM_ARCHIVE` | 10.9.4 / 2,714,849 | `4bfba8a0c823024d1926ec9d97a37a00eb60fd2adf44b3d34a686fc32e8f51e4` |

| [固定 CLI](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs) | 帧 | 本轮回环实测 |
| --- | --- | --- |
| `installed_three_step_projection` | `[4,1,10]` | 提交 1，HTTP 9，Read 1，建流 1、更新 3，版本 18，整项结果 1，过程 `1`、`2`，最终仅 `3`。重启握手 `[0,1,6]`，查询帧增量 `[0,0,0]`，额外 HTTP 0。 |
| `installed_no_progress_budget` | `[6,1,12]` | 提交 1，HTTP 8，建流 1、更新 1，版本 22，重试数 0/1/2/3，结果 0，读取与等待期间帧、版本和 HTTP +0。 |
| `installed_cc_paid_call_never_repeats` | `[2,1,8]` | 本机模型 HTTP 4、合成图片受理 1；待核对期间额外模型与图片请求 0，版本 +0、结果 0，仅 `Unknown` 通知 1。 |

其余七项均通过：`installed_conversation_handoff`、`installed_image_server`、`installed_workflow_and_compaction`、`installed_responses_cache`、`installed_relay_failures`、`installed_read_image`、`installed_toolbar`。不从合成图片调用推算实际扣费。

<a id="decision"></a>
### 试用包判断、限制与回退

**通过本轮功能门槛，仅放行至内部试用包候选复核。** F33～F42、R01～R20、前三轮 16 组和本轮 6 组均有本轮核验；上述范围内未观察到误消费、重复执行、错误解锁或丢失草稿。跨端验证为原生共享命令、回环管道及浏览器模拟 IPC 分层证据，不是生产中控联调。最终轮次以 `rust`、`full`、`cli`、`notices` 为准；原失败日志与专项复测独立保留。本节归档 15 张截图，含改前对照 1 张。

**不等于实际构建、签名、安装或分发获准。** 当前工作树含既有修改和未跟踪源码，不能把基线 `75a936208fa8` 当作本次受测源码。`package-lock.json` 和 `src-tauri/Cargo.lock` 的 SHA-256 分别为 `3feb13b0c0cbb662eff9e47a285fad40012efeeadb0fdb3da3482fcc3926d38c`、`6b32fe7cc6b77579c790e511bfc409cdc61602880a78016fd8bbd4b8aa13e0da`。后续须另获明确授权，按 [DISTRIBUTION.md](../../DISTRIBUTION.md) 核对完整候选源码、锁文件、版本、工具链、架构、声明、签名配置和产物审计。没有执行打包、替换扩展、安装、提交、推送或发布。

**未测。** 其余 20 个默认忽略项（包括另需控制器的用例）、生产共享服务、真实历史、真实收费、断电、系统读屏器、其他操作系统与架构、其他 CLI、安装包签名、公证和安装。未单独接入的用户帧、控制请求/应答、只读查询、HTTP、授权消费、图片受理、队列版本、结果、通知及共享 ACK 均为未测，不按 0 计。仅回环、无真实凭据；未将测试内容上传外部服务。

**回退。** 若出现误解锁、重复执行、阶段反转或缺口误删，停止候选放行并暂停相关队列，撤销未消费授权与未认领票据。停用可疑兼容入口、跨端自动解除或自动推进，保留只读核对、原决定收尾和新旧证据读取；不从旧正文推断成功。保留关闭令牌、未确认写入依据、认领、尝试、提交、报告、历史、草稿和待办计数文件。不要清空队列、删除坏文件、批量补签或重放模型、工具、图片、许可、核对和提交。


