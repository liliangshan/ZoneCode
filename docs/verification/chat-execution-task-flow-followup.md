# 聊天执行与任务队列第二轮修复验收

2026-12-17 · [实施方案](../chat-execution-task-flow-followup-implementation.md) · [Z08～Z10 基线](chat-execution-task-flow-fixes.md)

## Z11｜工具授权、父子请求归属与副作用防重

**F12、F13 已从源码风险转为本地可复现问题，连同 F14 修复后通过本机原生回归。** 外来回调不能消费有效图片授权；不能唯一归属的续轮不发往模型；出现副作用证据后断流再取消，保留原执行并暂停核对。没有使用真实收费服务。

### 环境与证据口径

- ZoneCode 0.1.0，macOS 27.2.1 arm64，Rust/Cargo 1.99.1，Node 25.8.1，隔离 CLI 2.1.141。临时项目、独立数据根及私有 CLI 配置，模型和图片服务均为本机回环。
- 日志位于 `tests/.data/chat-execution-task-flow/`，以下只列文件名。帧依次为 `[用户输入, control_request, control_response]`，按原生管道刷新点计。控制应答包含握手、拒绝和只读查询，**不是**模型请求或收费次数。模型 HTTP、图片服务接收、原生授权消费和队列提交分别核对。未列出的计数未测。
- 受控用例通过 [CLI 夹具](../../tests/fixtures/runtime-cli.mjs)、原生 `Instance::apply → sdk_mcp` 及 `relay::dispatch` 入口。外来事件为合成输入，不代表真实 SDK 曾发出错误回调；本地图片受理不代表实际扣款。系统通知检查的是原生订阅事件，不是系统横幅。

### 修复前反例与正常对照

| 编号 | 故障点 | 原始结果 | 修复后同一断言 |
| --- | --- | --- | --- |
| F12 | 已有合法图片授权，先送入带错误来源的回调，或把调用元数据改为非法类型 | 错误回调消费 1 份授权，回环图片受理 1 次；之后正确调用被拒绝。断流或主请求退休后的旧授权也可被消费。 | 错误回调消耗 0；仍有效的正确调用消费 1 份，重放新增 0。断流、退休、撤回后受理 0。 |
| F13 | 父 Agent 与子 Read 使用同一 ID，子请求携带工具结果继续 | 中继接受为主请求，归属 `[Main, Child, Main]`，模型 HTTP 3 次。 | 只保留 `[Main, Child]` 和原候选，HTTP 2 次，歧义续轮新增 0。 |
| F14 | 已受理图片或已有副作用标记，断流后收到取消 | 普通及共享队首消失；带队尾时队列版本由预期 6 变为 8。 | 原执行仍在队首，逻辑 `unknown`，暂停；队尾不派发，版本只 +1。共享任务保留一个同执行的待核对回执。 |

`z11-matrix-red.log`：修复前 11 项中 8 项失败、3 项正常对照通过。**已有防护反证**：两个子请求提示相同或两个子请求的续轮 ID 相同，旧实现均能拒绝；不同 ID 的子续轮再接主续轮可正常完成；三类任务无未决副作用时取消行为正常。保留这些用例，未把父子冲突扩大为全面禁止复用 ID。

### F12｜图片授权与只读查询

[SDK 分发](../../src-tauri/src/runtime/image_mcp.rs)在调用任务和图片工具之前，核验当前执行、项目、区域、进程代次和内外层回调来源；显式身份冲突以及非法 `_meta` 或调用 ID 不能走兼容分支。图片调用还复核实时队首、原认领、修订、提交、会话及绑定的上下文。握手、发现和合法只读查询不消费付费授权。

[流内候选](../../src-tauri/src/runtime/stream.rs)由经校验的主请求创建，绑定模型请求、调用 ID、工具和参数。[受限授权](../../src-tauri/src/runtime/stream/controls.rs)必须在匹配的许可应答写出后才生效，不能从 CLI 回显重新创建授权。全权模式仍要求真实主请求。旧 SDK 省略 ID 只允许唯一匹配；同参数的两份候选即使一份已消费，也不能让无 ID 重放选中另一份。

[图片入口用例](../../src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs)及[单次消费对照](../../src-tauri/src/runtime/tests/image_mcp.rs)，取 `z11-focused-final.log` 每个独立场景的实测值：

| 场景 | 帧 | 模型 HTTP | 错误授权消费 / 总消费 | 图片受理 / 重放新增 |
| --- | --- | ---: | ---: | ---: |
| 外来回调后送正确生成或编辑，全权 | `[1,1,19]` | 1 | 0 / 1 | 1 / 0 |
| 同上，受限且明确批准 | `[1,1,21]` | 1 | 0 / 1 | 1 / 0 |
| 非法元数据后合法无 ID 编辑，受限 | `[1,1,12]` | 1 | 0 / 1 | 1 / 0 |
| 主请求退休 / 断流 | `[1,1,7]` / `[1,1,5]` | 各 1 | 0 / 0 | 0 / 0 |
| 外来、过期或已撤回的许可 | 各 `[1,1,6]` | 各 1 | 0 / 0 | 0 / 0 |
| 合法图片已实际受理，随后断流再取消 | `[1,1,5]` | 1 | 0 / 1 | 1 / 0 |

外来回调矩阵覆盖生成、编辑分别在两种权限下执行。每组在外层及请求层分别替换父来源、执行、代次、模型请求、队列、项目及区域；另测错误参数、错误调用 ID、许可前调用。读取和回调本身不改队列版本，权限登记、应答检查点和之后的终态另计。

### F13｜先确认唯一归属，再消费续轮

[中继](../../src-tauri/src/runtime/relay.rs)在槽位锁内先计算主、子候选，确认唯一后才消费。歧义时保留候选，不创建付费授权；有潜在副作用时标记核对。子请求只保留已声明的只读检索工具，不继承写入、命令执行、图片、任务回写或递归委派资格。[请求匹配](../../src-tauri/src/providers/cli.rs)拒绝混入缺失或非字符串 ID 的结果。网络请求期间不持槽位锁。

[归属与尾帧测试](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs)：正常序列为 `[Main, Child, Child, Main]`，HTTP 4；父子同 ID、两子提示相同、两子 ID 相同分别止于 2、1、3 次 HTTP。旧代、错误结果及重复子续轮均未多发请求。各组 `[1,1,0]`，匹配前后帧和队列版本增量为 0。

另用单字节管道阻塞子请求尾帧，允许主请求先进入新一轮。`z11-late-red.log` 中旧子结果被转发，原生请求登记数为 4；修复后仅当原 Agent 仍属于当前主请求才登记子续轮，旧结果被拒绝，登记数 3，`z11-late-check.log` 4/4。此处第 4 次为转发尝试，不计作服务端已受理 HTTP。

### F14｜断流取消、关闭、重启及共享 ACK

[进程终态](../../src-tauri/src/runtime/process.rs)在结算前合并断流、拒绝和副作用证据，CC 判断不能覆盖已有核对要求。除主请求工具登记和图片授权消费外，[流解析](../../src-tauri/src/runtime/stream.rs)也记录已出现的非只读工具，覆盖关闭确认期间仅收到 SDK 工具事件的次序。

- [取消矩阵](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/cancellation.rs)：普通、旧逐行、CC 各测 `cancelled`、`interrupted`、停止 ACK 加中断标记后的 `error_during_execution`。三类帧分别 `[1,1,0]`、`[1,1,0]`、`[2,1,0]`。九种故障均保留原执行和步骤、版本 +1、私有结果 0、无续推票据；重复终态、取消关闭和重新打开不重发。通知开启仅一次 `Unknown`，关闭时无通知。普通恢复操作不能越过核对。
- 正常取消以预先手动暂停队尾为对照：普通任务保留 1 条 `cancelled` 结果和 1 次 `Cancelled` 通知；旧逐行和 CC 仅退休本次尝试，步骤不前移，整项结果和通知均为 0。另测先打开关闭确认、后收到编辑工具事件和断流取消，三类任务均无法通过确认关闭把未决执行结算掉。
- [离线共享用例](../../src-tauri/src/runtime/tests/fifo/reports.rs)：`[1,1,0]`，结算及 ACK 帧增量 0。一个 `unknown` 结果与一个同执行待发回执同版保存，版本 +1；ACK 只移除匹配回执，版本增量 0。冷重启保留待核对队首和原结果，不重建已确认回执，用户帧 0。没有连接远程控制器。

### 失败复测与最终结果

| 检查 | 结果及证据 |
| --- | --- |
| 夹具校准 | `z11-entry-red.log` 的测试比较要求 `Scope: Debug`，改为布尔身份断言。`z11-entry-baseline.log` 在管道刷新前采样导致对照版本不稳，改为等待同一任务 `written` 后计数；以 `z11-matrix-red.log` 为正式失败基线。初修复 `z11-matrix-check.log` 13/13。 |
| 补充反例 | `z11-close-first.log` 的关窗先到用例失败，补记 SDK 非只读工具后 `z11-close-recheck.log` 4/4。`z11-permission-red.log` 中子来源及退休许可仍可确认，已撤回许可原本即被拦截；修复后 `z11-permission-check.log` 7/7。 |
| 专项 | `z11-focused-final.log` **22/22**，含 16 项 `z11_` 及 6 项相邻防护。专项属于全量子集，不相加。 |
| 压缩夹具 | `z11-rust-final.log` 首轮库 271 通过、1 失败、30 忽略。`z11-compact-isolated.log`、`z11-compact-trace.log` 定位到编辑后仍在等待维护轮；子进程先记录输入再发压缩边界，原测试可能过早注入成功。仅调整[测试同步](../../src-tauri/src/runtime/tests/attachments.rs)，等待同一执行的 `Compacted` 且核对精确帧数，未改生产压缩逻辑或放宽超时。`z11-compact-barrier-1.log` 至 `-3.log` 每轮 2/2。 |
| 最终原生全量 | `z11-native-verified.log`：格式、Node 夹具语法、默认及 `lifecycle-probe` 两套全目标严格 Clippy 通过；锁定离线、单线程 Rust 库 **272**、应用 **6** 通过，0 失败，30 项默认忽略。 |
| 真实 CLI | `z11-cli-smoke.log` 3/3；`z11-cli-final.log` 按[方案白名单](../chat-execution-task-flow-followup-implementation.md#checks) **10/10**。未无筛选执行忽略集。 |

| CLI 2.1.141 最终轮 | 帧 | 服务与工具 | 队列及恢复 |
| --- | --- | --- | --- |
| 三步 | `[4,1,14]` | 模型 HTTP 9，Read 1、建流 1、更新 3 | 提交 1、执行 4、结果 1、版本 18。历史 1 条，过程 1、2，最终仅 3。重启 ACK `[0,1,2]`，SDK 列表完成 `[0,1,6]`，再读取增量 `[0,0,0]`，额外 HTTP 0。 |
| 第二步无进展 | `[6,1,12]` | 模型 HTTP 8，建流 1、更新 1 | 提交 1、执行 6、结果 0、版本 22，计数 0/1/2/3 后暂停。读取版本增量 0，额外 HTTP 0。 |
| CC 图片已受理 | `[2,1,8]` | 模型脚本 4，图片 1；核对期间额外模型及图片请求均为 0 | 逻辑 `unknown`，步骤完成数和整项结果均为 0，观察窗版本不变，仅一次 `Unknown`。 |

### 范围与回退

本项不增加持久格式或修改界面。兼容验证包括旧 SDK 缺省 ID 的受控样例和 CLI 2.1.141 正常回环，不代表已覆盖所有 SDK。未测外部收费、生产中控、其他平台或 CLI 版本；Z12 运行时恢复、Z13 桌面及联合回归另验。没有修改真实用户数据、安装、推送或发布。

若需回退，先暂停相关队列并撤销未消费授权及未认领票据，保留原认领、待核对状态、聊天、草稿、结果和共享回执。不要退回允许外来回调、搁置归属冲突或以物理取消释放未决队首的逻辑；无法核实旧 SDK 身份时宁可停用该付费入口，不重发试探。

<a id="z12"></a>
## Z12｜取消关窗、续推容错与断流恢复

**2026-12-17，F15～F18 本机验收通过。** 取消关闭后，两个区域分别恢复，读写仍失败的区域可单独重试。已提交步骤只发布一次终态。页面丢失订阅后只允许核对有证据的当前执行；终态后的“重新读取”只读取状态，不等于“已核对”或“继续”。

环境：ZoneCode 0.1.0，macOS 27.2.1 arm64，Rust/Cargo 1.99.1，Node 25.8.1，Chromium 149.0.7827.55、WebKit 26.5。原生使用临时项目、独立数据根、受控子进程、真实队列文件及测试专用故障点。浏览器使用[本地桌面 IPC 夹具](../../tests/browser/executionDesktop.ts)驱动实际聊天组件。日志在 `tests/.data/chat-execution-task-flow/`；下文帧计数沿用 Z11 的 `[用户输入, 控制请求, 控制应答]`，浏览器单列读取和操作次数，不推算 HTTP。

### F15｜释放关闭令牌后逐区处理

[运行时关窗](../../src-tauri/src/runtime/closing.rs)在原锁顺序下撤销两个区域的延时票据，只留核对所需的身份。写项目关闭标记失败时保留原决定和令牌。磁盘确认释放后才移除登记；逐区解除关闭限制、处理确认框打开期间提交的检查点。一处失败不提前退出。重试通过[原生恢复逻辑](../../src-tauri/src/runtime/flow_delay.rs)重新检查项目生命周期、队列、任务、修订和续推身份，不重建旧定时器。

- [原生关窗与恢复夹具](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)：两区同在等待期，分别注入主区读失败、并行区暂停替换失败、主区替换后目录同步不确定，以及退出撤销时主区替换失败。故障区可单独重试；恢复后两区均为 `manual`，原续推标识不变、无认领、无整项结果，用户帧各 1。旧票据重复唤醒新增 0。另测确认框内刚提交、项目标记替换失败后持原令牌重试、释放后重复令牌被拒。原有手动暂停及正常普通队尾延后推进对照通过。
- [桌面关窗夹具](../../tests/browser/closing.spec.ts)：首次取消失败显示错误，再次取消成功后只有并行区出现准备失败和重试入口。仅重试该区，主区原进程、历史及草稿保留；操作顺序为两次取消、一次并行区运行时重试，没有重开项目。

### F16｜已提交的终态不受后继故障影响

[存储夹具](../../src-tauri/src/storage/tests.rs)新增 `ReadTwiceAfterSave` 和 `ReplaceAfterSave`，仅在发布成功后布置故障，保留 `ReadAfterSave` 的单次语义。[队列驱动](../../src-tauri/src/runtime/queue.rs)先按持久处置发布任务状态并结束本轮流，再复核版本并准备后继。[进程清理](../../src-tauri/src/runtime/mod.rs)不再对已退休的流递归结算。已认领的后继只能按其自身执行身份转核对，不能重发以验证写入。

| 故障与对照 | 终态及队列实测 | 恢复实测 |
| --- | --- | --- |
| CC 保存后连续两次读失败；建票失败再暂停替换失败 | 两组均 `[3,1,0]`，提交版本 +1，第三次尝试 `succeeded`；`TaskState` 1、`Terminal(Succeeded)` 1、最终段 0、整项结果 0、完成通知 0。迟到重复帧未改写终态。 | 进程单独报准备失败。重试时再读失败不换代；成功后手动暂停，保留原步骤、续推和额度。恢复用户帧 +0，明确继续 +1，已用重试次数 1→2，旧点击被拒。 |
| [普通队尾及旧逐行](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs)保存后连读失败；取消关窗后普通队尾读失败 | 三组均 `[1,1,0]`、原终态 `Succeeded` 恰好 1 次。普通前项结果和完成通知各 1；旧逐行仅第一步完成，整项结果和完成通知均为 0。 | 以原队列版本、队首身份和内容摘要复核延后推进。重试暂停写失败不换代；恢复后仅暂停版本 +1，任务、提交回执和结果不变，用户帧 +0。手动继续 +1，重用旧版本无效。 |
| 原单读故障，带等待后继 | 普通、旧逐行、CC 的帧分别为 `[1,1,0]`、`[1,1,0]`、`[2,1,0]`，均保留已提交处置。 | 提交和暂停合计版本 +2，后继用户帧 +0。无故障的普通队尾在取消关闭后仍按顺序执行一次。 |

### F17｜丢失 E1 订阅后只核对 E2

[原生历史投影](../../src-tauri/src/storage/recovery/history.rs)仅在打开区域时，从唯一提交回执核实项目、区域、队列、提交、任务、展示锚点、顺序尝试及已暂停的 `unknown` 队首。E2 可以没有助手消息。只对可证明已退休的前序行附加 `reviewSuccessor`，不外发 `submissions`。认领落盘但尚未写入子进程时，进程轮询也报告 E2，不再把未决结果归给 E1。错项目、重复回执、错序号、执行冲突和未成功尝试均未产生关联；读取前后版本不变，仍只有 E1 的 1 帧。

[执行桥](../../src/bridge/execution.ts)复核关联、队首、代次及展示修订。[两引擎用例](../../tests/browser/execution-process.spec.ts)均显示恰好 1 组 E2 核对操作；无 E1 最终段、倒计时、旧授权或发送入口。悬停、聚焦并按 Enter 选择“已核对，保留当前步骤”，仅发一次带 E2 执行 ID 和当前版本的 `retryStep`，返回手动暂停。关联缺失、外来执行或错误代次只显示重连，不猜测归属。旧通道迟到不改正文，`fast=missing` 对照未伪造成功。

### F18｜终态后的只读自动重试和手动重读

终态后保留独立读取任务，按挂载、区域、队列、进程代次、请求序号和最低可信版本过滤回包。首次读取失败后按 **250 / 750 / 1500 ms** 最多再读 3 次，同一时刻只读一次。失败后须有对应终态、已提交检查点或原生核对证据才接受回读。读取成功只清本次读取阻断，不替代进程重试、原生核对或未确认的提交。

- 普通及结构化回复各测一次首次失败：合计读 2 次即恢复，保留修改后的草稿和唯一答复。原提交 1 次、原观察 1 次；只有明确发送下一项后提交才变为 2 次。
- 连续 3 次失败后返回旧版本：自动读取止于 4 次。显示“重新读取”和“状态待读取”，无错误的运行标记或停止操作。草稿仍能编辑，发送入口隐藏，按 Enter 不提交也不清稿。键盘重读后合计 5 次，可信空队列恢复输入。重复点击仅增加 1 次读取；进程已失败时即使读到空队列也不解锁。
- 缺少结果证据时保留入口。切到并行区后主区迟到读取不插入消息；进程换代后旧回包和旧许可不覆盖新弹窗。仅跟随新执行一次，自动应答 0，用户明确拒绝后仅向新请求应答 1 次。恢复观察未新增提交、队列修改或工具操作。

### 浏览器样式与操作验收

改前参照同端 Z09 重连行、Z10 核对区、FIFO 的未知执行操作、双区关闭弹窗及原有运行时重试按钮，`z12-reference.log` 12/12。保留原队列按钮、状态标签、字号、位置和主题；未重排工具栏。截图为本地 Chromium 夹具，交互与尺寸断言在两引擎均执行。

| 现场 | 实际结果 |
| --- | --- |
| [取消关闭后单区重试](chat-execution-task-flow-followup/z12-cancel-recovery.png) | 故障提示和重试只在并行区，主区记录及草稿仍在原位置。 |
| [后继核对和长标题](chat-execution-task-flow-followup/z12-successor.png) | 队首长文本在行内省略，未挤走核对操作；警告与待核对行一致。进入核对时显示防重复提示，保留步骤后才显示重试额度。 |
| [320 px 浅色](chat-execution-task-flow-followup/z12-reread-320.png) · [760 px 深色](chat-execution-task-flow-followup/z12-reread-760.png) | 实测聊天容器宽 320 / 760 px，Chromium、WebKit 横向溢出均为 0 px。“重新读取”悬停和键盘焦点可见，Enter 可操作，答复与草稿各保留一份。 |

压力对照：55 行队列、1,000 个正文增量、50 对工具事件。两引擎各 2 个补丁、35,260 字节，最终段完整；Chromium / WebKit 分别渲染 4 / 7 次，夹具记录耗时 15 / 22 ms，正常观察窗额外 `load_area` 和操作命令均为 0。

### 失败复测与最终结果

| 轮次 | 结果与处理 |
| --- | --- |
| 原生反例 | `z12-native-red.log` 为夹具误用私有方法的编译错误，改用项目列表后 `z12-native-before.log` 5 项均失败：两区取消返回 I/O 错、两种已提交检查点收到 `Unknown`、后继关联缺失。初修 `z12-native-first.log` 10/10。`z12-owner-before.log` 再复现认领后轮询仍指 E1，修复后 `z12-owner-check.log` 14/14。 |
| 补充队尾反例 | `z12-waiting-red.log` 3 项失败：普通、旧逐行双读失败只禁用输入，取消关窗后故障未留恢复目标。初修 `z12-waiting-first.log` 11 通过、2 失败：夹具在进程清理后仍直接投递第二次终态，返回 `Exited`。改为单帧投递，重复包走真实接收入口，并让队尾停在可观测的写入点。`z12-waiting-second.log` 13/13。 |
| 协议与构建 | `z12-protocol-red.log` 6 通过、1 失败，补齐可选展示字段后 `z12-protocol-check.log` 7/7；`z12-bridge-check.log` TypeScript、Rust 协议各 7/7。`z12-web-verified.log` 类型检查、前端单测 19/19、生产构建通过。 |
| 双浏览器 | `z12-browser-red.log` 10 失败、8 通过。初修 `z12-browser-first.log` 6 失败、12 通过：测试误把核对提示当额度、把禁发当草稿不可编辑。分别改验防重提示和实际准入、发送、Enter；另修正旧行误显执行中和停止按钮。`z12-browser-second.log` 18/18，增加换代授权和双击后 `z12-browser-extended.log` 22/22。`z12-combined.log` 关窗、执行、FIFO、运行时、快捷操作、批次、会话及输入联合回归 **160/160**（每引擎 80）。 |
| 最终原生 | 初轮 `z12-native-full.log` 库 277、应用 6。补齐普通队尾后 `z12-native-verified.log` 格式、默认与 `lifecycle-probe` 两套全目标严格 Clippy 通过；锁定离线单线程库 **280**、应用 **6**，0 失败、30 默认忽略。各专项与全量重叠，不相加。 |

### 兼容、未测范围与回退

无队列持久格式迁移。`reviewSuccessor` 仅供原生快照与桥校验；缺失或无法核实时不给出后继核对权限。可选 `reread` 仅随 `reconnect: true` 使用，旧样例沿用原重连语义，错误类型和孤立标志被拒绝。没有把这些展示字段写入共享结果或 ACK。

本轮未单独计量模型 HTTP、图片受理、授权消费或真实服务只读工具请求；浏览器 IPC 计数不能代替真实服务计数。Z11 的隔离 CLI 白名单不作为 Z12 改动后的复测结果，本轮未重跑，由 Z13 联合回归另验。未测其他系统、其他 CLI 版本、系统读屏器、安装包、生产中控及外部收费服务；完整七语言和键盘矩阵留在 Z13。未安装、替换扩展、推送或发布。

回退前先暂停受影响队列并撤销未认领票据。保留有效关闭令牌、认领、尝试、重试额度、结果、共享回执、草稿及历史。必要时停用自动续推或新提示，保留核验与手动恢复入口；不得以重放原提交、授权或工具来验证恢复。

<a id="z13"></a>
## Z13｜清除、暂停、待办恢复与联合回归

**2026-12-17，本机验收通过。** 已核对且没有保存正文的尾部尝试不再阻止清除；正文修订不变时，更新的队列暂停事实能结束交接状态。待办损坏后，只读打开不写文件，新的可信成功提交可恢复清单；重新订阅不会重新显示已损坏或过期的清单。

最终轮：Rust 库 **286**、应用 **6**，默认忽略 30；指定隔离 CLI **10/10**；浏览器 **412/412**（Chromium、WebKit 各 206），其中 Z13 各 9 项。类型、构建、前端单测、两端协议、格式及两套严格 Clippy 均通过。专项、分组、全量有重叠，不能相加。

### 范围与复测方法

- ZoneCode 0.1.0；macOS 27.2.1 arm64，Rust/Cargo 1.99.1，Node 25.8.1，Chromium 149.0.7827.55、WebKit 26.5。原生测试使用临时项目、独立数据根和可控子进程；浏览器在本地打开实际桌面宿主、聊天 iframe 和共享探针，用受控 IPC 注入状态。半途杀进程、文件故障和断订阅是夹具场景，不代表生产事故。
- 按[实施方案的检查清单](../chat-execution-task-flow-followup-implementation.md#checks)执行。日志目录为 `tests/.data/chat-execution-task-flow/`，以下只列文件名。帧按原生管道刷新点统计为 `[用户输入, control_request, control_response]`；控制应答包含握手和 SDK 发现。HTTP、图片受理、授权消费、队列版本和通知分别核对，不能从浏览器 IPC 次数推算服务流量。未列出的独立计数未测。
- 本轮仅修改 ZoneCode。未使用真实用户历史、远程注册或派发、生产中控、外部收费模型或图片服务；未替换扩展、推送或发布。

### F19｜清除只接受有证据的尾部缺口

[原生任务投影](../../src-tauri/src/runtime/presentation/task.rs)核对唯一提交回执、项目、区域、队列、任务、锚点、清除版本及每次尝试的顺序。尾部每个 ID 都必须有对应序号的 `retryStep` 核对记录、`unknown` 处置和无正文标记。[历史重建](../../src-tauri/src/storage/recovery/history.rs)读完冻结的聊天记录后再核实这些 ID 没有实际回复或结果，只返回按原顺序排列的 `clearTail`，不把缺口伪造成回复。

[桥缓存](../../src/bridge/taskProjection.ts)和[共享渲染器](../../packages/chat-ui/legacy/main.js)保留普通别名前缀规则。缩短只对更高的专用清除修订开放：保留的别名加缺口必须精确等于旧顺序，保留的正文也必须匹配。只有 `historyOnly`、无证明、缺一项、改序、错队列、错任务或删除已有正文均不能缩短。旧补丁与迟到初始化不能复活已清除行。

[原生追加失败用例](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs)与[桌面操作](../../tests/browser/execution-process.spec.ts)实测：E1 已保存，E2 仅实时可见。核对前清除被拒；核对并保留步骤后清除，页面从 `2,999,999` 立即变为 `3,000,000`，`cleared`、`pending=false`，只剩 E1 原文。没有最终段、最终复制按钮、重试按钮或倒计时。清除版本 +1，用户帧、结果和完成通知新增均为 0。切区返回与原生重启一致；另验两个连续缺口及无缺口对照。

### F20｜队列暂停不重写正文

[执行桥](../../src/bridge/execution.ts)分别比较正文修订、阶段所依据的队列版本和请求用量修订。[桌面宿主](../../src/bridge/layoutHost.ts)以同一打开视图初始化历史和队列，刷新先送队列事实。只在同一任务、锚点、尝试和别名序列下，已确认暂停的未认领等待队首才可用更新的 `phaseVersion` 将同版 `betweenSteps` 改为 `paused`。渲染器再比对已接受队首，不因补丁自报版本而更新。旧初始化、迟到用量和新认领之后到达的旧暂停不能反向改阶段。

- 手动暂停、取消关闭、延时认领前读失败三组：原生队列版本各 +1，正文修订不动，续推身份和额度保留，旧票据唤醒用户帧 +0，明确继续才 +1。
- 浏览器同一 `1,999,999` 修订下，聊天与队列均显示已暂停，`pending=false`，倒计时消失，保留正文、工具卡、折叠选择、草稿和独立用量。缺匹配队列的提前补丁无效；同版迟到用量可以更新到 987，不重开交接。切区返回仍暂停。

### F21｜损坏待办的可信重建及重挂

[文件判别](../../src-tauri/src/storage/sessions/todo_file.rs)先核对普通文件、支持的版本和本会话归属，再检查摘要及正文。[会话写入](../../src-tauri/src/storage/sessions.rs)在区域写锁内复核当前认领、提交与执行身份；[工具结果](../../src-tauri/src/runtime/todos.rs)仍要求匹配的完整主请求、相同参数和成功结果。已确认本会话的内容损坏或摘要不匹配，只能用新过滤结果原子替换，不能沿用坏正文或修订。读取和重挂不修文件。未知版本、无法确认归属的文件、外来项目或队列、未来上下文、可疑路径及 I/O 故障均不覆盖。

- 旧格式无 `rebuild` 视为第 0 代，旧修订 87 正常递增到 88。可信重建使用独立、带作用域和摘要的 `native-todos-counter.json` 先预留新代次，再发布快照，写入中断可跳号但不复用旧号。计数文件损坏时保留数据并拒绝猜测。桥和面板按项目、队列、上下文、重建代次、修订判断先后。
- 实测摘要损坏后只读为空且字节不变。失败结果、参数冲突未改文件；新成功恢复为修订 1，再更新到 2。再次损坏并注入替换失败后，下一次可信空列表仍能清空。旧代高修订和旧清单均未复活。上限仍为 100 项、单字段 500 个 Unicode 字符，路径及敏感内容过滤对照通过。队列、共享结果及回执、管道帧没有因待办修复发生变化。
- [订阅回放](../../src-tauri/src/runtime/stream.rs)只允许与当前可信磁盘快照相同的最新待办事件通过；旧事件用 `TodoSkipped` 保持原序号，不留序号缺口，不重发工具。写入未确认只在本地诊断记录时间、区域和固定状态，不记录正文、参数或路径，不冒充 CLI 故障或完成通知。重复结果没有重复记账。

### 失败、复测与最终检查

| 轮次 | 结果及处理 |
| --- | --- |
| 原始反例 | `z13-native-red.log` 为测试无法访问已有文本夹具的编译错误，调整测试可见性后 `z13-native-before.log` 2 失败、1 负例通过，分别缺清除尾证据、可信写入后仍为空。`z13-protocol-red.log` 6 通过、1 失败，旧校验拒绝新合法样例。`z13-browser-red.log` 两引擎共 10 失败，覆盖桌面和共享渲染。 |
| 首轮修复 | `z13-native-first.log` 17/17，`z13-native-second.log` 10/10。`z13-browser-first.log` 14 通过、2 失败：已清除，草稿实为任务前缀加原文。按已有“清除并新建”约定改验完整前缀和原文、无自动提交，未改交互。`z13-browser-second.log` 24/24。 |
| 交叉与回放 | `z13-cross-first.log` 28/28。追加重挂反例后 `z13-replay-before.log` 5 通过、1 失败，磁盘已坏时订阅仍回放旧待办。修复后 `z13-cross-verified.log` 29/29，包含双区写失败及回放序号检查。`z13-cross-desktop.log` 10/10，`z13-keyboard.log` 12/12。 |
| 类型与编译 | `z13-web-final.log`：`npm run typecheck`、`npm test` 19/19、离线 `test:protocol` TS 和 Rust 各 7/7、`npm run build` 通过。 |
| 原生全量 | `z13-native-full.log` 初轮库 285、应用 6。补充联合故障和回放修复后 `z13-native-verified.log`：格式检查、锁定离线 `--all-targets` 默认和 `lifecycle-probe` 两套 Clippy（`-D warnings`）通过。单线程库 286、应用 6，0 失败，30 默认忽略。 |
| 双引擎 | `z13-desktop.log` 执行、关窗、FIFO、批次、快捷操作 150/150；`z13-display.log` 历史、会话、输入、共享探针及语言 86/86。补充用例后 `z13-browser-full.log` 三个 worker 共 412/412，0 失败；不另加专项数字。 |
| 真实 CLI | `z13-cli-final.log` 首轮 10/10。最后一次原生改动后重新核对三份固定夹具的大小和 SHA-256，核对忽略说明及 `z13-cli-latest-list.log` 精确命中 10 项，`z13-cli-verified.log` 10/10。未无筛选运行忽略集。 |

### R01～R20 复跑对照

按[原始场景表](../chat-execution-task-flow-implementation.md#z07)逐项对应以上最终轮，不以总量代替场景。下表中的浏览器文件名省略目录和后缀。

| 编号 | 验证入口 | 实测结论 |
| --- | --- | --- |
| R01 | `execution-process`、原生历史恢复 | 单答不产生空过程，整轮或单请求用量只展示一份。 |
| R02 | `request_trace`、`execution` | 多请求同文及工具交错不混归属，迟到用量不重复累计。 |
| R03 | `request_trace_child_calls`、`installed_toolbar` | 父子同名不重绑，子输出不成为主答案。 |
| R04 | `execution-process`、`chat-probe` | 手动折叠在流式更新后保持，成功后仍可展开、搜索和复制。 |
| R05 | `terminal_tests`、`installed_relay_failures`、`execution-process` | HTTP 400、非法参数、断线、取消不提升阶段文本，未知结果保留核对入口。 |
| R06 | `fifo::timing`、`fifo` | 双区、午夜、静默、迟到及重挂不串时间，观察不写输入。 |
| R07 | `fifo::batch`、`chat-probe` | 删除后保留 #1、#3、#4，分母按成员计算，重复提交不重编号。 |
| R08 | `batch_admission_before_and_after_last_settlement`、`queue-batch` | 交错结果为旧批 #4 或新批 #1；拒写保留已完成批次与草稿。 |
| R09 | `attachments`、`failure_pause_cancel_and_remove` | 失败不计完成，坏附件和手动暂停均阻止后继越过。 |
| R10 | `after_claim`、`after_write`、`z09_gap_claimed/written` | 两个边界重启均不猜成功、不重发，核对绑定原执行。 |
| R11 | `settlement`、`fifo::reports` | 聊天或队列保存失败保留核对；已提交结果不因通知丢失或重复终态再次提交。 |
| R12 | `installed_three_step_projection`、`installed_workflow_and_compaction`、`execution-process` | 三步共用锚点，最终仅 3，压缩不新增逻辑任务，队尾不插队。 |
| R13 | `installed_no_progress_budget`、`guards` | 错 ID、重复、回退或仅文字不冒充推进，额外尝试最多 3 次。 |
| R14 | `guards::recovery`、`closing` | 等待期暂停、关闭、队尾追加、明确继续均不复用旧票据。 |
| R15 | 长工具与授权用例、`installed_cc_paid_call_never_repeats` | 等待不触发另一执行，已受理图片未重复请求。 |
| R16 | `image_mcp`、`installed_read_image`、`shortcuts` | 重复通知、缺图、SVG、切回不产生第二次投递或历史路径重读。 |
| R17 | `storage::task_history`、`task-history` | 同前缀换尾、跨项目、缺正文及旧证明不产生未经核实的全文。 |
| R18 | `chat-probe`、`composer`、`task-history` | 搜索、复制、切语言、后台补丁保持阅读位置、焦点和选区；统计不重开授权。 |
| R19 | `fifo::reports`、`protocol`、`z09_replacement_view_is_read_only_and_scoped` | 共享 ACK 只移除匹配回执，不增版本；旧订阅不能控制新会话。 |
| R20 | `protocol`、`storage::tests`、`batch_bad_display_only` | 旧格式可读；未知展示字段按对应边界拒绝或降级，核心队列损坏不重建、不派发。 |

### 两轮十组交叉故障

证据为 `z13-cross-verified.log`、`z13-cross-desktop.log`、`z13-browser-full.log` 与 `z13-cli-verified.log`。原生和桌面分层验证，不把分开的夹具描述为一次真实线上事故。

| 组合 | 故障与实测 |
| --- | --- |
| F01 × F05 | 聊天追加或队列替换失败，关窗前后顺序均验。普通、旧逐行 `[1,1,0]`，CC `[2,1,0]`；版本 +1，结果 0，通知开仅一次 `Unknown`、关为 0。 |
| F02 × F07 | 同 ID 复用与早到回调：首次合法更新只消费一次，HTTP 1、`[2,1,0]`，未获第二份授权。 |
| F03 × F04 | `Z10 missed watch and lost ticket`：订阅和票据同时丢失后手动暂停、1/3、无倒计时；取消不写，明确清除仅一次。 |
| F08 × F09 | `z10_compaction_edit_interruption_and_gap`：两次维护、编辑替换附件、认领中断后核对，实际负载 1 帧、结果 1，读取新增 0。 |
| F10 × F11 | `z10_clear_keeps_todos_and_reset_discards_them`：清除 CC 不清独立待办，切会话隔离，切回恢复，重置上下文不增队列版本。 |
| F12 × F13 × F14 | 同 ID 父子冲突止于 `[Main,Child]`、HTTP 2。另从真实 MCP 入口先投错误父来源，再合法受理，再断流取消：非法消费 0，合法消费 1，图片 1，重放新增 0，仅一次 `Unknown`。全权和受限分别 `[1,1,19]`、`[1,1,21]`。 |
| F15 × F16 | [双区联合注入](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs)：确认框打开时提交检查点，保存后读失败，取消时两区暂停替换均失败。原流只发布一次 `Succeeded`，两区分别重试恢复手动暂停，用户帧各 1，旧唤醒新增 0。 |
| F16 × F17 × F18 | E1 已提交、E2 未决、首次读取失败，分别保留和丢失订阅。只出现一个 E2 核对入口，回读不重发。两种后继调度双故障另验证原终态不改写，恢复 +0、明确继续 +1，额度 1→2。 |
| F17 × F19 × F20 | 丢失订阅后核对 E2 并保留步骤，暂停后清除、投递旧包、切区重挂，均为 `cleared`。只记录一次提交、一次 `retryStep`、一次 `clearFlow`；同版暂停另以队首事实和新认领反向验证。 |
| F19 × F21 | E2 追加失败且独立待办摘要损坏，核对再清除不写坏文件。下一项明确提交后的可信 TodoWrite 恢复待办，原 CC 清除行未变，冷重启仍一致。 |

### 固定样本、交互及截图

真实 CLI 2.1.141、隔离 Node 22.22.0、npm 10.9.4。白名单为 `installed_three_step_projection`、`installed_no_progress_budget`、`installed_cc_paid_call_never_repeats`、`installed_workflow_and_compaction`、`installed_toolbar`、`installed_relay_failures`、`installed_read_image`、`installed_image_server`、`installed_responses_cache`、`installed_conversation_handoff`。仅使用本机回环。以下为最后一轮采样，SDK 列表应答的到达时间不同，控制应答数不作为计费次数。

| 样本 | 帧及请求 | 结果 |
| --- | --- | --- |
| 三步 | `[4,1,10]`，提交 1，模型 HTTP 9，Read 1、建流 1、更新 3 | 物理执行 4，版本 18，前两步结果 0、最终结果 1，最终仅 `3`。重启 ACK `[0,1,2]`，两份 SDK 列表完成 `[0,1,6]`，再读 `[0,0,0]`、额外 HTTP 0。 |
| 第二步无进展 | `[6,1,12]`，提交 1，模型 HTTP 8，建流 1、更新 1 | 版本 22，已用重试 0/1/2/3 后暂停，结果 0，再读版本和 HTTP 增量 0。 |
| 受理后未确认 | `[2,1,12]`，图片受理 1 | 保留核对，额外模型及图片请求 0，仅 `Unknown`。 |
| 55 行、1,000 个正文增量、50 对工具事件 | 两引擎各 2 补丁、35,260 字节，Chromium / WebKit 分别渲染 5 / 9 次，夹具耗时 11 / 24 ms | 终态前数据完整，正常窗口额外读取和命令 0。原生队列文件未变，版本、stdin 增量均为 0；耗时为单次本机观测，不是延迟承诺。 |

改前在本地打开同端 Z09 重连、Z10 清除和独立待办、Z12 后继核对及设置页已有日志行，见 `z13-reference.log` 10/10 和 `z13-log-reference.log` 2/2。改后复用原任务行、折叠、面板、字号和日志行，未重排工具栏。以下 8 张截图从最终 Chromium 全量结果逐字节核对归档；WebKit 执行相同布局和交互断言，不为截图放宽 CSP。

- [后继核对](chat-execution-task-flow-followup/z13-successor.png) → [核对缺口后清除](chat-execution-task-flow-followup/z13-verified-gap.png)：长标题省略、不遮挡按钮，保留已保存原文。“清除并新建”只准备含原草稿的任务前缀，不代替发送。[同版暂停](chat-execution-task-flow-followup/z13-same-revision.png)的聊天标题、队列、待办均显示暂停，展开仍见原文。
- [320 px 浅色德语](chat-execution-task-flow-followup/z13-todos-320-light-de.png) · [760 px 深色简中](chat-execution-task-flow-followup/z13-todos-760-dark-zh-cn.png) · [55 行队尾](chat-execution-task-flow-followup/z13-batch-long.png)：按实际聊天宽 320、760 px × 浅深 × 简中、繁中、英、日、韩、法、德，每引擎各 28 组。待办矩阵最大横向溢出 0 px，55 行矩阵全部 ≤1 px，末行可达，滚动后批次栏位置稳定。长待办换行、标签省略，输入法合成中选区 `[1,4]` 和草稿保留。
- 键盘与可访问性：实测悬停、Space、Enter、Esc、焦点归还、授权弹窗、切区和重挂。320 px 下 Chromium 普通 Tab 到下一按钮，Shift+Tab 返回；macOS WebKit 普通 Tab 到输入框，Option+Tab 和 Shift+Option+Tab 在两标题间往返。待办更新后标题焦点及列表滚动 48 px 保留，三种图标可访问名称不同，倒计时 `aria-live=off`。见 [Chromium 强制高对比](chat-execution-task-flow-followup/z13-todos-contrast.png)。
- [320 px 待办诊断](chat-execution-task-flow-followup/z13-todo-log.png)：同原有日志时间、区域、状态三段对齐，悬停可读，窄屏设置内容横向溢出 ≤1 px，Esc 返回聊天，无额外操作。

### 兼容、未测项与回退

[协议清单](../../packages/chat-protocol/contract.json)、[新旧样例](../../packages/chat-protocol/samples.json)、[TS](../../packages/chat-protocol/index.ts)和 [Rust](../../src-tauri/src/protocol.rs)共同校验可选展示字段。缺 `clearTail` 仍要求正常别名前缀，缺 `phaseVersion` 不能凭同版补丁改阶段，缺 `rebuild` 按旧代读取。拒绝重复或冲突的缺口、非暂停阶段挟带版本、非法代次。新增的待办计数文件只用于本会话展示，不迁移队列或聊天，不写入共享结果、ACK 或远程配置。

未实测其他系统、架构、CLI 版本、系统读屏器、WebKit 强制高对比、生产远程服务、实际收费、签名安装包或真实断电。无法识别版本或归属、计数文件不可验证时，不尝试自动修复。浏览器用例不代替完整 Tauri 安装包联调。

回退前暂停受影响队列并撤销未认领票据，保留关闭令牌、认领、核对缺口、提交与共享回执、历史、草稿，以及待办快照和计数文件。优先停用有问题的展示或自动续推，保留能读取当前格式、核验授权和防重发的原生层。不得删除坏文件试探、清空队列、批量补签、退回拒绝 `displayBatch` 的旧严格读者或重放任务验证。验收通过不等于安装或发布授权。