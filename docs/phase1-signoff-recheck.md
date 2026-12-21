# ZoneCode 一期封板前复审报告（Z70～Z77）

> **复审日期**：2026-12-22 · **复核版本**：`b7697b6` · [实施方案](./phase1-final-recheck-implementation.md) · [分项与联合验收](./verification/phase1-final-recheck-implementation.md)
>
> **复核结论**：封板前修 **S-1** 的并发错误码和 **S-2** 的两处字面量误起链。**S-4** 是真实的会话切换误提示，建议单独修；**S-3** 暂不要求改生产代码。S-2 中远处右括号的歧义不单独判错。以下是修复取舍，不是修复完成回执。

| 编号 | 标记 | 判定依据 |
| --- | --- | --- |
| [S-1](#s1) | **必修 · 协议回归** | 同一可共享行、修订号正确，仅编辑者不同，普通保存和图片预检返回不同错误码。原拒绝有效，需修分类，不增加权限。 |
| [S-2](#s2) | **必修 · 两处误起链**；远处 `)` **暂不改** | 字面示例内部网址可点，违反 Z70 的明确约束。仅凭右括号距离不能区分独立正文和真实跨界目标。 |
| [S-3](#s3) | **非阻断 · 暂不改生产代码** | 畸形低代回包可导致提示缺失，但正常原生成功路径不产生该回包，未见错误状态被采纳。 |
| [S-4](#s4) | **建议修 · 独立跟进** | 会话选择已提交后，退出撤销或回收超时仍可能被解释成“有未结束的任务”。不能只替换通用文案。 |

---

## 一、本地验证覆盖边界

以下两条为**原复审的运行记录**，与本次补充复核分开计。

- **原复审实测通过**：
  - `npm run typecheck`、`npm run typecheck:chat`、`npm test`（27/27）、`node --test tests/verify.test.mjs`（17/17）、`npm run build`（主包 `779.92 kB`）、`python3 -I scripts/notices.py --check`（69 npm / 318 Rust / 222 份声明）；
  - `cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings`（含 `--features lifecycle-probe`）；
  - Rust 非回环定向单测：`z75_binding_part_and_final_are_separate_checks`、`z73_native_all_cuts_and_independent_receiver`、`z73_summary_recheck_shares_the_native_boundary`、`z76_ordinary_read_can_overtake_the_replacement_poll`、`z72_reset_command_maps_the_stage_not_the_storage_code`、`runtime::tests::reservations`（8/8）。
- **原复审未运行**：需本机回环 TCP 的 Rust 集成测试、依赖 macOS Keychain 的测试、Playwright 双引擎回归及 Windows 原生编译与单测。

**本次补充复核**：非 Markdown 输入摘要 `75816c9097704cf8` 与 [Z77 末轮](./verification/phase1-final-recheck-implementation.md#z77)一致。原仓库定向 Rust 6/6；另在隔离副本用合成队列对照错误码，生产实现未改。Chromium、WebKit 实测本地共享渲染器和桌面模拟 IPC。未跑外部 Go 中控、真实 WebView 或新一轮全量 `npm run verify`。下文区分原生观察、模拟回包和源码推断。

---

## 二、已有对照，本轮无需重开

- **`P1-2`（[Z71](./verification/phase1-final-recheck-implementation.md#z71) / [Z72](./verification/phase1-final-recheck-implementation.md#z72)）**：交接后复核预留身份并读取已确认偏好；重置按提交阶段反馈，不再从最终存储错误猜测是否落盘。S-3 是异常回包兜底，S-4 是另一条会话选择命令，不推翻已验证的重置结果。
- **`P1-3`（[Z73](./verification/phase1-final-recheck-implementation.md#z73)）**：原生 Messages 支持 LF / CRLF，拒绝消费范围内的单独 CR 和 EOF 悬空 CR。普通流止于完整终态；专用压缩才等待实体结束并整段复核。无需让普通流也等待 EOF。
- **`P1-4`（[Z74](./verification/phase1-final-recheck-implementation.md#z74)）**：无目标故障槽结束等待；有效预留、原槽回滚和异会话分别核对。已有认领、通知和不重投对照，无新反例。
- **`P1-5`（[Z70](./verification/phase1-final-recheck-implementation.md#z70) / [Z75](./verification/phase1-final-recheck-implementation.md#z75)）**：右单引号前导已覆盖。无定位 `.done` 不能仅凭总文本相同改绑到另一消息；未发现支持放宽的契约，保留分项核验及 `reasoning_text` 类型限制。
- **`P1-6①`（[Z76 前端](./verification/phase1-final-recheck-implementation.md#z76)）**：已测追平、同版去重、提前正向回执、缺版本人工重读及重挂。S-1 只涉及共享写操作的拒绝原因，不要求改桌面查证逻辑。

---

## 三、封板前必须修复

<a id="s1"></a>
### S-1【必修】有效共享行的并发冲突被误报为目标变更

**成立，但不是所有拒绝都映射错误。** [行查找](../src-tauri/src/runtime/shared.rs#L961-L978)先匹配条目和修订号；找不到仍为 `StaleRevision`。找到行后，[`row_actions`](../src-tauri/src/runtime/shared/controls.rs#L38-L71)仅返回允许与否，写端把 `!allowed` 统一转成 `InvalidReference`。这才是[错误码](../src-tauri/src/runtime/shared.rs#L361-L373)丢失并发冲突语义的位置。

| 隔离样本 | 当前实测 | 判定 |
| --- | --- | --- |
| A 开始编辑后，B 用当前修订 2 保存或取消 | 普通登记请求和原生直调均为 `QUEUE_TARGET_CHANGED`；相同编辑者冲突的[图片保存预检](../src-tauri/src/runtime/shared/images.rs#L354-L384)为 `QUEUE_CONFLICT` | **修**。B 不拥有锁，不等于目标换了。与[跨端保存断言](../src-tauri/src/runtime/tests/fifo/cross.rs#L259-L275)不符。 |
| A 正常保存，再以旧修订 2 保存 | 首次成功，修订变为 3；旧请求返回 `QUEUE_CONFLICT` | **不改**。已正确区分过期修订。 |
| 有效共享行已运行，修订仍为 1，此时开始编辑或移除 | 两者均为 `QUEUE_TARGET_CHANGED` | **修**。同一目标已被认领，应按状态冲突拒绝。`dispatching` 另补写前闸门，不计入实测。 |

上述失败请求的队列指纹、版本、结果、待报与管道计数均未变。问题是错误码，不是越权写入。**不要把所有拒绝反向改成冲突**：[私有行](../src-tauri/src/runtime/tests/fifo/cross.rs#L283-L297)、无效归属和损坏证据不得获得权限；编辑、取消、保存、移除仍按各自前置条件判断。`taskFlow` 标志单独禁止移除，不能据此认定真实并发或放开移除。

- **判定顺序【采纳，限于已匹配行】**：保留原条目、请求修订不匹配的 `QUEUE_CONFLICT`。匹配后先核验共享归属、行修订、唯一回执与[认领证据](../src-tauri/src/runtime/submission.rs#L158-L225)，不能因私有行恰好在运行或编辑就报并发冲突。有效共享行已认领、编辑锁属于另一端，或动作与当前合法状态不兼容，才按 `StaleRevision` / `QUEUE_CONFLICT` 拒绝。不要把合法 `active` 与证据损坏混为一类。
- **正文校验【不作为统一前置条件】**：隔离实测，索引有效、已编辑但原正文不可共享时，`Begin`、`Save` 返回 `QUEUE_TARGET_CHANGED`，`Remove` 和持锁者 `Cancel` 仍成功。保留[按动作区分的判定](../src-tauri/src/runtime/shared/controls.rs#L57-L70)，否则会阻止删除问题行或释放编辑锁。新提交的替换正文是否合法，仍由[保存校验](../src-tauri/src/runtime/shared/images.rs#L189-L217)处理。
- **图片保存【需要核对同一拒绝原因】**：合成行移除共享域后，[图片预检](../src-tauri/src/runtime/shared/images.rs#L354-L384)返回 `QUEUE_CONFLICT`，普通保存返回 `QUEUE_TARGET_CHANGED`；仅改坏提交索引的域时，预检放行而普通保存拒绝。建议对同一目标的归属失效与编辑锁冲突分别核对错误码，另测拒绝时是否发起 GET。本次只直接调用预检，未实测下载；[传输后写入复核](../src-tauri/src/remote/registration/operations/photos.rs#L150-L194)不能省略。
- **`taskFlow` 禁删【保留拒绝，不当作正常并发】**：[共享提交](../src-tauri/src/runtime/shared.rs#L870-L885)固定 `workflow: false`，且[入队层](../src-tauri/src/runtime/submission.rs#L545-L551)不接纳共享工作流。[仅注入标记的样本](../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency.rs#L181-L203)实测 `Remove` 返回 `QUEUE_TARGET_CHANGED`、写入 0。可固定这一防御性断言，不据此把所有禁止操作改成 `QUEUE_CONFLICT`。

**验收**：在[默认 Z76 用例](../src-tauri/src/remote/registration/tests/waits/receipts/logical/consistency.rs#L49-L69)补精确返回码，保留拒绝零写入、合法编辑者可保存及私有行拒绝断言。`controller_matrix` 的断言与观察值冲突，但本次没有执行该外部集成用例，不能写成已跑失败。

<a id="s2"></a>
### S-2【必修两处，暂缓一处】纯文本反引号保护范围

**把误起链和漏识别分开判定。** [Z70 验收约定](./phase1-final-recheck-implementation.md#L44-L53)同时要求示例内动作 0、独立网址可点、真实跨界目标受到保护。以下三例均为 `markdown=false`。Chromium、WebKit 的用户气泡原文均未变，实际锚点一致；未点击或外发网址。

| 场景 | 实测与判定 |
| --- | --- |
| ① 文件示例后是另一对反引号，第二段内含 `[`、`)` 和网址 | **必修**。[续接判断](../packages/chat-ui/legacy/markdownLinks.js#L113-L123)在第二段内部截断第一段，保护区间 `[0,19)` 与 `[16,47)` 重叠。[行内消费](../packages/chat-ui/legacy/main.js#L3390-L3428)跳过第二段起点，结果内部链接 1、外部 0；应为 0、1。 |
| ② 首段标题未闭合，第二段以引号与右括号开头 | **必修**。[标题探测](../packages/chat-ui/legacy/markdownLinks.js#L33-L41)从[首段文件示例](../packages/chat-ui/legacy/markdownLinks.js#L81-L95)越过另一段的起始反引号。内部链接 1、外部 1；应为 0、1。 |
| ③ 首段文件示例后有普通文字、中间网址和远处 `)` | **现象成立，暂不按距离改规则**。中间链接 0、末尾 1。相同结构也能表示尚未结束的真实目标，现有[跨界样本](../tests/browser/tickExamples.ts#L23-L58)明确要求保护其中网址。未约定能区分两者的语法前，不宜靠空格、字数或距离决定。 |

最小复现输入：前三条对应上表，第四条从[续接入口](../packages/chat-ui/legacy/markdownLinks.js#L115-L123)探测标题，第五条在两段之间再插入完整字面量。第四、五条均属②的变体。Chromium、WebKit 下分别用桌面和非队列模式复核，两条均出现内部链接 1、外部链接 1；应为内部 0、外部 1。另测标题跨过中间完整字面量、在其后正常结束，两处入口均只出现外部链接 1，必须保留。

```text
`[a](docs/a.md` `[) https://inside.invalid/one` https://outside.invalid/end
`[a](docs/a.md "open` `") https://inside.invalid/two` https://outside.invalid/end
`[a](docs/a.md` prose https://middle.invalid/m more ) https://outside.invalid/end
`[a](docs/a.md` "open `") https://inside.invalid/three` https://outside.invalid/end
literal `[a](docs/a.md "open` `foo` `") https://inside.invalid/seven` https://outside.invalid/end
```

**不采纳原报告的两条一刀切规则。** 在内存中分别替换扫描条件，复用[原 82 行](../tests/browser/tickExamples.ts#L4-L84)观察真实 DOM。两个引擎结果相同：

- 给续接判断加 `!span`：①恢复，旧 82 行的锚点主机序列不变，但②仍失败。可作为①的候选修正，不是完整方案。
- `titleClose` 凡遇反引号就拒绝：②恢复，却使旧样本 **4 行**新增内部链接。合法标题本来就可能跨过第一段闭合符。
- 在 `!span` 基础上要求续接字符紧贴闭合反引号：③的中间网址出现，却使旧样本 **6 行**新增内部链接。不能为消除漏识别而破坏原保护范围。

**验收**：仅阻止前一示例在另一段独立、完整的字面量内部结束；[首段标题探测](../packages/chat-ui/legacy/markdownLinks.js#L88-L95)与[续接标题探测](../packages/chat-ui/legacy/markdownLinks.js#L115-L123)两处 `titleClose` 入口须共用同一边界判定（允许跨过首段自身闭合符及中间完整字面量，但禁止结束点落在另一段完整反引号对内部）；保留真实跨界标题、嵌套括号及未闭合目标。两宿主、两引擎逐项核对内外链接数、实际 `href`、文字与文件动作，并复验 Z68、Z70 旧矩阵和长行计数。当前证据只证明出现了可点击节点，不代表发生网络泄露。

---

## 四、非阻断项的取舍

<a id="s3"></a>
### S-3【暂不改生产代码】低代畸形重置回包没有提示

**现象可复现，正常成功路径不可达。** [历史菜单](../src/shell/HistoryActions.tsx#L85-L111)先过滤低于最新代的回包。两个引擎用模拟 IPC 固定请求代与当前代为 9，只改变回执代：0、8 保持原提示；9 提示“重置未确认”；11 走成功分支。每组只请求一次重置，无额外写操作，草稿、附件及历史保留。

**不列为必修的原因**：[原生重置](../src-tauri/src/runtime/context.rs#L110-L160)先核对旧代，再分配递增的新代。未发现正常成功回包能返回 0 或比请求更低的代；真正的迟到回包又必须静默，不能覆盖新代提示。当前风险限于异常 IPC 的反馈缺失，不是旧代被接纳。建议先补低代与[新轮询先到](../tests/browser/reset-context.spec.ts#L179-L193)的成对用例。若后续补齐 [Z72 的异常兜底](./phase1-final-recheck-implementation.md#L80-L82)，仅在仍是原挂载和原请求代时提示未确认，不删除迟到保护，不自动重置。

<a id="s4"></a>
### S-4【建议单独修】会话已切换，却提示仍有任务

**真实可达，不只是措辞偏好。** [会话索引发布](../src-tauri/src/storage/conversations.rs#L266-L283)先于[旧进程回收和新代发布](../src-tauri/src/runtime/mod.rs#L674-L716)。已确认发布后若交接被撤销或回收超时，[切换入口](../src-tauri/src/runtime/conversations.rs#L32-L39)仍将 `None` 转为 `ProjectBusy`，[桌面命令](../src-tauri/src/workspace/execution.rs#L116-L139)再把它解释成“还有未结束的任务”。

- 原生[退出撤销](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L149-L187)与 [macOS 持管道超时](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L308-L366)均通过，断言恰好确认了 `ProjectBusy` 与会话已换可以同时成立。另验[提交前目录失败](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L368-L397)仍保留原会话；[启动失败但成功发布故障槽](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L171-L210)返回带 `failure` 的状态，不能与未发布混为一谈。
- 两引擎用模拟 IPC 先切换，随后返回现有忙提示。[会话抽屉](../src/shell/ConversationControls.tsx#L73-L108)仍提示处理队列，而轮询已显示新历史；每端切换 1 次。此为页面对照，不是原生端到端实测。

**建议修，但不阻塞本轮**：错误会误导用户排查队列，值得修；已有交接保护和显式重试仍有效，未观察到旧实例复活、重复切换或丢稿。会话选择与上下文重置的提交点不同，不应直接套用 `ResetError` 或替换所有 `ProjectBusy` 文案。仅在索引已确认切换且对应新实例确实尚未就绪时提示“会话已切换，新实例尚未就绪”；目录待确认、实际队列忙和提交前拒绝分别处理。先重读当前会话，不自动再切一次。

**旧断言【核对，不要求一律改写】**：建议参照[重置的兼容映射](../src-tauri/src/runtime/context.rs#L26-L52)，在能区分提交阶段的原生入口保留结果，供桌面命令映射；若旧 `change_area` 仍返回原存储错误，则保留 [desktop.rs](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop.rs#L149-L187) 与 [retries.rs](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L308-L366) 的 `ProjectBusy` 兼容断言，另测桌面阶段和提示。只有明确变更旧接口契约才同步调整相关断言。已复验[重试成功先于旧命令返回](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets/desktop/retries.rs#L139-L165)：旧命令仍返回 `ProjectBusy`，但新代已就绪，不能再用迟到错误覆盖当前状态。

---

## 五、封板前的验证要求

1. 先固定 S-1 的精确错误码，以及 S-2 两类误起链的四条反例（第 1、2、4、5 条），再做最小修正。另补两条标题跨过中间完整字面量后正常闭合的正例。第 3 条只作歧义对照，不要求中间网址起链；S-3 暂不改生产行为，S-4 单独跟踪。
2. S-1 的默认原生回归不能只断言 `.is_err()`。[`controller_matrix`](../src-tauri/src/runtime/tests/fifo/cross.rs#L79-L87) 默认忽略；只有取得独立授权并具备[隔离 Go 中控夹具](../tests/remote-owner/run.mjs#L8-L35)后，才用 `npm run test:cross` 验证跨端链路。缺少条件时单列未测，不把默认 Cargo 筛选或 `verify` 当作该项通过。
3. 修复后按[非打包规程](./verification-ci.md#顺序)核对计划，再执行一次完整 `npm run verify`。旧回执 `verify-6apNQu` 的 22/22 仍是原版本实测，不覆盖新增反例。以修订版的同次完整回执、两锁和专项结果决定是否建议冻结内部基线；不据此开放生产中控或宣称发行验收通过。