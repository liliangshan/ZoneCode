# 扩展差异修补验收

2026-12-20 · 本地工作树 `0.1.0`。按[实施方案](../extension-fixes-gap-implementation.md#tasks)分项记录 Z38～Z53。[联合验收](#z53)：macOS 本机非打包入口首轮 22/22 步通过，原生 30 项按条件忽略。专项与全量不相加，未测不算通过。保留历史结论，不批准发行或生产远程启用。

<a id="z38"></a>
## Z38｜图片直投的认领与回退恢复

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1。使用临时项目、独立数据根、合成完成事件与受控子进程，不调用图片或模型服务。两份锁文件摘要与[受审基线](project-evaluation-implementation.md#L5)相符。

**复现。** 改前 [图片中断与切会话](../../src-tauri/src/runtime/tests/image_mcp.rs)、[Z25](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency/submissions.rs)、[后继认领](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/successors.rs)及 [ACK](../../src-tauri/src/runtime/tests/fifo/reports/ack.rs) 共 28/28 通过。新增三例首跑 0/3：`z38_claim_and_settlement_online` 在认领替换后未见 `queue_pending`；`z38_history_or_read_failure_consumes_event` 的运行时结果为空；`z38_rejected_channel_preserves_original_claim` 在通道拒收、回退替换失败后未进入预期恢复分支。接入保护后 3/3 通过。另测仅改变上下文代而保持原队列，首次 `z38_context_change_cannot_authorize_recovery` 发现旧队列仍被改写，补上原槽与上下文校验后两阶段均拒绝。这是直接修改隔离存储的反例，不是说正常重置可以越过在途队首。

**改动。** [图片事件](../../src-tauri/src/runtime/image_delivery.rs#L50-L90)在追加条目和索引前固定已确认版本 `V` 的完整指纹。[派发](../../src-tauri/src/runtime/queue.rs#L1218-L1301)使用受保护发布实际保存的后像，认领 `C = V + 1`，没有独立等待写入。以[输入通道接收](../../src-tauri/src/runtime/process.rs#L980-L1014)为分界：之前的失败只能将原认领转待核对，之后归原管道。需要重试时[保留恢复阶段](../../src-tauri/src/runtime/queue/unadmitted.rs#L129-L181)；确认 `C + 1` 不再结算。回退成功仍是投递失败。[通知](../../src-tauri/src/workspace/notifications.rs#L240-L249)只保留未尝试事件。未改队列格式、IPC 或聊天样式。

### 故障与计数

[运行时专项](../../src-tauri/src/runtime/tests/image_mcp/delivery.rs)使用[文件注错器](../../src-tauri/src/storage/tests.rs)检查故障确实被消费。下表测试名省略 `z38_`。帧只计图片用户帧：独立子进程接收记录与写端刷新计数分开检查；气泡按原会话消息身份和图片结果条数核对。管道受理不等于已刷新。

| 用例与实际断点 | 结果 | 帧 / 气泡 |
| --- | --- | --- |
| `rejected_preimage_does_not_publish`：替换前拒绝、读后同版变化 | 原件逐字节不变，无索引、见证或恢复任务 | 0 / 0 |
| `claim_and_settlement_online`：认领目录失败 → 补同步失败 → 确认后回退替换失败 → 回退替换成功但两次同步失败 | 同一运行时先只见 `V`，再见 `C`；未确认时保留原槽、待恢复，不可调度。确认最后后像只到 `V + 2`，一个 `unknown`；重复重试和重复完成均不增版。显式核对后主区新任务 1 帧，故障期间并行区原代普通任务 1 帧 | 0 / 0 |
| `history_or_read_failure_consumes_event`：历史写满或受理前读回失败 | 直接结算为待核对，原代可用，不把投递报为成功 | 0 / 0 或 1 |
| `history_failure_and_failed_rollback`：写满后回退替换失败 | 只留已确认 `C` 的原凭据，不虚构目录见证；显式恢复不补历史 | 0 / 0 |
| `rejected_channel_preserves_original_claim`、`in_place_settlement_sync_still_reports_failure`：历史已写，接收端断开或通道已满 | 分别验证回退替换前失败、替换后两次同步失败及原地补同步成功。已写气泡不重复，补同步成功无需换代 | 0 / 1 |
| `lost_witness_blocks_both_stages`、`context_change_cannot_authorize_recovery`，以及在线恢复中的同版冲突 | `C`、`C + 1` 的见证被独立确认或上下文换代均拒写；另改图片行、索引、待报、认领修订、执行代，逐项拒写并保留所在阶段 | 0 / 0；已写历史的冲突为 0 / 1 |
| `cold_reopen_never_replays`、原 `image_claim_interruption_does_not_write_or_retry` | 另行释放运行时与数据根后冷开，`C` 只转一次待核对，`C + 1` 不再增版；不从历史发起投递 | 0 / 0 |
| `accepted_then_broken_stdin_uses_live_owner` | Unix 子进程在初始化应答前关闭自身输入、保留输出。通道已受理，实际刷新 0；原执行待核对，不进入未受理恢复。核对后才换代，重复事件不重投 | 0 / 1 |
| `accepted_once_even_with_early_and_late_results` | 写端已刷新、写回前闸门暂存快速终态；释放后成功一次，迟到回执、重复事件和重试不增加结果或气泡 | 1 / 1 |
| [同版 ACK](../../src-tauri/src/runtime/tests/fifo/reports/ack.rs#L296-L346) `ack_cannot_consume_an_image_witness` | 两阶段均拒绝旧 ACK；原 2 条报告保留，恢复后新代确认 1 条，版本不变，无新增唤醒，原普通帧仍为 2 | 0 / 0 |
| [应用通知](../../src-tauri/src/workspace/notifications.rs#L377-L394) `only_unattempted_images_stay_in_backlog` | 两轮扫描，未尝试项仍可等待，已消费项不留队，三类错误各只提示 1 次 | 不涉及管道 |

### 原页、样式与回归

- 原生先列名；补齐通道拒收后的双同步故障再跑：库 40/40（12 个 `z38_` 和原 28 项，36.23 s）、应用 2/2（含 1 个 `z38_`），无失败或忽略；文档命中 0，不算通过。格式检查、默认及 `lifecycle-probe` 全目标严格 Clippy、两项类型检查通过。验证器自测 14/14；[清单](../../tests/verify-inventory.mjs)将本轮实施与验收文档纳入当前脱敏检查，新 spec 自动进入重点组。
- [原页专项](../../tests/browser/image-recovery.spec.ts)：`Z38 image claim / settlement / held original mount`。参照[同端未决与普通核对行](../../tests/browser/submission-recovery.spec.ts)、[图片气泡](../../tests/browser/execution.spec.ts#L61-L96)和 [FIFO 明确核对](../../tests/browser/fifo.spec.ts#L179)。先跑参照每引擎 4/4；首次新增两路径每引擎 8/8。扩充同代直接核对、样式断言与参照后，Chromium 149.0.7827.55、WebKit 26.5 各 14/14（新 9、参照 5），各轮失败、跳过、自动重试、偶发失败均 0。各轮不累加。
- 真实聊天 iframe 和合成 IPC：一次失败提示；待恢复时无可执行队首，悬停并点原区重试；回退已确认则同代直接核对。保留换行草稿，图片气泡数分别为 0、1、1；焦点移至核对按钮按 Enter，原 iframe 未卸载。核对前后图片操作、普通提交、订阅均为 0；之后明确提交普通任务才有 1 次提交、1 次订阅。浏览器计数不替代原生帧。
- 结算路径每引擎 7 语言 × 浅深 × 实宽 320 / 760 px，共 28 组。核对行同参照：12 px 字、1 px 分隔线、上留白 5 px、垂直居中。长标题悬停仍省略，德语窄栏操作换行、中文宽栏右侧并列，核对按钮完整可达，页面和队列横向溢出 ≤ 1 px。已目检本机隔离截图：`tests/.data/project-evaluation/` 下 `z38-reference` 的 `uncertain.png`、`resolved.png`，`z38-images-02` 两引擎的 `pending.png`、`review-320.png`、`review-760.png`。只留本机合成证据，不上传原件。
- 补充复验：快速终态可能先于写线程记账，改为同时等到终态暂存和写端取走闸门，定向复跑 1/1；格式和两套 Clippy 再通过。编辑器本次文件诊断 0。计划预览为 6 组 22 步，实际重点命令包含新 spec，非全量运行。当前链接与脱敏检查覆盖 107 篇文档、2950 条本地链接。
- 限制：未使用真实 CLI、系统通知服务、收费服务或原生 WebView；未测 Windows。此处是 Z38 定向复验，不代替 [Z53 联合门禁](../extension-fixes-gap-implementation.md#checks)。

<a id="z39"></a>
## Z39｜组长先退与组外持管道

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1。独立[回环夹具](../../tests/fixtures/leader-exit.mjs)使用两个独立连接。组长确认收到初始化或用户帧后，按测试指令自行退出；有终态时在完整行写完后退出。组外持有者以独立会话启动，只继承 stdout，测试端半关闭其租约令其自行退出，断线和 20 s 硬期限兜底。另有同目录、独立启动且可往返探活的对照进程。没有用主动关闭或结束持有者制造原槽故障。

**改前与改动。** [专项](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit.rs)首跑 0/4：检测到退出 900 ms 后，握手前仍 `Starting`、空闲仍 `Idle`、运行中无结果仍 `Running`，即使缓冲结果在检测后 15 ms 已成功结算也仍是可发送的 `Idle`。这是观察窗口内未失效，不推断永久卡死。原观察线程停止同组后即返回，读线程仍在等 EOF；原 `fail` 丢弃工作线程句柄，而析构不能等待自身。

[观察线程](../../src-tauri/src/runtime/process.rs)仍按 100 ms 周期检查，确认组长退出后即撤销输入与新授权，保留原执行的写入确认和读端。只对该代开启 **350 ms** 单次排空窗口；读取和超时都核对原归属，失效不覆盖已结算结果，[后继](../../src-tauri/src/runtime/queue.rs)只能依据原指纹暂停。`Failed` 可见时间还包括取锁、结算和调度；测试观察上限为检测后 900 ms，非额外的派发窗口。健康任务没有总时限。[故障槽](../../src-tauri/src/runtime/mod.rs)保留已断开的进程与工作线程，重试在[预留](../../src-tauri/src/runtime/reservation.rs)下先回收再核对存储；[关闭](../../src-tauri/src/runtime/closing.rs)或[关停](../../src-tauri/src/runtime/shutdown.rs)超时保留原所有者。没有扩大进程组边界，也不从其他线程强关读端。

### 组长先退时间线

首轮修复 4/4；增加后继、关闭重试、跨代和迟到终态后，逐名复测 5/5。下表单位 ms，名称省略 `z39_`。前两列以发出自退指令为零，EOF 指组长租约，非 stdout；终态、失效、释放以检测为零，首次清理耗时从该操作开始计。最后两列以释放租约为零，先观察两个连接结束且旧槽仅剩自身弱引用，再显式回收并确认无剩余重试句柄。空闲行的最后一列含新代启动与握手。

| 用例 | 组长 EOF | 检测 | 成功入队列 | 观察到 Failed | 首次清理超时 | 释放 | 工作线程退出 | 显式清理完成 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `before_handshake` | 1 | 95 | — | 359 | 1000 | 1360 | 6 | 6 |
| `idle` | 1 | 91 | — | 359 | 1002 | 1362 | 7 | 109 |
| `running_without_terminal` | 1 | 56 | — | 374 | 1001 | 1377 | 5 | 5 |
| `buffered_terminal` | 2 | 36 | 16 | 350 | 1001 | 1363 | 7 | 17 |
| `terminal_callback_after_cutoff_cannot_change_review` | 2 | 41 | — | 373 | 1002 | 1377 | 6 | 7 |

- 五例检测后均不就绪，排空中与失效后新增提交均拒绝。握手前与空闲用户帧 0、队列指纹不变。其余三例子进程各确认收到 1 帧，写端各刷新 1 帧。无终态和超期回调只保留原执行 `unknown`，成功记录 0。缓冲行先由读线程取到，经闸门等到检测后才放行，结果 1 条成功；后继仍 `waiting`、手动暂停、无执行号，后继帧 0。清理前后再次比较队列完整指纹和帧数。
- 回收预算 1000 ms，全部首次超时后只剩读线程和槽自引用，持有者与独立对照仍能应答。握手前、无终态和迟到三例 `shutdown` 先假后真；空闲例两次重试都不能越过未回收所有者，释放后显式重试才出现新代，旧回调无效；缓冲例关闭返回 `Io`，释放不自动完成关闭，原令牌再试才关闭。
- [Z29 与 R-L5](../../src-tauri/src/runtime/tests/closing/ownership.rs)保留原对照：同组继承的组长退出后 96 ms 观察到线程结束，握手超时例含 3 s 启动预算共 3005 ms。主动关闭 / 主动退出首次分别 1029 / 1039 ms（含原轮停止，回收预算各 1000 ms），释放后原决定重试完成分别 15 / 19 ms；每轮 1 个用户帧、1 条取消记录。含 Z39 的本次计时组 14/14，22.69 s。另跑关闭、预留回滚、隔离、图片交接等 61/61，57.92 s，筛选有重叠不相加。
- 最后区分原执行写入确认和新授权，复跑 Z39、Z29、R-L5、停止授权、提交回执、队列与图片交接 45/45，62.71 s，无失败或忽略。格式、双配置全目标严格 Clippy、夹具语法及当前文档脱敏与链接（107 篇、2965 条）通过；编辑器诊断 0，两份锁摘要未变。
- 未改页面、IPC 和持久化格式，无截图项。仅验证本机受控进程，不代替 Windows Job、真实 CLI、原生 WebView 或联合全量。

<a id="z40"></a>
## Z40｜双所有者关停与切代预算

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1。只用临时项目和独立数据根。[新增专项](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets.rs)在两区真实子进程已接管管道、尚未发布时分别设闸；各自组长及持管道子进程由独立回环连接确认存活。[受控 CLI](../../tests/fixtures/runtime-cli.mjs)仅在专项开关下报告实际 stdin EOF 并等待释放，连接断开和 20 s 上限兜底。等待探针只在测试构建中报告持柄数量和截止时刻，不保存参数或帧内容。

**复现。** 先列名，既有 R-M6、隔离、切代与预留等 16/16，18.73 s。新增首跑 1/4，仅普通通知通过。毒锁下第一个所有者 3 ms 完成交接后，等待已返回，第二个仍存活；独立无进展通知也没有重新进入等待（`did not re-enter owner wait: Timeout`，测试失败后两闸断连，子线程报 `Disconnected`）。这两例是提前结束等待，不是假报回收成功。另在收到 EOF、组长仍能应答时发起退出，`gate_ok=false`，审批等待 1010 ms、切代总计 1264 ms。实测确认等待可妨碍交接，并非每次切代都超时。

**改动。** [等待协调](../../src-tauri/src/runtime/shutdown.rs)从毒锁错误中同时取回守卫和超时标记，重新隔离，不清毒。每次非超时唤醒都复查持柄预留，只用原绝对截止的剩余时间；最终还要检查遗留槽和待收句柄。[切代](../../src-tauri/src/runtime/mod.rs)只在相应预留登记撤销信号，`gate_exit` 作废在途启动或[封闭注册表](../../src-tauri/src/runtime/reservation.rs)时断开信号。[空闲等待](../../src-tauri/src/runtime/process.rs)不持槽或注册表锁，正常仍最多 1200 ms；撤销只结束优雅期，不省略原句柄回收。交接线程的回收和每次审批盘点或关停各有 1000 ms 预算，不把几段耗时相加当成承诺。

### 闸门与时间线

修复后原四例 4/4；扩充后计时组 11/11（9 个 `z40_`、2 个既有对照），11.22 s。下表为该次单机采样，单位 ms；预期的中毒是夹具线程受控中断，未清除毒标。缩写测试名省略 `z40_`。

| 对照 | 实际观测 |
| --- | --- |
| `ordinary_notifications_preserve_both_owners`、`poisoned_first_owner_is_not_the_last` | 两种锁均在 3 ms 交还首个所有者，另一个仍能应答，剩余数 1；无进展通知后继续等同一截止，重入关停被拒。放行第二个后 2 ms 清空，总计各 6 ms，迟到发布 0。 |
| `poisoned_no_progress_keeps_one_deadline` | 无进展、首次交接、再次无进展，等待观察依次为 2、2、1、1，截止时刻逐次相等。1004 ms 返回假，隔离中仍有 1 个持柄预留；放行后再关停 3 ms 完成。 |
| `normal_switch_preserves_full_grace_and_early_exit`、`z29_idle_handoff_preserves_new_generation` | 从放行优雅期到新代准备，组长自行早退 20 ms，保持存活 1209 ms；各只发布一个新代。原健康交接对照 70 ms。 |
| `rm6_switch_retirement_is_part_of_shutdown`、`exit_during_idle_wait_preserves_live_peer` | 进入前撤销：优雅等待入口 0 次，3 ms 收完。进入后再审批：19 ms 取得计划，切代总计 67 ms，旧预留未启动；并行区原执行仍运行，取消前后中断帧均为 0。再次明确退出并确认后 43 ms 收完，用户帧 1、中断帧 1、取消结果 1。 |
| `both_areas_cancel_grace_on_shutdown` | 同一注册表和项目索引，分区准备缓存。主区切会话、并行区重置上下文均到 EOF，观察到两个 `Retire`。最终关停 3 ms 收完两棵受管树；两次换代都拒绝发布，保留已变更的会话和上下文代。 |
| `gate_timeout_fences_attached_late_owner` | 审批盘点中无进展唤醒不重置截止；1008 ms 拒绝，无磁盘关闭决定，旧预留不能被另一次启动超越。放行后 2 ms 只留下无 PID 的失败槽，迟到发布 0；重新发起并确认退出 32 ms。 |
| `escaped_pipe_survives_cancelled_grace_until_retry` | macOS 组外持有者继续应答，关停 1001 ms 返回假，1002 ms 交还一份待收句柄。未启动替代实例，释放租约也不自动完成；释放至明确再试完成 11 ms。 |
| `drop_is_only_a_final_safety_net` | 健康空闲实例析构后 3 ms 观察到管道线程和受管树结束，另查注册表、磁盘项目仍开放、无确认决定；不是退出批准。 |

**复验。** 关闭、隔离、预留、双区与取消后继串行回归 66/66，69.93 s，失败与忽略均 0；包含上述专项，不累加。格式和默认、`lifecycle-probe` 两套全目标严格 Clippy 通过，编辑器诊断 0，锁摘要未变。验证器自测在架构索引已链接、验收锚点尚未写入时首跑 12/14（Z27、Z36 链接检查失败），补齐本节后 14/14；脱敏与链接检查覆盖 107 篇、2977 条。非 Z53 全量。

[桌面事件](../../src-tauri/src/workspace/background.rs)仅源码核对：`ExitRequested` 未获批准时先拦截，`settle` 成功且确认才置批准位；缓存忙可以在进入运行时盘点前拒绝。以上直接调用原生运行时，不等同于实际窗口触发。最终 `RunEvent::Exit` 和 `Drop` 不消费关停返回值，只是兜底，不能证明超时后已完成。未测原生事件、系统弹窗、真实 CLI 历史刷新或 Windows Job；无页面改动与截图项。

<a id="z41"></a>
## Z41｜隔离后退出与五处观察入口

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1 · Playwright 1.61.1。临时项目、隔离数据根、合成执行及回环子进程，不连接中控。先列名，既有原生隔离、正常退出、租约和计时对照 15/15，13.13 s。

**复现。** 在[桌面入口](../../src-tauri/src/workspace/background.rs)和[运行时](../../src-tauri/src/runtime/exit.rs)之间提取相同的审批逻辑，先保留旧判定、用测试回调代替系统弹窗。四例首跑 0/4：存储与恢复缓存正常，仅注册表中毒，两次明确退出均为 `Err(Io)`，不是循环等锁；状态列表已空但原槽仍能给出活动、普通订阅、挂载和视图订阅，旧租约也被修改；[倒计时](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L180-L203)仍覆盖 3990 ms；已缓存数据仍可读。首轮修复后四例和已确认退出重试共 5/5。另用复制后的闸门发现[共享问题投影](../../src-tauri/src/runtime/shared.rs)在封闭后仍返回 1 条而非 0，补充返回前的读权限复查。

### 退出决定、回收与持久化

- [退出事件与批准位](../../src-tauri/src/workspace/background.rs)在未批准时拦截，合并重入；`settle_exit` 只在原注册表确实中毒时隔离，释放锁后才显示“清理并退出 / 返回”，说明下次可能要核对未完成任务。取消不调用关停，确认只做本机清理，`shutdown` 未完成则报错并允许下次明确请求。普通 `Io`、空状态、健康封闭或单槽中毒都不授予此选择。启动失败的无任务路径在干净锁下核实确无槽、预留、待收句柄和决定后才关停。
- [审批反例](../../src-tauri/src/runtime/tests/poison/isolated_exit.rs)：`cancel_twice_then_confirm_preserves_original_gate` 两次取消均返回假，原进程仍在；第三次确认才回收。三次均未追加用户帧、未发中断，原队列指纹和项目关闭标记不变。释放数据根后另起健康运行时按原令牌明确复核，项目关闭，原执行 `unknown`，成功记录 0。`normal_consent_cannot_be_reused_after_poison_during_dialog` 在正常弹窗期间中毒，旧确认返回 `Io`，不会自动转清理；再次请求先取消后确认，原标记不变。
- [组外持管道](../../src-tauri/src/runtime/tests/closing/ownership.rs#L520) `isolated_quit_retries_only_after_explicit_consent`：取消后两连接可探活。首次确认 1001 ms 返回 `ProjectBusy`，保留 1 个所有者；再次取消不动句柄。释放组外租约不自动批准，再次确认后清空，释放到完成 5 ms。用户帧总计 1、中断帧 0，原归档决定、队列与独立对照不变。正常已确认退出 [R-M6](../../src-tauri/src/runtime/tests/closing/ownership/shutdown.rs#L494) 通过同一审批入口只补收句柄，无二次询问。
- `busy_cache_io_and_sealed_registry_are_not_isolation_consent`、`normal_stop_confirmation_is_not_local_cleanup`、`slot_fault_does_not_mask_healthy_close_or_its_terminal`：缓存忙、中毒、存储不可用且有任务、仅封闭注册表均拒绝，无隔离确认；单槽中毒不封掉健康项目。正常审批取消前后无中断，确认后 1 次；健康项目关闭中仍可读取原活动、挂载和收到 1 个合法取消终态。

### 观察与交付

- [活动](../../src-tauri/src/runtime/mod.rs)、[倒计时](../../src-tauri/src/runtime/flow_delay.rs)及[三个流入口](../../src-tauri/src/runtime/stream.rs)共同拒绝已封闭、隔离或退役的目标。`no_observer_or_lease_after_seal` 分测注册表中毒和普通封闭，四个读入口及租约变化均为假；`isolation_hides_only_the_live_countdown` 验证新读和重复覆盖同一份视图均无 `remainingMs`，保存的步骤、队列指纹与原 1 帧不变。
- `seal_after_snapshot_copy_discarded_before_delivery` 在复制后、返回前隔离，整份快照丢弃；`waiting_subscriptions_wake_without_new_output` 让两个接收者先开始等待，再封闭，无新输出也均收到关闭；`buffered_live_receiver_stops_after_isolation` 验证缓冲包不再返回。普通后台停止仍用独立终态接收者。关闭信号不递增视图租约，不要求持槽等待。桌面[交付边界](../../src-tauri/src/workspace/execution.rs#L254-L310)在附着确认、逐条回放和实时发送前复查；不能撤回已交给 IPC 的数据，已返回给调用者的快照不是持续授权。

**原生复验。** 隔离、停止、回放与计时等库 45/45（44.95 s），应用 2/2；追加 `shared_projection_cannot_return_a_copied_prompt_after_seal` 首跑 0/1，修复后投影 1 → 0。最终专项含全部 `z41_` 及原有共享回答、正常退出重试，库 16/16（其中新增 12，9.79 s），应用 2/2。各次复验均无忽略，文档命中 0 不算通过，各轮不相加。应用 `z41_exit_requested_is_coalesced_and_only_approved_after_cleanup` 和 `z41_cleanup_prompt_never_uses_a_project_or_a_normal_stop_label` 覆盖事件合并、批准位与文案。两次错误、取消、超时均不批准，成功后清理与放行只发生 1 次。默认严格 Clippy 首次报 `items_after_test_module`，当次第二配置未运行；将测试移至文件末尾后格式、默认与 `lifecycle-probe` 两套全目标严格 Clippy 均通过。TypeScript 检查通过，编辑器诊断 0，锁摘要未变。

### 同端参照与边界

[项目关闭界面](../../tests/browser/closing.spec.ts)使用真实聊天 iframe、合成 IPC，参照原确认、取消重试、R-L5 超时、冷开复核和长项目名。改前 Chromium / WebKit 各 6/6；新增中德定向各 2/2；扩到七语言后整个文件 Chromium 149.0.7827.55、WebKit 26.5 各 25/25，两引擎各轮首跑失败、跳过、自动重试和偶发失败均 0。每引擎 7 语言 × 浅深 × 聊天容器实宽 320 / 760 px 共 28 组。选区进入主区后打开归档，返回键默认聚焦，悬停、Escape、聚焦重试并按 Enter；只见原令牌的两次取消，原聊天仍在。行留白上下 8、左右 12 px，垂直居中；按钮边框 1、最小高度 30、水平留白 11 px，中德样本字号 12.22 px。对话框、长标题、正文及操作区横向溢出 ≤ 1 px。目检 `tests/.data/project-evaluation/` 下 `z41-before` 的 `confirm.png`、`z18-de-light.png` 与 `z41-layout-01` 两引擎的 `project-320.png`、`project-760.png`：德语窄栏标题和错误提示换行，按钮完整可达，中文宽栏对齐与同端参照一致。未改网页模板或样式。原生仅验证审批函数、门控与七语言文案，沿用系统双按钮框；未实测操作系统退出事件、原生确认框、WebView、Windows 或真实 CLI。

<a id="z42"></a>
## Z42｜取消关闭后的普通后继

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1。临时项目、独立数据根和[受控子进程](../../tests/fixtures/runtime-cli.mjs)。[专项](../../src-tauri/src/runtime/tests/closing/ownership/deferred.rs)先等待前驱已写入，再打开原生关闭计划，由受控 CLI 对原执行的中断返回成功。确认前驱已结算、后继为唯一等待行、`advance_on_cancel` 含匹配完整指纹的预分配执行号后，才半关闭组长独立的回环连接令其退出。没有用另一条消息探测，也没有通过确认关闭制造故障。

**改前。** 先列名，[正常取消](../../src-tauri/src/runtime/tests/fifo.rs#L424-L449)、手动暂停、延迟票据、[R-H4](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/successors.rs)等库对照 23/23，19.67 s。首批新增 0/2：`exit_then_cancel_retry_only_pauses` 重试后仍有 1 行，版本增量 0，`pending=false`、`pause=None`、后继 0 帧；`same_version_change_cannot_replace_the_original_tick` 同版改变提交索引后仍从第 1 代换到第 2 代。丢失的是原推进依据，不是任务。另两例改前 1/2：认领目录故障原本就保留 `Claim`；只改变上下文代、保留队列时，健康取消仍改写原件。后者是隔离存储注错，不代表正常重置允许越过关闭门控。

**修复。** 原逻辑取走暂存目标后，[调度](../../src-tauri/src/runtime/queue.rs#L992-L1036)在槽位不就绪时正常返回，未进入错误恢复。[释放关闭决定](../../src-tauri/src/runtime/closing.rs#L254-L275)后改为[按原槽分流](../../src-tauri/src/runtime/flow_delay.rs#L634-L672)。已失败或正在排空时把原 `Waiting` 移交给显式重试，保留退出原因并标记待恢复。活跃认领、未确认结算、待确认队列或核对决定优先；撤销的计时器只允许暂停。健康取消与[恢复阶段](../../src-tauri/src/runtime/flow_delay.rs#L501-L603)复核原上下文代，队列写锁内仍按完整前像保护发布。不同步时只保留实际到达的阶段；[原认领](../../src-tauri/src/runtime/queue/unadmitted.rs#L129-L162)复用同一受检会话。没有改普通调度、IPC、持久格式或页面。

### 分支和实测

首轮修复后 4 个专项及 3 个对照 7/7，5.17 s；扩充后独立 `z42_` 9/9，10.58 s。下表省略该前缀。`V` 为前驱结算后版本，帧仅计后继用户帧。旧代以写端刷新计数和匹配的 CLI 终态核对，新代另比对临时子进程接收记录；受理按[管道接收后才设置的执行身份](../../src-tauri/src/runtime/process.rs#L1009-L1051)判断，不从保存成功推导。

| 用例 | 结果 |
| --- | --- |
| `healthy_cancel_spends_only_the_deferred_tick` | 错令牌不消费，原令牌取消只推进原执行号一次，再取消拒绝。前驱和后继各成功 1 次，后继 1 帧。 |
| `exit_then_cancel_retry_only_pauses` | 故障取消后仍为 `V`，原目标、等待行和成功结果不变，拒绝旧槽写入。显式重试后 `V+1`，原生视图为 `manual`、等待行无执行号。重试、只读查证和迟到旧终态均无新受理，后继 0 帧。旧代继续拒绝；新代明确继续产生不同执行号，受理 1 次、刷新和子进程接收各 1 帧、成功 1 次，重复继续拒绝。并行区队列指纹、原代和执行未变，1 用户帧、0 中断，单独停止原轮才返回成功。 |
| `cancel_while_draining_keeps_the_tick_until_retry` | macOS 组外仍持管道，检测退出后、失效前取消，已保留原目标。失效后释放组外租约，22 ms 观察到线程退出；重试只暂停，0 帧。 |
| `same_version_change_cannot_replace_the_original_tick`、`context_change_blocks_cancel_and_retry` | 同版分别改提交索引、队首指针、修订、条目身份、暂停或待报，均拒写、保留原代和指纹；第一处变化先于取消。恢复夹具原件后只暂停。健康和已退出两支单改上下文代均不改队列。 |
| `pause_witness_is_not_a_second_pause` | 替换失败仍为 `Waiting`，无伪见证；暂停替换后两次目录同步失败，物理 `V+1`、`Pause` 持实际后像，视图仍见 `V` 且待确认。同版换暂停原因、再次目录失败均不放行，恢复原件后只补同步，字节不变，0 帧。 |
| `cancel_claim_barrier_takes_priority` | 健康取消时认领已替换、目录未确认，保留 `Claim`，未受理；重试仅把原认领转 `unknown`，不能普通继续，0 帧。 |
| `confirm_is_not_cancel_or_resume`、`no_tick_never_promotes_a_waiting_row` | 确认关闭后原令牌作废，重开才是 `restarted`；已有手动暂停和无暂存目标的合成等待行分别取消、重试，指纹均不变。三支后继均 0 帧。 |

**回归与限制。** 合并原分支处理并复用受检会话后，重新列名，串行库回归 91/91，113.52 s，失败与忽略 0，含上述 9 项，不累加。另覆盖 [Z12、Z13、Z15 取消与计时](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)、[Z18 未确认结算及核对决定](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/durability.rs)、Z38 两阶段与上下文、Z39 排空。延迟步骤旧唤醒不发帧，显式继续才有下一次；未确认原执行只核对原件，不借取消重发。格式、默认和 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，锁摘要不变。[验证器](../../tests/verify-inventory.mjs)识别新增文件，自测 14/14。只验证本机原生库、受控管道和原生队列投影；本项未跑应用、文档测试、浏览器或联合全量。无页面改动或截图项；未测原生窗口、真实 CLI 和 Windows，同窗口任务流入口另见 [Z43 验收](#z43)。

<a id="z43"></a>
## Z43｜跨代任务流暂停与原页处置

2026-12-20 · macOS 27.2.1 arm64 · Rust/Cargo 1.99.1 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1。原生使用独立数据根和[受控进程](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L21-L164)，页面使用回环服务、真实窗口级待提交表和聊天 iframe，替换桌面 IPC。两者的计数分开。

**改前。** [原页用例](../../tests/browser/flow-generation.spec.ts)先阻止原提交回包。初版夹具有一次在旧代仍就绪时抢先查询，未命中，不作为复现。改为等故障代撤下输入权限才释放不确定结果，点击原区重试。Chromium 和 WebKit 各 0/2：`stopped`、`noProgress` 均一次提交、换代后一次有效查询，页面仍只有“重新读取”，没有恢复入口；[回执判定](../../tests/browser/submission-evidence.spec.ts#L14-L65)也各 0/2，期望 `held` 实得 `undefined`。原生另有两个缺口：耗尽步骤的检查点 ID 与计划不一致时仍允许重置预算；保持队列不变、仅读回后递增隔离存储的上下文代，分别以清除和继续为首支，动作均被接受。后者是直接存储注错，并非正常重置允许越过在途行。

**权限。** [原提交](../../src/bridge/execution.ts#L1216-L1235)保留任务流标记和上下文代，不保存正文或文件。[查证](../../src/bridge/submissionEvidence.ts#L87-L149)只接受项目、区域、会话、原提交代与编号、草稿修订、条目和观察版本一致的已保存等待项；新代须已空闲就绪、无在途或待复核执行、无待确认写入。[首行判定](../../src/bridge/submissionEvidence.ts#L25-L69)再比对暂停原因、步骤、已完成数和重试次数。[操作入口](../../src/bridge/execution.ts#L389-L401)与[变更](../../src/bridge/execution.ts#L742-L778)只允许原首行的 `clearFlow` 或 `resumeFlow`，不接受普通继续、编辑或移除。复用[恢复菜单](../../src/bridge/execution.ts#L1296-L1346)，不代填继续稿。已绑定旧执行仍需独立处置证明。`cancelled` 是已见的尝试终态；[检查点](../../src-tauri/src/runtime/workflow.rs#L179-L208)将停止写成 `stopped`，[冷开](../../src-tauri/src/storage/recovery.rs#L423-L433)不覆盖已有暂停。未查到把 `cancelled` 写作任务流暂停的来源，未放开。

### 原生检查点与用户帧

[原生专项](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/flow_generation.rs)先核对已确认的 `waiting`、空队首指针、条目和索引均无当前执行、无结果或延迟票据。旧代退出后显式换代；原提交代和观察版本不变。两次查询、旧唤醒和错代、错步骤、错条目、旧修订或旧版操作均不改变原指纹。下表各行的清除和继续使用独立夹具；旧帧含建流，新增只计用户帧。

| 用例（省略 `z43_`） | 暂停前用户帧及最近终态 | 重试与查证 / 清除 / 继续新增 | 继续认领后的已用次数 |
| --- | --- | --- | --- |
| `stopped_planning_has_no_step_id` | 1，取消，尚无步骤 | 0 / 0 / 1 | 0，步骤 ID 仍为空 |
| `stopped_preserves_retry_count` | 3，步骤第一次重试时取消 | 0 / 0 / 1 | 1，保留中断前预算 |
| `exhausted_only_explicit_restart_resets_budget` | 5，建流后首次加三次均正常结束但未推进 | 0 / 0 / 1 | 仅显式重启由 3 归 0 |

清除确认 `cleared`，不派发。继续确认新执行号和执行代、`active`、`written`、写端刷新和子进程接收各 1 帧，重复动作拒绝；没有把新尝试算成终态成功。旧尝试记录不变。`exhaustion_requires_matching_step_and_budget` 在[移除检查点之前](../../src-tauri/src/runtime/queue.rs#L295-L335)拒绝错步骤、错次数和错原因；`context_change_after_read_blocks_flow_actions` 通过[写前会话检查](../../src-tauri/src/runtime/queue.rs#L714-L729)拒绝两种旧操作，队列指纹与帧数不变。`cold_reopen_does_not_replay_or_rebudget` 重开存储后两类暂停、索引和队列行均保留，0 新帧，无窗口待提交表。初版修复 5/5；加上下文反例后 6/6，6.27 s。最终串行库回归 56/56，47.63 s，失败与忽略 0，含 Z42、Z43、Z09、Z10 清除、Z12、Z13 暂停、Z20、Z26 与 R-H3 等，不累加。

### 双引擎原页与参照

- Chromium 149.0.7827.55、WebKit 26.5 修补后定向各 6/6，扩充专项各 23/23；最终六文件各 93/93，合计耗时 4.1 分钟，各轮失败、跳过、自动重试与偶发失败均 0。含[普通暂停、附件、失败、重开与查无](../../tests/browser/submission-generation.spec.ts)、[旧回包与稿件](../../tests/browser/submission-recovery.spec.ts)、[窄栏重读](../../tests/browser/submission-width.spec.ts)和[原有恢复框及切语](../../tests/browser/shortcuts.spec.ts)。
- 两类暂停在原 iframe 均只提交 1 次。恢复后查询 1、变更 0、订阅 0；稍后关闭和旧通用操作不变更。明确清除或继续后查询累计 2、变更 1，分别订阅 0 或 1。读取失败后手动重读只恢复菜单，已保存稿仍在，清除后也保留。受控时钟越过提交期限后再释放旧回执，不解锁、不清新换行稿。切区返回重新查证，旧菜单不能处置新版。同代或原回执先到仍走普通继续稿。错上下文、直接命令、图片、编辑中、未决、错误预算及已绑定旧执行均未借此开放管理。
- 两引擎各 7 语言 × 浅深 × 实宽 320 / 760 px 共 28 组。目检 `tests/.data/project-evaluation/` 下 `z43-before` 的 `manual.png`、`cc-held.png`，`z43-gated` 的 `unresolved.png` 与 `z43-expanded` 的 `paused-320.png`、`restore-320.png`、`paused-760.png`、`restore-760.png`。参照同端暂停行、待办面板和恢复框；改后仅恢复原入口，无通用移除。实际折叠、展开、悬停、键盘开关、焦点返回。队列行字号 12、边框 1、上下留白 5 px，垂直居中。中德样本框边 1、正文水平留白 16、间距 12 px；按钮字号 12、高 30、边框 1、水平留白 12 px，靠右。德语窄栏操作换行，中文宽栏同排；长标题省略、步骤说明换行，操作完整可达，横向溢出 ≤ 1 px。未改样式或模板。

格式、两套类型检查、默认和 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，锁摘要不变。新增文件进入候选清单，浏览器专项进入重点集。未将浏览器 IPC 当作管道证据，未验证系统 WebView、真实 CLI 或 Windows；应用、文档测试和联合全量另列。

<a id="z44"></a>
## Z44｜方向键、候选确认与回车发送

2026-12-20 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。实际进入本地聊天 iframe；主输入用[桌面队列](../../tests/browser/desktopQueue.ts)和可控 IPC，重发使用[同端离线示例](../../tests/browser/desktop-language.spec.ts#L197-L235)。正式桌面历史没有重发操作，未为它增加入口。只计渲染端 `queue/submit`、模拟 `submit_execution` 或示例 `user/resend`，不代表原生受理、CLI 写入或终态。

**改前。** 逐名列出[主输入及附件](../../tests/browser/composer.spec.ts)、重发切语和[卸载](../../tests/browser/chat-adapter.spec.mjs)等对照，两个引擎各 4/4 通过。新增[左移用例](../../tests/browser/ime-enter.spec.ts#L86-L109)各 2 通过、2 失败：两个框均由 `[4,4]` 左移到 `[3,3]`，直接回车提交 0、默认换行 1；先改一个字符则提交 1、换行 0。原有 `arrowPressed` 不看平台、时间或选区。另跑模拟合成和时间窗各 0/6，独立性和卸载各 0/2；合成中误发，旧文档销毁时注入的迟到键可到旧渲染端口，宿主已撤销，不等同于真实派发。Shift 换行及七语言参照各 9/9。

**改动。** [共享守卫](../../packages/chat-ui/legacy/main.js#L2478-L2522)按输入框保存合成状态、合成结束时间、方向键时间与选区两端。平台优先使用 `userAgentData.platform`，缺省回退 `navigator.platform`。只在 Mac、两段间隔均在 `[0,1000)` 毫秒、选区不变时将下一个普通回车当作候选确认。失焦、点击、改字、新合成或其他按键不沿用旧候选。主输入随挂载释放；[重发](../../packages/chat-ui/legacy/main.js#L5578-L5599)关闭即撤销键盘和按钮监听。首次改动后重发框关闭和切区已通过，但[历史替换、截断和移除首行](../../tests/browser/ime-enter.spec.ts#L288-L306)三种补测各引擎 0/3，向已移除节点注入回车仍有 1 次重发。改为在[消息处理结束](../../packages/chat-ui/legacy/main.js#L7046-L7048)核实编辑器还在列表中；保留切语时重新挂回的同一节点，不改宿主、协议、模板和样式。

### 键盘与合成事件分列

| 场景 | 两个输入框的实测 |
| --- | --- |
| 浏览器键盘左移后回车；先改字再回车 | 各提交 1、换行 0；主输入仅一次模拟提交，重发绑定原消息 ID，不碰主草稿。Shift+Enter 提交 0、换行 1。 |
| 合成事件与受控时间戳，配合浏览器默认光标动作 | 两段各 999 ms，末尾右移未移动，回车提交 0、换行 0；相同时窗内真实左移提交 1、换行 0。合成结束后末个输入事件不误清候选。 |
| 合成键盘矩阵 | 合成未结束、`isComposing`、229 保留默认确认，不提交；已阻止、重复回车不提交。两段分别恰好 1000、1001 ms、时间逆序、仅起点或终点变化、非 Mac 或无合成均能提交一次。连续方向键、候选只消耗一次、点击与失焦复位、输入期间 Escape、Ctrl / Cmd+Enter 均有对照。 |
| 取消与卸载 | Escape、取消按钮恢复原气泡和键盘焦点，保留另一个输入框换行稿；销毁时向旧输入注入两次回车，不发送。切区返回无旧编辑器，手动发送才新增一条。 |

**页面。** [布局矩阵](../../tests/browser/ime-enter.spec.ts#L308-L354)改前改后每引擎各 7 语言 × 浅深 × 实宽 320 / 760 px 共 28 组，切语保留原重发节点及反向选区，悬停、展开重发、键盘取消、重新打开和焦点返回均实操。目检 `tests/.data/project-evaluation/` 下 `z44-before`、`z44-after` 的 `composer-left.png` 和 `resend-left.png`：由意外换行变为单次发送或关闭编辑框。`z44-controls-before` 与 `z44-after` 的德语 `edit-320.png`、简中 `edit-760.png` 对比：窄栏长文本框内换行、长模型名省略，操作完整可达；宽栏双输入对齐未变。两引擎窄栏及 WebKit 宽栏像素相同，Chromium 宽栏差异仅在悬停的发送按钮，单通道最多 2 级。样本字号均 13、外框和按钮边框 1、主框留白 9 / 10 / 8、重发框 12、图标按钮高 22 px，工具栏垂直居中、右对齐。样本横向溢出 0，矩阵均 ≤ 1 px。最终 `z44-final` 对照改前四图，只有 WebKit 窄栏悬停按钮的单通道差值为 1，其余三图像素一致。

**回归及边界。** 首次修补后专项每引擎 21/21，增加默认动作与点击对照各 4/4，首轮六文件各 117/117。补齐历史移除监听释放后重跑，Chromium、WebKit 各 120/120（各含 Z44 28/28），共 3.1 分钟，最终首跑失败、跳过、自动重试及偶发失败均 0；覆盖输入、重发、切语、适配器、[FIFO](../../tests/browser/fifo.spec.ts)与[执行过程](../../tests/browser/execution-process.spec.ts)，各轮不累加。脚本语法、两套类型检查通过，编辑器诊断 0。Node 协议、语言、资源与验证器自测 39/39；写入索引后、验收锚点尚未写入时中间检查 37/39（Z27、Z36 链接断言），补齐后 39/39。隔离 Web 构建及 21 项资源核验通过，保留大于 500 kB 分块提示，锁摘要未变。输入法合成、平台信息和时间戳均为模拟；系统输入法候选窗、原生 WebView、Windows、真实 CLI 与联合全量未测。

<a id="z45"></a>
## Z45｜行内代码与中日文链接

2026-12-20 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。使用[本地桌面 iframe 与可控 IPC](../../tests/browser/executionDesktop.ts#L424-L447)，合成历史和工具结果；网页默认导航在点击计数后拦截，项目文件只核对渲染端口请求，不代表宿主已读取文件。

**改前复现。** 逐名运行正文与适配器 Z28 基线，两引擎各 17/17，合计 29.3 秒。新增首轮各 0/10，命中同一行代码示例中未闭合的标题引号：文件标签失效，网页只剩裸网址，节点 1 而非 2；同一前缀后的图片、未完成目标出现额外链接。全角冒号未截止，顿号之后第二个网址和日文双层引号内的网址未识别，混合行 4/7、用户气泡 2/5。首版布局断言误将悬停色与静止色相比；分别悬停取值后改前布局各重跑 7 项，样式对照通过，仍因上述链接缺失各失败 7 项，不将夹具差异算作样式缺陷。

**实现与对照。** [分词器](../../packages/chat-ui/legacy/markdownLinks.js#L4-L47)只在当前位置匹配非空单反引号代码段，记录原文起点到排他终点，直接越过段内标题、括号与链接起点。未闭合代码和空对按原规则留作字面量至行末。后续仍按[原偏移和转义](../../packages/chat-ui/legacy/markdownLinks.js#L65-L92)发出互不重叠的目标；[行内渲染](../../packages/chat-ui/legacy/main.js#L3367-L3404)使用同一张边界表，不移除代码再拼接，不回扫拒绝目标。两遍顺序扫描和互不重叠的切片保持线性。裸网址在全角冒号、顿号和两类日文引号处结束，分隔符及左引号允许起链；显式目标不套用裸链截断。未改模板、样式、宿主路径校验和图片授权。

| 入口与检查 | Chromium 与 WebKit 的改后实测 |
| --- | --- |
| [实时四片、完成、切区回读](../../tests/browser/chat-content.spec.ts#L529-L551) | 未闭合代码与未完成文件各 0 链；文件完成而网页未闭合时只有 1 个文件动作。两者齐备后各阶段均为 2 个原标签，周边和代码文字逐字相符；每次键盘激活仅 1 次精确项目相对文件请求（第 2～4 行、无浏览器目标），点击对应网页仅 1 次，真实 URL 保留括号及查询。回读后点击行内代码仅复制 1 次。 |
| [一次性追加及展开 Read](../../tests/browser/chat-content.spec.ts#L553-L570) | 同一组标签、目标和激活计数；悬停、空格展开、回车折叠实操。[标点行](../../tests/browser/chat-content.spec.ts#L485-L527)各阶段 7/7，核对显示文本、顺序、浏览器归一化后的完整地址、强调父节点、明确标注的含标点目标及其余文字。用户气泡 5/5。 |
| [偏移、转义和原子目标](../../tests/browser/chat-content.spec.ts#L572-L613) | 2048 行含多字节字符、多个代码段、转义标签、括号及引号的 CRLF 样本，修前返回 2050 项且偏移不符，修后逐一核对 2048 项、2048 个未完成起点。跨代码片段不能拼出链接；图片、被拒协议、越界路径、嵌套及未完成目标不产生额外动作，外部请求、未授权取图、弹窗均 0。 |

**页面。** 对照[原正文、列表、Diff 和长代码](../../tests/browser/chat-content.spec.ts#L98-L133)与[同端历史新样本](../../tests/browser/chat-content.spec.ts#L615-L662)，改前改后每引擎各 7 语言 × 浅深 × 实宽 320 / 760 px，共 28 组。目检 `tests/.data/project-evaluation/` 下 `z45-before`、`z45-hover-before`、`z45-after`、`z45-final` 的日文 `inline-320.png`、`inline-760.png` 及展开 `tool.png`：裸地址还原成标签，焦点框只包围网页标签，四张历史样本高度均少 24 px；长网址与标题在窄栏折行，代码块内部可滚动，换行草稿和选区保留。悬停和聚焦与相邻列表链接一致，字号 13、行高约 24.05、段距 12、行内代码边框 1、内距 1 / 4 px，段落左边缘对齐，样本横溢 0，矩阵均 ≤ 1 px。`z45-baseline` 与最终简中 Z28 四图逐字节一致；两轮修补后日文图 WebKit 一致，Chromium 仅 3 × 2 像素范围内单通道差值最多 1。

**回归与边界。** 首修专项每引擎 10/10，合计 19.9 秒。复用行末跳过逻辑、加强被拒目标并增加跨代码拼接反例后，重建本地双宿主探针并比对脚本。最终 Chromium、WebKit 各 47/47（正文各 27，含 Z45 各 11；[适配器](../../tests/browser/chat-adapter.spec.mjs)各 17、[双宿主工具字段](../../tests/browser/chat-probe.spec.mjs#L380-L416)各 2、[长会话](../../tests/browser/long-conversation.spec.ts)各 1），共 1.1 分钟，首跑失败、跳过、自动重试、偶发失败均 0。保留仅网址的代码链接、授权预览与关闭复焦、显式复制、工具错误纯文本及端口权限。两份脚本语法、两套类型检查和隔离 Web 构建 21 项资源核验通过；保留大于 500 kB 分块提示，两份锁摘要未变。正文用例在重点与全量发现内。Node 资源、夹具、协议、语言及验证器自测 41/41，文档检查 107 篇、3073 处链接。未实测原生 WebView、真实扩展、CLI、外部网站或 Windows；本项不代表联合全量。

<a id="z46"></a>
## Z46｜缓存说明局部切语

2026-12-20 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。改前逐名运行缓存说明、原按钮回焦、流式压缩、区域用量及手动压缩对照，两个引擎各 5/5，合计 17.8 秒。使用正式聊天 iframe、本地模拟 IPC 与合成历史。桌面启用模型选择、区域策略、队列快照和输入；另以 `queueEnabled: false` 单测非队列宿主，不将两类发送方式混算。

**复现。** [桌面执行桥](../../tests/browser/desktop-language.spec.ts#L485-L537)先切区加载低命中历史，再通过页面提交一次模拟任务，普通运行和压缩期间分别打开旧回复的说明。初版用错 Playwright 禁用断言参数（TS2353），两引擎都停在普通运行态，压缩分支未测。修正断言后两引擎均复现：打开及关闭后发送提示由“正在压缩上下文…”退回“发送消息”，普通运行的发送提示不变。发送无障碍名称、用量指示器、手动压缩文字、附件和输入禁用态未见同类覆盖。

[双宿主对照](../../tests/browser/chat-adapter.spec.mjs#L473-L562)改前每引擎 0/4。在按键打开前观察标注翻译键的节点，统计弹窗外文字子节点、提示、占位和无障碍名称的写入，包括同值写入。下表为两引擎各自结果；模型提示是已配置具体模型时增加的检查，不表示模型配置被更改。

| 宿主与状态 | 改前每次外部写入及实际变化 | 改后每次外部写入及保留状态 |
| --- | --- | --- |
| 桌面队列运行 | 73；模型提示被替换为通用选择提示，发送提示和名称不变 | 0；模型提示保留，发送可用，停止仍在队列行 |
| 桌面队列压缩 | 73；另有发送提示退回发送 | 0；标题为压缩提示，名称为发送，输入、附件和发送均禁用 |
| 非队列运行 | 67；停止提示和名称均退回发送，模型提示也被覆盖 | 0；停止方块、提示、名称均保留，明确按键才发一次取消 |
| 非队列压缩 | 67；压缩提示和停止名称均退回发送，模型提示被覆盖 | 0；保留压缩提示、停止名称和禁用状态，结束压缩回到停止 |

**修补。** [打开说明](../../packages/chat-ui/legacy/main.js#L2123-L2142)只遍历[弹窗内部](../../packages/chat-ui/legacy/index.html#L165-L180)的五个静态文案节点，再用当前回复的模型名或当前语言的缺省名称填入步骤，均按纯文本写入。[真实切语](../../packages/chat-ui/legacy/main.js#L864-L913)先翻译全页，局部函数跳过已翻译的节点、更新步骤，再由原逻辑重绘用量、发送、队列与消息。不以重新写回发送标题掩盖全页副作用。对照 Z45 隔离构建副本，仅 `main.js` 变化，未改模板、样式、协议或宿主。

**焦点和操作。** [七语言与同号片段](../../tests/browser/chat-adapter.spec.mjs#L354-L401)覆盖两条回复使用同一片段 ID。切语重绘后原模型中的占位符、特殊字符保持字面量，缺省名随语言更新；关窗返回对应回复的入口。Escape、确认和[设置](../../packages/chat-ui/legacy/main.js#L7448-L7468)分别操作，只有显式设置请求一次 `config/open`；后来移到另一条回复或[外层文档](../../tests/browser/chat-adapter.spec.mjs#L645-L657)的焦点不被夺回。换行草稿与选区保留。桌面执行桥仅一次模拟提交及一次订阅，开关窗不增加次数，不代表原生受理或 CLI 写入。

**页面。** [布局矩阵](../../tests/browser/chat-adapter.spec.mjs#L564-L643)改前改后，两个引擎各自、两宿主分别实测七语言 × 320 / 760 px × 浅深主题，各 28 组。初次布局与外层焦点合计 26/30；非队列法语、德语窄栏各引擎各失败 1 项。分节点核实内部容器额外宽度 21 / 29 px 仅来自关闭且不可见的用量浮层，文档横溢 0，弹窗没有超宽。分列隐藏层、文档、弹窗和可见控件边界，改前重测 30/30（20.5 秒），未修改或隐藏用量控件。各组实操悬停、空格与回车打开、切语、关闭、重开；设置与确认按钮完整可达，页面和可见区域横溢 ≤ 1 px，桌面内部容器亦 ≤ 1 px。

目检 `tests/.data/project-evaluation/` 下 `z46-ref` 与 `z46-after` 德语浅色 `cache-320.png` 和简中深色 `cache-760.png`：八图逐字节一致。窄栏长标题和模型不遮挡入口，桌面与非队列分别保留原设置名称；弹窗实测宽约 294 / 288 px，宽栏均 460 px。标题、正文和确认字号分别 13 / 13 / 12 px；外框及按钮边框 1 px，主体内距 16、内容内距 12 / 16、间距 12、确认高 30 px，右边对齐，焦点框可见。`z46-bridge-before` 与 `z46-after` 两张 `compacting.png` 逐字节一致，发送按钮的压缩提示以 DOM 实读而非截图推断。首轮缓存专项连同原有两项每引擎 22/22，合计 30.8 秒。

**复核与限制。** 以 Z45 和 Z46 隔离 Web 构建的静态聊天包分别回放，`z46-visual` 下两引擎各 56 对弹窗截图均逐字节一致。逐组目检四张七语言拼图：英、法、德长文和日、韩文字均按栏宽折行，标题、设置和右下确认可见，浅深主题无新增裁切。六文件联跑时 Chromium 的输入区比首次参照多了[估算标记](../../packages/chat-ui/legacy/style.css#L2647-L2657)，相邻开关右移；截图在开窗前，原夹具不保证[用量快照](../../src/bridge/execution.ts#L546-L548)已到达。改为先观察 25% 用量与估算类再开窗，普通运行、压缩均检查该类，未加睡眠。定向复核 `z46-meter` 每引擎 22/22（29.8 秒），均显示估算标记，八张弹窗图仍与改前一致。

六文件联跑 Chromium、WebKit 各 132/132（各含 Z46 20/20），共 3.4 分钟；适配器 36、桌面语言 17、执行 13、快捷操作 11、输入法 28、聊天正文 27，均为单引擎数。首跑失败、跳过、自动重试及偶发失败均 0，与缓存专项不累加。两项改动测试文件均纳入重点和全量发现。脚本语法、两套类型检查、隔离 Web 构建与 21 项资源核验通过，编辑器诊断 0，保留大于 500 kB 分块提示。Node 与验证器自测 41/41，锁摘要未变。未操作已安装扩展、真实 CLI、外部服务、原生 WebView 或 Windows，未以本项代替联合全量。

<a id="z47"></a>
## Z47｜SSE 流首 BOM 兼容

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · 锁定离线依赖。使用合成事件、临时项目、独立数据根、无凭据的本机回环和内存输出。按名称单线程执行；分片由测试直接提交，网络回环只验证端到端字节，不从 TCP 写入次数推断读取边界。

**改前。** [原有三协议与工具矩阵](../../src-tauri/src/providers/tests.rs#L55-L112)、模型设置、终态及请求归属合计 22/22（4.83 秒）。原 SSE 以心跳开头，不能证明首行数据可识别。新专项首轮 1/9；拆开 Messages 与 Responses、单测首行事件和截断字节后 2/12（1.90 秒）。首行 `event:` 后的数据和非流式 JSON 是通过的对照；BOM 紧贴 `data:` 时，Chat 两段正文只收到一段，Messages 首个身份未绑定，Responses 首段缺失，最前面的错误帧也会被略过。原生转发未处理前缀，双 BOM 反例比预期多 3 字节；仅 BOM 而无事件时也多 3 字节。

**改动。** [每请求一个前缀状态](../../src-tauri/src/providers/decode.rs#L23-L40)，只记已匹配的 0～2 个字节数。空片不改变决定，完整匹配后仅跳过流首一次；一旦不匹配，先交还暂存字节再交付当前片，从此不再尝试。普通首字节无需等待满三字节。[解析与转发](../../src-tauri/src/providers/decode.rs#L509-L591)共享相同的两个借用切片，不复制整段流、不在后续行去标记。[原生路径](../../src-tauri/src/providers/cli.rs#L485-L542)仍按原始上游字节执行 16 MiB 上限、先绑定消息再转发，保留工具与终止分片，EOF 时交还未匹配完整的前缀。[终态校验](../../src-tauri/src/providers/decode.rs#L592-L615)和[非流式 JSON 路径](../../src-tauri/src/providers/mod.rs#L238-L260)未放宽。

| 对照 | 实测结果 |
| --- | --- |
| [三协议与所有切点](../../src-tauri/src/providers/sse_tests.rs#L44-L115) | Chat 无 / 有 BOM × 首行数据 / 事件，共 638 个两段切点，含空片，均恰好两次增量，首尾与合计逐字相符。多行数据配 CRLF 按单字节输入，BOM 整片、1+2、2+1、1+1+1 中间插空片均正确。Messages 首段一次，输入 / 输出计数 9 / 2；Responses 聚合正文不重复追加。 |
| [非匹配与共享切片](../../src-tauri/src/providers/sse_tests.rs#L116-L225) | 100 组前缀分割与首行组合，包含相似前缀、回退后再遇 BOM、双 BOM 和空片；交给转发器的字节逐一吻合，每组身份绑定一次。空行、心跳或空格之后的 BOM 不是流首，未知字段仍不视为数据。正文内及后续增量起点的字符均保留；字段值中的非法 JSON 不修正。 |
| [真实回环到原生输出](../../src-tauri/src/providers/sse_tests.rs#L227-L325) | 检查去掉 HTTP 头后的完整输出字节，含首行多行数据、事件、心跳、CRLF 和正文。7 组合法流各发送、绑定、完成一次；无工具调用。空流和仅 1 / 2 / 3 个前缀字节的流分别输出 0 / 1 / 2 / 0 字节，均无绑定与完成。缺末事件只观察到发送和绑定；首帧错误后即使跟随完整成功流也无绑定、无完成、无终止帧。 |
| [非流式及失败对照](../../src-tauri/src/providers/sse_tests.rs#L327-L370) | 通过真实非流式传输分支，字符串内 BOM 保留，JSON 文档头额外 BOM 仍拒绝。三协议分别去掉 `message_stop`、`[DONE]` 或 `response.completed` 后，即使正文已出现也不返回成功。 |

逐名核对以下 15 项均通过（省略 `z47_`），计在下方 49 项内：

- 首事件与多行：`data_and_event_all_splits`、`messages_first_event`、`responses_first_event`、`event_first_does_not_consume_data`、`multiline_crlf_and_empty_chunks`。
- 前缀边界：`only_absolute_start_and_no_false_terminal`、`wire_prefix_partition_and_mismatch`、`prefix_never_delays_ordinary_data_or_restarts`、`initial_error_cannot_be_hidden_by_bom`。
- 回环字节与非流式对照：`native_data_wire`、`native_event_wire_preserves_other_prefixes`、`native_missing_terminal_stays_invalid`、`native_truncated_prefix_is_not_a_bom`、`native_first_error_prevents_completion`、`json_is_not_sse`。

**回归。** 修补后 12/12；补显式共享切片和非匹配前缀后 14/14，相关联跑 45/45。中继身份筛选初用 `tests` 未命中，按 `compatibility` 实名补测 3/3。补原生首帧错误、透传多行及 Responses 缺终态后重新列名，最终 Rust 库 49/49（15.02 秒，0 失败、0 忽略，565 项未选），含本项 15、原提供商 14、[请求归属](../../src-tauri/src/runtime/tests/streaming/request_trace.rs) 8、[主子请求](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs) 6、流式控制及终态 2、中继兼容 4，互不累加。格式、默认与 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，锁摘要不变。新增测试文件在候选清单内。无页面改动；仅验证到模拟 CLI 接收端的字节，未使用已安装 CLI、真实网关、Windows 或付费服务，未跑联合全量。

<a id="z48"></a>
## Z48｜专用压缩摘要放行与失败分类

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。锁定离线依赖、独立数据根、临时双区、受控子进程和本机回环。先列名再单线程跑库测试；不读取用户历史或真实 CLI 配置。这里只验证中继和结算，不对摘要的语义质量作判断。

**改前。** 原有终态、双区与流式对照 24/24（11.22 秒）。新回环首轮 1/3（8.87 秒）：本地配置和 HTTP 错误已有一次性出口；另外两项分别命中 6/6 组提前写入、12/12 组空白或截断先发成功头。第二组 1/3（5.56 秒）：6 组调用或拒绝均未直接返回单个 HTTP 错误，原生混合工具还重新授予续轮；两种伪边界被误判成功。已有步骤预算对照通过，不改认领和预算算法。另在 `written_command_can_still_fail` 确认，原生失败包装被当作助手正文发出。修补中追加的显式错误事件名和聚合字段冲突两例首测未拒，链接保护对照通过；补齐后 3/3。真实监听器重复访问对照通过，但提前的 CLI 边界能在中继消费前结算；改为在原管道受理时初始化压缩尝试后复测。

**时序。** [手动及自动认领](../../src-tauri/src/runtime/queue.rs#L1110-L1197)仍只看绑定角色，不搜索历史正文。[受控回环](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L113-L293)先核对队首执行号、角色、已写阶段和管道刷新计数，再等子进程的压缩状态通知；观察上游独立 POST 和请求状态。成功首字节按[下游写入回调](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L53-L94)与[校验、完成信号和下发](../../src-tauri/src/providers/cli.rs#L579-L587)的先后判定，不用 TCP 分片次数或睡眠估算。表内每格为手动 / 自动两次独立尝试，字节含 HTTP 头。

| 协议 | 改前完成信号前已写 | 改后完成信号前已写 | 改后通过后下发 | 空白 / 缺终态 |
| --- | ---: | ---: | ---: | --- |
| Messages | 96 / 96 | 0 / 0 | 516 / 516 | Failed / Incomplete |
| Chat Completions | 552 / 552 | 0 / 0 | 813 / 813 | Failed / Incomplete |
| Responses | 552 / 552 | 0 / 0 | 796 / 796 | Failed / Incomplete |

- [三协议正反例](../../src-tauri/src/providers/terminal_tests.rs#L159-L316)按单字节喂入。原协议必须有非空白文本、合法停止证据且没有调用或拒绝；Messages 要求文本块闭合和停止原因，Chat 允许停止后的用量尾帧但不能缺终止标记，Responses 对照片段、完成项与最终正文。仅心跳、推理、用量、参数，混合工具，拒绝后再完成，长度截断和冲突均不通过。通用工具流仍能按原声明通过。
- [有界下发](../../src-tauri/src/providers/cli/output.rs#L5-L68)复用原始上游 16 MiB 限制；专用压缩对实际编码后的成功头、原生或转换正文、末帧合计限 32 MiB。[下游复核](../../src-tauri/src/providers/decode/summary.rs#L5-L24)重解即将写出的 Messages 字节，不再剥一次 BOM；复核非空白、原文相等、无工具、完整终止和链接保护后才发布完成。6 组合法流各一份摘要、一个终止事件。实送超过 16 MiB 的上游心跳被拒；转换上限用同一写入器缩小边界，恰满通过，超 1 字节或多一帧均拒。普通和压缩路径均以[内存链接替身](../../src-tauri/src/providers/cli/output.rs#L70-L119)实测跨帧命中拒绝、未命中通过，不接触对象服务。
- [一次消费](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L678-L739)：真实回环监听器先收不匹配输入，上游 0；合法认领后模型端只收到 1 个 POST，终止前与失败后各一次重复访问均只在本机拒绝，上游增量 0。配置校验失败 0，HTTP 429、空白、断流、工具及拒绝各 1；校验不通过只返回一个 HTTP 422，不先写 200 或正文，不发工具授权。保留[客户端禁重试及超时](../../src-tauri/src/providers/mod.rs#L190-L197)与[子进程禁重试](../../src-tauri/src/runtime/launch.rs#L215-L221)，未加跨请求锁，未切模型补发。
- [错误分类](../../src-tauri/src/runtime/relay.rs#L430-L476)和[执行内记录](../../src-tauri/src/runtime/relay.rs#L531-L582)只含阶段、协议、是否尝试上游、允许的状态码和固定原因。发送标记不代表已受理或已计费。已收 POST 但未回头即断、收到 200 后断连、等待期间取消和超限都无成功前缀；断流保留不完整状态，不推断未计费。外部沿用固定错误码，[受控诊断](../../src-tauri/src/runtime/tests/checkpoints.rs#L271-L301)不再作为助手正文，普通引用不受影响。未增加持久化字段或正文日志。
- [CLI 边界](../../src-tauri/src/runtime/stream.rs#L1177-L1195)与[结算](../../src-tauri/src/runtime/process.rs#L726-L778)分开：嵌套、无元数据、过早及缺失均不能确认压缩。合法摘要后手动缺边界只落一个失败结果；自动缺边界原行仍等待、结果 0、用户帧 1。合法顶层边界对照使用压缩后的 1200，不用摘要用量。重复结果不重复结算。[双区](../../src-tauri/src/runtime/tests/shortcuts.rs#L268-L357)和[挂起上游](../../src-tauri/src/runtime/tests/streaming/compaction.rs#L604-L675)三协议均在主区未结束时从并行区读到普通首片，彼时请求仍为 Open；历史含压缩指令不改变普通角色。主区失败暂停，明确继续后新执行才再发 1 次，主区用户帧 1→2，并行区保持 1。
- [步骤预算](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L205-L258)：受控票据到期时插入自动维护，成功与缺边界失败都保留原步骤、进度 0 和已用重试 1，维护记录没有步骤重试数。失败后触发旧票据仍为 4 帧；成功后正常推进或失败后明确恢复，到真正下一次步骤认领才变为 5 帧、已用 2。

**回归与限制。** 首轮修补 7/7，加入脱敏与原对照 9/9，扩充分协议终态及分类 10/10，断连、超限和双区 3/3。最终 `z48_` 16/16（18.63 秒）；相关库联跑 83/83（47.55 秒，0 失败、0 忽略、547 未选，含专项，不累加）。含 Z47、Z43、普通工具续轮和主子归属、附件维护、原生命令与写入回执。格式、默认及 `lifecycle-probe` 全目标严格 Clippy、子进程语法检查通过，编辑器诊断 0，两份锁摘要不变。三个新增 Rust 文件均被现有清单发现。超时配置只做源码核对，未实等 90 秒；CLI 终态部分由测试注入原执行，未运行已安装 CLI、生产网关、云上传、Windows 或联合全量。未改页面。

**逐名核对。** `z48_` 以下 16 项均通过，按实际分支分列，包含在本节专项和 Z53 库回归内：

- 协议与有界输出：`messages_and_actual_cli_bytes`、`chat_stop_and_usage_trailer`、`responses_final_and_intermediate_evidence`、`linked_tail_requires_both_checks`、`encoded_limit_includes_header_and_terminal`。
- 放行时序与错误：`manual_and_threshold_reject_before_success`、`first_byte_after_validation`、`call_or_transient_refusal_is_not_a_summary`、`disconnect_and_cancellation_discard_held_bytes`、`transport_loss_before_headers_and_oversize`、`local_and_http_rejection`。
- 归属、边界与恢复：`summary_does_not_supply_a_cli_boundary`、`early_boundary_cannot_validate_a_later_summary`、`real_listener_consumes_one_attempt`、`peer_stream_and_explicit_resume`、`maintenance_keeps_the_pending_retry`。

<a id="z49"></a>
## Z49｜Responses 指令布局与前缀对照

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。**保留生产布局。** [显式缓存契约](model-settings.md#L28-L29)及[既有回环断言](../../src-tauri/src/providers/model_tests.rs#L320-L335)要求原指令只在顶层 `instructions`。候选把原指令移入 `input`，且仅有历史提醒时会改变发键条件，不能作为等价替换。只增加测试，不改生产准入、模型设置、协议或启动命令。

**改前依据。** 既有库对照分批 20/20（5.25 秒）、3/3（0.53 秒）。[基线反例](../../src-tauri/src/providers/response_layout_tests.rs#L615-L650)使用合成历史，在四种模式下直接传入带尾随系统提醒的原始请求，末条检查不通过，转换返回配置错误；经[原归一化](../../src-tauri/src/runtime/relay.rs#L231-L276)后 3 条非系统历史准入。只改变中段提醒，4/4 组现有指令前缀均改变。不能以删除归一化解决。

### 字段顺序与前缀

[测试内的顺序记录](../../src-tauri/src/providers/response_layout_tests.rs#L65-L176)只保留顶层块数及各行位置与块数，内容取自已经准入、筛选和处理的视图。每行复用现有转换器，允许一行展开为多个工具项。下表 `U/A/S/D` 对应 user、assistant、system、developer。现状将顶层、中段、尾随指令合并，候选用固定短 `instructions`，三个 `D` 分别承载这三段。空数组不生成行。

[字段断言](../../src-tauri/src/providers/response_layout_tests.rs#L206-L319)中 `F` 的实际顺序为 `input → instructions → max_output_tokens → model → reasoning → store → stream → temperature → tools`；`F−I` 仅去掉 `instructions`；`F+K` 在 `model` 后依次插入 `prompt_cache_key → prompt_cache_options`。这是本地序列化顺序。[前缀比较](../../src-tauri/src/providers/response_layout_tests.rs#L192-L203)在内存中按指令、工具、会话键、选项和截至首条助手回复的输入历史逐字节比较，不是整包开头字节或网关分词。各对均为**现状 / 候选**。

| 模式 | 字段 | 输入角色顺序 | 只变末条用户文本：前缀相等 | 中段提醒变化：提醒前相等 | 原生断点数 | 准入 / 上游 POST |
| --- | --- | --- | --- | --- | --- | --- |
| 自动 | F / F | U A U / D U A D U D | 是 / 是 | 否 / 是 | 0 / 0 | 共用准入，0 / 0 |
| 透传 | F−I / F | S U A U / D U A D U D | 是 / 是 | 否 / 是 | 4 / 4 | 共用准入，0 / 0 |
| 关闭 | F / F | U A U / D U A D U D | 是 / 是 | 否 / 是 | 0 / 0 | 共用准入，0 / 0 |
| 显式优先于透传 | F+K / F+K | U A U / D U A D U D | 是 / 是 | 否 / 是 | 0 / 0 | 共用准入，0 / 0 |

- 候选比较范围扩大到中段 `D` 后，提醒变化的四组均不再相等。透传的 4 个断点落在工具、顶层指令、中段提醒和本轮用户块。有效会话配非空顶层指令时，显式键使用原会话、选项为 explicit / 30m；未绑定、空 UUID 均无成对参数，换会话换键。原顶层为空、仅中段提醒非空时，现状以合并指令发键，候选不发。[排除路径](../../src-tauri/src/providers/response_layout_tests.rs#L503-L590)按三协议 × 三种角色 × 四个测试范围对比，36 组中仅普通 Responses 主请求改变；Messages、Chat、压缩、任务流、子请求、内部和原生搜索标记保持原转换。范围标记不代表运行过真实搜索。
- [空位与非法历史](../../src-tauri/src/providers/response_layout_tests.rs#L322-L379)：首条为助手且只有空白提醒时，候选仅 A U；有中段文本时为 A D U。不把尾随提醒当作用户输入。历史含非法块、末条为助手或不匹配均拒；非法顶层图片在转换时拒绝。[附件和工具](../../src-tauri/src/providers/response_layout_tests.rs#L382-L500)：图文图换序、缺图、改字节，双工具结果缺失、重复、多出、外来编号均未准入。合法两次调用和两个结果保持原 ID、顺序和嵌套图片位置。调用原筛选器移除无绑定图片工具，模拟准入后的链接替换，候选未恢复被删工具或原图；未做对象 I/O。

### 归属与实际发送

[受控 Responses 回环](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs#L472-L662)在独立根、受控子进程的已写队首上，逐次调用真实 `dispatch`，独立核对本机接收端 POST、原执行追踪及管道刷新。每轮都含中段和尾随提醒，实际发送均为合并 `instructions`、助手历史在前，子请求只带 Read。候选无发送入口。

| 情形 | 归属与结果 | 现状 POST | 候选 POST |
| --- | --- | ---: | ---: |
| 非法系统图片、错末条、错代、外来结果 | 本地拒绝，不占用合法续轮 | 各增 0 | 0 |
| 不同 ID，子续轮再主续轮 | 主 → 子 → 子 → 主；前三个完成，末次 HTTP 400，记 `ZC_HTTP_400` | 共 4，失败尝试仅 1 | 0 |
| 子续轮重复、主请求失败后重复 | 已消费，不自动切布局，不再次转发 | 各增 0 | 0 |
| 主子同 ID | 主 → 子；结果同时匹配，拒绝且原主请求引用不变 | 共 2，冲突增 0 | 0 |
| [既有 Messages 对照](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs#L145-L208) | 唯一、父子同 ID、两子同提示、两子同 ID | 分别 4、2、1、3 | 0 |

两组 Responses 先核对原队列、提交、条目、执行号、目录无待确认及 `written`，刷新帧（用户、控制请求、控制应答）均为 1、1、0。归属检查前后帧数、队列版本和发布指纹不变，结果仍为 0；HTTP 状态不当作 CLI 终态。未保存上游请求体。

**启动与标识。** [新建及恢复两种权限](../../src-tauri/src/runtime/environment/tests.rs#L26-L72)均核对[私有启动命令](../../src-tauri/src/runtime/launch.rs#L208-L221)保留 `CLAUDE_CODE_ATTRIBUTION_HEADER=0` 及两项重试上限 0；[两种合成标识](../../src-tauri/src/providers/response_layout_tests.rs#L593-L612)在系统与用户历史位置原样保留，未加入 `cch` 替换。[M3.4 真实 CLI 前缀](m3-4.md#L5-L9)只作历史参照。

**回归与限制。** 先列名再单线程离线执行。基线及布局 3/3，扩充附件、范围及标识后 6/6，新增回环单测 1/1；补强字段顺序、断点归属和仅历史提醒发键断言后，`z49_` 7/7（3.88 秒）。用例为 `z49_baseline_reminder_changes_the_existing_prefix`、`z49_order_breakpoints_and_shared_prefix`、`z49_empty_slots_assistant_first_and_invalid_history`、`z49_attachment_order_and_filtered_tool_results`、`z49_excluded_routes_and_session_keys`、`z49_no_billing_marker_rewrite`、`z49_responses_ownership_and_no_layout_retry`。相关库联跑 70/70（31.13 秒，含专项、模型、启动、归属、追踪、Z47 和 Z48；0 失败、0 忽略、567 未选，不累加）。格式、双配置全目标严格 Clippy、文档链接及脱敏检查通过，编辑器诊断 0，新文件被现有清单发现，两份锁摘要不变。无页面改动；未运行已安装 CLI、Windows、真实网关或联合全量。前缀相等不证明公网命中率或费用变化。

<a id="z50"></a>
## Z50｜请求时限与登记失效范围

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。仅用[隔离登记替身](../../src-tauri/src/remote/registration/tests/waits.rs#L139-L236)、临时数据根、内存凭据、本机回环和[受控双区管道](../../src-tauri/src/runtime/shared.rs#L898-L949)。**最早截止时间只限制等待，不决定撤销范围。** 原身份及登记仍有效时，不再因一条请求或一个区域过期清除双区证据。

### 改前与分支证明

原登记及共享队列基线 34/34（32.15 秒）。新夹具首次编译因 `Instant` 没有 `abs_diff` 未运行，改用单调时刻界限核对。改前局部组 0/2：进入前和等锁阶段都按预期拒绝，但获锁后两例均为 `checked=false`、两区旧许可失效。扩充组 2/6：获锁后的账号失效、显式撤销与断开已有保护；账号在进入前或等锁时到期、等待中授权代被替换三例仍保留登记标记，另有预览返回时单区许可失效误清并行区。单独追加旧帧反例 0/1：探测过期时原帧已返回 `STALE_TARGET`，同一登记的新心跳确认后，原帧再次到达却返回成功，队列版本 +1。以上均为本机替身结果，不是实际网络断线证据。

[锁交接夹具](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L228-L325)逐项设置单请求、探测发送时刻加 90 秒和原账号到期时间。短窗为进入前已到期或 200 ms，非目标时限保持有效。先占会话锁并轮询原处理器：立即返回且未进入等待；或进入等待后由实际定时器唤醒，仍持锁让超时返回；或唤醒后先交还锁、确认 FIFO 排队者已获预留，再轮询处理器。任务内观察点核对实际等待截止与是否获锁，不用睡眠猜顺序。三者同时失效、两个局部时限同时失效另列。

### 修补及实测

[请求入口](../../src-tauri/src/remote/registration/operations.rs#L378-L443)保留完整路由、设备版本和原时间限制。有效关联号在检查探测及等锁前进入原有有界去重表，保留原请求截止，不按更短探测时限清理。未获锁时只用可独立证明的[原授权代与账号期限](../../src-tauri/src/remote/registration.rs#L330-L340)，不追加等待；获锁后先验证[原始绑定](../../src-tauri/src/remote/registration.rs#L41-L69)和授权代，再单独判断局部超时。[末次复核](../../src-tauri/src/remote/registration/operations.rs#L549-L579)仍拒绝原身份、连接及目标不符；仅该区许可到期不再清空另一条通道。

| 故障与阶段 | 本次回复 | 原主区 / 并行区许可 | 同一登记的后续验证 |
| --- | --- | --- | --- |
| 仅请求：进入前、等锁、获锁复核 | 3 次 `STALE_TARGET` | 有效 / 有效 | 两区均不重新确认；另一个新请求才能暂停主区 |
| 仅主区探测：同三阶段；请求与探测同时越界：获锁复核 | 4 次 `STALE_TARGET` | 失效 / 有效 | 主区旧许可读失败，未确认新探测前拒写；新心跳不复活原许可 |
| 仅探测到期的原帧在新心跳后迟到 | 三阶段仍为 `STALE_TARGET` | 旧失效，新有效 / 未参与 | 旧帧版本增量 0、0、0；全新操作各 +1 |
| 账号：同三阶段；仅登记捕获的账号期限、三时限同时失效：获锁复核 | 5 次 `STALE_TARGET` | 失效 / 失效 | 清除双区证据，两区预先构造的旧操作均被拒绝 |
| 等待中撤授权、换设备版本、换登录修订、换登录凭据、换授权代、当前账号到期、登出；等锁超时并换代 | 8 次 `STALE_TARGET` | 失效 / 失效 | 即使同时越过局部截止也完整失效 |
| 本地断开、回环明确撤权 | 断开后 `Disabled`；撤权后的首次复核 `STALE_TARGET` | 失效 / 失效 | 两区旧请求均为 `Disabled`，不能重新发布状态 |
| 空预览 POST 到达后使主区信号到期，再返回 204 | 预览 `Stale`，后续队列操作 `STALE_TARGET` | 失效 / 有效 | 本地 POST 1 次、正文 0 字节，另一条通道仍可编辑 |

- [原许可与独立登记](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L105-L226)：先在并行区暂停、提交合成条目并取得编辑权（修订 1→2）。局部故障后核对原探测发送时刻、确认版本、弱许可截止、原编辑句柄和去重到期时刻均不变。重复开始编辑被拒，用原许可和原连接分别读取同一可编辑快照，随后明确取消编辑才使修订 2→3、版本 +1，不增加管道帧。独立对照登记保留原许可并读回自身队列，未借用故障登记的新心跳。
- [无写入](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L36-L89)与[完整失效](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L415-L551)分开核查。所有故障前后，对参与区核对项目、区域、队列号、原代、已确认版本和发布指纹；拒绝时版本增量 0，无目录待确认、执行、结果或待报。受控管道刷新计数（用户、控制请求、控制应答）均保持 `[0,1,0]`，仅有初始化控制帧，无新增用户帧，不据此推导 CLI 终态。真正失效后原 socket、问候、检查标志、序号、双区探测、编辑与重复记录均清空；原连接弱引用不能升级。未用旧操作重发推断首次结果，重放反例仅在首次拒绝及无写入已独立确认后注入。

**回归与限制。** 首轮修补 9/9（14.73 秒）。追加单区信号失效后的下一条队列请求，初测收到内部 `Stale` 而非关联回复；补齐取许可失败的拒绝出口，并扩大新心跳后旧帧对照至三个阶段。最终 [Z50 专项](../../src-tauri/src/remote/registration/tests/waits/deadlines.rs#L327-L581) 9/9（15.91 秒）：`z50_request_only_preserves_both_areas`、`z50_probe_only_does_not_retire_its_peer`、`z50_expired_probe_does_not_rebind_rejected_frame`、`z50_account_expiry_before_wait`、`z50_account_expiry_while_waiting`、`z50_account_expiry_at_handoff`、`z50_concurrent_authority_loss_wins_over_local_deadline`、`z50_disconnect_and_explicit_revoke_reject_both_old_routes`、`z50_expired_area_at_final_recheck_keeps_peer`。先列名再单线程离线联跑登记、共享队列和报告 58/58（48.91 秒，含专项，0 失败、0 忽略、588 未选，不累加）。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁摘要不变，清单发现新增文件。未运行依赖中控的 `controller_matrix`、`controller_receipts`、Windows 实机或联合全量，无页面改动。未启用[生产远程](../../src-tauri/src/remote/registration.rs#L289-L299)，没有观察或推断公网连接状态。

<a id="z51"></a>
## Z51｜共享查询与带图去重使用已确认回执

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。临时双区项目、独立数据根、内存身份、本机回环 JPEG 和受控 Node 子进程。**回执只说明原提交的保存事实，不是 CLI 已写入、执行成功或可以再次派发的证明。**

### 改前与分支命中

[照片故障](../../src-tauri/src/runtime/tests/fifo/cross/photos/faults.rs)、[原生回执反例](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency/submissions.rs#L344-L741)和[报告 ACK](../../src-tauri/src/runtime/tests/fifo/reports/ack.rs)基线 31/31（24.87 秒）。新回环组首跑 1/6（2.79 秒）：错头及缺少移除证明均被查询和照片预检当作成功；运行时未处于恢复、但会话目录待确认时，普通快照仍给出 `canStopItem=true`；下载期间出现待确认同号记录时最终去重也返回成功；仅 ACK 待确认时同版改动暂停字段仍通过原生查询。正常双图及请求指纹冲突对照已通过。

追加组 1/4（1.36 秒）：运行时恢复拦截有效；单独目录待确认时查无返回空回执、照片预检发出 1 次 GET，回环拒绝后才报图片不可用；同号错绑返回空回执或提交冲突；另一个范围虽不能入队，却进入可下载分支。合并观察断言后单跑证实：原许可已失效，同范围重复提交会重新安装调度许可，尚未发出用户帧。首轮修补后 10/10（4.16 秒），联跑 101 通过、2 忽略。补测旧文本与原草稿修订时 1/2：仅将持久化修订从 1 改为 2，原指纹仍被认作成功。补齐原始负载复核，保留编辑后查询原提交的对照。

### 读取、授权及计数

- [槽内读取](../../src-tauri/src/runtime/queue.rs#L588-L623)先挡运行时恢复；[会话写锁](../../src-tauri/src/storage/sessions.rs#L671-L703)下同时读取队列与确认状态，用户发布待确认时不使用物理后像，也不从旧基线断言查无。仅报告 ACK 待确认时要求物理后像完整匹配见证；只读不补同步、不清见证。显示及报告仍取原确认基线，[恢复](../../src-tauri/src/runtime/queue.rs#L833-L887)仍能读物理队列。
- [原生处置](../../src-tauri/src/runtime/submission.rs#L312-L359)接收已有快照，不嵌套取槽。命中核对唯一索引、首行、执行和结果；缺失要无同号孤立条目或结果且版本与运行时一致。原生仍可显示 `unresolved`，共享协议无该状态，返回 `QUEUE_OUTCOME_UNKNOWN`，不发回执。共享 `unknown` 有保存证明，不等于 `unresolved`。
- [共享身份](../../src-tauri/src/runtime/shared.rs#L106-L185)核对范围、原客户端提交号和本地映射的一对一关系。首版按原授权、正文、草稿修订、来源和有序图片摘要[复核指纹](../../src-tauri/src/runtime/shared/images.rs#L225-L266)，不读附件字节；后续合法编辑不拿新正文重算旧提交。[预检](../../src-tauri/src/runtime/shared/images.rs#L322-L385)和[最终去重](../../src-tauri/src/runtime/submission.rs#L464-L504)共用判定。仅[新追加确认后](../../src-tauri/src/runtime/submission.rs#L598-L618)安装许可。原有[下载间及提交前授权复核](../../src-tauri/src/remote/registration/operations/photos.rs#L150-L195)保留，不持锁等 HTTP。

[回环闸门和计数](../../src-tauri/src/remote/registration/tests/waits/receipts.rs#L96-L201)在处理同一请求时接收 GET，不用睡眠判定。每次匹配本地提交号的原生状态与两个不同请求号的共享回复。入队按新增持久化提交记录计，另核对完整队列指纹、用户及控制帧刷新计数、物理及基线待报数和报告唤醒。表内为本次请求增量，不把夹具预置的记录算作本次入队。

| 条件 | 原生 / 共享结果 | GET | 入队 | CLI 用户帧 | 报告新增 |
| --- | --- | ---: | ---: | ---: | ---: |
| 已确认无同号项；首次双图提交（暂停中） | 原生查无，查询为空；新提交保存 1 条 | 0 / 2 | 0 / 1 | 0 | 0 |
| 等待、已移除、运行中、合法未核对、唯一已结束；含完整 ACK 后像及确认后 | `waiting`、`removed`、`active`、`unknown`、`settled`；查证及去重均返回原四字段回执 | 0 | 0 | 0 | 0 |
| 错头、首行错位、执行不符、重复索引或结果、未来代、同号孤立项或结果 | 原生拒绝；共享不确定 | 0 | 0 | 0 | 0 |
| 运行时恢复、独立目录见证、同版后像冲突、版本超前的查无 | 原生拒绝；共享不确定，目录待确认的普通快照不返回控制权 | 0 | 0 | 0 | 0 |
| 无移除证明；同号错绑或首版修订、指纹、正文、清单不一致 | 原生 `unresolved` 或仅能判定 `waiting`；共享不确定 | 0 | 0 | 0 | 0 |
| 原记录正常但请求改正文、顺序、摘要、草稿修订 | `SUBMISSION_CONFLICT` | 0 | 0 | 0 | 0 |
| 旧文本无 `kind`，原执行已写入并提问；重查、无图重复及空图片列表 | 原回执，管道计数保持 `[1,1,0]` | 0 | 0 | 0 | 0 |
| 第二次 GET 已到、返回前撤权或换会话 | 均 `STALE_TARGET`，新会话无新增记录 | 2 | 0 | 撤权 0；换槽不比较旧槽计数 | 0 |
| 第二次 GET 已到、返回前并发保存同号，或随后出现目录待确认 | 只返回并发原条目或不确定；两例均只保留并发方 1 条 | 2 | 0 | 0 | 0 |

[范围与许可](../../src-tauri/src/runtime/tests/fifo/cross/photos/faults.rs#L27-L113)：另一范围同一客户端号查不到原条目，原共享项仍在时预检和写入均拒绝；失效原许可不因同范围查证或重复提交重新生效，显式本地恢复仍被拒绝。合成队首与结果只用于证明读回语义，不冒充真实执行。仅 ACK 待确认的物理待报为 0、基线为 1，查证不改变二者。

### 复验与限制

离线列名后首轮 12/12（5.29 秒）；加严首行错位、合法终态、明确查无及编辑后去重断言，最终 12/12（5.46 秒）。[登记专项](../../src-tauri/src/remote/registration/tests/waits/receipts.rs)为 `z51_same_version_bad_head_execution_index_and_orphan`、`z51_legacy_without_disposition_is_not_a_receipt`、`z51_unconfirmed_absence_does_not_start_a_download`、`z51_runtime_recovery_is_not_a_negative_lookup`、`z51_same_scope_requires_the_original_client_binding`、`z51_directory_witness_blocks_hit_miss_and_snapshot`、`z51_unknown_and_ack_only_are_not_pending_user_writes`、`z51_fingerprint_must_agree_with_the_original_revision`、`z51_text_legacy_and_active_receipt_do_not_repeat_a_frame`、`z51_fresh_download_duplicate_and_fingerprint_conflict`、`z51_transfer_rechecks_authority_target_and_final_dedupe`；照片故障组 `z51_duplicate_is_not_a_lease_and_scope_is_not_a_fingerprint`。

登记、共享、报告、原生回执、Z38、R-H4 和 `z23_submit_enqueue_barrier` 串行联跑 120 项：118 通过、0 失败、2 忽略、538 未选，91.71 秒，含专项不累加。仅外部中控 `controller_matrix`、`controller_receipts` 按原配置忽略。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁摘要不变。无页面变更；不涉及真实中控、生产远程、真实 CLI、外部图片服务或 Windows 实机，不代替 Z53 联合全量。

<a id="z52"></a>
## Z52｜停止终态、时限内锁竞争与 Windows 夹具

2026-12-20 · macOS 27.2.1 arm64 · Rust / Cargo 1.99.1 · Node 25.8.1。临时项目、隔离数据根、合成登记、本机回环与两个受控 Node 子进程。**积压没有丢掉最后的终态。复现的误拒是取消已保存、授权仍有效、最终核对原登录时短暂遇忙。**

### 首跑与改动依据

- 改前 `rm4_` 和 `z31_stop_late_terminal` 11/11（16.84 秒），包括 [两种请求截止](../../src-tauri/src/remote/registration/tests/waits/stop.rs#L94-L148)及[撤权后迟到](../../src-tauri/src/remote/registration/tests/waits.rs#L735-L802)。新组首跑 5/6：[原处理器短读](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries.rs#L326-L370)已观测到一个终态、一个已确认的取消结果、一次会话锁拒绝，交还锁后原登记及租约仍有效、请求未过期，回复却是 `QUEUE_OUTCOME_UNKNOWN`。不是根据外层登录成功推断应当取消。
- [停止授权](../../src-tauri/src/runtime/shared.rs#L401-L485)仍要求已写入的原执行和修订。只在收到 `Cancelled` 且读到唯一已确认取消后区分[登录拒绝与锁忙](../../src-tauri/src/remote/registration/operations.rs#L513-L547)。遇忙退出槽内回调，以原请求、连接和账号最早截止为限等待一次锁可用；获锁即释放，不把可用当作授权。[重新核对一次](../../src-tauri/src/runtime/shared.rs#L997-L1108)原目标、登录代和绑定、租约、原提交回执、执行、共享范围与整条取消结果；再忙或证据变化仍不确定。保留[外层复核](../../src-tauri/src/remote/registration/operations.rs#L469-L497)，不重发中断，不延长期限。
- 扩充负例时，仅换草稿修订、随后仅换客户端号分别暴露了错误成功；补齐完整原回执、原指纹及范围内唯一客户端绑定。一次编译因本机空间不足（`No space left on device`）未进入测试，清理旧增量构建缓存后复跑；没有调整截止时间或放宽断言。

### N-7｜积压与结算分开计数

[真实停止接收者](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries.rs#L91-L208)订阅后暂停轮询，确认写入闸门已被取走再放行。夹具收到中断后输出 640 个文本增量，超过[容量 512](../../src-tauri/src/runtime/stream.rs#L346)。确认流已有 640 条文本、终态为 0、接收者尚未报告跳过。第一例等取消落盘后才恢复接收；其余先轮询命中 `Lagged(128)`。以下跳过数为[接收循环](../../src-tauri/src/runtime/stream.rs#L1598-L1649)实测，非按容量推算。只加测试观察点，未改生产等待顺序。

| 条件 | 跳过 / 停止方收到终态 | 原生停止回复 | 原流终态 / 结果 / 待报 |
| --- | ---: | --- | --- |
| 终态已在缓冲，仍在有效窗口 | 131 / 1 | 成功 | 1 / 1 / 1，取消 |
| 原取消后换成另一执行的队首 | 128 / 1 | 成功，只确认原执行 | 1 / 1 / 1，取消 |
| 原结果在截止前保存，截止后才恢复接收 | 128 / 0 | 拒绝，无进程失败 | 1 / 1 / 1，取消 |
| 保存后撤权、开始退出（各一例） | 各 128 / 1 | 均不成功 | 各 1 / 1 / 1，取消 |
| CLI 不回终态，有效授权下耗尽进程预算 | 128 / 0 | 不确定，`Failure::Timeout` | 1 / 1 / 1，运行时结算 `unknown` |

每例[核对原执行、条目、范围和最后一包](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries.rs#L18-L69)。准入及写入各检查一次，只有无终态例进入第三次超时检查。控制请求刷新数从初始化 1 到 2，即中断 1 次；换队首另有 1 个用户帧，不是第二次中断。并行区仍空闲。`rm4_request_deadline_preserves_late_terminal`、`rm4_native_deadline_does_not_become_process_timeout`、`z31_stop_late_terminal_is_not_an_authorized_reply` 另覆盖请求先结束再放行终态及撤权，不借迟到结果补成功。

### N-12｜按阶段占锁

[探针](../../src-tauri/src/runtime/shared/stop_probe.rs)随原停止和写线程计数；[竞争用例](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries.rs#L217-L330)分别占会话锁和注册表锁。前三阶段每把锁各命中一次拒绝；两种锁分别实测，不将预留、写许可、控制帧刷新和落盘合并。

| 阶段 | `permits` 次数 | 管道中断 | 结果及授权 |
| --- | ---: | ---: | --- |
| 预留前 | 1 | 0 | 拒绝，原执行仍运行，终态和结果均为 0 |
| 已预留，写线程取走闸门后 | 2 | 0 | 拒绝，队列版本和指纹不变，终态和结果均为 0 |
| 中断已刷新，进程预算耗尽 | 3 | 1 | 拒绝升级，原执行仍运行；释放夹具后取消终态、结果及待报各 1 |
| 取消已保存，进入正常注册表锁序之前 | 2 | 1 | 探针实测 `WouldBlock` 后放行，持槽反向拒绝 0，原结果确认成功、指纹不变 |
| 取消已保存，登录短读后释放 | 2 | 1 | 原处理器在原时限内成功，终态、结果及待报各 1 |

[复核中变更单个事实](../../src-tauri/src/remote/registration/tests/waits/stop/boundaries/confirmation.rs#L28-L193)：等待时仍能通过注册表核对槽位、读回原队列。登录修订、授权代（保留旧代强引用）、项目授权、租约、退出、等到原截止、第二读者抢先、目录待确认、执行代、范围、重复结果、取消时间、草稿修订、指纹或客户端号变化，原生均返回 `QUEUE_OUTCOME_UNKNOWN`。仅 ACK 移除待报时原结果不变，允许确认。每例只发 1 次中断，原流终态 1 次；对照注入之后的文件字节与报告唤醒，复核新增写入 0、通知 0。第二读者例命中两次登录忙，不启动第三次检查。

### N-9 与回归边界

[测试启动器](../../src-tauri/src/runtime/shared.rs#L898-L949)原先清空环境后仅保留 `PATH`，现按[同类夹具](../../src-tauri/src/runtime/launch/suspended.rs#L58-L65)仅在 Windows 追加 `SystemRoot`，未改生产启动器。影响按 [Lab 构造](../../src-tauri/src/remote/registration/tests/waits.rs#L139-L166)判断：登记等待、预览、应答、停止及其子模块中经此路径的用例会启动 Node；只有执行中断终态回调才触发随机标识生成。错目标未发中断和仅测预览不证明该回调；[报告 ACK 组](../../src-tauri/src/runtime/tests/fifo/reports/ack.rs)不因同为 `z31_` 就归入此夹具。上述均非 Windows 专属测试。Windows 只对照源码，启动、终态、SDK 及真实链接未测。

离线列名、串行执行，最终 `z52_` 10/10（11.33 秒）：`z52_lagged_then_terminal_with_original_and_replaced_head`、`z52_lagged_late_revoked_and_exit_keep_the_original_result`、`z52_lagged_missing_terminal_requires_real_process_budget`、`z52_login_busy_never_authorizes_a_signal_or_escalation`、`z52_registry_busy_never_authorizes_a_signal_or_escalation`、`z52_forward_registry_lock_after_terminal_is_not_a_permit_denial`、`z52_confirm_already_saved_cancel_after_short_login_read`、`z52_final_read_rechecks_original_authority_and_exit`、`z52_final_read_uses_one_wait_with_original_cutoff`、`z52_final_read_requires_same_confirmed_execution_and_result`。登记、共享、报告及 Z40 联跑 91 项：89 通过、0 失败、2 忽略、577 未选（74.87 秒，含专项不累加）；仅外部中控 `controller_matrix` 和 `controller_receipts` 忽略。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0，两份锁摘要不变。无页面变更，未接真实 CLI、生产远程或外部服务。

<a id="z53"></a>
## Z53｜交叉验收与本机非打包回归

2026-12-20 · macOS 27.2.1 arm64 · Node 25.8.1 / npm 11.11.0 · Rust / Cargo 1.99.1 · rustfmt 1.10.0、Clippy 0.1.99 · Python 3.14.3 · Apple Clang 21.0.0。默认 SDK 查询未定位到命令行工具别名，显式查询已装 macOS SDK 得到 27.3。Playwright 1.61.1 的 Chromium 149.0.7827.55、WebKit 26.5 均能实际启动。未安装或下载工具。

按[联合验收条件](../extension-fixes-gap-implementation.md#checks)使用临时项目、独立数据根、合成历史及双区管道。前端本地开发依赖与锁定版本比对，Git 只读检查限定本目录。实绑 `127.0.0.1:1421` 独占后释放，[Vite](../../vite.config.ts#L39-L43) 严格端口，[Playwright](../../playwright.config.ts#L13-L17) 禁止复用。回环服务使用独立监听器；不把相邻项目、外部中控、凭据或历史原件带入测试。npm、Cargo 仅离线，禁用工具链自动安装和浏览器下载。

### 六组交叉故障

新增三项 `z53_` 串联原有夹具，另外三组复用已经覆盖同一故障顺序的用例及原对照。首跑 1/3（3.37 秒），仅双所有者通过。为定位失败复测两项 0/2（2.30 秒）：`StaleRevision` 来自用发布前副本确认见证，写入会[重建显示元数据](../../src-tauri/src/storage/sessions.rs#L542-L569)；`Protocol` 来自把截断后模拟的 CLI 成功交给只接受正常终态的助手。改用实际发布后像并要求完整见证匹配；改从[读线程入口](../../src-tauri/src/runtime/mod.rs#L341-L355)投递两次同号结果，要求截断进入待核对，不能冒充普通失败。只改测试和测试条件观察点，定向复跑 2/2（1.70 秒）。

| 组合 | 本轮实际顺序和证据 | 结论 |
| --- | --- | --- |
| 图片 × 持久化 × 重试 | [首认领与回退](../../src-tauri/src/runtime/tests/image_mcp/delivery.rs#L148-L247) `z38_claim_and_settlement_online`：认领替换后目录未确认，同版冲突拒写；核对原件后回退替换失败，再次替换后双同步失败，显式重试只确认原后像。另跑拒收、同版本 ACK、冷开及[原页](../../tests/browser/image-recovery.spec.ts#L8-L83)。 | 先只显示 `V`，再显示 `V+1`，确认到 `V+2` 仅一个待核对项。未受理图片用户帧 0，气泡 0；已写历史后通道拒收保留 1 个气泡，不补写。报告不重复。明确核对后普通新任务 1 帧，另一侧 1 帧。 |
| 组长退出 × 关闭 | [Z39 缓冲终态](../../src-tauri/src/runtime/tests/closing/ownership/leader_exit.rs#L145-L259)和 `rl5_group_boundary_requires_explicit_close_or_quit_retry`。组长先退，组外继续持输出，旧代失效、拒写。首次关闭超时，先保留原句柄及令牌，释放受控连接后再按原决定重试。 | 已保存成功 1 次、后继 0 帧；无有效终态或回调过晚时仍待核对。重试前后队列指纹一致；组外持有者未释放前不得批准退出，独立对照进程仍响应。 |
| 双区 × 隔离 | [双所有者闸门](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets.rs#L26-L216) `z53_two_owners_require_fresh_consent_and_cold_review`：两区均已接管私有管道时设置磁盘关闭决定，毒化注册表。取消、明确确认、只放行一个、等待超时、再次取消、放行最后一个、再次确认。 | 观察数 2→1，同一截止；不展示活动。仍剩一个时 `ProjectBusy`，取消后其两路存活探针仍响应。最后交还才通过，保留原决定；释放数据根后新运行时用原令牌复核关闭，未拉起新槽。 |
| 取消关闭 × 暂停 | [Z42 正常和异常](../../src-tauri/src/runtime/tests/closing/ownership/deferred.rs#L160-L361)、[Z43 同窗和旧回执](../../tests/browser/flow-generation.spec.ts#L140-L243)、Z26 延迟查证及附件对照。 | 普通正常取消只推进 1 次；故障后重试只暂停，旧回调不推进，明确继续才有新执行 1 帧。换代任务流只恢复相应菜单，清除 0 帧、显式继续 1 帧。旧回执不清新草稿和原附件；浏览器只计 IPC，帧数来自原生专项。 |
| SSE × 压缩 × 布局 | [同一运行时和回环入口](../../src-tauri/src/runtime/tests/streaming/compaction/crossed.rs) `z53_split_prefix_rejected_summary_then_ordinary_peer`。每写一个前缀字节等[真实解码器](../../src-tauri/src/providers/decode.rs#L511-L526)确认暂存长度 1、2；不从 TCP 分写推导分片。空白或缺终止各一轮，再来同一尝试，随后并行区普通对话。 | 每轮压缩 POST 1、重复 0、并行区 1。无成功前缀；空白记一次失败尝试，截断保留原执行 `unknown`，两者结果 0。两个 POST 逐一核对系统指令和用户、助手、用户顺序；普通历史含压缩模板仍在终止前读到文本，状态 `Open`→`Completed`，主区原指纹不变。 |
| 共享 × 持久化 × 授权 | [同一登记](../../src-tauri/src/remote/registration/tests/waits/receipts.rs#L203-L291) `z53_pending_photo_then_expired_stop_preserves_peer`：已写双图，队列目录双同步失败，带图查重；确认原件后停止已刷新，等请求过期再放行终态。另跑 Z50 真实撤销替身和 Z52 撤权。 | 待确认不返回可用回执；确认后和结算后只读原回执，重复 GET、入队及用户帧增量均 0。原用户帧 1、中断 1，过期返回 `STALE_TARGET`；迟到取消、待报各 1。三次核对并行区原许可、编辑修订和指纹均不变。局部过期不扩大；项目授权真正撤销则双区均不得沿用。 |

**取消关闭的同窗补测。** 原 [Z12 弹窗重试](../../tests/browser/closing.spec.ts#L215-L230)和 [Z26 附件保留](../../tests/browser/submission-recovery.spec.ts#L279-L317)分开测。另用本轮已核对的静态 Web 构建，在内存路由中只放行清单内的页面资源，不复用正式入口的服务。三例均在原 iframe 放入一个合成附件、拦住普通提交的回执、编辑成换行草稿，从项目菜单打开关闭弹窗，用 Escape 取消。先核对[原决定](../../src/shell/Workspace.tsx#L326-L356)，最后才放行旧回执：

- `Z53 normal cancel before old receipt` 和 `Z53 failed cancel before old receipt`：正常取消一次；首次取消报错时弹窗仍在，点返回按原令牌再取消一次。两例均看到运行行，放行后只订阅其执行一次，未查证或重发。
- `Z53 rotated cancel before old receipt`：取消返回故障槽，受控时钟触发提交超时，显式重试后仅按原号查证一次。确认普通手动暂停行可移除或继续，未打开任务流菜单。放行旧回执后仍暂停，发送不可用，订阅 0。
- 每例提交 1、迟到回执 1、队列变更 0、身份拒绝 0；原 iframe 仍挂载，换行草稿和附件均保留。临时探针 `z53-cGOT2s/cancel-e6vexB` 下 `probe-4sNgxI`，逐名列出后执行，Chromium、WebKit 各首过 3/3（合计 4.92 秒），各失败、跳过、重试、偶发均 0，未复跑。不计入正式发现数，任务流另由 Z43 验证。

### 11 项扩展对照

只复核[原报告的 11 项](../extension-fixes-gap-analysis.md#L146-L162)，不重建扩展或操作已安装版本。下表「实测」限定为本机自身代码及替身；相似结果不代表两个产品实现完全相同。

| 项目 | 已有对照与本机实测 | 源码核对及未测 |
| --- | --- | --- |
| 1 建流授权 | `z08_early_creation`、[错代和复用拒绝](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/early.rs#L130-L184)、`disconnect_after_proposal_does_not_commit_or_replay`：错误授权不能消费，断开不提交进度、不重放。 | [选择工具及核对调用](../../src-tauri/src/runtime/task_mcp.rs#L414-L499)是两个步骤；未实测真实 CLI 跨 Read 后二次建流。 |
| 2 压缩识别 | `plan_guards`、`z48_manual_and_threshold_reject_before_success`、Z53 分片组：普通区历史中存在同一摘要指令仍正常流式输出。 | [显式命令和阈值](../../src-tauri/src/runtime/queue.rs#L1110-L1177)先定角色，不扫描全部历史决定压缩；不推及其他 CLI 模板。 |
| 3 数据根锁 | [Unix 重开](../../src-tauri/src/storage/tests.rs#L209-L227)有工作句柄时第二写者被拒；最后一个 Store 释放后，即使有重复描述符也可重开。 | [独占文件锁](../../src-tauri/src/storage/mod.rs#L215-L248)随所有者释放；不是扩展的宿主恢复协议，未测 Windows 和机器断电。 |
| 4 停止与迟到回复 | [旧请求过期](../../src-tauri/src/runtime/tests/controls.rs#L330-L408)、Z29、Z52：旧答案和旧停止均无效，新一轮仍能处理许可。 | [标记中断](../../src-tauri/src/runtime/stream.rs#L1308-L1318)清授权，[流结束](../../src-tauri/src/runtime/stream.rs#L473-L505)才通知取消，未证明所有挂起工具即时退出。 |
| 5 新会话首条回复 | `z29_idle_handoff_preserves_new_generation` 核对换代。独立静态页 `Z53 new session first delta before terminal after high revision`：旧任务修订 1,999,999 后从[新建会话](../../src/shell/ConversationControls.tsx#L73-L99)切换，旧 iframe 已卸载。新队列提交、订阅各 1，注入旧通道迟到片和新通道首片，未发送新终态。新修订 1,000,002 的文本已可见，旧文本未混入。 | [任务合并](../../packages/chat-ui/legacy/main.js#L6492-L6512)及[重载](../../packages/chat-ui/legacy/main.js#L6657-L6692)先区分归属。`cancel-e6vexB/probe-8mbJP2`：Chromium、WebKit 各首过 1/1（合计 2.84 秒），各失败、跳过、自动重试、偶发均 0，未复跑。仅验证可控 IPC 的显示顺序，不代表真实 CLI 首答耗时。 |
| 6 最近输出时间 | `effective_output_only_and_same_second_coalescing`、[FIFO 时间](../../tests/browser/fifo.spec.ts#L4-L69)：同秒多次更新只写一次，午夜进位，旧身份不更新；编辑选区保留。 | 仅核对本机本地时间与活动时长分离，不涉及跨机时钟同步。 |
| 7 活动日志 | [导出与清理](../../src-tauri/src/storage/activity.rs#L135-L204)核对 256 条，每条仅时间、区域、事件；清理不清草稿或历史。 | 只覆盖该日志，不据此声明所有外部进程输出均无明文。 |
| 8 草稿、附件和结果 | [延迟查证](../../tests/browser/submission-recovery.spec.ts#L279-L317)保留新文本和原附件；[失败、未决、停止](../../tests/browser/execution-process.spec.ts#L427-L454)均不把进度提升为答案；[详情校验](../../src-tauri/src/runtime/tests/fifo/task_history.rs#L63-L89)拒绝错绑。 | 缺失或校验不符可以没有详情，不保证总有可读摘要。 |
| 9 历史顺序 | [同名双会话](../../src-tauri/src/storage/task_history/tests.rs#L91-L149)按完成时间降序，10 / 10 / 1，无串项目；[历史弹窗](../../tests/browser/task-history.spec.ts#L32-L60)按原文、两步、结论分段，过时详情不覆盖当前项，关闭复焦。 | 只读历史没有派发权；未测真实用户数据。 |
| 10 原任务号与重试 | [预算对照](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L260-L312)逐帧核对原 ID，拒绝序号和错状态；首次加 3 次自动重试后才暂停，后继 0 帧。Z43 另验清除和显式重启。 | 不将 3 次重试写成 3 次总尝试；未调用安装版 CLI。 |
| 11 大历史与中断 | `recovery_order_is_area_scoped_and_history_is_lazy`、`rebuild_is_idempotent_across_views_and_restarts`、`interrupted_consent_is_not_replayed` 和 [48 条热切换](../../tests/browser/long-conversation.spec.ts#L5-L57)验证按区延迟读、重建不重投、阅读位置及反向选区。 | [顺序扫描](../../src-tauri/src/storage/transcript.rs#L77-L97)后仍[累积消息](../../src-tauri/src/storage/recovery/history.rs#L728-L741)，未证实只读文件尾、超大文件内存上界或所有中断工具的画面。 |

### 双引擎同端视觉验收

**专项名称与计数。** 文件、行号及标题参数均按 Playwright 发现结果核对。下列为单引擎首过数，每个参数变体按独立 ID 计一次：

| 标题及来源 | 变体 | 首过 |
| --- | --- | ---: |
| [Z38 image](../../tests/browser/image-recovery.spec.ts#L6-L8) | `claim`、`held` 各简中 1 项，`settlement` 七语言 | 9 |
| [Z41 project close reference](../../tests/browser/closing.spec.ts#L172) | 七语言 | 7 |
| [Z43 暂停和旧回执](../../tests/browser/flow-generation.spec.ts#L140-L245)与[原步骤](../../tests/browser/submission-evidence.spec.ts#L14-L65) | 两类暂停各清除、继续、重读、迟到 4 项；同代、正常回执、绑定旧执行、建流、重挂和新版共 6 项；布局 7、证据 2 | 23 |
| [Z44 输入框和重发框](../../tests/browser/ime-enter.spec.ts#L86-L308) | 每框 8 项，独立性及切区 2、移除监听 3、布局 7 | 28 |
| [Z45 行内边界](../../tests/browser/chat-content.spec.ts#L529-L615) | 分片、整段及工具、偏移、禁止拼接各 1；历史布局 7 | 11 |
| [Z46 双宿主](../../tests/browser/chat-adapter.spec.mjs#L529-L645)与[桌面压缩](../../tests/browser/desktop-language.spec.ts#L485-L537) | 队列和非队列各运行、压缩及七语言布局；外部焦点、桌面提示各 1 | 20 |

以上 98 项加 32 项相邻对照，Chromium、WebKit **各 130/130**（合计 316.03 秒）。专项没有自动重试或另行复跑。另用本轮构建前保留的旧聊天包与当前页面分别回放：旧包还含原方向键标志、旧链接解析和开窗时全页切语，检查请求确实读入旧脚本。R-L1 原恢复框同时使用冻结的旧外层宿主；其余保持同一可控桌面宿主，只更换聊天资源，便于隔离比较。不是旧版完整应用回归；旧链接用例明确观察旧标签缺失，正式目标断言不变。

| 回放 | Chromium 首过 / 首败 | WebKit 首过 / 首败 | 各引擎跳过 / 自动重试 / 偶发 |
| --- | ---: | ---: | ---: |
| 专项及相邻参照 | 130 / 0 | 130 / 0 | 0 / 0 / 0 |
| 冻结参照（97.91 秒） | 36 / 0 | 36 / 0 | 0 / 0 / 0 |
| 同条件当前目标（105.56 秒） | 36 / 0 | 36 / 0 | 0 / 0 / 0 |

每个引擎 **七语言（简中、繁中、英、日、韩、法、德）× 实宽 320 / 760 px × 浅深 = 28 组**。每组 8 个局部：图片核对行、暂停行、恢复框、重发框、主输入、历史链接、缓存说明、原恢复框对照。共每引擎 224 对，不按截图数累计测试。实操折叠、展开、悬停、选区、切语、切区、Enter、Space、Escape、关闭与焦点恢复。逐组看过当前拼图、窄浅／宽深参照并排图、差异裁片和专项相邻状态。实测页面及受检可见区域横溢 ≤ 1 px，长代码块内部可滚动。

- [暂停与恢复](../../tests/browser/flow-generation.spec.ts#L245-L286)对照 [R-L1](../../tests/browser/shortcuts.spec.ts#L211-L247) 和图片核对。行字 12、边框 1、上留白 5 px，居中；长标题省略，进度仍见。窄栏英法德的继续按钮自然折到下一行，宽栏右对齐，控件高 30 px。项目[取消重试](../../tests/browser/closing.spec.ts#L171-L213)长标题与说明换行，原决定可键盘重试。
- [输入与重发](../../tests/browser/ime-enter.spec.ts#L308-L355)保留换行草稿、反向选区和长模型名，输入框字号相同，边框 1 px；重发工具栏右对齐、图标高 22 px。键盘专项另核对左移后回车、合成与换区释放。两种输入框、暂停行与[缓存说明](../../tests/browser/chat-adapter.spec.mjs#L574-L643)两引擎各 28 对逐像素一致。说明正文和长模型折行，设置与确认可见；压缩时的提示及禁止状态由 DOM 和事件核实。
- [行内链接](../../tests/browser/chat-content.spec.ts#L615-L662)在两引擎每组都从原始 Markdown 或裸地址恢复为标签，焦点只包住网页标签；中日文分隔符不并入目标。相对相同内容的旧回复，宽度不变，高度均少 24 px。控件与相邻列表链接悬停样式一致，展开工具结果未把无效图片变成可执行入口。
- 其余非链接局部，WebKit 逐像素一致；Chromium 有 2 张核对行、10 张恢复框、1 张原框只在圆角和焦点轮廓有每通道最多 2 级差异，尺寸相同，放大核查未见文字或控件位移。本机隔离证据位于 `tests/.data/project-evaluation/` 下 `z53-cGOT2s` 的 `before-kuR26x`、`after-G8tyWK`、`special-ktYBki`、`compared`。仅合成样本，不入候选源码，不上传或替换历史原件。

### 原生专项

变更前列出 Rust 库 668、应用 9、文档 0；新增三个交叉用例后再列出 671 / 9 / 0。串行专项实际名称与预期集合相同，库 **164/164**（149.48 秒），0 失败、0 忽略，507 未选；应用 **9/9**（0.45 秒，含 Z38 1、Z41 2）。库按前缀：Z38～Z43 分别 12、5、9、12、9、6，Z47～Z53 分别 15、16、7、9、12、10、3，另 39 项原对照。格式和双配置全目标严格 Clippy 通过。浏览器 Z44～Z46 不按 Rust 前缀猜测。上述专项、定向、重点及全量各自独立，不累加。

### 本机非打包入口

按[正式顺序](../verification-ci.md#顺序)先运行 `npm run verify -- --plan`：六组、22 步均为 `not-run`，`complete=false`，只核对计划。再用 `npm run verify`，不以打包入口替代。逐引擎核对发现清单：46 个文件各 562 项，按文件、行号和标题匹配，无重复或差集；Z26 各 73，重点 18 文件各 384。新增题名中，Z38、Z43～Z46 的 91 项在重点内；Z41 的 7 项在 `closing.spec.ts`，只有全量与另跑的专项覆盖。原生按 33 个模块、216 个必保留名称及[忽略身份](../../tests/verify-inventory.mjs#L46-L108)核对，不把源码中未编入本机的条件项列作忽略。

**正式首轮 `verify-H1p0sK`：六组 22/22 步通过，失败 0、未执行步骤 0，退出 0。** 总耗时 2,398.59 秒。`complete=true`，`locksUnchanged=true`。只存本地汇总和相对候选清单。以下是各组自身结果，不与上方专项相加。

| 组 | 步骤通过 | 首轮实测 |
| --- | ---: | --- |
| 1 清单及既有专项 | 8/8 | 预检、原生和浏览器列名通过。库 Z24、Z25、Z26 分别 2/2、6/6、3/3，验证器自测 14/14；浏览器 Z26 各 73/73。 |
| 2 前端及协议 | 5/5 | 全局与聊天局部类型检查通过；Node 27/27，协议 Node、Rust 分别 7/7、7/7。Web 构建通过，保留 Vite 分块体积告警。 |
| 3 原生静态检查 | 3/3 | 格式、默认与 `lifecycle-probe` 两套全目标严格 Clippy 通过。 |
| 4 原生默认全量 | 1/1 | 串行 411.54 秒。发现 680 项，650 通过、0 失败、30 忽略。库发现 671，641 通过、0 失败、30 忽略；应用 9/9，0 失败、0 忽略；文档 0 项，不计通过。 |
| 5 双引擎 | 2/2 | 重点 2 workers、887.05 秒；全量 3 workers、850.16 秒。每引擎按发现 ID 核对，结果分列如下。 |
| 6 许可、资源与文档 | 3/3 | 离线第三方声明一致，Web 资源 21 项，107 份 Markdown、3,315 处本地链接及当前材料脱敏检查通过。另比对桌面 Web 及测试宿主的 18 份聊天资源，字节一致。 |

默认忽略即本机发现但未执行：已安装 CLI 16、固定归档 6、联网 2、外部中控 4、平台与 CLI 组合 2。未执行忽略集，未将文档空套件或其他平台的条件测试列作通过。

| 浏览器筛选 | 引擎 | 首过 / 首败 | 跳过 / 自动重试 / 偶发 | 未执行 | 失败后定向复跑 / 完整复跑 |
| --- | --- | ---: | ---: | ---: | ---: |
| Z26（215.52 秒） | Chromium | 73 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |
| Z26 | WebKit | 73 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |
| 重点 | Chromium | 384 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |
| 重点 | WebKit | 384 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |
| 全量 | Chromium | 562 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |
| 全量 | WebKit | 562 / 0 | 0 / 0 / 0 | 0 | 0 / 0 |

正式入口首轮无失败，没有定向或完整复跑。首次运行全量是计划中的独立步骤，不是重点组的复跑。先前 `z53_` 夹具首败、诊断和定向复跑另记在六组交叉故障中，不以本轮通过覆盖。

### 候选、链接与脱敏

- [只读发现](../../tests/verify-inventory.mjs#L20-L44)共 578 项：根目录 17、文档目录 100、共享组件 31、脚本 7、原生 229、前端 83、测试 111。[Z36 快照](project-evaluation-implementation/inventory.md#files)的 540 条、[上一轮](project-evaluation-recheck.md#rl5)的 554 条路径均在。相对上一轮增加 2 份文档、18 份 Rust 文件、3 份浏览器用例和 1 个受控进程夹具。路径保留不表示内容未变，也不是已提交清单。两锁与[原始摘要](project-evaluation-implementation.md#L5)逐项相符。
- [架构索引](../ARCHITECTURE.md#topics)、方案任务表及本记录对应 Z38～Z53 共 16 项。对照函数复查代码行范围，保留旧报告原判断。新增 24 个候选和差异报告均通过标记检查。[当前材料规则](../../tests/verify-inventory.mjs#L155-L188)包含本方案和本记录；在两者及架构索引的内存副本中分别注入未允许的测试路径、本机路径、错误锚点、私有目录链接，12/12 均拒绝，磁盘原件未注入。
- 正式入口起止的候选路径一致。按修改时间核查，运行期间仅架构索引、方案和本验收记录有改动，471 个非 Markdown 输入均无较新修改。入口结束后只补验收文档，再验 107 份 Markdown、3,316 处本地链接和当前材料脱敏；所查文件无编辑器错误或警告。
- 参照、目标、专项与拼图目录中分别核验 470、470、76、23 张 PNG 的完整性。参照和目标各 448 张矩阵裁片，按引擎、区域、语言、宽度和主题配对，无重号或缺失。503 张有 EXIF，仅见色彩空间和尺寸，未见定位或文本块。此检查不代替画面复核，不说明历史图可公开。临时目录和截图不在候选清单中。

### 判定、回退与未测

- **本轮修补与保留项。** [图片认领](#z38)只恢复原阶段；[组长退出](#z39)、[关停预算](#z40)和[隔离审批](#z41)不以不可见代替已回收。[普通后继](#z42)与[任务流](#z43)分开授权。聊天组件局部修补[输入守卫](#z44)、[行内链接](#z45)和[说明弹窗刷新](#z46)。[流首解码](#z47)按请求处理；[专用压缩](#z48)先校验再放行。[Responses 候选布局](#z49)与显式缓存契约不等价，保留生产布局和原标识设置。共享路径只在本机验证[失效范围](#z50)、[已确认回执](#z51)和[停止授权](#z52)；积压未复现丢终态，保留等待顺序。不改持久化格式或外部协议。
- **停止条件。** 若发生重复受理、跨代误写、拿未确认队列当确认、误清稿、过期仍成功、未收完即批准退出、未验摘要先放行，立即冻结对应路径的新派发。保留原队列、确认基线、见证、历史、草稿、待报和句柄归属，只撤回本轮相关改动。不得清空队列、删锁、覆盖旧数据、重发探测或扩大进程清理范围。该段是操作边界，不是发行回退演练。
- **未测与外部限制。** 未验证 Windows 实机及 SDK 链接、系统输入法、原生 WebView、系统确认框和通知送达、已安装 CLI、真实网关命中率或费用、生产中控、源码入库与干净克隆、历史图公开性、托管 CI、签名、公证、安装、升级及发行。没有上传、提交、推送或发布。[M5.2 归属限制](m5-2.md#L35-L37)和[发行限制](../ARCHITECTURE.md#release)不变。
