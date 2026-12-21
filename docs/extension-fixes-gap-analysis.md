# 扩展侧差异与复查修补二次核验报告（含新发现问题）

> **更新日期**：2026-12-20 · **文档范围**：
> 1. **扩展侧差异（`E-1`～`E-10`）**：`claude-code-config-helper-new` 自 `3.2.123`（提交 `af8de5e`，即 ZoneCode 聊天层提取基线）起至 `3.2.155`（含提交 `276330f`、`f2ae301` 及当前工作树）的非远程修复核查；已排除远程办公、VS Code 扩展专有逻辑及二期浏览器工具。
> 2. **复查修补二次核验（`N-1`～`N-13`）**：针对 [project-evaluation-recheck.md](./project-evaluation-recheck.md)（`R-H1`～`R-L5`）最新一轮修补进行的源码级独立核验与新缺陷排查。

> **审阅批注 · 2026-12-20**　下表保留原报告的分组和计数，**不是已复现的缺陷数**。第一节和 3.3 节的标题、问题描述与修复建议保留原判断供对照；「异议」指出与源码或实测不符的结论或不宜采纳的建议，「限定」说明成立条件或缺失证据。未标注不代表已做端到端验证。
>
> [验证范围](#review-tests) · [复查项总览](#review-matrix) · [排期异议](#review-order)
>
> **影响排期的判断**：保留 N-1 的在线恢复风险，N-3 单列为组长异常退出场景；不要把 E-2 重复立项，也不要按 N-7 原建议放宽过期请求的成功条件。N-9 是 Windows 待验证风险。原定优先级与核验后的建议见文末。
>
> **版本边界**：本次只读比对扩展 `af8de5e`（3.2.123）和 `f2bfef6`（3.2.155）及本地工作树。[提取基线](../packages/chat-ui/README.md#L7)固定的是 `media/chat`，不是扩展全部中继代码。E-2、E-7 在该基线前已存在，属于横向对照，不是这段版本区间新增的修复。

| 原报告分类 | 数量 | 原判断摘要（异议见对应条目） |
| --- | ---: | --- |
| **复查修补新发现 / 残留高危（`N-1`～`N-3`）** | 3 | 图像直投目录同步卡死队列、单请求超时误踢整条注册连接、`setsid` 子进程持 `stdout` 致槽位假死 |
| **复查修补新发现 / 残留中危（`N-4`～`N-10`）** | 7 | 任务流暂停跨代锁死、中毒退出与 1200ms 退场预算错配、中毒后退出死锁与读接口未封口、远程停止漏检终态、`shared_read`/`photo_check` 绕过校验、Windows 测试缺 `SystemRoot`、Markdown 链接新回归与 CJK 边界不对称 |
| **复查修补新发现 / 残留低危（`N-11`～`N-13`）** | 3 | 关闭确认期 CLI 崩溃丢弃 `advance_on_cancel`、远程停止 `try_lock()` 偶发误判、缓存说明弹窗全页 `applyI18n()` 覆盖动态文案 |
| **扩展侧高优先级待补（`E-1`～`E-4`）** | 4 | 直接影响 Prompt Cache 命中率、专用压缩安全性与中/日文输入体验 |
| **扩展侧中优先级待补（`E-5`～`E-8`）** | 4 | 影响长回合思考展示、未决任务续跑体验、第三方网关 SSE 兼容与队列查看体验 |
| **扩展侧低优先级 / 按需评估（`E-9`～`E-10`）** | 2 | 涉及提示词干预与调试落盘，需结合 ZoneCode 现有隐私与纯净上下文原则取舍 |
| **扩展侧已有等价实现或架构不适用** | 11 | 逐项核实无需重复开发 |

---

## 一、ZoneCode 尚未补上的扩展侧修复

### 🔴 高优先级（P0）

#### E-1. OpenAI Responses 指令布局未改用 `developer` 前缀，且中段 `system` 搬移破坏缓存（扩展 `3.2.143` / `3.2.150` / `3.2.151` / `3.2.152`）
- **扩展侧修复**：
  - 在 `src/relay/converters/responsesInstructionLayout.ts`（`arrangeResponsesPrefix`）与 `anthropicToOpenAIResponses.ts` 中，对所有模型的常规 Responses 对话（无论是否开启 Explicit Prompt Cache），在转换历史前将非空顶层指令放入 `input[0]` 作为 `role: "developer"` 消息，顶层 `instructions` 统一置为短固定文本 `"Follow the developer instructions."`；
  - 对历史消息中的 `role: "system"`（如中途工具增补 `tool_addition`、环境提醒等）**原位保留在各自时间顺序中并映射为 `role: "developer"`**，不往前追加到顶层前缀，避免中途提醒击穿整条 Prompt Cache；
  - 专用压缩、标题生成等内部请求通过 `preserveInstructionLayout: true` 保留原 `instructions` 布局。
- **ZoneCode 现状（缺失）**：
  - [runtime/relay.rs](../src-tauri/src/runtime/relay.rs#L234-L266) 的 `normalize_system` 会把 `messages` 里所有 `role == "system"` 全部抽离并**追加到顶层 `body["system"]` 末尾**，导致中段出现系统提醒时直接改写前缀；
  - [providers/cli.rs](../src-tauri/src/providers/cli.rs#L73-L89) 与 [L366-L369](../src-tauri/src/providers/cli.rs#L366-L369) 在 `Protocol::V1Response` 下：非透传模式把整段 system 放在顶层 `body["instructions"]`，透传模式则输出 `role: "system"`，尚未实现 `developer` 前缀与历史 `system` 原位 `developer` 映射。
- **建议补齐**：在 `providers/cli.rs` 为常规 Responses 请求（非 `Compaction`）实现与扩展一致的 `developer` 前缀布局，并避免 `relay.rs` 把中段 `system` 提醒合并到顶层前缀中。

> **限定 E-1｜布局差异成立，不能直接删除归一化。** 扩展 `anthropicToOpenAIResponses.ts:131–148` 还排除原生网页搜索。ZoneCode 在[请求归属核对前](../src-tauri/src/runtime/relay.rs#L270-L309)就已归一化；[准入检查](../src-tauri/src/providers/cli.rs#L211-L222)要求末条为用户消息，[转换器](../src-tauri/src/providers/cli.rs#L90-L101)只接受用户和助手角色。仅跳过归一化会使部分请求被拒。应分开处理归属校验与上游排列，保留原始顺序供符合条件的 Responses 转换，并验证末尾系统提醒、工具结果和其他协议不受影响。前缀变化本身不能证明实际缓存损失。[Z49 离线对照](verification/extension-fixes-gap-implementation.md#z49)确认中段提醒会改变现有前缀；候选可保留提醒前的历史，但改动了[显式缓存约定](verification/model-settings.md#L28-L29)，仅在测试内比较，不切换生产布局。

---

#### E-2. 未归一化 CLI 注入的易变计费头 `x-anthropic-billing-header` 中的 `cch=...`（扩展 `src/relay/taskRequestInjection.ts`）
- **扩展侧修复**：
  - `taskRequestInjection.ts` 识别位于 `system[0]`、所有 `cache_control` 断点之前的 `x-anthropic-billing-header: cc_version=...; cch=<易变短哈希>;`，将每轮变化的 `cch=` 归一化为固定占位符 `stable`（保留完整 header 结构）。
  - 因前缀缓存要求从首字节逐字节一致，该修复避免了每轮请求约 29K system 前缀持续失效并反复触发 `cache_creation`。
- **ZoneCode 现状（缺失）**：
  - [providers/cli.rs](../src-tauri/src/providers/cli.rs#L315-L398) 原样转发 `source["system"]`，全仓无 `x-anthropic-billing-header` / `cch=` 归一化处理。
- **原建议**：在转发前针对 `cch=` 做定界归一化。

> **异议 E-2｜已有替代实现，不认定为 P0 缺失。** [私有 CLI 启动器](../src-tauri/src/runtime/launch.rs#L208-L216)设了 `CLAUDE_CODE_ATTRIBUTION_HEADER=0`，从源头关闭该段，而不是中继改写。[M3.4 回环复验](verification/m3-4.md#L5-L9)记录 CLI 2.1.141 两轮前缀一致；[回归断言](../src-tauri/src/runtime/tests/streaming.rs#L456-L478)也核对了缓存提示。扩展的 `0abe18f` 早于提取基线；约 29K 是其特定场景，不是 ZoneCode 的测量。只有在受支持 CLI 上证实开关失效并定位到该字段后，才需要评估后备方案。[Z49](verification/extension-fixes-gap-implementation.md#z49)复核新建和恢复启动命令，合成标识在系统和历史用户文本中均不改写；本次未重跑真实 CLI。

---

#### E-3. 专用压缩缺少「摘要完整性校验」与「单会话防自动重试 / 结构化诊断」（扩展 `3.2.140` / `3.2.154`）
- **扩展侧修复**：
  - `src/relay/compactionFailure.ts`（`CompactionResponse`、`CompactionFailureGuard`）与 `src/relay/requestOutcome.ts`：
    1. 校验压缩响应既有上游合法完成标记（非 `incomplete`/`refusal`/`function_call`），又在**转换前后均检测到非空摘要正文**，防止空摘要或截断摘要以 HTTP 200 返回给 CLI 导致上下文损坏；
    2. 压缩失败后按会话阻断 CLI 自动重试，并记录结构化 `firstFailure`（原请求 ID、时间戳、协议、上游状态码、脱敏原因），明确区分「本地配置/校验错误」「连接失败」「上游 HTTP 错误」与「摘要不完整」；用户显式重试时仅清除当前会话的失败锁定。
- **ZoneCode 评审时现状（见 [Z48 复验](verification/extension-fixes-gap-implementation.md#z48)）**：
  - [providers/cli.rs](../src-tauri/src/providers/cli.rs#L449-L588) 的 `relay_checked` 原先对 `ModelRole::Compaction` 未单独校验“摘要正文非空 / 未含工具调用或拒绝”，原生 Anthropic 透传路径（[L485-L501](../src-tauri/src/providers/cli.rs#L485-L501)）直接分片转发给 CLI，且无按会话的 `CompactionFailureGuard` 与结构化失败分类诊断。
  - *（注：扩展 `3.2.153` 的“正文引用压缩指令误判压缩”问题，ZoneCode 因认领期绑定角色且 [cli.rs](../src-tauri/src/providers/cli.rs#L269) 已使用 `starts_with`，不受影响。）*
- **建议补齐**：为 `ModelRole::Compaction` 补齐“缓冲校验摘要非空且以合法文本回合结束再放行（或转为明确失败）”机制，并记录区分本地校验/网络/上游 HTTP/摘要不完整的结构化诊断。

> **限定 E-3｜缺少压缩专用的放行前校验，不是没有校验或防重。** [通用解码器](../src-tauri/src/providers/decode.rs#L592-L615)要求终止事件，拒绝无正文也无调用的结果；[原生中继](../src-tauri/src/providers/cli.rs#L485-L501)可提前转发普通文本，但会暂存工具和终止分片。[运行时结算](../src-tauri/src/runtime/process.rs#L726-L778)把没有压缩边界的成功回包改判为失败。仍应验证纯空白、工具型结果和校验前已送出的分片。另有[禁用自动重试](../src-tauri/src/runtime/launch.rs#L215-L221)、[消费本轮请求](../src-tauri/src/runtime/relay.rs#L278-L315)及[错误分类](../src-tauri/src/runtime/relay.rs#L430-L476)。这些不等于扩展的会话级首次失败记录，也不能据此断言已重复调用或损坏上下文。 [Z48](verification/extension-fixes-gap-implementation.md#z48) 已对绑定的压缩尝试增加[摘要校验与链接保护](../src-tauri/src/providers/cli/output.rs#L18-L60)，分类只保留在原执行流内，不增加跨请求失败锁。

---

#### E-4. Mac 输入法回车护栏 `installImeEnterGuard` 仍为旧版逻辑（扩展最新工作树 `media/chat/main.js`）
- **扩展侧修复**：
  - 扩展新版 `media/chat/main.js` 重写了 `installImeEnterGuard`：监听 `compositionstart`、`compositionend`、`blur`、`pointerdown`，仅在 Mac 上 `compositionend` 后 1 秒内且方向键**未引起光标位移**（`selectionStart`/`selectionEnd` 未变）时，才把紧随其后的回车判为输入法候选词确认，同时补上 `event.defaultPrevented` 与 `!event.repeat` 守卫。
- **ZoneCode 现状（缺失）**：
  - 评审时 [packages/chat-ui/legacy/main.js](../packages/chat-ui/legacy/main.js#L2478-L2522) 仍是旧版 `arrowPressed` 开关：用户在输入框里按方向键移动光标修改文字后直接按回车，**第一次回车会被错误吞掉无法发送**，且无 `event.repeat` 防重复触发。见 [Z44 复验](verification/extension-fixes-gap-implementation.md#z44)。
- **建议补齐**：同步扩展新版 `installImeEnterGuard` 实现（并注意结合 `navigator.userAgentData?.platform` / `navigator.platform` 兼容判断），补双引擎方向键移光标后回车发送与 IME 选字回归测试。

> **限定 E-4｜实际触发条件是紧接方向键，不限 Mac。** Chromium、WebKit 的桌面队列模式都复现：左移光标后直接回车，提交 0 次且插入换行；左移后键入一个字符再回车，提交 1 次。旧逻辑没有阻止该次默认换行，其他普通按键会清除标记。扩展 `main.js:2226–2240` 分别检查“合成结束到方向键”和“方向键到回车”两个时间间隔。此处只验证键盘行为，未验证系统输入法候选窗。

---

### 🟠 中优先级（P1）

#### E-5. 长回合「可见思考过程」未按单次模型请求独立分组（扩展 `3.2.132`）
- **扩展侧修复**：
  - `media/chat/thinking.js` 新增 `disclosureKey(segment, replyId)`，优先按 `requestId` / `responseMessageId` / 块序号为单轮内的每次模型请求独立生成折叠面板（旧数据中间夹杂工具或正文时也自动拆分为新面板），思考内容留在各自请求位置而非全部堆在首个工具之上，且各自保持独立展开/折叠记忆。
- **ZoneCode 现状（缺失）**：
  - [packages/chat-ui/legacy/thinking.js](../packages/chat-ui/legacy/thinking.js#L34-L85) 仍停留在 `3.2.123` 版本，整条助手消息复用同一个 `key`，多步工具调用的思考会全部聚合堆叠到第一个锚点。
- **建议补齐**：同步 `thinking.js` 的按请求分组逻辑，并核对 `main.js` 传入的 `requestId`/`responseMessageId` 字段完整透传。

> **异议 E-5｜组件差异属实，桌面主路径的影响未证实。** [旧渲染器](../packages/chat-ui/legacy/main.js#L3553-L3567)确实按回复分组；但新认领通常带 `displayTurn`，此时[执行桥](../src/bridge/execution.ts#L964-L980)跳过 `thinking` 增量，使用的请求标识也是 `modelRequestId`。[任务投影](../src/bridge/taskProjection.ts#L18-L44)明确排除私有推理。应先定位实际可见的公开摘要或旧消息路径，不能为复用折叠面板而扩大采集、展示或持久化范围。

---

#### E-6. 桌面队列对未决 `unknown` 普通任务缺少「只发一次 `继续`」入口（扩展 `3.2.153`）
- **扩展侧修复**：
  - `media/chat/taskQueue.js` 与 `src/chatQueue/queue.ts`（`continueUnknown` / `reserveFollowUp`）为桌面队列中的未决任务新增 `queue/continueItem` 操作：**在原会话只发送一次 `继续`**，不重发原始长提示词和附件；执行前复核原会话与尝试身份，不干扰活跃代次或审批请求，保留手动暂停与既有失败回执。
- **ZoneCode 现状（缺失）**：
  - [packages/chat-ui/legacy/taskQueue.js](../packages/chat-ui/legacy/taskQueue.js#L401-L420) 对 `unknown` 普通任务只提供「跳过并继续（跑后续项）」与「停止并保持暂停」（`retryStep` 仅对任务流与自动压缩开放），想让未决普通任务在原会话接着做完时需先跳过再手动发“继续”。
- **建议补齐**：按 ZoneCode 既有的强身份绑定与 Barrier 规范，评估为普通 `unknown` 队首增加显式「继续当前任务（仅发一次 `继续`）」动作，严禁重放原文或附件。

> **限定 E-6｜这是新增操作，不是现有核对动作的别名。** [核对逻辑](../src-tauri/src/runtime/queue.rs#L431-L474)会移除原队首，选择继续还可能推进下一项。手动另发“继续”是新提交，不能保证仍接续原任务。若增加入口，应保留原未知结果，独立核对后续尝试的身份与副作用；不能把“不重发原文”当成“不重复执行”。

---

#### E-7. SSE 解析未剥离首行 UTF-8 BOM 前缀（扩展 `2c18428`）
- **扩展侧修复**：在解析上游 SSE 流时剥离首行可能存在的 UTF-8 BOM（`\uFEFF`），避免兼容网关带 BOM 输出时丢失第一帧事件。
- **ZoneCode 评审时现状（见 [Z47 复验](verification/extension-fixes-gap-implementation.md#z47)）**：
  - [原逐行处理](../src-tauri/src/providers/decode.rs#L542-L590)直接调用 `self.line.strip_prefix(b"data:")`，若首个 chunk 开头带 UTF-8 BOM（`0xEF 0xBB 0xBF`），首条 `data:` 行会被静默跳过。现由[流首判定](../src-tauri/src/providers/decode.rs#L509-L542)和[原生透传](../src-tauri/src/providers/cli.rs#L485-L501)共享去除一次流首 BOM 后的字节。
- **建议补齐**：在 `Decoder::feed` 处理首字节/首行前剥离可选 UTF-8 BOM，并加 1 条单元测试覆盖。

> **限定 E-7｜属于基线前的兼容性差异。** `2c18428` 对应扩展 3.2.89。当前解析器按行累积，受影响的是 BOM 直接紧邻首行 `data:`；如果首行是 `event:`，下一行 `data:` 不会因此被跳过。建议分别验证流首 BOM 跨分片、无 BOM 和正文内部 BOM，只忽略流首一次。

---

#### E-8. 队列面板默认展开，且「查看结果」在行内展开而非跳转任务历史弹窗（扩展 `3.2.126` / `3.2.137`）
- **扩展侧修复**：
  - `3.2.126`：任务队列默认以折叠态显示（`expanded = false`），折叠时仍保留控制按钮，减少对聊天正文高度的挤压；
  - `3.2.137`：点击已完成任务的「查看结果」直接打开**任务历史弹窗**并定位到该条结果（弹窗提供「全部任务」入口），不再把大段详情撑开在队列行内。
- **ZoneCode 现状（差异）**：
  - [packages/chat-ui/legacy/taskQueue.js](../packages/chat-ui/legacy/taskQueue.js#L3) 仍为 `expanded = true`，且 [L290-L335](../packages/chat-ui/legacy/taskQueue.js#L290-L335) 点击「查看」是在队列行内展开 `task-queue__detail`；[taskHistory.js](../packages/chat-ui/legacy/taskHistory.js) 尚未联动单条结果直达弹窗。
- **建议补齐**：若期望与扩展端保持一致的紧凑交互，可将「查看结果」改为唤起任务历史弹窗定位单条结果，并按需调整默认折叠行为（同步更新既有浏览器断言与截图基线）。

> **限定 E-8｜是呈现方式不同，不缺单条详情读取。** [桌面挂载](../packages/chat-ui/legacy/main.js#L6332-L6340)已经将历史组件传给队列；[查看按钮](../packages/chat-ui/legacy/taskQueue.js#L301-L316)按批次、条目和执行号调用 `history.detail`。差异在于详情显示在行内而非弹窗。当前还会[记住同批次的展开选择](../packages/chat-ui/legacy/taskQueue.js#L341-L346)，不能只改初始变量就认为默认折叠已生效。
>
> **补充对照**：无批次时扩展 `media/chat/taskQueue.js:291–295` 把当前执行或待核对项也计入未完成数；[ZoneCode](../packages/chat-ui/legacy/taskQueue.js#L349-L373)只统计等待和编辑项。有批次时两边都显示完成数与总数。是否统一应先确定要显示「等待数」还是「未完成数」。

---

### 🟢 低优先级 / 按需评估（P2）

#### E-9. 抑制重复 `ToolSearch` 的内置系统提示词规则（扩展 `3.2.128`）
- **扩展侧修复**：内置系统提示要求模型直接使用已加载工具、避免重复 `ToolSearch`、最多换一次查询词后切换替代方案或报告阻塞。
- **ZoneCode 现状与取舍**：ZoneCode 当前坚持不向原生 CLI 注入自定义系统提示词。建议先观察实际模型在 ZoneCode 中的工具检索表现，确有高频死循环检索再考虑轻量引入。

> **限定 E-9｜提示词是行为引导，不是调用次数限制。** 这里比较的是[启动参数](../src-tauri/src/runtime/launch.rs#L222-L247)和通用系统提示；[任务流续推文本](../src-tauri/src/runtime/task_mcp.rs#L118-L137)另有生成逻辑。未观察到重复检索的频次与代价前，不把缺少这段提示列为功能缺陷。

#### E-10. 本地脱敏上游请求快照存档（扩展 `3.2.129`～`3.2.131`）
- **扩展侧实现**：在受信任工作区自动保存 `.LLSOAI/chat/YYYY-MM-DD/<sessionID>/` 脱敏请求快照（含压缩前备份与图片），方便排查网关协议与缓存问题。
- **ZoneCode 现状与取舍**：ZoneCode 诊断链路坚持零消息正文落盘且不污染业务目录。**不建议默认开启**；若后续排查 Responses 缓存或第三方网关兼容性需要，可评估作为「默认关闭、手动开启、存放在 ZoneCode 私有目录」的调试选项。

> **限定 E-10｜过滤凭据不等于快照不含隐私。** 扩展 `src/relay/requestArchive.ts:87–108、143–180` 会保留嵌入图片，普通请求按日和会话覆盖最新一份，压缩另存备份。消息、代码和工具结果仍可能在内。ZoneCode 的[活动记录](../src-tauri/src/storage/activity.rs#L73-L86)与[会话历史](../src-tauri/src/storage/recovery/history.rs#L728-L741)是两类数据；「零正文」只适用于前者。排查前缀变化可先比较字段位置和相等性，不必保存原始请求。

---

## 二、已核对：ZoneCode 已有等价实现或架构不适用的扩展修复

以下 11 项为原报告的对照结论。**「无需照搬实现」与「已验证行为完全等价」不同**，尤其是文件锁、停止时机和历史恢复。

| 扩展版本 | 扩展修复内容 | ZoneCode 核实结果 |
| --- | --- | --- |
| `3.2.155` | 任务流完成后二次建流保持创建工具跨 `Read` 可用、失败不损旧工作流、停止不误杀其他会话 | **限定：工具选择不等于调用获准。** 独立 FIFO 行在未设置字符串 `stepPrompt` 且非自动压缩时[选择 `CREATE`](../src-tauri/src/runtime/task_mcp.rs#L414-L423)，仍须[核对本轮工具调用](../src-tauri/src/runtime/task_mcp.rs#L445-L490)并通过[提案校验](../src-tauri/src/runtime/task_mcp.rs#L261-L293)。这能说明旧计划不靠原位替换，不能单凭该分支证明跨 `Read` 二次创建和跨会话停止均已验证。 |
| `3.2.153` | 历史摘要引用压缩指令不再误判为新压缩请求 | **限定：相同的误判机制不适用。** [显式命令](../src-tauri/src/runtime/queue.rs#L1110-L1127)与[自动压缩阈值](../src-tauri/src/runtime/queue.rs#L1142-L1163)决定角色，不按历史正文全局匹配；[`starts_with`](../src-tauri/src/providers/cli.rs#L259-L276)只校验已绑定的压缩请求，不负责分类。 |
| `3.2.141` / `3.2.150` | 跨重启文件锁恢复（`ownedFileLock` / `lockHost`）与宿主退出自动释锁 | **异议：并非只有进程内锁。** ZoneCode 用 [`WriterLease`](../src-tauri/src/storage/mod.rs#L215-L248) 独占数据根，最后一个 `Store` 释放时解锁，有[双写者与重开对照](../src-tauri/src/storage/tests.rs#L209-L227)。无需照搬扩展的锁文件恢复机制；[冷启动](../src-tauri/src/storage/recovery.rs#L594-L606)调用 `hold_previous_work`，`hold_interrupted` 用于[关闭复核](../src-tauri/src/storage/closing.rs#L176-L182)。 |
| `3.2.141` | 并行停止释放挂起工具请求，旧轮迟到回复不阻塞下一轮 | **异议：清理与取消通知分两步。** [标记中断](../src-tauri/src/runtime/stream.rs#L1308-L1318)清除任务和图片授权；`cancel.send_replace(true)` 在[流结束](../src-tauri/src/runtime/stream.rs#L473-L505)时才触发。不能据前一步断言请求已即时取消。 |
| `3.2.139` | 新对话绑定 CLI 后重置修订号，首条回复立显 | **限定：已有身份隔离。** [重新载入](../packages/chat-ui/legacy/main.js#L6683-L6692)先区分项目和队列，[任务合并](../packages/chat-ui/legacy/main.js#L6494-L6512)再比对条目、锚点与修订号。避免跨队列比较旧修订，不等于已实测新会话首条回复的显示时机。 |
| `3.2.137` | 运行中任务显示模型最后输出本地时间 `HH:mm:ss` | **已具备**：见 [timing.rs](../src-tauri/src/runtime/timing.rs#L168-L177) 与 [taskQueue.js](../packages/chat-ui/legacy/taskQueue.js#L215-L225)。 |
| `3.2.136` / `3.2.137` / `3.2.152` | 移除常规中继、恢复与队列明文日志 | **限定：仅核实活动日志。** [记录结构](../src-tauri/src/storage/activity.rs#L13-L35)含时间、区域和枚举事件，不含消息正文；单凭这个结构不能断言所有生产输出均无明文。 |
| `3.2.135` | 失败不误显进度为最终答复、草稿与附件路径保护、未验证结果仅摘要 | **限定：未验证的详情不返回正文。** [最终答复](../src-tauri/src/storage/task_history/detail.rs#L277-L321)要求执行成功并命中最终片段；[读回](../src-tauri/src/storage/task_history.rs#L544-L587)可能返回无详情状态，[界面](../packages/chat-ui/legacy/taskHistory.js#L89-L103)显示对应提示，未必有可读摘要。草稿与附件另见[跨代提交验收](verification/project-evaluation-recheck.md#rh3)。 |
| `3.2.133` / `3.2.134` | 任务历史弹窗与有序展示中间回复 | **已具备**：见 [task_history.rs](../src-tauri/src/storage/task_history.rs)、[detail.rs](../src-tauri/src/storage/task_history/detail.rs) 与 [taskHistory.js](../packages/chat-ui/legacy/taskHistory.js)。 |
| `3.2.127` | 任务流续推带精确 `taskId` 与无进展预算 | **限定：3 次是自动重试数。** [续推提示](../src-tauri/src/runtime/task_mcp.rs#L135-L137)携带精确 ID；[预算测试](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs#L260-L302)覆盖首次尝试加 3 次重试，连续 4 次无进展才暂停，不是第 3 次无进展即暂停。 |
| `3.2.124` | 主机恢复后未确认工具标记中断 / 大历史流式处理 | **限定：只确认逐行解析。** [扫描](../src-tauri/src/storage/transcript.rs#L77-L97)是顺序读取；[历史重建](../src-tauri/src/storage/recovery/history.rs#L728-L741)仍累积并返回消息列表。不能等同于扩展从文件尾仅读最近记录，也不能由队列恢复推断每个未确认工具的展示状态。 |

---

## 三、`project-evaluation-recheck.md`（R-H1～R-L5）二次独立核验与新发现问题

<a id="review-tests"></a>
### 3.1 本地验证覆盖边界

- **原报告在其沙盒中的记录（并非全部通过）**：
  - `npm run typecheck`、`npm run typecheck:chat`（已覆盖 `packages/chat-ui/layout.js` 与 `taskEvidence.js`）、`npm test`（27/27）、`node --test tests/verify.test.mjs`（14/14）、`npm run build`（Vite 主包 `773.39 kB` 体积提示仍在）、`python3 -I scripts/notices.py --check`；
  - `cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings`（含 `--features lifecycle-probe`）；
  - Rust 非回环定向单测：`launch::suspended`（3/3）、`reservations`（8/8）、`successors`（14/14）、`submissions::`（22/22）、`poison`（11/12；其中 `rl3_poisoned_registry_hides_but_still_reaps_managed_tree` 因沙盒禁止本机回环 TCP 连接在 fixture 建连阶段中止）。
- **原沙盒未验证**：需回环的相关 Rust 集成用例、依赖 macOS Keychain 的 `isolated_secure_roundtrip`、Playwright 浏览器 E2E 和 Windows 原生编译及测试。

> **异议｜不能把沙盒受限写成项目从未实测。** `poison` 是名称筛选，匹配 12 项，其中 `::poison::` 模块 9 项；11 项通过、1 项夹具中止不能写成整组通过。`rm4_*` 并非 Windows 专用，本机发现 10 项。另一次 [R-L5 联合验收](verification/project-evaluation-recheck.md#rl5)保留了首轮 3 项浏览器失败；完整复跑 Rust 522 通过、30 忽略，双引擎各 464/464。该记录不证明以下新增场景已经覆盖。
>
> **本次审阅验证**：macOS 离线逐名复跑 12 项既有对照，12 通过、0 失败、0 忽略。包括图片认领中断、正常取消关闭、组外持管道、切代回收、关停超时、两项隔离退出、四项停止时限及任务流预算。另以合成输入检查 N-4 的判定函数，在 Chromium、WebKit 的真实聊天 iframe 上核对 E-4、N-10、N-13。首版模拟宿主未启用模型选择和队列快照，输入框等待超时；补齐后两引擎结果一致。未运行真实 CLI、付费服务、外部中控或 Windows 实机，未重跑全量。

<a id="review-matrix"></a>
### 3.2 原复查项（R-H1～R-L5）核验总览

> **归属更正**：表中「已闭环」仅指原问题的已核对路径。R-H1 未经 Windows 链接实测；R-L1 包括恢复按钮、工具字段和缓存弹窗，R-L2 对应释放守卫与局部类型检查。N-3 不能归因为 R-L5 引入，N-7 尚不能判作 R-M4 回归。

| 原编号 | 核验结论 | 说明 |
| --- | --- | --- |
| **R-H1** | ✅ 主体已闭环 | 已改为 `GetModuleHandleW(w!("ntdll.dll"))` + `GetProcAddress(s!("NtResumeProcess"))` 动态解析，符号与 `Cargo.toml` 特性已对齐 `windows-sys-0.61.2`（另见测试环境缺口 `N-9`） |
| **R-H2** | ✅ 已闭环 | `StartGuard` 覆盖 `ensure()`/`replace_slot()` 全路径异常与 unwind；维持 `registry -> slot` 锁序、保留毒标且不会二次 panic |
| **R-H3** | ⚠️ 判定缺口可复现 | `waitingPause()` 未覆盖任务流 `stopped` / `noProgress`，完整跨代锁死链未实测（见 **`N-4`**）。 |
| **R-H4** | ⚠️ 另有相邻路径 | 后继认领已加守卫；图片直投仍走 `Publication::Ordinary`（见 **`N-1`**），异常取消关闭可能丢失推进机会而非队列项（见 **`N-11`**）。 |
| **R-M1** | ✅ 已闭环 | `layout.js` 已前置校验文本节点、连通性、归属与偏移边界，并纳入 `tsconfig.chat.json` |
| **R-M2** | ⚠️ 有解析边界 | 行内代码示例可影响后续链接标签，裸网址的中日文标点边界不对称；未证实为此次修补引入（见 **`N-10`**）。 |
| **R-M3** | ✅ 已闭环 | `execution.ts` 已拆分不可逆会话失配（`live`）与可恢复传输阻断（`transport`），不再单向锁死重试 |
| **R-M4** | ⚠️ 需区分失效范围与授权时限 | N-2 存在边界分支，N-12 有保守拒绝；N-7 的触发链未成立，N-9 属 Windows 夹具风险，均不宜直接归为已证实的新回归。 |
| **R-M5** | ⚠️ 关联入口遗漏 | 桌面端 `submission_status`/`enqueue`/`final_receipt` 队首对齐与冲突校验已补齐；但远程 `shared_read` 与 `photo_check` 绕过 `disposition` 与 `queue_pending`（见 **`N-8`**） |
| **R-M6** | ⚠️ 等待边界待测 | `Relay::start` 已后移且退出会等待在途启动；毒锁唤醒可能提前结束等待，切代与关停预算重叠时可能超时，但不是必然超时（见 **`N-5`**）。 |
| **R-L1** | ⚠️ 有局部副作用 | 桌面队列压缩中打开缓存说明弹窗，发送按钮 `title` 被覆盖；未复现其他所列字段变化（见 **`N-13`**）。 |
| **R-L2** | ✅ 已闭环 | [直接端口释放与局部类型检查](verification/project-evaluation-recheck.md#rl2)覆盖释放后的 `getState` 及六份 JS 根文件的类型反例。 |
| **R-L3** | ⚠️ 有关联缺口 | 注册表隔离后无法通过常规桌面审批退出，另有读取和订阅入口未检查 `closed`，并非已证明锁循环等待（见 **`N-6`**）。 |
| **R-L4** | ✅ 已闭环 | 非测试及公共路径的 `Z30 retry_reserve_us` `eprintln!` 已完全清除 |
| **R-L5** | ⚠️ 另有未测场景 | [原专项](verification/project-evaluation-recheck.md#L136-L142)已验证主动关闭超时和显式重试；组长自行异常退出、后代仍持管道是另一条路径（见 **`N-3`**）。 |

---

### 3.3 二次核验新发现的问题清单

#### 🔴 高危（阻断级）

##### N-1. `Dispatch::Image` 仍走 `Publication::Ordinary` 且无 `PendingClaim`，目录同步或入队故障可永久卡死区域队列（关联 R-H4 遗漏）

> **限定 N-1｜保留高优先级，但区分两次写入。** 首次认领缺少受保护的发布凭据，风险成立。第二条路径的[回退结算](../src-tauri/src/storage/closing.rs#L424-L428)走 `save_with_preview`，使用[屏障并先尝试补同步](../src-tauri/src/storage/sessions.rs#L562-L579)；不能把首次同步失败等同于持续拒写。外层会发出 `ImageDeliveryFailed` 再移除待投事件，并非静默丢失。现有[认领中断对照](../src-tauri/src/runtime/tests/image_mcp.rs#L323-L349)证明冷启动能转待核对，不证明同一运行时可恢复。应分别注入认领后同步失败、回退结算及补同步均失败，验证同代可恢复且不重复投递。前像指纹须在追加图片行和索引**之前**获取，恢复应走[原认领凭据](../src-tauri/src/runtime/queue/unadmitted.rs#L164-L181)，不能只设置 `pending_queue`。

- **位置**（下文保留评审时行为；见 [Z38 复验](verification/extension-fixes-gap-implementation.md#z38)）：[派发前像](../src-tauri/src/runtime/queue.rs#L1038-L1061)、[认领与回退](../src-tauri/src/runtime/queue.rs#L1218-L1301)、[核对](../src-tauri/src/runtime/queue.rs#L435-L443)；[图片直投](../src-tauri/src/runtime/image_delivery.rs#L50-L90)；[拒绝未确认写入](../src-tauri/src/storage/sessions.rs#L505)、[保留见证](../src-tauri/src/storage/sessions.rs#L562)；[通知](../src-tauri/src/workspace/notifications.rs#L240-L249)。
- **触发路径与后果**：
  1. 生图完成回调走 `deliver_image` -> `dispatch(..., Dispatch::Image(_))`。因 `before` 为 `None`，认领写盘走 `Publication::Ordinary`。若 `rename` 已落盘但 `sync_dir` 失败（`Error::DurabilityUncertain`），`sessions.rs` 第 556 行不会设置 `writer.uncertain`，`dispatch` 直接返回 `Err` 且不挂 `PendingClaim`、`flow_recovery` 或 `failure`，外层 `notifications.rs` 直接丢弃事件。此时磁盘 `queue.json` 队首停留在 `state = "dispatching"`、`head = Some(item)`，但内存槽位仍为 `Status::Idle` 且 `failure = None`（无法触发 Retry），而 `QueueAction::Review` 只接受 `"unknown"`，导致该区域队列永久卡死直至重启整个应用。
  2. 若认领成功但随后 `record_image` 或 `admit` 失败，回退调用 `store.settle_head` 时一旦再遇 `DurabilityUncertain`，`writer.uncertain` 被置位，但槽位同样没有 `PendingClaim` / `recovery_pending`，后续所有写操作均会被 `sessions.rs` 第 499 行永久拒绝且无恢复出口。
- **修复建议**：让 `deliver_image` 捕获前置 `q.fingerprint()` 并通过 `Publication::Guarded` + `PendingClaim`（或等价受保护认领协议）进入 `dispatch`，在目录同步或入队回退不确定时统一纳入既有 `pending_queue` / `recovery_pending` 恢复闭环。

---

##### N-2. 单条远程请求 `deadline` 到期误调 `self.invalidate()`，可踢断整条注册连接与双区域在线会话（关联 R-M4 新缺陷）

> **限定 N-2｜确有过度失效分支，不是普通超时必断线。** 评审时[进入前已过期或等待锁超时](../src-tauri/src/remote/registration/operations.rs#L383-L430)只拒绝本次请求。争议是已经取到锁、复核时刚好越过单请求或单区时限，且原登录仍然有效。此时会清除同一 `Registration` 的两区临时证据，但 `invalidate()` 本身没有关闭网络连接或注销账号。原有[时限测试](../src-tauri/src/remote/registration/tests/waits/stop.rs#L313-L377)未断言这个边界下另一区的确认仍有效。[Z50 隔离复验](verification/extension-fixes-gap-implementation.md#z50)复现并修补了局部超时误清及旧帧借新心跳写入，保留真实失效的双区撤销。以下为改前分析。

- **位置**（链接指向修补后）：[operations.rs](../src-tauri/src/remote/registration/operations.rs#L397-L435)；[registration.rs](../src-tauri/src/remote/registration.rs#L235-L242)。
- **触发路径与后果**：
  - `login_until` 取 `f.deadline`（单条浏览器请求的截止时间）、`probe.sent + FRESH` 与 `self.expires` 三者最小值。
  - 当 `office.session.lock().await` 在 `login_until` 边界返回（例如某浏览器的短 `f.deadline` 恰好在拿到锁瞬间过期），第 401 行将 `self.original(store, &state).is_err()` 与 `Instant::now() >= login_until` 混在同一个 `if` 中执行 `self.invalidate()`。
  - `invalidate()` 会立刻清空整个 `Registration` 的 `socket`、`hello`、`checked`、`probes` 与全部 `clients` 状态——单条过期请求或短暂锁竞争即可把完全健康的注册连接及两个工作区的所有在线终端一起踢断。
- **修复建议**：拆开判断条件——仅在 `self.original(store, &state).is_err()` 或 `self.expires` 自身过期时调用 `self.invalidate()`；单条请求的 `f.deadline` 或单区 `probe` 超时仅拒绝该请求，严禁销毁整个 `Registration`。

---

##### N-3. 组长异常退出、组外后代仍持 `stdout` 时，运行时可能长期不更新（原判定：R-L5 引入永久假死）

> **异议 N-3｜风险成立，归因和兜底方案不成立。** [Z29 组长先退](../src-tauri/src/runtime/tests/closing/ownership.rs#L289-L327)用普通启动器，[R-L5 组外持管道](../src-tauri/src/runtime/tests/closing/ownership.rs#L333-L427)验证主动关闭；两者都未覆盖组长先退且组外后代继续持管道的组合。不能据此归因于 R-L5。[观察线程](../src-tauri/src/runtime/process.rs#L324-L361)在启动期限前发现组长已退、组终止成功时可提前结束；若始终没有 EOF、写错或主动关停，状态可能长期不变。[后续写管道失败](../src-tauri/src/runtime/process.rs#L233-L243)仍能触发退出处理。这里的进程组实现限定 macOS。`FD_CLOEXEC` 不能撤回后代已继承的描述符，也不能以跨线程关闭读端代替确认工作线程退出。应分开验收槽位失效与读线程回收，保留缓冲终态、原代次和句柄归属。

- **位置**：[process.rs](../src-tauri/src/runtime/process.rs#L347-L360)；[launch.rs](../src-tauri/src/runtime/launch.rs#L324-L355)、[launch.rs](../src-tauri/src/runtime/launch.rs#L380-L398)。
- **触发路径与后果**：
  - `watch` 线程检测到 `process.child.exited() == Ok(true)` 后调用 `process.child.terminate()`，只要 `terminate()` 返回 `Ok(())` 即直接 `break` 退出 `watch`，寄望于 `reader` 线程很快收到 `stdout` EOF 后触发 `instance.receive(generation, Err(Failure::Exited))`。
  - 但在 macOS/Unix 上，若 CLI 通过工具链派生了调用过 `setsid()` / `setpgid(0, 0)` 且继承了 `stdout` 文件描述符的后代进程，主进程退出后 `kill(-group, SIGKILL)` 因原进程组已无其他存活成员（返回 `ESRCH`，或 `EPERM` 且 `vacant_group() == true`）仍返回 `Ok(())`。
  - 此时 `watch` 已退出、`reader` 将永久阻塞在 `stdout` 读取上，槽位永久停在 `Starting` / `Running` / `Idle`；若崩溃发生在 `Starting` 阶段，连 20 秒握手超时也不会再触发。
- **修复建议**：`watch` 调完 `terminate()` 后不要立刻 `break`，应设置一个短上限（例如数秒缓冲排空窗口）等待 `reader` 真正结束并推进状态；若超时后槽位仍由当前 `generation` 持有且未进入终态，则由 `watch` 主动触发 `instance.receive(generation, Err(Failure::Exited))`（并配合 `FD_CLOEXEC` 或兜底关闭读取侧防止永久阻塞）。

---

#### 🟠 中危（功能闭环与稳定性问题）

##### N-4. `waitingPause()` 漏掉 `stopped` / `noProgress`，任务流暂停后跨代重启仍永久锁死（关联 R-H3 遗漏）

> **限定 N-4｜判定缺口可复现，完整锁死链未证实。** 同一份合成等待回执输入 `reconcileSend`：同代 `stopped`、`noProgress` 返回 `accept`；换代后均返回 `undefined`，而 `manual`、`restarted`、`failed` 返回 `held`。但[窗口级待提交表](../src/bridge/layoutHost.ts#L356-L365)不会随应用冷启动恢复；正常收到有效回执时也会[清除等待](../src/bridge/execution.ts#L1216-L1236)。必须是旧等待仍在**同一窗口**、CLI 已换代、原回执未先被确认，才适用这条推断。另需核实[后端允许的 `cancelled`](../src-tauri/src/runtime/queue.rs#L295-L323)是否有存量来源；不能仅按暂停名称放开普通队列或待复核项。

- **位置**（下文保留评审时行为；见 [Z43 复验](verification/extension-fixes-gap-implementation.md#z43)）：[原提交](../src/bridge/submissionEvidence.ts#L14-L20)、[暂停首行](../src/bridge/submissionEvidence.ts#L25-L69)、[查证](../src/bridge/submissionEvidence.ts#L131-L141)；[workflow.rs](../src-tauri/src/runtime/workflow.rs#L116-L118)、[workflow.rs](../src-tauri/src/runtime/workflow.rs#L193-L207)；[recovery.rs](../src-tauri/src/storage/recovery.rs#L423-L433)。
- **触发路径与后果**：
  - 任务流在 `g1` 提交时遭遇 `submitOnce` 超时进入待核对队列，执行若干步后因用户停止（`q.paused = "stopped"`）或连续无进展耗尽（`q.paused = "noProgress"`）暂停；`workflow.rs` 将 `record["execution"]` 置空、`item["state"] = "waiting"`。
  - 若随后进程重启至 `g2`，`recovery.rs` 仅在 `queue.paused.is_none()` 时写入 `"restarted"`，原有的 `"stopped"` / `"noProgress"` 保持不变。
  - 前端 `reconcileSend` 校验 `waitingPause(q)` 时，仅放行 `manual` / `failed` / `restarted` / `attachment`，导致 `"stopped"` 与 `"noProgress"` 返回 `undefined`，队列管理按钮与续跑入口被永久锁死。
- **修复建议**：将合法的任务流暂停态 `'stopped'` 与 `'noProgress'`（仅当队首为任务流行或按后端精确暂停语义限定）纳入 `PendingSend['pause']` 与 `waitingPause()`，并补充对应跨代恢复单测。

---

##### N-5. `wait_for_owners` 在 `registry` 已中毒时遇首次唤醒即放弃等待；`replace_slot` 的 1200ms `finish_idle()` 击穿 1000ms `REAP_LIMIT`（关联 R-M6 + R-L3 交互）

> **异议 N-5｜两个问题应分开。** 毒锁分支确实提前退出等待，但[关停返回值](../src-tauri/src/runtime/shutdown.rs#L100-L108)仍检查剩余所有者，不会直接把未回收判为成功。1200 ms 是最长优雅等待，子进程可提前退出，且进入等待前有 `guard.current()`。只有剩余耗时超过关停预算才可能超时；[正常退出审批](../src-tauri/src/runtime/shutdown.rs#L40-L61)遇忙返回错误，不是批准退出。`RunEvent::Exit` 和析构阶段未消费返回值值得另验，不能从两个上限推出必然超时或已经遗留孤儿进程。

- **位置**：[shutdown.rs](../src-tauri/src/runtime/shutdown.rs#L11-L35)、[shutdown.rs](../src-tauri/src/runtime/shutdown.rs#L56)、[shutdown.rs](../src-tauri/src/runtime/shutdown.rs#L67)、[shutdown.rs](../src-tauri/src/runtime/shutdown.rs#L101)；[mod.rs](../src-tauri/src/runtime/mod.rs#L582-L585)；[process.rs](../src-tauri/src/runtime/process.rs#L24)、[process.rs](../src-tauri/src/runtime/process.rs#L401-L407)；[background.rs](../src-tauri/src/workspace/background.rs#L336)。
- **触发路径与后果**：
  1. `self.registry` 中毒后不会清除毒标。若此时同时存在两个在途 `StartPhase::Spawn` / `Retire`（例如主区与并行区），`wait_for_owners` 调用 `drained.wait_timeout` 在首个区域完成通知（或系统伪唤醒）时必定返回 `Err(PoisonError)`；第 27～31 行未判断 `error.get_ref().1.timed_out()` 就无条件 `break`，直接放弃剩余预算并返回，留下另一个仍在拉起的区域。
  2. 切换会话或重置上下文进入 `replace_slot` -> `child.finish_idle()` 后，会在关闭 stdin 后循环等待 1200ms 且循环体内不复检 `guard.current()`。而 `REAP_LIMIT` 仅 1000ms，一旦并发触发 `gate_exit()` 或 `shutdown()`，`wait_for_owners` 必定超时；在 `RunEvent::Exit` / `Drop for Runtimes` 忽略 `shutdown()` 返回值的路径下，应用可能早于 `SIGKILL` 退出并遗留孤儿 CLI 进程。
- **修复建议**：`wait_for_owners` 在 `Err(error)` 分支提取 `(next, timed) = error.into_inner()`，仅在 `timed.timed_out()` 时 `break`；`finish_idle()` 传入取消检查回调（监测 `guard.current()` / 关闭状态），一旦进入退出即刻中止优雅等待转入 `reap()`。

---

##### N-6. `registry` 中毒后桌面退出陷入死锁，且 5 处读/观察接口未检 `registry.closed`（关联 R-L3 未完全收口）

> **异议 N-6｜正常退出审批反复失败，不是锁死。** 在存储与恢复缓存可用时，`retry_exit()` 遇毒锁会报错，[桌面错误分支](../src-tauri/src/workspace/background.rs#L260-L269)仍会重置 `deciding`；再次退出会遇到相同错误，并无循环等锁的证据。五个入口确实缺少 `closed` 检查，但仍须命中保留的槽位及相应身份。已有[隔离回收对照](verification/project-evaluation-recheck.md#rl3)表明隐藏槽位不代表已回收。应保留磁盘关闭决定，明确确认后仅在 `shutdown()` 成功时放行；回收未完须可重试，不能见到空状态就退出。

- **位置**：[background.rs](../src-tauri/src/workspace/background.rs#L178-L202)、[background.rs](../src-tauri/src/workspace/background.rs#L260-L269)、[background.rs](../src-tauri/src/workspace/background.rs#L323-L330)；[closing.rs](../src-tauri/src/runtime/closing.rs#L571)；[mod.rs](../src-tauri/src/runtime/mod.rs#L804-L823)；[flow_delay.rs](../src-tauri/src/runtime/flow_delay.rs#L687-L724)；[stream.rs](../src-tauri/src/runtime/stream.rs#L1389-L1443)。
- **触发路径与后果**：
  1. 正常运行中（`owner` 与 `cache` 均正常）若 `self.registry` 中毒，用户点击退出时被 `ExitRequested` 拦下并走 `settle()` -> `runtimes.retry_exit()`；因 `closing.rs` 第 571 行使用 `checked(&self.registry)?` 必然返回 `Err(Error::Io)`，界面反复弹窗报错且永不调用 `runtimes.shutdown()`，用户无法正常退出（强杀会遗留存活子进程）。
  2. `quarantine()` 置 `closed = true` 但保留 `registry.slots` 待 `shutdown()` 回收；尽管 `states()` 已返回空，但 `queue_activity`、`overlay_flow_delay`、`observe`、`attach_view`、`observe_view` 均直接 `locked(&self.registry)` 且未检查 `registry.closed`，隔离后仍对外返回实时活动计时、倒计时覆盖与流订阅。
- **修复建议**：在 `settle()` 检测到 `runtimes` 已进入隔离/中毒态时允许走 `runtimes.shutdown()` 清理句柄并放行退出；为上述 5 处读/订阅接口补齐 `if registry.closed { return None / return; }` 拦截。

---

##### N-7. `stop_checked` 遇 broadcast `Lagged` 或短请求 `deadline` 时未复核 `stream.outcome`，已成功取消的远程停止会误报失败（关联 R-M4 新缺陷）

> **异议 N-7｜不能把本地取消成功等同于过期请求仍有权收到成功回执。** [流结束](../src-tauri/src/runtime/stream.rs#L473-L505)最后才发 `Terminal`。此前的高频输出不能挤掉之后才发的终态；`Lagged` 会继续接收，收到终态即返回，未证明同一流在终态后还有足够多的新事件。另有[外层截止与授权复核](../src-tauri/src/remote/registration/operations.rs#L475-L496)。本次复跑的[两项截止测试](../src-tauri/src/remote/registration/tests/waits/stop.rs#L94-L148)和[撤权对照](../src-tauri/src/remote/registration/tests/waits.rs#L735-L772)均通过：迟到终态由原执行结算，旧请求不得补发成功。尚未覆盖广播积压；应先证明**授权仍有效且未过期**时会漏报，不采纳无条件前移 `outcome` 读取的建议。

- **位置**（下文保留评审时行号及推断；见 [Z52 积压实测](verification/extension-fixes-gap-implementation.md#z52)）：[停止等待与超时处置](../src-tauri/src/runtime/stream.rs#L1598-L1649)。
- **触发路径与后果**：
  - 第 1538 行遇到 `RecvError::Lagged(_)` 后仅 `continue` 而不复查 `instance.stream.outcome`。若高频输出事件把 `Output::Terminal` 挤出广播缓冲，循环将一直阻塞到 `until` 超时。
  - 更关键的是跳出循环后，第 1542～1546 行在 `until < process_limit || now < process_limit` 时**先于**第 1549 行的 `if let Some(outcome) = stream.outcome` 直接返回 `None`。因此无论因 `Lagged`、`Closed` 还是短请求 `deadline` 跳出，即便本轮早已干净落盘 `TurnOutcome::Cancelled`，远程停止仍被误判为 `STALE_TARGET`。
- **修复建议**：在 `Lagged` 分支与跳出循环后、执行 `process_limit` 升级门控**之前**，优先加锁读取 `stream.outcome`（仅在 `stream.outcome` 为 `None` 且准备升级调用 `instance.fail(Failure::Timeout)` 时才要求达到 `process_limit`）。

---

##### N-8. 远程 `shared_read` 与 `photo_check` 调用 `submission::lookup` 但绕过 `disposition` 与 `queue_pending` 校验（关联 R-M5 关联缺口）

> **限定 N-8｜缺的是回执一致性与持久化确认，不是所有校验。** [共同入口](../src-tauri/src/runtime/queue.rs#L588-L623)已拒绝 `recovery_pending`、关闭和代次不符；查询核对共享范围及提交身份，带图去重还核对内容指纹。但[物理队列](../src-tauri/src/storage/sessions.rs#L449-L462)与[确认基线](../src-tauri/src/storage/sessions.rs#L659-L665)可能不同，`recovery_pending` 也不能替代 `queue_pending()`。应分别验证索引冲突、未确认写入和历史 `unresolved`，明确只读查证与重复提交各自的回执语义；去重命中本身不是再次派发。

- **位置**（下文保留评审时行为；见 [Z51 复验](verification/extension-fixes-gap-implementation.md#z51)）：[原生索引](../src-tauri/src/runtime/submission.rs#L105-L144)、[处置与缺失判定](../src-tauri/src/runtime/submission.rs#L312-L359)、[最终去重](../src-tauri/src/runtime/submission.rs#L464-L504)；[请求确认](../src-tauri/src/storage/sessions.rs#L682-L697)、[共享绑定](../src-tauri/src/runtime/shared.rs#L106-L185)、[共享查询](../src-tauri/src/runtime/shared.rs#L707-L723)、[图片预检](../src-tauri/src/runtime/shared/images.rs#L322-L385)。
- **触发路径与后果**：
  - `submission::lookup` 仅在未命中时调用 `check_head`，命中时要求调用方继续校验 `disposition`（桌面 `submission_status` 与 `enqueue` 均已补齐，且 `submission_status` 额外拒绝 `session.queue_pending()`）。
  - 但远程 `shared_read(lookup = Some(_))` 与 `photo_check` 命中记录后直接返回回执（`photo_check` 命中后还会直接跳过 `enqueue()`），均未调用 `disposition(&q, &receipt)`，也未检查 `session.queue_pending()`。当 `q.submissions` 与 `q.items` / `q.head` / `q.results` 存在冲突或目录同步未确认时，远程查询与带图重试可能误将损坏/未确认记录当成有效回执。
- **修复建议**：在 `shared_read`（有 `lookup` 时）与 `photo_check` 中补齐与 `submission_status`/`enqueue` 一致的 `queue_pending()` 及 `disposition(&q, &receipt)` 校验。

---

##### N-9. `Runtimes::control_fixture` 清空环境变量后未保留 `SystemRoot`，Windows 下新增 `rm4_*` / `z31_*` Node 测试会失败（Windows 测试环境缺口）

> **异议 N-9｜夹具配置差异属实，Windows 失败未证实。** 该函数仅在 `cfg(test)` 下编译，影响范围应按[实际使用夹具的用例](../src-tauri/src/remote/registration/tests/waits.rs#L165)判定，而不是按名称前缀推及整组。`node:crypto` 在收到中断并生成终态时才使用。可参照[同类夹具](../src-tauri/src/runtime/launch/suspended.rs#L58-L65)统一 Windows 环境，但没有 Windows 原生对照结果，不能宣称 Node 必然启动失败或 CI 已失败。[生产启动器](../src-tauri/src/runtime/launch.rs#L188-L201)已保留 `SystemRoot`，与此夹具不同。

- **位置**（下文保留评审时配置；见 [Z52 平台边界](verification/extension-fixes-gap-implementation.md#z52)）：[测试启动和中断终态](../src-tauri/src/runtime/shared.rs#L898-L941)；对照 [ownership.rs](../src-tauri/src/runtime/tests/closing/ownership.rs#L60-L67)。
- **触发路径与后果**：
  - `control_fixture` 调用 `cmd.env_clear().env("PATH", ...)` 启动 `node` 并执行 `require('node:crypto')`，但未像 `ownership.rs`、`job/tests.rs`、`suspended.rs` 那样在 `#[cfg(windows)]` 下透传 `SystemRoot`。在 Windows 环境下 Node 启动或加密子系统初始化会因缺少 `SystemRoot` 失败，导致 `rm4_*`、`z31_*` 等新增测试无法通过 Windows CI。
- **修复建议**：在 `control_fixture` 中参照 `ownership.rs` 补齐 `#[cfg(windows)]` 下的 `SystemRoot` 环境变量透传。

---

##### N-10. `markdownLinks.js` 未跳过反引号行内代码导致未闭合引号吞掉同行后续链接；CJK 裸链前后边界符号不对称（关联 R-M2 新回归与边界）

> **限定 N-10｜可复现的是标签解析丢失，不一定整条链接都不可点。** Chromium、WebKit 都复现：行内代码中的示例含未闭合标题引号时，同一行后续文件链接变成纯文本；网页链接的标签失效，但括号里的网址仍可能被[裸链分支](../packages/chat-ui/legacy/main.js#L3397-L3404)单独识别。中文冒号后接说明、顿号紧接第二个网址和 `『』` 包裹网址也均有识别缺口。建议分别断言可点击目标、标签和周边文本，保留未完成链接及图片不激活的规则。未对比修补前版本，不能仅据现状认定是 R-M2 新引入。

- **位置**（下文保留评审时行号和行为；见 [Z45 复验](verification/extension-fixes-gap-implementation.md#z45)）：[代码段与标题](../packages/chat-ui/legacy/markdownLinks.js#L9-L47)；[裸链分词](../packages/chat-ui/legacy/main.js#L3372)、[前导边界](../packages/chat-ui/legacy/main.js#L3399)。
- **触发路径与后果**：
  1. `scanMarkdownLinks` 逐字符扫描时未跳过反引号行内代码片段：若某一行前面在反引号内出现带未闭合标题引号的链接示例文本，后接真实 Markdown 链接，第 24～27 行在 `quotedTitle` 匹配失败时会直接推进到行尾，把同行之后的所有正常 Markdown 链接全部吞成纯文本。
  2. 裸链正则第 3366 行与前导边界第 3393 行字符集不对称：
     - 中文冒号 `：` 在前导集（允许 `访问：https://...`）但不在尾部截断集，导致 `访问：https://example.com：详情` 把 `：详情` 吞入主机名、被 `new URL()` 拒绝并降级为纯文本；
     - 中文顿号 `、` 在尾部截断集却不在前导集，导致 `参见 https://a.com、https://b.com` 漏掉第二个链接；
     - 日文双引号 `『』` 在前后集合均缺失（单引号 `「」` 已支持，面对日语用户场景建议一并补齐）。
- **修复建议**：在 `scanMarkdownLinks` 扫描循环中跳过反引号行内代码段；将 `main.js` 裸链的尾部截断集与前导允许集按中日文常见标点对称补齐（加入 `：`、`、`、`『`、`』`）并补回归单测。

---

#### 🟢 低危（边缘交互与体验打磨）

##### N-11. 关闭确认弹窗打开期间 `advance_on_cancel` 遇 CLI 崩溃，取消关闭后被静默丢弃（关联 R-H4 / 关闭交互）

> **限定 N-11｜可能丢失的是一次推进机会，不是已保存的后继任务。** [既有对照](../src-tauri/src/runtime/tests/fifo.rs#L426-L449)验证正常取消关闭后后继执行一次，未覆盖前驱已结算、确认框未关闭时 CLI 退出。[显式重试](../src-tauri/src/runtime/mod.rs#L261-L280)只恢复已保留的证据，不等同于[冷启动暂停](../src-tauri/src/storage/recovery.rs#L423-L433)。这条交错值得补测；应同时检查原等待行仍在、旧目标与队列指纹一致、已有恢复记录不被覆盖，且重启本身不自动派发。

- **位置**（下文保留评审时行为；见 [Z42 复验](verification/extension-fixes-gap-implementation.md#z42)）：[取消关闭](../src-tauri/src/runtime/closing.rs#L254-L275)；[后继推进](../src-tauri/src/runtime/queue.rs#L992-L1016)；[取消后的分流](../src-tauri/src/runtime/flow_delay.rs#L634-L672)。
- **触发路径与后果**：关闭确认打开（`flow_closing = true`）期间前序回合完成，普通后继被暂存到 `advance_on_cancel`（`flow_recovery = None`）；若用户取消关闭前 CLI 崩溃（`status = Failed`），取消关闭时 `hold_cancelled_flow` 因 `failure.is_some()` 跳过，`advance_matching` 因 `status != Idle` 直接返回 `Ok(())` 丢弃 `target`。后续用户点 Retry 重启 CLI 后，队列停在 `paused = None` 且队首为 `"waiting"` 的静默挂起态。
- **修复建议**：取消关闭时若存在 `deferred` 且 `status != Status::Idle`，应将其写回 `flow_recovery`（或将队列安全暂停并保留恢复凭据）而非静默丢弃。

---

##### N-12. `stop_session` 与 `StopGrant::permits` 内部使用 `try_lock()`，短暂并发读取可能误判已成功的远程停止（关联 R-M4 锁竞争边界）

> **限定 N-12｜未能确认，不等于停止失败。** [最终确认](../src-tauri/src/runtime/shared.rs#L1063-L1108)调用的是会话检查，不调用 `permits` 的注册表 `try_lock()`。前者遇忙可能返回 `QUEUE_OUTCOME_UNKNOWN`；后者用于准入、写入与超时处置，持槽时不能反向等锁。[外层复核](../src-tauri/src/remote/registration/operations.rs#L551-L579)不核对已落盘的原执行取消记录，不能单独替代内层判定。若优化，只能在原时限内重读并核对同一执行、结果和授权，不得重发中断。尚未定时复现只读锁竞争。

- **位置**（下文保留评审时行为；见 [Z52 分阶段复验](verification/extension-fixes-gap-implementation.md#z52)）：[外层调用](../src-tauri/src/remote/registration/operations.rs#L488)、[登录状态](../src-tauri/src/remote/registration/operations.rs#L515-L547)；[持槽授权](../src-tauri/src/runtime/shared.rs#L434-L484)、[最终只读复核](../src-tauri/src/runtime/shared.rs#L1082-L1107)。
- **触发路径与后果**：为避免持槽锁时产生锁序死锁，`stop_session` 对 `office.session`、`permits` 对 `registry` 采用非阻塞 `try_lock()`。但在 `shared_stop` 已收到 `TurnOutcome::Cancelled` 后的确认分支（评审时 `shared.rs` 第 971 行），外层 `operations.rs` 评审时第 465 行紧接着就会 `await self.recheck(...)` 完整复核登录与注册；若恰逢 `office.snapshot().await` 等只读路径瞬时持锁，`try_lock()` 偶发失败会把已经干净取消的远程停止误报为 `QUEUE_OUTCOME_UNKNOWN`。
- **修复建议**：`shared_stop` 在 `TurnOutcome::Cancelled` 确认阶段释放槽锁后再复核会话（或统一交给外层已带 `timeout_at` 的 `self.recheck(...)` 复核），避免持槽锁时用 `try_lock()` 误杀成功回执。

---

##### N-13. `showCacheSolutionDialog()` 调用全页 `applyI18n()`，打开弹窗会覆盖运行中/压缩中动态文案（关联 R-L1 副作用）

> **异议 N-13｜桌面队列模式仅复现压缩时的发送按钮提示被覆盖。** Chromium、WebKit 中，`chat/running` 时开弹窗未见所列字段变化；`compaction/started` 后开弹窗，发送按钮 `title` 从压缩提示变回发送提示，`aria-label`、用量指示器和压缩按钮文字均未变。[发送按钮逻辑](../packages/chat-ui/legacy/main.js#L2430-L2442)仅在非桌面队列模式下切到停止；[压缩提示](../packages/chat-ui/legacy/main.js#L7352-L7359)写入用量指示器而非弹窗内的压缩按钮。赞成局部刷新，不能把其他宿主的表现计入桌面复现范围。

- **位置**（下文保留原评审描述；两类宿主的实际差异见 [Z46 复验](verification/extension-fixes-gap-implementation.md#z46)）：[全页切语及动态重绘](../packages/chat-ui/legacy/main.js#L864-L913)、[缓存说明局部刷新](../packages/chat-ui/legacy/main.js#L2123-L2142)。
- **触发路径与后果**：`showCacheSolutionDialog()` 为刷新弹窗内模型步骤说明直接调用全页 `applyI18n()`，但未跟进 `rerenderLocalizedChatUi()`。当聊天处于运行中或上下文压缩中打开缓存提示弹窗时，发送按钮的 `title`/`aria-label` 及紧凑压缩按钮的动态文案会被重置回静态默认值，直到下次状态事件推送才恢复。
- **修复建议**：将缓存说明弹窗的文案刷新拆为仅更新弹窗内部节点与 `cacheSolutionStepsEl` 的局部函数，不再在打开弹窗时重刷整页 `[data-i18n*]` 属性。

---

<a id="review-order"></a>
## 四、合并后的建议修复与补齐顺序

> **排期异议｜不建议照原批次直接立项。** 原文把复现结果、源码推断和产品取舍放在一起；E-3 在第一节列 P0，在此又排到第三批。建议按以下证据区分：
>
> 1. **优先处理 N-1，单独验证 N-3。** N-1 分开验证首次认领、回退结算两次写入，确保恢复不重投；N-3 用组长先异常退出的独立场景验证，不能用主动关闭的 R-L5 代替。N-4、N-5、N-6、N-11 先补对应的跨代、关停与取消交错，确认可恢复路径。
> 2. **优先修已复现的桌面行为。** E-4、N-10、N-13 按批注中的最小复现范围处理。E-3 的摘要放行条件应先于诊断增强验证；E-7 按网关兼容性处理。
> 3. **远程与平台单列。** N-2、N-8、N-12 在隔离环境验证失效范围、回执一致性和锁竞争；N-7 不放宽授权时限。N-9 只列 Windows 夹具兼容性风险，不计作已有失败。
> 4. **不承诺「99%+ 命中率」。** E-1 先验证协议与前缀，E-2 不重复开发。[历史回环结果](verification/model-settings.md#L34-L38)只证明请求形状和模拟回执传递，不能预测公网命中率。E-5、E-6、E-8 是展示或操作取舍；赞成暂缓 E-9、E-10。

### 原报告排期（保留供对照，非审阅结论）

1. **第一批（一期底盘安全与死锁兜底，优先修补）**：
   - **`N-1`（`Dispatch::Image` 纳入受保护认领）** + **`N-2`（单请求超时不再误踢整条注册连接）** + **`N-3`（`watch` 应对 `setsid` 子进程持 `stdout` 假死）** → 先消除三个高危阻断/假死隐患；
   - **`N-4`（任务流 `stopped`/`noProgress` 跨代放行）** + **`N-5`（中毒态 `wait_for_owners` 与 `finish_idle` 退场取消）** + **`N-6`（中毒态桌面退出与 5 处读接口封口）** + **`N-7`（`stop_checked` 优先读取 `stream.outcome`）** + **`N-8`（`shared_read`/`photo_check` 补 `disposition` 与 `queue_pending`）** + **`N-9`（`control_fixture` 补 Windows `SystemRoot`）** → 收口本轮复查残留与跨平台测试隐患。
2. **第二批（最直接体验与缓存收益，纳入一期收口）**：
   - **`E-1`（Responses `developer` 前缀布局与历史 `system` 原位保留）** + **`E-2`（`x-anthropic-billing-header` `cch=` 归一化）** → 直接守住 99%+ Prompt Cache 命中率；
   - **`E-4`（新版 Mac IME 回车护栏）** + **`N-10`（`markdownLinks.js` 跳过行内代码与中/日文裸链边界对称补齐）** + **`E-7`（SSE UTF-8 BOM 剥离）** → 解决高频输入、日/中文链接展示与第三方网关兼容；
   - 顺手清理 **`N-11`**、**`N-12`**、**`N-13`** 三项低危边缘交互。
3. **第三批（多轮与队列体验增强）**：
   - **`E-3`（专用压缩摘要非空/完整性校验与失败诊断）**；
   - **`E-5`（`thinking.js` 按单次模型请求独立分组）**；
   - **`E-6`（桌面队列对 `unknown` 任务支持只发一次 `继续`）**；
   - **`E-8`（查看结果跳转任务历史弹窗 / 默认折叠态，按界面预期取舍）**。
4. **暂缓 / 观察项**：**`E-9`**、**`E-10`**（按实际需求与隐私原则决定，不默认照搬）。
