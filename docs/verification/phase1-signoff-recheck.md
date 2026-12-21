# 一期封板前复审 · 修复验收

按[复审报告](../phase1-signoff-recheck.md)记录实际结果。专项与全量有重叠，不相加；未执行的外部集成不计通过。

<a id="s1"></a>
## S-1｜共享行并发冲突错误码

2026-12-22 · [判定依据](../phase1-signoff-recheck.md#s1) · macOS 27.2.1 arm64，Cargo 1.99.1、Node 25.8.1。仅在隔离根 `s1-4QOtjV/` 使用合成队列、受控进程及本机图片回环。锁定离线列出库测试，按全名串行运行，未连接真实账号、图片服务或外部中控。

**结论：已修并验证。** [逐操作判定](../../src-tauri/src/runtime/shared/controls.rs#L28-L116)保留拒绝原因，[共享快照](../../src-tauri/src/runtime/shared.rs#L663-L681)仅投影允许与否。[图片预检](../../src-tauri/src/runtime/shared/images.rs#L354-L377)和[实际写端](../../src-tauri/src/runtime/shared.rs#L961-L1000)在各自确认视图上重新判断，未复用旧授权。保留原租约、截止、图片限制、[最终队列检查](../../src-tauri/src/runtime/queue.rs#L487-L550)和提交时复核，未更改整队、停止或审核权限。

### 首次结果与修正

- `baseline` 非文档输入 `75816c9097704cf8`，库列名 858，原有相邻项 33/33。新增 5 个默认测试，并把 [Z76 的拒绝断言](../../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency.rs#L49-L72)改为核对精确错误码。
- `first` 3 过 7 败。修正夹具中两处假设：用户帧写后与收到问题各提交一个检查点；合法保存会更新展示摘要，原提交其余字段须完全相同。未改生产逻辑时 `controls` 仍为 **4 过 6 败**：有效行并发误报目标变化，7 个无效图片保存各发起一次多余 GET，传输中换编辑者也报错码。修正后 `fixed` 同输入 10/10。
- 追加同版换执行、损坏待报对照后 `active-controls` 9 过 1 败：仅检查持久化 `active` 会把这两种不一致都归为并发。增加当前执行和关联报告核验，`active-fixed` **10/10**，未扩大可写范围。

### 末轮实测

| 场景 | 错误码、下载和写入 |
| --- | --- |
| [编辑锁、旧修订、动作不符](../../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency/codes.rs#L40-L67) | 跨编辑者保存与取消、有效行状态冲突、条目不存在和旧修订均为 `QUEUE_CONFLICT`。持锁者可保存，未提供替换图片时保留原附件。 |
| [认领与写入](../../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency/codes.rs#L69-L134) | [写前闸门](../../src-tauri/src/runtime/process.rs#L232-L247)内 `dispatching` 用户帧 0，放行后 `running` 共 1。两阶段均为原修订 1，开始编辑、移除各拒绝一次并返回 `QUEUE_CONFLICT`。同版错误执行、私有行、错域、重复索引、认领修订矛盾及损坏待报均为 `QUEUE_TARGET_CHANGED`。 |
| [预检拒绝及正文例外](../../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency/codes.rs#L136-L175) | 新增测试中共 50 次下载前或无图拒绝：15 次冲突、35 次目标变更，含 13 次带图请求；GET 0、写入 0。原正文不适合展示时仍允许持锁取消和随后移除；仅注入任务标记时禁删，返回 `QUEUE_TARGET_CHANGED`。不合规的请求字段仍由解析层拒绝。 |
| [图片传输后](../../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency/codes.rs#L177-L229) | 第二个 GET 已收到、回包未发时分别换编辑者、更新修订、撤掉共享域、改变索引域。前两者返回冲突，后两者返回目标变更；每组 GET 2，竞争后指纹、附件数、报告和帧无增量。合法两图保存 GET 2、版本增 1、修订 2 → 3；旧请求再到 GET 0、写入 0。 |

`adjacent` **150/150**（155.776 s，回执摘要 `3818366f9b37eea0`），非文档输入 `ddc8d52feba217b5`，包含原基线和专项全部身份。登记等待 110、默认可执行的 `fifo::cross` 5、`fifo::reports` 15，另含相邻协议等对照。库列名 863，原 858 个身份均保留；默认忽略集 30 项未执行。格式、默认及 `lifecycle-probe` 全目标严格 Clippy 通过，编辑器诊断 0。npm / Cargo 锁摘要 `3feb13b0c0cbb662` / `6b32fe7cc6b77579` 未变。

**边界**：未获独立中控授权，未运行 [`controller_matrix`](../../src-tauri/src/runtime/tests/fifo/cross.rs#L79-L87) 或 `npm run test:cross`。本节只判定 S-1；不替代修订版完整 `npm run verify` 或一期封板结论。

<a id="s2"></a>
## S-2｜纯文本文件示例与后续字面量

2026-12-22 · [复审用例](../phase1-signoff-recheck.md#s2) · Playwright 1.61.1，Chromium 149.0.7827.55、WebKit 26.5。隔离根 `s2-7O0FRs/`，本机回环，真实共享 iframe，合成历史和模拟端口。参照[原 Z70](phase1-final-recheck-implementation.md#z70) 的用户气泡、助手正文与展开工具，未改模板、CSS、Markdown 模式或文件权限。

### 首次结果与同输入复验

- `baseline` 非文档输入 `ddc8d52feba217b5`，双引擎原 Z68、Z70 各 44/44。首次列名 `first` 因新助手与旧测试同名而失败（TS2440、TS2554），未执行页面；仅改名后，原扫描器 `counterexamples` **0/4**（`3409439d8b198d1e`）。两宿主和两引擎逐行结果一致，见下表。
- [续接](../../packages/chat-ui/legacy/markdownLinks.js#L124-L134)不在另一完整字面量中消费引号或右括号。[首段](../../packages/chat-ui/legacy/markdownLinks.js#L97-L106)从自身闭合符之后检查，续接标题从引号处检查；两处共用[同一终点判断](../../packages/chat-ui/legacy/markdownLinks.js#L33-L52)，可越过完整中间段，但不能只吃掉下一段的起点。不按距离截断。
- 仅改扫描器后 `fixed` **20/20**，非文档输入 `a8dbe77b27120727`。第 1 条保护区间改为 `[0,15)`、`[16,47)`。本地另查双入口、单双引号、空白及 0～16,384 个中间段的 112 组偏移。重复两入口各 16,384 次，段内终止与合法闭合的索引访问分别为 2,424,886 / 2,949,174，均小于输入长度的 2 倍。

| [七行样本](../../tests/browser/tickExamples.ts#L86-L126) | 修前：内部 / 外部 | 修后：内部 / 外部 |
| --- | --- | --- |
| 1：后段方括号及右括号 | 1 / 0 | 0 / 1 |
| 2、4、5：首段、续接或越过中间段后在另一段内终止 | 每行 1 / 1 | 每行 0 / 1 |
| 3：远处右括号，仅观察 | 中间 0 / 末尾 1 | 中间 0 / 末尾 1，不规定中间网址必须起链 |
| 6、7：两入口均在中间完整段之后正常闭合 | 每行 0 / 1 | 每行 0 / 1 |

[桌面历史](../../tests/browser/chat-content.spec.ts#L978-L985)和[非队列追加](../../tests/browser/chat-adapter.spec.mjs#L990-L997)各在 320 px 下保持七行原文，横溢 0 px。修后每组 7 个外部节点，逐行核对文字、目标地址、`_blank` 和 `noopener noreferrer`。外链聚焦、悬停后有下划线，Enter 各触发一次被拦截的默认动作；文件动作、图片预览、外站请求均为 0。修前发现的是可点击节点，不是已外发的请求。

### 联合回归与同端参照

**S-2 已修并验证。** `joint` 回执摘要 `80dfdc1b68b24956`（259.896 s），每引擎首过 **100/100**：Z28、Z45、Z58、Z68、Z69、Z70、S-2 分别 19、11、18、23、6、21、2，失败、跳过、重试和偶发均为 0。每端列名 735 → 737，旧身份全部保留。联合组覆盖 `baseline` 和 `fixed`，非文档输入与 `fixed` 相同，两锁未变。严格类型、局部聊天检查、差异格式和编辑器诊断通过。

- [Z68 重叠矩阵](../../tests/browser/chat-content.spec.ts#L910-L957) 95 行仍只有 8 个外链；[Z70 原矩阵](../../tests/browser/tickExamples.ts#L4-L84) 82 行仍为 70 个外链、内部 0。桌面追加、历史、重挂及非队列追加、取消编辑、回读均保持原文。原 746 条指标逐项匹配（不比较渲染耗时）。
- [原长行](../../tests/browser/tickLinks.ts#L148-L184) 1,024 / 4,096 / 16,384 组，Z68 的 sticky 探测为 1,025 / 4,097 / 16,385，Z70 为 3,073 / 12,289 / 49,153。最大行索引访问分别 524,388 / 1,032,292，两端与修前相同。每行只保留末尾一个正确网址，未闭合记录 0。
- [布局与交互](../../tests/browser/tickLinks.ts#L192-L243)以同一宿主内普通链接为参照。两套布局 × 两宿主 × 两引擎 × 七语言 × 320 / 760 px × 浅深色 × 三个区域，共 672 组。悬停、键盘焦点、展开和收起、长网址换行与代码区独立滚动正常；字号、行高、内距和边框同基线，最大横溢 0 px。`baseline/` 与 `joint/` 下日文窄浅、宽深截图 48 对，46 对逐字节一致，另两对为非队列窄浅正文：WebKit Z68 差异限于聚焦的 Guide 字形区域，Chromium Z70 仅代码框边缘两像素，目检无换行、位置或焦点框变化。截图仅保留于本机。

本节为本机浏览器专项，不替代正式非打包全量或真实 WebView 验收。

<a id="s3"></a>
## S-3｜低代重置回执与新轮询对照

2026-12-22 · [判定依据](../phase1-signoff-recheck.md#s3) · **只补测试，保留现有提示限制。** 隔离根 `s3-oRozox/`，本机 Chromium、WebKit，真实桌面页面及聊天 iframe、模拟 IPC。原 Z72 每端 17/17；新增每端 9/9 首过（`new` 回执摘要 `7cc8d4e96036fae5`）。

[模拟回执](../../tests/browser/reset-context.spec.ts#L49-L71)固定主区请求代 9、上下文代 7，不用畸形回包更新轮询源。[成对对照](../../tests/browser/reset-context.spec.ts#L284-L321)先挂起回执，确认菜单忙；新轮询组等到页面重读、图片任务作用域已变为 10 再放行。以导出项重新可用确认处理结束，避免把尚未返回误判为静默。

| 回执代 | 当前仍为 9 | 已轮询到 17 |
| --- | --- | --- |
| 0、8 | 保持原 CLI 提示，上下文仍为 7，未出现“重置未确认” | 保持当前提示，上下文仍为 10 |
| 9 | 提示“上下文重置未确认”，上下文仍为 7 | 保持当前提示，上下文仍为 10 |
| 11 | 提示成功，启动中禁用发送，就绪后作用域为 8 | 保持当前提示，上下文仍为 10，不显示迟到的成功提示 |

[切区对照](../../tests/browser/reset-context.spec.ts#L323-L339)在并行区已挂载并填写独立草稿后放行主区回执 8。并行区焦点、提示、草稿及作用域 8 保留，未混入主区附件或历史；返回主区作用域仍为 7。所有组均保留主区草稿、附件和历史；每组只发出一次用户触发的重置，自动重置、重试、额外执行与队列写入均为 0。

**限制**：[历史菜单](../../src/shell/HistoryActions.tsx#L85-L111)先忽略低于最新代的回执，原挂载上的畸形低代也因此没有未确认提示。此处验证的是反馈缺失而非接纳旧状态；未把模拟回包视作[原生正常成功路径](../../src-tauri/src/runtime/context.rs#L110-L165)可达，也未删除迟到保护。

`joint` **52/52**（105.837 s，回执摘要 `388d6a2a0fb8ac94`），每引擎 Z72 17 项、S-3 9 项，均首次通过，跳过、重试和偶发为 0。全套列名由每端 737 增至 746，原身份全部保留。另以离线锁定模式运行[原生正常重置正例](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/reset.rs#L176-L213) 1/1，新代严格递增，原请求不得再次重置。非文档输入从 `a8dbe77b27120727` 到 `7d1e69206496a6de`，仅 `reset-context.spec.ts` 不同，双锁未变。类型与差异格式检查通过，编辑器诊断 0。

<a id="s4"></a>
## S-4｜会话切换误提示（独立跟踪，未修复）

2026-12-22 · [复审依据](../phase1-signoff-recheck.md#s4) · **问题成立，非阻断，留作后续桌面反馈修复。** 切换的提交点是[会话索引发布](../../src-tauri/src/storage/conversations.rs#L266-L295)，不是创建新目录、启动成功或窗口收到回执。即使[旧实例回收或新代发布](../../src-tauri/src/runtime/mod.rs#L681-L740)中断，已经确认的索引也不会因此撤销。[旧入口](../../src-tauri/src/runtime/conversations.rs#L14-L52)把交接未返回状态转为 `ProjectBusy`，[桌面命令](../../src-tauri/src/workspace/execution.rs#L115-L139)再统一提示处理队列，丢失了失败阶段。

### 原生实测与后续判据

| 阶段 | 本次复验的事实 | 后续桌面处理（尚未实现） |
| --- | --- | --- |
| 提交前拒绝 | [运行中或排队](../../src-tauri/src/runtime/tests/conversations.rs#L88-L114)返回 `ProjectBusy`，会话未换；[已占用](../../src-tauri/src/runtime/tests/conversations.rs#L30-L60)返回 `InUse`。索引替换失败为 `Io`，旧代仍就绪。[新目录初始化](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L368-L397)即使报 `DurabilityUncertain`，索引也尚未发布，原会话、缓存与槽均保留。 | 仅有任务或队列证据时才提示处理队列。占用、旧请求和其他提交前拒绝分别反馈，不宣称切换成功。 |
| 索引可见、目录待确认 | [索引目录同步失败](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L365-L407)同样返回 `DurabilityUncertain`，但盘面已换、旧代失效、缓存为待确认。[故障槽](../../src-tauri/src/runtime/tests/image_mcp/delivery/handoff/rollback.rs#L61-L115)没有可用会话目标，旧完成事件只消费一次。 | 提示保存结果待核对，只读核对当前归属。不能从同一个存储错误推断是否已换，也不能凭轮询就绪宣称持久化成功。 |
| 已提交，退出撤销交接 | [退出进入回收后取消](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L148-L189)，旧命令返回 `ProjectBusy`，缓存和失败代已指向新会话，旧目标失效，确认前并行任务中断 0。[交接期间保存偏好](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/preferences.rs#L477-L530)时，旧预留启动 0。 | 先核对同一项目、区域、已选会话及最新代。索引确认且该实例仍未就绪，才提示“会话已切换，新实例尚未就绪”。 |
| 已提交，旧进程回收超时 | [macOS 持管道](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L307-L366)返回 `ProjectBusy`，失败代已换会话。旧句柄占用时不能抢占旧会话，原区重试也不准入；另一工作区仍能独立新建。释放后显式重试就绪。 | 保持回收互斥和原重试入口，不建议重做切换，不自动重启。 |
| 已发布带失败信息的状态 | [启动失败](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L171-L210)的会话分支返回 `Ok(State)`，其中 `failure = Spawn`，并非命令没有状态。显式重试沿用同一会话、生成更新代，无用户帧。 | 接纳匹配的新会话，保留[侧栏故障原因及重试](../../src/shell/ProjectList.tsx#L97-L117)，不当作旧会话或队列忙。 |
| 重试先就绪，旧命令后返回 | [先重试再放行旧命令](../../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L124-L169)：新代已就绪，旧命令仍返回 `ProjectBusy`，就绪代未倒退，并行区仍健康。 | 丢弃失效请求的提示，不能把队列忙机械替换为“尚未就绪”。不得覆盖更新会话、区域或已就绪的新代。 |

### 页面复现与修复边界

- `s4-6rzfmb/`：macOS 本机隔离进程与回环，锁定离线、按全名串行执行默认库 **20/20**（18.543 s，`native` 摘要 `c7b10e8b1ab79130`），未运行 30 项默认忽略测试。包含上述分支、[旧代不可复活](../../src-tauri/src/runtime/tests/reservations.rs#L263-L279)及[未回收前禁止再次启动](../../src-tauri/src/runtime/tests/closing/ownership/shutdown.rs#L411-L457)。
- [既有会话页面用例](../../tests/browser/conversations.spec.ts#L59-L110) Chromium、WebKit 各 3/3 首过，无重试、跳过或偶发。核对抽屉开关、焦点、长标题、跨区草稿、占用和任务忙；窄栏 320 px 无横溢。既有用例通过不表示误提示已修复。
- 另用同一桌面夹具模拟 IPC，每端观察 4 组（`first` 摘要 `568037aa3348766f`）。提交前拒绝保留原稿；返回带 `Spawn` 的状态时显示新历史和重试。交接中断、新代先就绪两组均已显示新历史，[抽屉](../../src/shell/ConversationControls.tsx#L73-L108)仍提示处理队列，共 **4/8 组复现误提示**。每组切换 1 次；关闭重开只读列表后归属正确，未触发自动重试、重置、提交或队列写入。新代先就绪由轮询模拟，非真实桌面端到端重试；目录待确认单列于原生验证。
- **后续范围与兼容**：在原生会话选择入口保留提交阶段，桌面命令按阶段映射，抽屉选择与顶部新建均在显示错误前重读归属、核对请求和代次。外层缓存不可用与内层交接无状态不能混为一谈。不复用重置的提交点，不全局替换 `ProjectBusy`。若旧 `change_area` 继续映射为原存储错误，则保留退出、超时、迟到的兼容断言，另测桌面阶段和提示；仅在明确改变旧接口契约时调整旧断言。
- **暂不阻断理由**：误提示会误导排查，但本次对照未见旧实例复活、重复切换、越区写入或丢稿，回收保护和显式重试仍有效。若出现这些状态或数据问题，重新列为阻断项。本项只追加跟踪记录，未改生产代码、旧接口或常规测试；非文档输入 `7d1e69206496a6de` 和两锁均未变。

<a id="s5"></a>
## S-5｜修订版正式回归与封板判定

**2026-12-22：正式回归未通过，暂不建议冻结一期内部基线。** `verify-j46WM4` 共 22 步，17 过、1 败、4 未执行。第 18 步 Chromium 的 [Z68 桌面布局](../../tests/browser/chat-content.spec.ts#L964-L971)首败 1 项。`complete=false`、`locksUnchanged=true`、退出 1。未获得同一轮 22/22 通过的回执；[旧版 Z77](phase1-final-recheck-implementation.md#z77)、专项及诊断结果均不补计。

### 输入和专项复核

- 按[复审第五节](../phase1-signoff-recheck.md#五封板前的验证要求)和[本机非打包规程](../verification-ci.md#顺序)，在 macOS 27.2.1 arm64、Node 25.8.1、npm 11.11.0、Cargo 1.99.1、Playwright 1.61.1 下使用合成夹具、隔离临时根及本机回环。运行前后 1421 端口可用，空间 46,661 → 49,414 MiB。先执行 `npm run verify -- --plan`，预览摘要 `22c3dc8862a9d72c`，六组 8 / 5 / 3 / 1 / 2 / 3 步均为 `not-run`，不计通过。
- `s5-HWLy9j/` 冻结修订版候选 625 项，内容清单摘要 `b26d14a998d07b30`，非 Markdown 510 项 `7d1e69206496a6de`。相对 `b7697b6` 原 622 项无移除，新增复审报告、本文和 S-1 的 `codes.rs`。正式执行前后逐文件差异 0，npm / Cargo 锁 `3feb13b0c0cbb662` / `6b32fe7cc6b77579` 与基线一致。以下 SHA-256 摘要均取前 16 位。
- [S-1](#s1) 原生相邻 150/150，50 次下载前或无图拒绝的 GET 与写入均为 0，4 组传输后竞争各 GET 2、写入 0。其后无 Rust 变动。[S-2](#s2) 两端各 100/100，此后仅新增重置测试；[S-3](#s3) 各 26/26，保留低代异常无新提示的限制。[S-4](#s4) 原生 20/20、页面 6/6，另有 4/8 组模拟复现误提示，**未修复**。原生新增 5 项、每引擎新增 11 项均已按身份核对，浏览器新增项均在重点筛选内。
- 同端复核 Z68、Z70 七语言 × 320 / 760 px × 浅深色，两宿主与两引擎的用户气泡、正文、展开工具共 672 组量测，横溢最大 0 px。原聊天和重置参照共 60 对裁图，57 对逐字节一致；另两对见 S-2，德文窄栏重置菜单差异限于左上边缘，焦点框、文字与按钮位置未变。另核对会话抽屉及长标题。以上为专项证据，不代表正式重点筛选全部通过。

### 同次六组回执

`npm run verify` 于 2026-12-22 02:55:26 至 03:33:33（UTC+8）执行，耗时 **2,287.563 s**，`verify-j46WM4/summary.json` 摘要 `eb619e3957677363`。进程正常返回非零退出码，无终止信号；未将会话中断通知当作测试失败原因。

| 组 | 同次执行结果（括号内为秒） |
| --- | --- |
| 1 发现与专项 · 8/8 过 | 预检 625 项（0.162）；Rust 库 863、应用 11、文档 0（24.864）；浏览器 49 文件、重点 21，每端全量列名 746、重点 567（1.270）。Z24、Z25、Z26 原生分别 2、6、3 过（8.878 / 4.532 / 2.365），Z27 验证器 17 过（2.560），浏览器 Z26 两端各首过 73（252.157）。 |
| 2 前端与协议 · 5/5 过 | 全局类型与聊天类型（2.712 / 1.168）、Node 27/27（0.566）、协议 Node 7/7 与 Rust 8/8（16.941）、Web 构建（3.581）。保留 Vite 分块体积告警，主 JS 779,928 字节。 |
| 3 静态检查 · 3/3 过 | rustfmt（0.775）、默认及 `lifecycle-probe` 全目标严格 Clippy（0.642 / 0.194）。 |
| 4 原生串行全量 · 1/1 过 | 844 过、0 败（651.448）：库 833 过、30 忽略，应用 11 过，文档 0，不计命中。含 [macOS 组外持管道](../../src-tauri/src/runtime/tests/closing/ownership.rs#L340-L427)。 |
| 5 浏览器 · 1 败、1 未执行 | 重点 2 workers（1,312.739），`command-failed`，1,133 过、1 败。按规程即停，3 workers 全量未运行。 |
| 6 许可、资源、文档 · 3 未执行 | `notices`、`web-resources`、`links-and-privacy` 均为 `not-run`。未用独立检查补齐。 |

| 筛选 | Chromium 首过 / 首败 | WebKit 首过 / 首败 | 每端跳过 / 重试 / 偶发 |
| --- | ---: | ---: | --- |
| Z26 | 73 / 0 | 73 / 0 | 0 / 0 / 0 |
| 重点 | 566 / 1 | 567 / 0 | 0 / 0 / 0 |
| 全量 | 未执行 | 未执行 | 未执行，不记零失败 |

### 首败定位、未测与回退

- [正式回执](../../tests/verify.mjs#L104-L134)只保留引擎、文件、入口行与失败状态。`chat-content.spec.ts:964` 是七种语言共用的声明，无法从中确定具体语言、主题或失败断言。针对该行按原输入、原判据、2 workers 诊断一次：`diagnosis` 摘要 `7e2acceba4204245`，两端各 7/7 首过（28.072 s），与 S-2 同身份的 [168 组量测](../../tests/browser/tickLinks.ts#L192-L243)逐项相同。12 对日文裁图中 11 对字节一致，另 1 对 Chromium 宽深工具区仅 32 个像素单通道相差至多 1 级，目检焦点、折行和间距不变。**未复现，根因未定**，不能认定为偶发或归因于 S-2。
- **独立复核**：受测版本 115 份 Markdown、4,437 个本地链接通过。两份新复审材料不在[自动当前材料名单](../../tests/verify-inventory.mjs#L155-L171)内，另对原件执行 `inspectBytes` 通过。Web 资源闭集 21 项，共享源、Web 与静态探针的 17 份资源和渲染模板逐字节一致，扫描器 `f383a4e27fb5da17`。编辑器诊断 0。正式回执后只补本文验收记录，不改判据或受测代码。补录后复核 115 份 Markdown、4,451 个本地链接，两份新材料的脱敏检查及内存拒绝对照均通过，S-1～S-4 原文摘要 `e27a4fa491507d5f` 未变。
- **未测**：本地 CLI 16、固定归档 6、联网更新 2、外部中控 4、平台与 CLI 组合 2 项均为默认忽略。未获独立 Go 中控授权，未启用[隔离夹具](../../tests/remote-owner/run.mjs#L8-L35)，未执行 `npm run test:cross` 或 [`controller_matrix`](../../src-tauri/src/runtime/tests/fifo/cross.rs#L79-L87)。Windows 原生与 WebView2、真实 CLI、原生 WebView、系统通知、真实账号和付费服务、生产中控、远程归属、干净克隆、签名、公证、安装、打包和发行均不在本轮结论内。
- **下一步**：保留首败，在可脱敏定位语言、宽度、主题和断言阶段的条件下查明布局失败。固定复现条件并验证针对性修正后，重新核对计划并从头执行正式入口。不得放宽断言、延长等待或反复运行取绿；只有同一修订版 22/22、`complete=true`、两锁与输入一致、退出 0 且专项仍成立，才重新评估冻结。
- **回退条件**：出现共享越权、拒绝后多余下载或写入、错误认领、字面量内起链、跨区误写、旧代复活、误清稿或自动重放，立即停用相关路径。保留版本、归属、原始提交、队列、报告、句柄及草稿。确认反例后仅撤回对应变更：S-1 同步核对行判定、图片预检及最终写端，S-2 同步核对续接与两处标题边界。S-3、S-4 无生产改动可回退。不得删锁、覆盖盘面、重发请求或开放生产中控。
