# 聊天执行与任务队列一致性验证

2026-12-18 初验 · [2026-12-19 再次复查](#review-1219) · [2026-12-19 提交写入复查](#review-1219b) · [实施方案](../chat-execution-task-flow-prepack-consistency-implementation.md) · [Z23 方案](../chat-execution-task-flow-prepack-consistency-followup-implementation.md) · 只在 ZoneCode 内执行，不打包。

| 本地任务 | 依赖 | 状态 | 范围 |
| --- | --- | --- | --- |
| Z20 | Z19 | completed | F43～F46 写入屏障、只读基线与恢复 |
| Z21 | Z20 | completed | F47～F49 核对清单、跨端竞争与换代 |
| Z22 | Z21 | completed | F50～F52 阶段一致性与联合验收 |

本地执行记录，不是扩展回执。当前会话没有 `create_llsccai_task_workflow` / `update_llsccai_task_workflow`，扩展未建流、未回写，已记入 `.LLSOAI/task_error.md`。下文状态只描述本地实施与验证。

macOS 27.2.1 / arm64；Rust、Cargo 1.99.1，Tauri 2.13.1；开发 Node 25.8.1、npm 11.11.0、TypeScript 5.9.3、Vite 8.4.2、Playwright 1.61.1。原生使用独立数据根、临时项目与受控管道子进程，固定 CLI 另用私有配置及回环服务；浏览器在本地打开工作区及真实聊天 iframe，使用合成 IPC。共享操作经原生本地入口验证，不是生产中控联调。各层和重叠筛选不能相加。临时日志以下省略 `tests/.data/chat-execution-task-flow/consistency-01/` 和 `.log`。

<a id="z20"></a>
## Z20｜故障写入与未确认终态

- 改前原生专项 10 项全红。F43 错误置故障、F44 重试代次仍为 1、F45 未确认即 `succeeded`、F46 单次目录同步返回错误。旧普通写未消费第二次目录故障，两个扩展用例首次止于注入器检查，未把它们计作业务断言。F48/F49 首次因下一项已运行返回 `ProjectBusy`，校正第一项与末项的拒绝类型后，分别命中清单缺失、证明代次 4 而原执行为 3。F50/F51 均为 `review` 而非 `paused`。
- 改前双引擎 24 项均未通过。F45 重挂显示成功；F47～F49 等待输入得到 0；F50 未送达证明列表；F52 两种终态路径等待 2.5 秒后仍 `review`。F51 先命中不覆盖用户草稿保护，测试显式清空草稿后双引擎同样复现 `review`。
- Z20 同锁核实、只读基线、关闭与历史入口、未派发后继单独暂停。保存与认领、写入确认分别计版；普通继续双失败恢复另写一次手动暂停，随后追加不派发。活动执行先确认用户写，后核实持有。改后专项及相邻回归 13/13，加入历史和 Z18 后 34/34，另测退出后编辑、指纹冲突及编辑归属 1/1。两批有重叠，不相加。双浏览器 Z15/Z18 对照 10/10；首次重挂因正确省略候选行导致断言要求元素存在而失败，改为实时检查正文、重挂检查成功行与最终按钮数均为 0，确认后成功及复制按钮各 1，复测 2/2。

[正式故障测试](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs) · [共享核对](../../src-tauri/src/runtime/tests/fifo/reports/consistency.rs) · [浏览器专项](../../tests/browser/consistency.spec.ts) · [阶段探针](../../tests/browser/chat-probe.spec.mjs)

| 问题 | 同一断言改后实测及对照 |
| --- | --- |
| F43 | `z20_resume_before_replace` 两次替换失败均为原始 `Io`，磁盘全等、无故障或恢复目标，两次重试不换代；明确重试才从 2 到 3 帧。认领和管道写入确认各 +1 版，故 `written` 时是 +2，不是两次认领。读取失败后改动同版本内容，拒绝覆盖；原文件恢复后重试只分类。`z09_explicit_resume_rename_boundary` 已发布认领转 `unknown`，帧不增。另测模型预检失败且暂停同步失败：没有认领，恢复只确认暂停。 |
| F44 | 普通、Legacy 旧执行各 1 个结果，未确认时看不到新成功或最终段；确认后后继整行不变，单独手动暂停。错误编辑者被拒，原编辑者分别取消、保存；显式继续前用户帧不增。篡改任务流、执行、队列、编辑者、重复提交记录时旧见证不消失、磁盘不改。 |
| F45 | `z20_unconfirmed_success_baseline` 无故障、一次目录失败、两次失败均为用户帧 4、结果 1、最终段 1；任务通知实测依次 1、1、0，双失败确认前无通知、确认后未补发。待确认时 `unknown`、恢复待处理，队列显示前一版，最终段为空，任务历史索引拒读。确认后历史 1 条、冷读成功。页面待确认无成功行、复制或输入权限，重挂保留草稿，确认后只显示一个复制入口，`change_queue` 0。 |
| F46 | 清除单次目录失败同锁补同步；双失败保留旧视图，关闭被拒，重复同步失败和同版 `displayBatch` 篡改不换代。恢复后只 +1 版，用户帧 1、结果/通知/共享报告 0，旧动作拒绝。`Pause/Resume/Begin/Save/Cancel/Remove/Detach` 分别覆盖替换前失败及双同步失败；普通 `Resume` 无主后继单独写保护暂停，故共 +2 版。 |

补测发现 `Begin` 已替换、尚待确认时切区会丢失编辑归属：`lease-red` 留在原页 2 通过、切离后确认前/后返回 4 失败，编辑框未恢复。同一窗口按项目、区域和队列暂存未确认租约，原生只返回 nonce 匹配的布尔值，复读还要匹配行及修订。`lease` 三种路径 6/6，操作严格为暂停、开始、取消，正常切区释放 2/2。无编辑者标识进聊天协议、无自动重做编辑。切区不承诺保存未提交的队列编辑框内容；输入区草稿单独保留。

另测先离页、后收到 `Begin` 不确定回包：`late-red` 4/4 失败，两个引擎均能看到“编辑中”却无编辑框和取消按钮。在另一区重试后才收到回包也会复现。`detach-red` 中，离页释放在替换前失败的 2 例同样无入口；错误编辑者、错误修订 4 例正确拒绝。现由[窗口宿主](../../src/bridge/layoutHost.ts)在发起编辑前保留原租约，按[桥接复读](../../src/bridge/execution.ts)核实本窗口、原队列、行与预期修订；迟到回包不能覆盖已确认的读取。正常离页仍释放；释放失败只读核对，不自动重发 `Detach`。`late-fix` 38/38（Z20 18、FIFO 16、附件 2、批次 2）。两种迟到路径均只写暂停、开始和用户取消各一次，释放失败路径仅多一次失败的离页释放。错身份/修订均无保存或取消入口，未替其他编辑者释放。

<a id="z21"></a>
## Z21｜跨端核对与换代

| 问题 | 改后验证 |
| --- | --- |
| F47 | 本地停止与外部继续竞争时，旧行为重读后输入仍为 0；现在输入和重挂各 1，外部变化 1，本地失败调用仅 1。另测保留对停止、停止对保留，按实际处置显示空队列或手动暂停。严格要求本地基准 V 的证明为 V+1，伪造 V+2 即使落在队列范围内也不放行。 |
| F48 | 两次共享核对间不读视图，决定 2 条、版本严格递增、兼容字段指向第二条；2 条 reviewed 结果、2 份独立报告、队列空、运行时就绪，冷读清单相同。报告不含决定字段。缺第一条、乱序、重复、非法数组、末尾不符、多余字段、错误代次/轮次均不采信；旧单条可验证、读时不改盘。 |
| F49 | 两次故障换代后分别做共享继续、停止，决定仍属各自原代次；浏览器回读原执行停用、另一端停止后输入恢复，未重放。另测原代次保留步骤后追加队尾、同代/换代的证明，不能把历史代次改成当前代次。Z19 的 8 种错误身份/版本/缺失 × 两引擎均为 4 读 + 1 手动读、重放 0；新核对、后继运行、独立故障、读失败及屏障各有独立对照。 |

[原生写入](../../src-tauri/src/runtime/queue.rs)在原提交行追加，4096 为上限；[原生验证](../../src-tauri/src/storage/recovery/history.rs)先查原序、唯一性、结果/尝试与原身份，再跨提交排序；[桥接](../../src/bridge/reviewEvidence.ts)按执行查证并校验队首和运行时。共享命令本身只提供核对停止/继续，不增加远端 `retryStep` 权限；跨页的保留竞争由本地原生操作和模拟 IPC 分层验证。旧格式中已被覆盖的决定不补造。代次比较仅在同一运行期内使用，冷启动以重新验证的持久化数据为准。

<a id="z22"></a>
## Z22｜阶段证据和联合验收

| 问题 | 改后验证 |
| --- | --- |
| F50 | 追加普通队尾，队列版本在决定上 +1，`keptSteps` 仍为第 2 轮，用户正文、修订、暂停阶段和冷读一致；新认领不再携带活动决定，清除优先。 |
| F51 | E2 保存、E3 丢失后两次保留，同一快照含第 2、3 轮证明；E2 持久修订 2,999,999、阶段暂停，E3 本地 3,000,003。移除 E2 的决定后原生保持 `review`。清除后修订 4,000,000，用户帧 3、结果/通知/报告/最终段 0。 |
| F52 | 静默终态和未提供持久阶段两条路径，点击后 2.5 秒内 `review → paused`，修订保持 2,000,003，`pending=false`，临时正文保留；重挂无临时正文。无倒计时、最终段或复制入口。单次保留只写 1 次，两次只写 2 次。 |

[共享阶段验证](../../packages/chat-ui/taskEvidence.js)在桥和渲染器同时生效。低修订只允许已验证的前缀和链接更新阶段，不替换本页正文。直接反例曾发现单条和清单冲突、队首无轮次时误接受，已改为拒绝；错代次、非前缀、零后缀、终态、迟到初始化也拒绝。以 `1..999998` 作为本地后缀，不采用原方案中互相矛盾的“同时为 0”条件。`phaseVersion` 在线上补丁仍须持久修订。两端共用[协议样例](../../packages/chat-protocol/samples.json)：事件 36、请求 16、拒绝 88、冲突 11，本轮新增两种合法事件及 12 个拒绝行。

### 页面、参照与截图

未改样式、布局或主题。参照同端已有项目故障行、关闭确认、队列核对行、恢复弹窗、聊天折叠区、待办及诊断行。两引擎实际点击、悬停、切换区域/主题、打开弹窗；窄屏诊断换行、队列长标题省略、长待办折行，核对操作分行可见；宽屏核对按钮并排。Tab/Shift+Tab（WebKit 结合 Alt）、Space、Enter、Esc、弹窗焦点返回、展开/折叠、搜索与复制、IME、输入焦点和选区分别在现有页面和探针中检查。合成名称/目录不是用户历史。截图用于检查显示，不以单帧侧栏状态替代运行时断言。

| 触发状态 | Chromium | WebKit | 观察 |
| --- | --- | --- | --- |
| F45 待确认 | [图](chat-execution-task-flow-prepack-consistency/chromium-f45-pending.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f45-pending.png) | 故障行可重试，原队首只读，无最终答案。 |
| F45 确认后 | [图](chat-execution-task-flow-prepack-consistency/chromium-f45-confirmed.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f45-confirmed.png) | 草稿仍在，复制入口 1。 |
| F47 不同决定 | [图](chat-execution-task-flow-prepack-consistency/chromium-f47.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f47.png) | 采用另一端的继续，不冒充本地停止。 |
| F48 竞争且两次核对 | [图](chat-execution-task-flow-prepack-consistency/chromium-f48.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f48.png) | 末次停止保留手动暂停，旧阻断解除。 |
| F49 换代后保留与尾追加 | [图](chat-execution-task-flow-prepack-consistency/chromium-f49.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f49.png) | 旧代正文仍在，新代不自启。 |
| F50 追加队尾 | [图](chat-execution-task-flow-prepack-consistency/chromium-f50.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f50.png) | 队首与聊天均暂停，后继仍等待。 |
| F51 第二次保留 | [图](chat-execution-task-flow-prepack-consistency/chromium-f51.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f51.png) | 保留当前正文，原生不补写缺失轮次。 |
| F52 静默终态 | [图](chat-execution-task-flow-prepack-consistency/chromium-f52.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f52.png) | 同页状态变暂停，临时段不带最终标记。 |
| F51 两次轮询后 | [图](chat-execution-task-flow-prepack-consistency/chromium-f51-stable.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f51-stable.png) | 侧栏空闲，聊天和队列均暂停，保存与临时正文并存。 |
| F52 两次轮询后 | [图](chat-execution-task-flow-prepack-consistency/chromium-f52-stable.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-f52-stable.png) | 暂停及本地修订不回退，无复制或倒计时。 |
| F46 迟到回包后 320 浅色 | [图](chat-execution-task-flow-prepack-consistency/chromium-lease.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-lease.png) | 已恢复的编辑行长文换行，保存与取消完整可见，悬停时选区 [1,4]、焦点保留，横溢 0 px，Esc 取消一次。 |
| 760 简中深色 | [图](chat-execution-task-flow-prepack-consistency/chromium-review-zh.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-review-zh.png) | 诊断一条、核对三项，保留草稿。 |
| 320 德语浅色 | [图](chat-execution-task-flow-prepack-consistency/chromium-review-de.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-review-de.png) | 长文案不挤出容器。 |
| 320 恢复弹窗 | [图](chat-execution-task-flow-prepack-consistency/chromium-paused-de.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-paused-de.png) | 按钮完整，Esc 返回原控件。 |
| 关闭待确认参照 | [图](chat-execution-task-flow-prepack-consistency/chromium-gate.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-gate.png) | 原失败提示、返回入口与焦点框。 |
| 长待办和工具结果参照 | [图](chat-execution-task-flow-prepack-consistency/chromium-summary.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-summary.png) | 三项工具状态和长文可辨；另测 [Chromium 强制高对比](chat-execution-task-flow-prepack-consistency/chromium-contrast.png)。 |

构建产物回环补测 `stable-visible`：立即截图时，侧栏可能还显示上次轮询的「运行中」或「待核对」。两引擎都在保留后等待至少两次空闲轮询，复查聊天仍暂停、原修订和草稿保留，重挂只余已保存正文。首个临时驱动 `stable` 在正文绘制前就发终态，收到 `3,000,002` 而非预设的 `3,000,003`，断言失败。按正式用例先等实时正文可见再送终态后两引擎均为 `3,000,003`。另用 `early-frame` 在同一帧连续送达增量和终态，两个引擎均复现 `3,000,002`，也都在 2.5 秒内暂停，原修订、临时片段及草稿保留，重挂无临时片段，两次保留各写一次。本地后缀由绘制次数和序列共同决定，不以固定后缀替代证明核验。

[性能断言](../../tests/browser/execution-process.spec.ts)和[核对/恢复交互](../../tests/browser/prepack.spec.ts)各按实际聊天宽度 320/760 × 浅/深 × 简中/繁中/英/日/韩/法/德，每引擎 28 组合。不是将每一种故障与 28 组合再做笛卡儿积。`desktop` 轮核对、恢复和压力矩阵横溢最大 0 px。55 行队列、1000 次增量、50 个工具；终态前每组字符 1000、工具 50、已完成 50、补丁 1、final=false。终态后每组补丁共 2、35,260 字节、final=true、时钟节点修改 1，原队列行稳定，额外读取/命令/版本/提交均 0，输入框保留焦点、草稿和 [1,3] 选区。Chromium 渲染 4～7 ms、观察 10～24 ms，WebKit 渲染 7～28 ms、观察 19～57 ms；只计模拟 IPC 的本地页面，不等同于原生 stdin。

### 固定 CLI、授权和报告

[固定清单](../../src-tauri/src/runtime/environment/packages.rs)与[原十项白名单](../chat-execution-task-flow-followup-implementation.md#checks)：`hashes`、`allowlist` 每项复核，十个名字分别对应一个默认忽略说明。开发机已有 CLI 加隔离缓存中的 Node/npm 归档，无下载或替换。`cli-final` 单线程、锁定离线、完整名 `--exact`、仅回环，**10/10**；未执行另外 20 个忽略项。帧顺序为 [用户、控制请求、控制应答]，按实际 flush 计，不用 HTTP 次数推算。

| 输入 | 版本、字节 | SHA-256 |
| --- | --- | --- |
| CLI | 2.1.141 · 207,076,896 | `31ac95bb19a33b1d0cddd3f3ff594bf8bfd2be5051cd2af7867109641cab705e` |
| Node | 22.22.0 · 49,923,798 | `5ed4db0fcf1eaf84d91ad12462631d73bf4576c1377e192d222e48026a902640` |
| npm | 10.9.4 · 2,714,849 | `4bfba8a0c823024d1926ec9d97a37a00eb60fd2adf44b3d34a686fc32e8f51e4` |

| [固定 CLI 用例](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs) | 实测 |
| --- | --- |
| `installed_three_step_projection` | 帧 [4,1,14]，HTTP 9、Read 1、合成建流 1、更新 3、提交 1、执行 4、版本 18。进度 0/1/2/3 对应累计结果 0/0/0/1，最终仅 3。重启握手 [0,1,6]，查询帧增量 [0,0,0]，额外 HTTP 0。合成建流不是当前扩展的回执。 |
| `installed_no_progress_budget` | 帧 [6,1,8]，HTTP 8、建流 1、更新 1、提交 1、执行 6、版本 22，重试 0/1/2/3，结果 0，额外帧及 HTTP 0。 |
| `installed_cc_paid_call_never_repeats` | 帧 [2,1,8]，模型 HTTP 4、合成图片 1、未知通知 1，待核对期间额外模型和图片请求 0，版本不增，结果 0。 |

其余 7 个精确测试名：`installed_conversation_handoff`、`installed_image_server`、`installed_workflow_and_compaction`、`installed_responses_cache`、`installed_relay_failures`、`installed_read_image`、`installed_toolbar`。不同轮次控制应答总数有差异，上表只取 `cli-final`，不把其他轮次拼接成一次运行。

`counts` 36/36：Z17 生成/编辑及权限组合 14 组，HTTP 14，A/B 授权消费 4/14，合成图片受理 18，帧合计 [14,14,90]；Z18 关闭不确定 4 组，HTTP 4，A/B 消费 0/4，图片受理 4，帧 [4,4,26]，迟到回调均未产生额外图片。共享核对单同步、双同步和同步后读失败共 4 组，每组帧 [1,1,0]，核对新增帧 0，结果/决定/报告/ACK 各 1，重复 ACK 拒绝，不增加版本。其他未接入的逐场景请求数、控制应答和系统通知投递数未测，不视作 0。

### 工具链、失败复测和边界

- `combined` 正式原生 18/18（Z20 11、Z21 4、Z22 3），`native-prior` 54/54（Z14～19 依次 4/5/6/15/21/3）。`native-all`：格式检查、默认与 `lifecycle-probe` 两套全目标 Clippy（`-D warnings`）通过。锁定、离线、单线程 Rust 库 358 通过、30 默认忽略，应用 6 通过，文档 0 项；忽略项只另选上述十项。库通过数包含本轮 18 项。
- 早期 `lease` 两引擎 50/50，含当时专项 44 和对照 6；追加编辑时序后 `focus-final` 54/54（Z20 18、Z21 22、Z22 14）。Z19 另有 32 个阶段组合。`gates-final` 类型检查、前端 19/19、协议 Node 与 Rust 筛选各 7/7、前端构建通过。Vite 仍提示压缩后分块大于 500 kB，未改阈值。第三方声明检查：69 个 npm 包、318 个 Rust crate、去重文本 222 及 Rust 库声明。
- 首次 `load_area` 多一个参数触发 Clippy 8/7，改为从已授权 webview 取受管运行时，未关闭 lint。部分早期外层脚本给 zsh 只读变量 `status` 赋值返回 1，日志实际显示 38/38、库 354/应用 6、CLI 10/10；正式结果采用改正包装脚本后独立复跑的退出码和日志。
- `z21` 首次 46 通过、2 失败，WebKit 项目/队列错身份等待“重新读取”超时；首次复测项目例仍有一次超时，后续 `phase`、`focus`、`lease` 和七文件组同断言均通过。早期超时未查明唯一原因，不把重跑当作从未出现。`group1` 309/310，繁中 WebKit 键盘事件派发超时、页面关闭；针对性复测及整组 `desktop` 310/310。`group2` 108/112，新探针向正常渲染通道发送了本应被协议拒绝的 `pending:true` 阶段补丁，四例出现 `INVALID_MESSAGE`；移到两端拒绝样例，并保留渲染层旧版本/非历史补丁反例，`history` 112/112。
- 首次三进程 `full` 621/622。WebKit [窄屏项目抽屉](../../tests/browser/projects.spec.ts)第 318 行在 Enter、下箭头后找不到改名菜单项，`toBeFocused()` 失败；截图中侧栏可见、操作菜单未显示。与[上轮相同记录](chat-execution-task-flow-prepack-recovery.md#z18)一致，无法据此确定原因。未修改项目菜单、超时或断言。`drawer-recheck` 原例 Chromium、WebKit 各 5/5；追加迟到回包用例前的 `full-recheck` 34 文件 622/622（各 311）。此结果不是最终增补后的分母。
- 初验 `combined-browser` 精确筛选 **56/56**（Z20 18、Z21 24、Z22 14）。含按两个引擎项目分别运行的 `Z21 dispositions` 直接判定测试，覆盖原任务未退休、原执行仍在、暂停缺失、错代次、恢复待处理、已认领的保留步骤、步骤错位及兼容字段矛盾；这两次不计作页面交互。`native-gate` 复跑格式、两套严格 Clippy 和原生 18/18 通过。
- 初验 `full-final` 三进程 **634/634**（34 个文件，Chromium、WebKit 各 317），无失败、跳过或自动重试。按用例名逐一比对 `full-recheck`，保留全部 622 项，新增 12 项。包含七文件组 310、六文件组 112 及本轮专项 56，不叠加。每引擎均命中 28 个不同的语言/主题/宽度组合，核对和性能组最大横溢均为 0 px。终态前后补丁 1/2、总字节 35,260，正文/工具/完成工具数 1000/50/50，终态前无最终标记，时钟节点修改 1，额外读取、命令、版本及提交均 0。Chromium 渲染 4～8 ms、观察 9～21 ms，WebKit 渲染 6～31 ms、观察 17～63 ms。
- `live-retry` 构建产物实测 6/6：两引擎不切区，F45 成功待确认、F49 换代后外部继续/停止均先让一次重试失败，输入仍关，成功标记、最终段、复制入口均无；第二次显式重试后分别确认成功或再核对原执行。每例用户提交 1、显式重试 2、本页队列写入 0，草稿保留。以上构建产物补测不并入 634。

<a id="review"></a>
### 追加复查｜写入冲突、漏收终态与证明一致性

本节记录初验后再次检查的结果。旧轮次保留用于对照，不把不同轮次的通过数相加。

| 场景 | 处理与验证 |
| --- | --- |
| Z20 继续认领遇到目录同步及回读失败 | [会话写入](../../src-tauri/src/storage/sessions.rs)在原写锁内校验整个前像；认领已替换时留下完整后像见证，不把错误转成成功。`z20_resume_claim_requires_exact_published_queue` 分别改同版队尾、放回前像，重试均不换代、不改盘、不清见证。恢复准确后像后仅转 `unknown`，用户帧仍为 1。 |
| Z20 已保留步骤后又编辑队尾 | [原生视图](../../src-tauri/src/storage/recovery.rs)用已确认基线的证明修正历史阶段，但不向待确认页面发证明。`z20_pending_tail_edit_keeps_confirmed_phase_private` 确认前队尾仍为等待，证明字段均空；确认前后聊天均暂停，用户帧 2。 |
| Z21 历史证明冒充当前决定、追加时接受坏清单 | [读取与追加](../../src-tauri/src/storage/recovery/history.rs)共用原提交行校验。`z21_rejects_inconsistent_keep_on_read_and_append` 在等待行残留认领修订时拒绝两种证明投影；旧决定代次错误时新核对被拒、文件逐字节不变，恢复后正常追加至 2 条。 |
| Z21 当前运行时、原执行与兼容字段 | [桥接校验](../../src/bridge/reviewEvidence.ts)区分空闲时残留的已完成执行与仍有归属的原执行。按原步骤进度及步骤标识校验保留，单条兼容字段必须指向清单中最新的有效处置。`Z21 dispositions` 覆盖三种已结束结果、错代次、未知结果、步骤错位与兼容字段落后。 |
| Z21 故障期已读到另一端决定 | `Z21 healthy retry` 验证故障期输入仍关；就绪后即使队列版本未再次增加也重新读证，原草稿保留，队列写入 0。 |
| Z21 终态与另一端核对落在两次轮询间 | [订阅恢复](../../src/bridge/execution.ts)先查原执行的处置，临时正文只在本页保留。`review-gap` 发现另一条路径：**本轮**已有持久回复、同轮队首为手动 `hold` 时，错误代次或缺失证明仍可通过普通检查点恢复输入，并非前一轮正常暂停。`review-proof-red` 10 通过、4 失败，两引擎均缺少重读入口。现禁止该回退；`review-proof-fix` 42/42，含有无持久正文 × 有效、缺失、错误代次及普通手动暂停对照。错误证据时保留待核对和草稿，补齐后只读恢复；两个物理轮次共 1 次提交、2 次订阅、0 次队列写入。反例是模拟 IPC 返回矛盾字段，不是原生生成了这种快照。 |
| Z22 已保存轮次同时是后续缺口的前驱 | [阶段判定](../../packages/chat-ui/taskEvidence.js)独立核实本轮与后继，允许同修订携带合法后继链接；错误执行、错代次、本轮冒充后继仍拒绝。`Z22 verifiedPhase` 与 `Z22 two proofs retain mounted body` 验证正文、修订、别名和非最终状态不变。 |

- `review-native`：格式和两套严格 Clippy 通过。单线程锁定离线 Rust 库 **361 通过、30 默认忽略**，应用 **6/6**，文档 0 项；库中 Z20、Z21、Z22 分别 13、5、3 项，新增 3 项均通过。
- `review-cli`：来源、大小和 SHA-256 与上表一致，原白名单 **10/10**。三步投影帧 [4,1,14]、HTTP 9、结果 1、版本 18，重启查询额外帧及 HTTP 0；无进展帧 [6,1,12]、HTTP 8、结果 0、版本 22；合成图片帧 [2,1,12]、受理 1、额外模型请求 0、未知通知 1。控制应答数按本次实测单列。
- `review-full`：新增健康重试和漏收终态后 638/638，逐项保留初验 634 项。此时还没有覆盖上述持久回复反例。`review-proof-web` 类型、前端 19/19、协议各 7/7、构建和第三方声明检查通过。

- `review-final`：补齐持久回复反例及普通暂停对照后，三进程 **650/650**（34 文件，Chromium 和 WebKit 各 325）。逐名核对保留 638 项，新增 12 项；Z20/Z21/Z22 为 18/40/14。每引擎 28 个不同的语言、主题、宽度组合，核对与性能页最大横溢 0 px；终态前 1000 字符、50 个工具全部完成、补丁 1、无最终标记；终态后补丁共 2，35,260 字节，时钟节点修改 1，额外读取、命令、版本和提交均为 0。Chromium 渲染 4～6 ms、观察 9～20 ms，WebKit 渲染 6～23 ms、观察 18～68 ms。

**补查队列状态。** `proof-ui` 在构建产物中复现：证据错误时输入已禁用，聊天显示“待核对”，但缓存队首仍显示“执行中”。`review-status-red` 对照两类入口后断言失败：预期“重新读取”，实际“重新连接”。现在依据最后一次是否确认同一执行仍在运行，复用[现有队列组件](../../packages/chat-ui/legacy/taskQueue.js)的两种状态；未新增控件、翻译或样式。

`review-status-ui` 在本机回环打开构建产物，对照 [Z09 断订阅和 Z12 终态待读取](../../tests/browser/execution-process.spec.ts)，两引擎共 8/8。实际聊天宽度 320 浅色、760 深色，悬停与聚焦按钮完整可见，长正文换行、队列长标题省略，最大横溢 0 px。缺失、错代次均无发送、停止、继续、最终段或复制能力；恢复有效证明后按 Enter 只读核验，转为暂停，焦点回队列折叠按钮，草稿不变；无页面错误或额外队列写入。以下为 320 px 截图。

| 同端参照与目标 | Chromium | WebKit | 实际显示 |
| --- | --- | --- | --- |
| Z09 已确认仍在运行 | [图](chat-execution-task-flow-prepack-consistency/chromium-proof-reference.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-proof-reference.png) | 执行中、重新连接。 |
| Z12 已收终态、回读失败 | [图](chat-execution-task-flow-prepack-consistency/chromium-proof-reload.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-proof-reload.png) | 状态待读取、重新读取。 |
| Z21 漏收终态、证明错代次 | [图](chat-execution-task-flow-prepack-consistency/chromium-proof-wrong.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-proof-wrong.png) | 聊天待核对，队列与 Z12 相同，不误报执行中。 |
| Z21 证明恢复后按 Enter | [图](chat-execution-task-flow-prepack-consistency/chromium-proof-recovered.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-proof-recovered.png) | 聊天与队列均暂停，用户可另行选择继续。 |

**12 月 18 日复跑。** `review-status-focus` 86/86（每引擎 43；Z09 4、Z12 10、Z20～22 共 72），`review-status-full` 三进程 **650/650**（34 文件，两引擎各 325），无跳过、失败或自动重试。专项已包含在全量中。每引擎 28 组核对及性能矩阵横溢最大 0 px，补丁、字节数、正文、工具、时钟和额外操作计数与 `review-final` 一致；Chromium 渲染 3～7 ms、观察 9～21 ms，WebKit 渲染 6～12 ms、观察 17～43 ms。`review-status-web` 类型、前端 19/19、协议 Node 和 Rust 各 7/7、构建及第三方声明通过，仍有 Vite 分块大小提示。最后两次修改仅涉及前端和浏览器用例，原生及 CLI 使用本次复查的 `review-native` 和 `review-cli`。

<a id="review-1219"></a>
### 2026-12-19 再次复查｜重启、读写交错与连续缺口

本节日志在 `tests/.data/chat-execution-task-flow/review-z22-5Oo3Fw0a/`，下文省略 `.log`。沿用上表隔离范围；浏览器 IPC 反例和原生临时文件故障分别验证。`red-native` 5 项均失败，`red-web` 在 Chromium 的 5 项均失败。修复后组合 `native-combined` 117 通过、3 默认忽略，`expanded-web` 双引擎 236/236。以下含后续追加的反例，以本节末尾全量复跑为准。

| 问题 | 修改及验证 |
| --- | --- |
| 成功报告在写入尚未确认时可读 | [报告读取](../../src-tauri/src/storage/recovery.rs)与聊天视图使用同一确认基线。`z20_report_reader_excludes_unconfirmed_success` 注入两次目录同步失败，物理队列有 1 条，读接口 0 条且无唤醒；显式确认后唤醒并只返回原执行 1 条。未启用真实远端派发。 |
| 新核对决定写入后不可读、轮次倒序仍被接受 | [提交](../../src-tauri/src/runtime/queue.rs)前校验候选决定与变更后的队列。[读取](../../src-tauri/src/storage/recovery/history.rs)和[桥接](../../src/bridge/reviewEvidence.ts)同时要求同一提交内的版本、物理轮次均递增，停止或继续核对只能在末尾。`z21_inconsistent_new_keep_does_not_retire_claim` 篡改轮次或锚点时文件不变；`z22_two_kept_steps` 颠倒执行后重排版本也被拒绝。 |
| 冷启动代次回退、换代重挂失去持有 | [冷启动](../../src-tauri/src/runtime/mod.rs)仅用唯一匹配的未知认领确定代次下限。`z21_cold_start_preserves_the_previous_claim_generation` 中新代大于 18，决定仍属于 18。页面没有活动执行时，也按队首原代次恢复持有；缺证明保持只读，证明恢复后可显式重读，不重发决定。 |
| 静默终态遇换代、旧工作流误解锁 | [执行桥](../../src/bridge/execution.ts)在释放匹配的旧订阅前保留未决正文。`Z21 lost terminal` 从执行中进入待核对，核对后暂停，原文本和草稿保留。`z21_legacy_review_is_distinct_from_a_manual_checkpoint` 对照无 `flowStatus` 的两种暂停；由原生核对修正的行带 `reviewedAttempt`，不能替代决定证明。 |
| 历史与打开视图阶段不一致、两次轮询间漏掉后继核对 | 两个原生读取入口共用 `project_kept`；`z22_history_and_open_view_agree_on_saved_keep` 验证同一快照消息一致、最终段为空。页面原为 `betweenSteps` 时，后继的合法保留链接可直接将前驱改为暂停；无证明、错代次或错执行不接受，正文与修订不变。 |
| 首轮和后续轮次均未保存时，队列暂停而聊天仍待核对 | 首轮无持久前驱，不能等待不存在的历史补丁。补测 `double-gap-before` 发现只处理首轮仍不够：前两轮都丢失时，原页与切区后第二次保留均停在 `review`。`gap-red` 首轮对照 2 通过、连续缺口 4 失败。现由[共享验证](../../packages/chat-ui/taskEvidence.js)要求从锚点到当前轮次的完整证明、严格有序的可见执行及末轮匹配，仅改变已挂载的非最终阶段。`gap-green` 构建产物 6/6；`gap-fixed` 32/32，含缺首轮、中间轮、末轮、冲突、旧版本及最终段反例。原生 `z22_first_two_replies_missing_before_plan_creation` 两次写入故障均无助手历史，用户帧 2、结果 0；页面仅 1 次提交、2 次订阅、2 次保留和 1 次用户继续，重挂不补造正文。 |

**并发与失败复测。**

- `focus-native` 和 `final-native` 先后有 3 次 `UnsafePath`，均指向 [FIFO 等待器](../../src-tauri/src/runtime/tests/fifo.rs)读取队列。单独复测通过，但[新增并发测试](../../src-tauri/src/storage/tests/atomic_saves.rs)确认同区另一句柄可在写锁释放前读到旧版本 1（`reader-red` 预期等待，实际 `Ok(Ok(1))`）。[物理队列读取](../../src-tauri/src/storage/sessions.rs)现与替换操作共用区域锁，已持锁的入口不重复加锁。不同区域独立，物理恢复仍读磁盘新版本，展示仍读已确认基线。`reader-fix` 4/4，`reader-stress` 同组 10 轮共 40/40。没有放宽路径或链接检查；未捕获当时的文件元数据，不能断言三次错误都由该并发窗口造成。
- `full-native` 首次库 365 通过、2 失败、30 默认忽略；`cut-red` 单跑 `after_claim` / `after_write` 都在重启后重用旧代请求时返回 `StaleRevision`。保留生产代次校验，[断点测试](../../src-tauri/src/runtime/tests/checkpoints.rs)改为同时要求旧代被拒、新代按原提交身份查重只能返回原代回执，磁盘版本和用户帧不增。`cut-and-gap` 8/8。

**页面验收。** 参照 Z19 队列核对与恢复弹窗、Z12 状态待读取；`visual` 10/10，Chromium、WebKit 的 320/760 px 核对与重读参照横溢 0 px。最终构建 `gap-green` 在 320 px 浅色实际悬停、Enter 保留、Space 折叠、Enter 展开，长正文换行，队列长标题省略，横溢 0 px。未改样式或布局。下列截图来自最终构建，后两行是默认桌面宽度；重挂只显示本次挂载中仍在内存的文本，不等同于保存了回复。

| 状态 | Chromium | WebKit | 实际显示 |
| --- | --- | --- | --- |
| 首轮保留 | [图](chat-execution-task-flow-prepack-consistency/chromium-leading-single.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-leading-single.png) | 聊天和队列均暂停，折叠按钮焦点可见，草稿保留。 |
| 连续两轮，原页 | [图](chat-execution-task-flow-prepack-consistency/chromium-leading-double.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-leading-double.png) | 两段临时正文同一行，未转为最终答案。 |
| 两轮间切区 | [图](chat-execution-task-flow-prepack-consistency/chromium-leading-remount.png) | [图](chat-execution-task-flow-prepack-consistency/webkit-leading-remount.png) | 只有第二轮临时正文，状态暂停；再次切区后两轮均无助手行。 |

**复跑结果。** `confirmed-native` 格式、默认及 `lifecycle-probe` 两套严格 Clippy 通过；锁定离线、单线程库 **368 通过，30 默认忽略**，应用 **6/6**，文档 0 项。包含 Z20/Z21/Z22 各 14/8/5 项和独立存储读锁测试，逐名保留上次 361＋6 项。`confirmed-web-gates` 类型、前端 19/19、协议两端各 7/7、构建和声明检查通过（69/318/222）；仍有 500 kB 分块提示。

`verified-cli`：按原清单复核三项来源、大小及 SHA-256，核对十项忽略说明后仅跑精确白名单，**10/10**。三步帧 [4,1,14]、HTTP 9、Read 1、更新 3、结果 1、版本 18，重启查询额外帧和 HTTP 0；无进展帧 [6,1,8]、HTTP 8、重试 0/1/2/3、结果 0、版本 22；合成图片帧 [2,1,12]、请求 1、额外模型请求 0、未知通知 1。其后原生只增改测试，未改运行代码。

`confirmed-browser`：三进程 **666/666**，34 个文件，Chromium、WebKit 各 333，无跳过和自动重试。逐名核实保留 12 月 18 日的 650 项；本次 `full-browser` 660 项后新增连续缺口和证明反例 6 项。Z20/Z21/Z22 分别 18/46/24 项，含按引擎运行的直接判定测试，不全是页面用例。每引擎 28 组核对和性能矩阵，横溢最大 0 px；终态前补丁 1、1000 字符、50 个工具全部完成、无最终标记；终态后补丁共 2、35,260 字节、时钟变更 1、额外读取/命令/版本/提交均 0。Chromium 渲染 4～8 ms、观察 9～23 ms；WebKit 渲染 6～13 ms、观察 19～34 ms。

构建产物 `production-check` 86/86（每引擎 43，含一致性套件及 Z09、Z12、Z19 对照）；`production-repeat` 选取重挂、静默换代、旧工作流及两种连续缺口场景，三轮共 30/30。`leading-subsets` 是直接判定补测：1～8 轮所有包含末轮的可见别名子集 × 三种修订后缀，765 个合法组合接受，14,583 个缺证、超出当前代次或非核对阶段的组合拒绝。以上不与全量相加。

<a id="review-1219b"></a>
### 2026-12-19 提交写入复查｜入队、认领与未受理命令

本节日志在 `tests/.data/chat-execution-task-flow/review-z23-Q8m2Vx41/`。只改 Rust 运行时与原生测试，前端、协议样例和样式未改；未重跑浏览器全量。改前临时探针 `z23_probe_submit_uncertain`（已删除）在临时目录真实故障下复现三项：

- F53：首条消息追加时目录同步在替换后失败，`submit_text` 返回 `DurabilityUncertain`；磁盘已为 `v2` 且含等待项，但 `queue_pending=false`，`startup.view` 已把未确认条目显示为确认队列；运行时仍 `Idle`、无故障、`queue_version` 停在旧值，`retry` 不恢复。
- F54：追加已确认后认领写入目录同步失败（`Fault::DirectoryAfterSave`），磁盘残留 `dispatching/claimed` 认领，运行时只置 `execution_ready=false`，无故障与恢复目标，`retry` 不换代。
- F55：直接命令（`/cost`）合并认领写入目录同步失败，磁盘残留认领，运行时无故障/待恢复记录且 `queue_version` 未推进。

修复：

- [提交入队](../../src-tauri/src/runtime/submission.rs)改用 `commit_user`（`Publication::Barrier`）：替换后同步失败由既有 Barrier 分支登记见证、`pending_queue`、`recovery_pending` 与 `Failure::Preparation`；`view_snapshot` 展示上一确认基线（`queuePending=true`）。
- 追加已确认后不再调用无目标 `advance`；由 `Recovery::from_queue` + `advance_successor` 认领，失败保留 `flow_recovery` 与故障：替换前失败重试后置手动暂停，替换后失败重试后经 `restore_hold` / `settle_head("unknown")` 转为待核对。无目标 `advance` 仅保留在测试构建。
- [直接命令认领](../../src-tauri/src/runtime/queue.rs)使用 Barrier，并在进程内登记 `pending_claim`；`recover_pending_queue` 先 `confirm_queue` 校验见证，再把精确匹配的未受理 `dispatching/claimed` 行结算为 `unknown` 待核对，不派发。

| 问题 | 改后实测及对照 |
| --- | --- |
| F53 | `z23_submit_enqueue_barrier`：双目录同步失败返回 `DurabilityUncertain`；`queue_pending=true`、视图 `queuePending=true` 且 `items=0`、版本为旧值；运行时 `Failure::Preparation` + `recovery_pending`；同版篡改被拒且文件不变；重试后仅 `v+1` 并置 `manual` 暂停、1 个 waiting、无结果/报告/用户帧。`z23_submit_single_directory_failure_confirms_in_place`：单次目录失败同锁补同步成功，原提交继续并只发送 1 帧。 |
| F54 | `z23_submit_claim_failure_recovers` 覆盖替换前（`ReplaceAfterSave`）与替换后（`DirectoryAfterSave`）：两者均进入 `Failure::Preparation` 与 `recovery_pending`，重试换代后分别得到 `manual` 暂停（可显式继续并写入 1 帧）与 `unknown` 待核对（可核对清空），失败与恢复期间用户帧为 0。 |
| F55 | `z23_command_claim_barrier`：双目录同步失败后 `queue_pending=true`、视图保持旧队列、磁盘认领存在而 `pending_claim` 已登记；同版篡改重试被拒且不改盘；恢复自身结算写入再遇双同步失败时物理队列前进一版并保留后像见证，下一次重试确认同一后像继续换代；确认后该认领转为 `unknown` 并暂停，核对后队列清空，用户帧始终为 0。 |

**复跑结果。** `regression.log`：`z23_` 4、`z20_` 14、`z21_` 8、`z22_` 5、`z15_resume_after_claim`、`z09_explicit_resume_rename_boundary`、`batch_admission_before_and_after_last_settlement`、`z18_shared_review_ack` 均通过。`native.log` 全量库 **372 通过、30 默认忽略**，应用 **6/6**，文档 0 项（逐名保留此前 368＋6 项并新增 4 项）。`fmt.log` 0，`clippy.log` 默认与 `lifecycle-probe` 严格 Clippy 均 0。`web-gates.log` 类型 0、前端 19/19、协议 Node 7/7 与 Rust 7/7、构建 0（仍有 500 kB 分块提示）、第三方声明 69/318/222。本轮未改前端、协议样例、布局/样式，未重跑浏览器全量（前轮 666/666 保留）；未归档新截图（沿用 47 张）。

**已知限制。** 内部普通写入（`written` 阶段、步骤检查点推进、图片认领、报告 ACK）按原方案保持 Ordinary；远程报告 ACK 默认关闭且本轮不启用，`confirm_report` 在替换后同步失败时仍只返回错误、不保留见证，列为后续远程路径待办。其余未测范围同前。

### 联合回归索引

| 组合 | 实际触发与证据 |
| --- | --- |
| F43 × F46 | `z20_resume_failure_then_clear_with_draft`：替换失败后直接清除遇双同步失败；确认后队列仅 +1，草稿及修订不变，用户帧 1，结果和通知 0。 |
| F44 × F45 | `z20_editing_successor`：结算未确认时检查基线与后继，重试后编辑仍可操作。 |
| F45 × F46 | 成功待确认期间立即暂停被拒，故此时不可能再消费第二个写入故障；先确认成功，再单独注入暂停双失败，暂停只 +1 版。 |
| F47 × F48 | `raceTwice`：本地停止仅 1 次，外部两次，按完整列表中第一次证明释放；`wrongVersion` 反例拒绝。 |
| F49 × F50 | `z21_kept_after_generation_and_tail` 和 `generationTail`：换代后用旧代保留证据，尾追加后 2 个等待项、暂停，页面额外队列写 0。 |
| F51 × F52 | `two`：重挂后继续，E3 仅本地，保留后两轮均有证据、原修订不变；切区只剩保存的 E1/E2。另测 `z22_two_keeps_then_clear`。 |

按[原 R01～R20](../chat-execution-task-flow-implementation.md#z07)及[上轮索引](chat-execution-task-flow-prepack-recovery.md#z19)核对本轮命中名称，不复用上轮的通过数：

- R01～06：直接回答和用量、父子请求、折叠与复制、单一失败、静默时钟。原生 `request_trace` 8、`terminal_tests` 5、`fifo::timing` 4，浏览器 `execution-process` 96。
- R07～12：批次编号、损坏附件、认领/已写断点、丢通知及三步投影。`fifo::batch` 4、`queue-batch` 2、`fifo` 浏览器 16、`z09_gap_claimed/written`、原生 `fifo::reports` 8 和固定 CLI。
- R13～16：无进展预算、关闭和手动继续、授权/图片受理、缺图和切区。`budget_wrong_id_tail_and_manual_resume`、`closing` 浏览器 34、`image_mcp` 原生 24 和上表回环。
- R17～20：历史、重挂、输入法及选区、共享 ACK、协议兼容和坏数据。`storage::task_history` 4、`task-history` 10、`composer` 6、`chat-probe` 70、`batch_bad_display_only`、协议两端。

| 历史组合 | 本轮实际核对的用例与结果 |
| --- | --- |
| F01 × F05 · F02 × F07 | `z08_close_before_result`、`z08_review_notifies_once`、`z10_early_callback_and_reused_id`：关窗不重复通知，早到或重用标识不借用授权。 |
| F03 × F04 · F08 × F09 · F10 × F11 | `Z10 missed watch and lost ticket`、`z10_compaction_edit_interruption_and_gap`、`z10_clear_keeps_todos_and_reset_discards_them`、`Z10 desktop`：丢订阅不重发，丢票据可清除；压缩中断保留实际负载，清除不误删独立待办。 |
| F12 × F13 × F14 · F15 × F16 | `z11_parent_child_collision`、`z11_real_admission_then_lost_cancel`、`z13_checkpoint_and_both_cancel_writes_fail`：冲突不转发，受理后不重发，双区原检查点可恢复。 |
| F16 × F17 × F18 · F17 × F19 × F20 · F19 × F21 | `z12_checkpoint_read_twice`、`z12_waiting_*` 3 项、`Z12 missed checkpoint` 8 项、`Z13 verified checkpoint` 4 项、`z13_clear_lost_append_and_restore_todos`：后继只认原执行，旧补丁不反转，坏待办仅凭有效结果重建。 |
| F22 × F23 × F24 · F24 × F25 · F26 × F27 | `z16_ambiguous_paid_callback_and_close_at_child_tail`、`z16_close_permission_and_cancel_sync`、`z16_double_write_review_then_claim_cut`：拒绝歧义图片和过期许可，后继认领故障不重写原结果。 |
| F26 × F28 × F31 · F29 × F30 × F31 · F29 × F32 | `z15_resume_after_claim`、`Z15 decision evidence` 8 项、`Z16 E1 handoff` 8 项、`z16_middle_gap_move_and_standalone_rebuild`、`Z16 reviewed gap`：回包丢失不解除其他持有；中间缺口清除保留已保存正文，独立待办重建不重复增版。 |
| F33 × F37 · F34 × F37 · F34 × F35 | `z18_uncertain_close_then_same_request_callback`、`z18_uncertain_gate_then_eof_and_hold_retry`、`z18_cancel_before_stop_then_review_after_failed_exit`：授权和图片数见上；关窗后 EOF、退出失败两组帧均为 [1,1,0]，结果分别 0、1，重放 0。 |
| F35 × F36 × F38 · F39 × F40 · F41 × F42 | `z18_review_barriers`、`z18_recovered_pause_has_its_own_barrier`、`z18_shared_review_ack`、`Z19 external decision`、`z19_two_reviewed_gaps_and_cold_clear`、`Z19 F39 x F40`、`z17_mixed_after_malformed_and_restored_summary`：决定和暂停各自确认，连续缺口可核对、冷读清除，独立待办实时/冷读均为成功、失败、成功。 |

### 验收范围与回退

**本地功能验收通过，仅进入内部试用包候选复核。** F43～F55、R01～R20、此前 16＋6 组、12 月 19 日两轮复查的 6 组及提交写入复查的 3 项在上述范围内通过。修复后未观察到未确认即成功、误解除其他执行、重复消费或派发、跨会话串写、丢失输入区草稿。最终结果见[12 月 19 日复查](#review-1219)与[提交写入复查](#review-1219b)，以 `confirmed-native`、`verified-cli`、`confirmed-web-gates`、`confirmed-browser`、`production-check`、`gap-green` 以及 `review-z23-Q8m2Vx41` 的 `native.log`、`clippy.log`、`web-gates.log` 为准。归档 47 张截图，均由报告引用。前述 WebKit 偶发超时仍需关注，不能据复测通过宣称已定位或修复。扩展建流与回写不可用，不计为功能测试通过项。

**本轮不打包。** 后续须另获明确授权，按 [DISTRIBUTION.md](../../DISTRIBUTION.md) 复核候选源码、锁文件、第三方声明、工具链、版本、架构与签名配置，再决定是否执行试用包构建。

**未测与限制。** 未运行白名单外 20 个默认忽略项、生产共享服务或中控派发、真实用户历史、真实计费、突然断电、系统读屏器、其他操作系统或架构、其他 CLI、签名、公证、安装与升级。强制高对比仅查 Chromium。进程内见证不能替代断电持久性证明；未单独接入的计数均为未测。跨端证据由原生共享命令与浏览器模拟 IPC 分层取得。未替换扩展、未启用远程服务、未打包、推送或发布。

**回退。** 如发现误解锁、重复执行、提前成功或阶段反转，停止候选放行，暂停受影响队列并撤销未消费授权和未认领票据。停用可疑的自动解除或阶段补丁，保留只读人工核对和显式恢复入口；不能用未确认的磁盘新内容代替已确认基线。保留写入见证、决定清单、关闭令牌、认领、尝试、提交、报告、历史、草稿和待办计数，不覆盖较新记录，不删坏文件、不批量补签、不重放。

