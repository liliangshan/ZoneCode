# ZoneCode 打包前修复验收

2026-12-17 · [实施方案](../chat-execution-task-flow-prepack-implementation.md) · [上轮验收](chat-execution-task-flow-followup.md#z13)

按 Z14 → Z15 → Z16 在仓库内执行，状态仅指本地实施和验证，不代表 IDE 扩展已建流或回写。日志目录 `tests/.data/chat-execution-task-flow/`。使用合成输入、临时项目、独立数据根和本机回环服务。帧为 `[用户输入, 控制请求, 控制应答]`；控制应答包括握手和发现，不能据此推算收费。未接入的独立指标均未测。

## 修复前正式基线

临时副本中的反例已迁入原生正式测试和[桌面套件](../../tests/browser/prepack.spec.ts)，不再依赖临时目录。`z14-prepack-native-red.log`：16 项中 8 个反例失败、8 个对照通过。`z14-prepack-browser-red.log`：两引擎 32 项中 26 通过、6 失败（每引擎相同 3 个反例）。先保留失败结果，后改生产实现。

<a id="z14"></a>
## Z14｜授权、子请求与关窗许可

| 问题 | 失败证据 | 修改及同一断言复测 |
| --- | --- | --- |
| F22 | 旧裸回调先消费，当前精确 ID 被拒 | [流内授权](../../src-tauri/src/runtime/stream.rs)将进程范围的参数摘要和归属与本轮授权分开，换流只继承歧义信息。容量满时不淘汰旧记录恢复兼容资格。跨轮及跨执行无证据拒绝，精确当前调用成功一次。 |
| F23 | 单字节管道卡在子工具结束和响应结束之间，歧义续轮记为第三次主请求 | [中继](../../src-tauri/src/runtime/relay.rs)在工具帧可见前登记待交付子归属，冲突拒绝、未交付不派发，交付后再核验父请求。冲突 HTTP 2，仅主、子；不同 ID 正常主、子、子、主共 4 次。 |
| F24 | 关闭中收到许可，运行中但没有等待项或应答 | [控制处理](../../src-tauri/src/runtime/stream/controls.rs)分离来源和放行，写前复核，合法关闭期请求明确拒绝；重复许可在生成、编辑及两权限模式下各只刷新 1 份应答，消费和图片受理均 0。 |

`z14-first.log` 17/17，`z14-extended.log` 22/22，`z14-verified.log` 32/32，含关窗、撤回、错误来源、旧许可与正常归属。数目有重叠。新[图片管道回归](../../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)在两权限 × 生成/编辑下，模型回环 1 次、第二轮直接注入验证过的候选，不追加模型调用。每组 A、B 各受理 1 次，共消费 2 份，迟到、重复新增 0。旧外来回调对照的全权/受限帧分别 `[1,1,19]` / `[1,1,21]`，错误消费 0；[单字节尾帧测试](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs)与已交付冲突对照均不产生额外转发。未调用实际收费服务。

<a id="z15"></a>
## Z15｜关闭令牌、队列故障与人工核对恢复

macOS arm64，离线 Rust 测试及 Chromium / WebKit 本机桌面夹具。重试只处理已有决定，不重新提交原操作。

| 问题 | 修复前 | 同一断言及负对照 |
| --- | --- | --- |
| F25 | 取消替换已可见，补同步失败后原令牌过期 | [关闭恢复](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)：原计划保留预期记录，在写锁内核对并补同步；关闭、归档、移除、退出及回读失败后原令牌可恢复，旧唤醒新增 0 帧。无对应证据不能仅凭标记消失解锁。 |
| F26 | 普通继续认领后中断，仍显示空闲 | [后继测试](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)：已提交快照决定是否推进；认领中断或替换后目录故障保留同一执行核对，重试用户帧 +0。读失败或认领替换前失败回到手动暂停，仅再明确继续 +1。 |
| F27 | 双写均失败后禁发而不能重试 | 同一夹具普通、逐行、CC 原地重试，读及替换再次失败后仍可恢复；同一认领转核对一次，新增帧 0。[共享回执](../../src-tauri/src/runtime/tests/fifo/reports.rs)帧 `[1,1,0]`，恢复 +0，Unknown 1、成功 0，队列版本 +1、ACK 阶段帧 +0。 |
| F28 | 已保存却丢失应答，核对后仍锁输入 | [执行桥](../../src/bridge/execution.ts)只读核对原操作、版本与身份。两引擎正常及丢应答均只变更 1 次，输入、继续、清除可用；未提交保留核对，证据缺失或换代不解锁，双击不重放，独立进程故障仍禁发，草稿保留。 |

专项日志以 `z15-` 开头：`matrix` 9/9、`native-decision` 15/15、`native-final` 16/16；`browser-first` 14/14、`browser-extended` 36 通过 2 失败、`browser-retry` 20/20、`browser-verified` 46/46，不累计。初次丢应答反例促成只读处置证明；扩展测试误把已落盘 unknown 当作未确认故障，修正为只有 `recoveryPending` 才复用原运行时重试。补齐注册测试的 State 初始化后重新编译通过。参照侧栏既有失败行和恢复弹窗，悬停、聚焦、Enter 仅触发一次重试：[原位重试](chat-execution-task-flow-prepack/runtime-retry.png) · [回读后恢复](chat-execution-task-flow-prepack/review-recovered.png)。无新样式。旧记录缺少处置证明时不推断成功；回退保留原认领、令牌和回执，禁自动推进。真实断电、原生 WebView 丢包与各故障独立 HTTP/图片计数未测。

<a id="z16"></a>
## Z16｜清除缺口、跨区历史、阶段与待办

**结论：本次复查的 F22～F32 原反例均已通过。可进入本机 macOS arm64 试用包构建与审计，尚未打包。** 此结论只针对当前工作区候选源码与下述本机环境，不代表签名、安装、发布或扩展任务状态已经确认。

环境：2026-12-17，macOS 27.2.1 arm64，Rust 1.99.1，开发 Node 25.8.1，Chromium 149.0.7827.55、WebKit 26.5。桌面使用模拟 IPC 驱动本地真实页面；原生另测持久快照、管道和受控回环。两个层次的观察不能相互替代。

### 原反例与相同断言

| 问题 | 修复前 | 本轮实测与边界 |
| --- | --- | --- |
| F29 | E2 追加失败、保留步骤、E3 保存后清除。当页仍暂停、3 个别名，重挂后才清除 | [原生清除](../../src-tauri/src/runtime/presentation/task.rs)与[冻结前缀](../../src-tauri/src/storage/recovery/history.rs)逐轮核对唯一提交、原序号、人工核对凭证、无结果和无对应事件。实时修订 3,999,999 → 清除 4,000,000；两引擎当页及重挂同为 `cleared`、2 个别名，只有 E1、E3，无 E2 临时文本、最终段或倒计时。 |
| F30 | 主区释放后并行区打开成功，但原清除阶段消失 | [会话索引](../../src-tauri/src/storage/conversations.rs)保留独占与空闲限制。[读取结果](../../src-tauri/src/storage/recovery.rs)将查看区域与已退休记录的提交区域分开。主 → 并行 → 主及冷重启，已保存消息与缺口相同；切区前后队列值相同。新清除凭证冗余记录原区域，篡改区域或缺口原序号均不能取得清除投影。 |
| F31 | E1 交接、E2 无正文待核对，核对前后都为 `betweenSteps`、`pending=true` | [桥](../../src/bridge/execution.ts)先接受队列，[投影](../../src/bridge/taskProjection.ts)以 `reviewSuccessor` / `reviewDecision` 关联 E2；[共用校验](../../packages/chat-ui/taskEvidence.js)再比队首、版本、代次、执行与轮次。收到或丢失 E1 终态 × 首读正常或失败，两引擎均 `review,false` → `paused,false`，原正文保留，变更恰为 1，页面错误 0。 |
| F32 | 顶层 `tool_result` 消耗去重 ID，随后聚合也没有待办 | [进程入口](../../src-tauri/src/runtime/process.rs)先核对外层及结果归属；[流解析](../../src-tauri/src/runtime/stream.rs)拒绝伪装成执行回执的模型块。仅观察新增的已解析结果，文件观察仍限 `user`。独立先到与聚合先到各提交一次，修订 1、2，重复 +0，队列版本与三类帧 +0。错误执行、子来源、项目、队列、代次和模型请求均不能抢占合法 ID。 |

[正式原生投影测试](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs)及[跨区和重建用例](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs)覆盖未清除、尾缺口、已保存后继、损坏待办、未知格式、归属错误、读写失败、空列表、100 项与 500 字符限制。新可信成功可重建；失败、畸形、半包或重放不更新，旧代高修订不复活。`TodoSkipped` 继续占用订阅序号，不重复发布过期待办。

### 执行记录与失败复测

日志下列名称均相对 `tests/.data/chat-execution-task-flow/`，前缀 `z16-`，后缀 `.log`。专项和分组均与全量重叠，不相加。

| 检查 | 结果 |
| --- | --- |
| 原生与协议起始轮 | `protocol-red` 旧端 6 通过、1 失败。`native-first` 编译报 E0502，来源检查移到取得可变进程借用之前，`native-ownership` 20/20。`native-cross` 1 通过、1 失败：总应答 2 而非 1，因另发了一次独立的 MCP 拒绝探针。按请求区分许可与 MCP，应答各一次，未放松许可计数。 |
| 专项复测 | `native-focused` 15/15（Z14 4、Z15 5、Z16 6），`result-boundary` 1/1，随后全量覆盖。`browser-first` 28/28 含 Z13 对照，`browser-focused` 28/28 含新增混合缺口和阶段负例。 |
| 前端与协议 | `types`、`build` 通过；`unit` 19/19；`protocol` TS 7/7、Rust 7/7。验证[清单](../../packages/chat-protocol/contract.json)、[正反样例](../../packages/chat-protocol/samples.json)、[TS](../../packages/chat-protocol/index.ts)与[Rust](../../src-tauri/src/protocol.rs)。 |
| 原生 | `fmt`、`clippy` 与 `clippy-probe` 均通过，后两项为全部目标、默认及 `lifecycle-probe`、`-D warnings`。`rust` 锁定离线单线程：库 301 通过、30 默认忽略，应用 6 通过，文档测试 0，不计为覆盖。比上轮新增 15 个库测试。 |
| 桌面 | `desktop` 154/154，`display` 100/100，`full` Chromium、WebKit 各 220，共 440 通过；比上轮增加 28，来自每引擎 12 个[打包前场景](../../tests/browser/prepack.spec.ts)及 2 个[共享探针](../../tests/browser/chat-probe.spec.mjs)。 |
| 隔离 CLI | `cli-list` 核对十个完整末级测试名，`cli` 仅执行白名单 10/10。其余 20 个默认忽略项未执行。未执行不带筛选的忽略集。 |
| 第三方声明 | `notices` 检查通过：69 个 npm 包、318 个 Rust crate、222 份不同声明及 Rust 库声明。 |

逐项读取忽略说明，使用已有的 CLI 2.1.141、Node 22.22.0 与 npm 10.9.4。运行前实测大小分别为 207,076,896 / 49,923,798 / 2,714,849 字节，完整 SHA-256 与[锁定清单](../../src-tauri/src/runtime/environment/packages.rs)一致（前缀依次为 `31ac95bb19a3`、`5ed4db0fcf1e`、`4bfba8a0c823`）。未下载、替换或改用其他版本。命中 `installed_three_step_projection`、`installed_no_progress_budget`、`installed_cc_paid_call_never_repeats`、`installed_workflow_and_compaction`、`installed_toolbar`、`installed_relay_failures`、`installed_read_image`、`installed_image_server`、`installed_responses_cache`、`installed_conversation_handoff`。

### 固定样本与副作用

| 样本 | 本轮数值 | 结论 |
| --- | --- | --- |
| [三步工作流](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs) | `[4,1,14]`，提交 1、执行 4、模型 HTTP 9、Read 1、CREATE 1、UPDATE 3、结果 1、版本 18 | 最终仅 `3`。重启握手 `[0,1,6]`，重读帧 +`[0,0,0]`，HTTP +0。 |
| 第二步无进展 | `[6,1,12]`，提交 1、执行 6、HTTP 8、CREATE 1、UPDATE 1、结果 0、版本 22 | 额度 0/1/2/3；读取增量 0，额外 HTTP 0。 |
| 图片受理后失去确认 | `[2,1,8]`，图片 1，额外模型请求 0，通知 `[Unknown]` | 核对期间无第二次受理或自动执行。授权消费单独由 Z14 管道夹具计数。 |
| [55 行队列、1,000 个增量与 50 对工具](../../tests/browser/execution-process.spec.ts) | 两引擎均 2 补丁、35,260 字节、50 工具、终态齐全；Chromium / WebKit 渲染 5 / 12 次，夹具 14 / 33 ms | 正常观察窗额外 `load_area` 与变更命令均为 0；原生 `streaming_burst_does_not_replace_queue_or_write_input` 另证队列和输入不变。耗时是单次观察，不是性能承诺。 |

### R01～R20 与前两轮交叉故障

以下为本轮 `rust`、`desktop`、`display`、`full`、`cli` 的覆盖索引。源用例与[上轮编号](chat-execution-task-flow-followup.md#z13)保持一致，不将上轮数字算入本轮。

| 编号 | 本轮通过的场景与对应套件 |
| --- | --- |
| R01、R02 | `execution-process` 单答无空过程、用量不重；`request_trace` 多请求同文、交错工具与迟到统计归属正确。 |
| R03、R04 | `request_trace_child_calls`、`installed_toolbar` 父子不混；`chat-probe` 手动折叠、搜索、复制保持。 |
| R05、R06 | `terminal_tests` 与 `installed_relay_failures` 拒绝异常终态；`fifo::timing` 双区、跨时、静默、重挂不改输入。 |
| R07、R08 | `fifo::batch`、`queue-batch` 保留成员编号，结算与入队交错不重编号，拒写不丢草稿。 |
| R09、R10 | `attachments`、`failure_pause_cancel_and_remove` 坏附件与暂停拦住后继；`z09_gap_claimed/written` 两个重启边界均不重发。 |
| R11、R12 | `settlement`、`fifo::reports` 重复终态不重写；三步及维护白名单保留单一逻辑任务、锚点与 FIFO。 |
| R13、R14 | `installed_no_progress_budget` 错 ID 和无进展不重置额度；`guards::recovery`、`closing` 停止和恢复不复用旧唤醒。 |
| R15、R16 | `image_mcp`、`installed_read_image`、`shortcuts` 长授权和受理不重发，缺图、切区、重复通知不重复投递。 |
| R17、R18 | `storage::task_history` 与 `task-history` 拒绝错归属和缺正文；`composer`、`chat-probe` 验证语言、阅读位置、焦点、选区。 |
| R19、R20 | `fifo::reports` 只移除匹配 ACK，旧订阅不能控制新会话；`protocol`、`batch_bad_display_only` 旧格式兼容，损坏展示数据不授权派发。 |

| 组合 | 复跑场景与实测边界 |
| --- | --- |
| F01 × F05 | `settlement` 聊天追加或队列替换故障与关闭交错，保留核对，不重复结算或通知。 |
| F02 × F07 | `guards::early`、`request_trace` 重用调用 ID、早到工具回调，既有成功只消费一次。 |
| F03 × F04 | `Z10 missed watch and lost ticket` 同时断订阅和丢票据，暂停保留 1/3，取消不写。 |
| F08 × F09 | `z10_compaction_edit_interruption_and_gap` 维护、编辑与认领中断，实际负载只提交一次。 |
| F10 × F11 | `z10_clear_keeps_todos_and_reset_discards_them` 清除不删独立待办，切回恢复，重置不增队列版本。 |
| F12 × F13 × F14 | `z11_parent_child_collision` 与 `z11_real_admission_then_lost_cancel` 分层验证冲突不转发、已受理后丢失不重复。 |
| F15 × F16 | `z13_checkpoint_and_both_cancel_writes_fail` 确认窗内提交，双区故障分别恢复，无旧票据重发。 |
| F16 × F17 × F18 | `z12_checkpoint_read_twice`、`z12_waiting_*`、`execution-process` 后继故障和丢订阅只核对当前执行。 |
| F17 × F19 × F20 | `Z13 verified checkpoint`、同版暂停探针覆盖核对、清除、投旧包及切区，不重新打开已处置任务。 |
| F19 × F21 | `z13_clear_lost_append_and_restore_todos` 缺口清除时坏文件不变；下一次成功后重建，重启不复活旧内容。 |

### 本轮六组交叉故障

| 组合 | 顺序、落盘与页面结果 | 独立计数 |
| --- | --- | --- |
| F22 × F23 × F24 | [子尾帧](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs)堵住时同 ID 续轮不转发；原流注入两份同参已验证候选，迟到裸回调被拒；关闭后合法许可明确拒绝，取消后无等待 | 实际 HTTP 2（主、子）；另两条主请求为合成信号，非 HTTP。许可应答 1、消费 0。 |
| F24 × F25 | [许可与取消](../../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)重复收到同一请求，取消替换后目录双同步失败；原令牌再试，两区解除关闭限制 | 许可拒绝 1，期间额外 MCP 探针另拒绝 1，消费及图片受理 0。 |
| F26 × F27 | [双写后继](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)双写失败，重试转核对，人工处置后新认领中断，再重试只核对新执行 | 原 `reviewed` 结果 1，不重写；用户帧累计 1，恢复 +0。 |
| F26 × F28 × F31 | 原生确认旧决定且后继独立故障；桌面模拟首次读失败、核对回包丢失，正确后继从待核对变为暂停；缺证据或独立故障不放开输入 | 每例变更 1 次，注入读错误时恰好 1 次，无重提。两层独立夹具。 |
| F29 × F30 × F31 | E2 无正文，核对后明确继续，E3 保存再清除，往返换区及冷启动；聊天只保留 E1、E3 | 用户帧 3；清除版本 +1，帧、结果、通知 +0。 |
| F29 × F32 | 同一原生用例中 E3 独立结果恢复损坏待办，聚合重复后清除有缺口的 CC；重挂后两份状态互不覆盖 | 更新不增队列版本；待办未重复提交，清除不产生共享报告。 |

### 浏览器验收与截图

参照改前的队列核对行、任务折叠区、恢复弹窗、独立待办与诊断行。复用原按钮、侧栏失败行和聊天样式，未更换主题。实测长队列标题省略、不盖住操作；同版变化只更换阶段，已保存第一步仍在。清除后输入区保留新任务前缀与选区，不代发。

- Chromium：[待核对](chat-execution-task-flow-prepack/z16-chromium-successor-review.png) → [已暂停](chat-execution-task-flow-prepack/z16-chromium-successor-paused.png) → [中间缺口清除](chat-execution-task-flow-prepack/z16-chromium-middle-cleared.png)。WebKit：[待核对](chat-execution-task-flow-prepack/z16-webkit-successor-review.png) → [已暂停](chat-execution-task-flow-prepack/z16-webkit-successor-paused.png) → [中间缺口清除](chat-execution-task-flow-prepack/z16-webkit-middle-cleared.png)。[尾缺口对照](chat-execution-task-flow-prepack/z16-chromium-verified-gap.png)。
- 实测聊天容器 320 / 760 px × 浅 / 深 × 简中、繁中、英、日、韩、法、德，每引擎 28 组，最大横溢 0 px；面板标题有可访问名称，长内容换行，输入区仍可用。[320 深色德语](chat-execution-task-flow-prepack/z16-chromium-todos-320-dark-de.png) · [760 浅色简中](chat-execution-task-flow-prepack/z16-chromium-todos-760-light-zh-cn.png) · [55 行长队列](chat-execution-task-flow-prepack/z16-chromium-batch-long.png) · [诊断行](chat-execution-task-flow-prepack/z16-chromium-todo-log.png)。
- 分场景验证悬停、折叠展开、Space、Enter、Esc、焦点归还、授权、选区、输入法合成、草稿、切区与重挂。Chromium 普通 Tab 到按钮；WebKit 普通 Tab 到输入区，Option+Tab 和反向组合到按钮，重建后列表滚动保持 48 px。仅 Chromium 模拟[强制高对比](chat-execution-task-flow-prepack/z16-chromium-todos-contrast.png)。WebKit 共享探针不绕过 CSP 插入截图样式，两端均验尺寸。倒计时按页面可访问属性检查，未用系统读屏器核听。

### 兼容、未测与回退

新字段是局部只读证据，不作为提交、控制、共享结果或 ACK 的权限。旧 `clearTail` 保留；`clearGaps` 与尾证明互斥，按 `start` 和原序号对齐，旧视图可已缺少部分已核对轮次，不允许少已存正文、错序、重复、跨任务或旧修订。普通别名前缀不放宽。`phaseLink` 只在已接受的队列与版本一致时关联后继；不凭高版本补丁推断成功。无证据的旧记录不补签。

未测：其他架构和系统、其他 CLI、真实断电、生产中控、真实外部收费、系统读屏器、安装包签名和安装。未独立接入的每例 HTTP、只读查询、控制帧、授权、图片、通知、结果与 ACK 计数均为未测，不能从模拟 IPC 反推。未执行安装、扩展替换、推送或发布。

若出现误授权、原执行重复、丢草稿或跨会话展示，先暂停受影响队列、撤销未消费授权和未认领票据，保留关闭令牌、认领、已核对尝试、提交、共享回执、历史、草稿及待办计数文件。优先关闭歧义兼容或自动推进，保留新格式只读与手动核对，不删队列或重跑任务。后续获准再按 [DISTRIBUTION.md](../../DISTRIBUTION.md) 核对候选源码、锁文件、签名与架构，运行试用包构建和审计；当前没有本次包路径或签名结论。
