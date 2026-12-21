# ZoneCode 聊天执行过程与任务队列实施文档

**状态：待实施，未验收**　｜　编写日期：2026-12-16　｜　适用范围：ZoneCode 主工作区、并行任务区

[交互原案](chat-execution-task-flow-plan.md) · [首版开发任务流](zonecode-task-flow.md) · [请求与计量](#z01) · [时间](#z02) · [过程折叠](#z03) · [队列批次](#z04) · [CC 任务流](#z05) · [任务历史](#z06) · [验收与回退](#z07)

本文把原案拆成 **7 个可单独验收的开发任务**。文中「现状」指编写时的仓库实现；新增字段、模块、接口、阈值和示例均为拟实施约定，不表示代码已经具备这些能力。验收时以真实队列、文件、CLI 输入帧和可见界面为准，不能以本文示意图或扩展测试结果代替。

## 一、从一条任务看最终效果

用户提交「把计划拆成三个步骤，依次回复 1、2、3」，执行中又提交「检查结果」。前者是一个 CC 任务流，后者是另一个普通任务。**这里有两项排队任务，不是四项；建流、步骤和压缩都不占新的排队编号。**

### 1. 执行中

```text
用户：按计划依次回复 1、2、3

⌄ 执行中，已用时 18 秒
  已建立 3 个步骤
  › 已更新任务进度 · 1/3
  1
  未缓存输入 3,000 · 缓存读取 22,000 · 缓存写入 1,000 · 输出 842 · 缓存命中率 84.62%
  › 正在执行第 2 步 · 回复 2

› CC 任务流   1/3 · 回复 2
⌄ 任务队列    0/2                                  暂停   停止
  #1  ● 执行中 09:08:38  按计划依次回复 1、2、3
  #2  ○ 等待             检查结果

[ 用户正在编辑的草稿，执行状态刷新不得改写这里 ]
```

- `09:08:38` 是最后一次模型响应的**本地时刻**。只显示时、分、秒，位置在「执行中」与任务标题之间。静默时不跳秒。
- `18 秒` 是本项累计**执行用时**，与最近响应时间来自不同的时钟。
- `1/3` 表示已确认完成的内部步骤数；`0/2` 表示整批成功的用户任务数。两者不能共用一个计数器。
- 示例中的「已建立」「正在执行」是宿主基于真实状态生成的标签，不作为模型正文写回，不虚构模型说过的话。

### 2. 第一项完成后

```text
用户：按计划依次回复 1、2、3
› 已完成，用时 1 分 13 秒
3

用户：检查结果
⌄ 执行中，已用时 2 秒
  正在核对三个步骤。

⌄ 任务队列    1/2                                  暂停   停止
  #1  ✓ 已完成           按计划依次回复 1、2、3
      3                                            查看结果   复制
  #2  ● 执行中 09:09:36  检查结果
```

第一项收起后只显示最终回复 `3`。展开看到中间回复 `1`、`2`、工具摘要及各次请求用量，`3` 不重复。第二项结束后整批保持可查，直到同会话的下一条普通任务**保存成功**。切区、点开结果、刷新、输入下一条草稿都不换批。

### 3. 先锁定五条不可破坏的规则

1. **展示不执行。** 折叠、恢复历史、查看详情、搜索、复制、换语言、重挂窗口，均不得产生 CLI 用户输入、模型请求、工具调用、授权答复、图片生成或远端派发。已在途任务的自然进度另计。
2. **保留原执行权。** `queue.json` 是调度依据，批次清单和历史索引只供显示。成功保存、写入管道、收到模型答复、工具成功、步骤完成、整项完成分别是不同事实。
3. **只认确切归属。** 任务编号、正文、时间相同不足以关联消息。换会话或重启后保留持久身份，销毁旧订阅和控制权限。主副区不能同时占用同一会话。
4. **不伪造结果。** 中断、未知写入、错误 400、无最终答案都不能以最后一句进度或全零用量代替。真实失败只提示一次，不自动切模型或重发原任务。
5. **最少保存。** 只保存可展示、已过滤的数据。原始私有推理、工具完整参数和回包、命令输出全文、授权答案、密钥、下载签名链接、Base64 和内部派发提示不进入新增历史、索引、日志及导出。

## 二、实施范围和开工基线

### 2.1 现状与改造入口

下表是现有文件。后文标注「新增」的是建议文件名，若实施时已有同职责模块则直接复用。

| 位置 | 当前行为 | 本次改造 |
| --- | --- | --- |
| [运行时中转](../src-tauri/src/runtime/relay.rs)、[CLI 协议转换](../src-tauri/src/providers/cli.rs)、[解码器](../src-tauri/src/providers/decode.rs) | 一次执行可发出多次上游请求；处理工具回传、子请求、缓存口径和协议转换 | 在真正的模型请求边界记录身份、结束证据和用量；不改变原模型、权限或请求次数 |
| [流式事件](../src-tauri/src/runtime/stream.rs)、[进程事件](../src-tauri/src/runtime/process.rs) | 按消息和块索引去重；`result` 处理汇总；部分子进程事件不进入主消息 | 保留请求归属、可见顺序和时间；分别判断请求结束、单次执行结束、整项结算 |
| [提交与正文](../src-tauri/src/runtime/submission.rs)、[队列](../src-tauri/src/runtime/queue.rs) | `enqueue` 保存提交，`dispatch` 认领，`written` 确认写入；`record_text` 拼接正文、取最后一次统计 | 提交时确定批次；每次执行保存一次安全展示记录；结算后再发布任务级状态 |
| [会话文件](../src-tauri/src/storage/sessions.rs)、[结算](../src-tauri/src/storage/closing.rs)、[恢复](../src-tauri/src/storage/recovery.rs)、[历史投影](../src-tauri/src/storage/recovery/history.rs) | 终态队首会从 `items` 移除；启动时核对中断；历史按消息、片段和结果引用合并 | 保存可重建的批次和展示片段，复用结果索引，避免回收已执行行后结果消失 |
| [任务工具](../src-tauri/src/runtime/task_mcp.rs)、[步骤检查点](../src-tauri/src/runtime/workflow.rs) | 精确 ID 回写已存在；`made_progress` 未满足时可能提前转失败；`checkpoint` 会保留内部执行或结束整项 | 独立区分前进、无进展、失败和不确定，限制自动续推，保持一个队首 |
| [桌面执行桥](../src/bridge/execution.ts)、[历史宿主](../src/bridge/layoutHost.ts)、[快照类型](../src/bridge/storage.ts) | `follow()` 按执行创建用户和助手行，`paint()` 重发整组片段，`refresh()` 按已绘制 ID 跳过历史 | 任务稳定展示 ID、快照修订、局部时间更新、恢复时复用同一投影 |
| [聊天主脚本](../packages/chat-ui/legacy/main.js)、[队列组件](../packages/chat-ui/legacy/taskQueue.js)、[聊天样式](../packages/chat-ui/legacy/chatPolish.css) | 已有工具卡片、用量头、任务流、原生待办；队列按等待数显示 | 复用布局和原按钮，增加任务级过程区、批次行、独立详情和最近响应时刻 |

### 2.2 参考对象与范围限制

- 扩展仅作只读参照。参考 `claude-code-config-helper-new` 的 `docs/chat-task-queue-batch-implementation.md`、`docs/chat-queue-history-fixes-implementation.md`、`docs/taskflow-usage-guide.md`；实现重点看 `src/chatQueue/{batch,taskReplies,history,historyHost}.ts`、`src/chat/cli/replyEvidence.ts`、`src/chatRuntime/requestUsage.ts`、`src/llsTask/{service,autoContinue}.ts`、`media/chat/{taskQueue,taskHistory,thinking}.js`。扩展现有功能与桌面新增要求的差异见[原案第 2 节](chat-execution-task-flow-plan.md)。
- 深色折叠截图是聊天交互目标；浅色队列截图只指定时间插入位置，旧的「0 等待」不是新版标题目标。请求统计字段参照扩展截图。不要照搬扩展窗口标题栏、编辑器专属控件或代码预览开关。
- 只在 ZoneCode 仓库和一次性数据目录内实施验证。保留[默认 CLI 工具](verification/default-cli-tools.md)、[写入校验与错误分类](verification/relay-write.md)、[图片投递](verification/image-tools.md)、[凭据保护](verification/credential-vault.md)。不读写扩展实际聊天、安装目录、真实队列和凭据，不修改中控，不开启远端注册或派发。
- 本轮不重做通用聊天分页、不新增自动重发、不开放任意附件路径、不改变计费或缓存策略。提交代码、打包、安装、公证或发布均需单独指令。

### 2.3 建流顺序

| 任务 ID | 前置 | 独立交付物 | 完成条件 |
| --- | --- | --- | --- |
| Z01 | 无 | 请求归属、分段、用量、最终答复判定及协议夹具 | 三种协议同一语义；错配、重放、截断均有反例 |
| Z02 | Z01 | 原生响应时刻、任务用时、队列局部刷新 | 静默不跳秒、跨午夜正确、时间不触发落盘或全量刷新 |
| Z03 | Z01 | 实时与历史统一投影、过程折叠、图片与错误兼容 | 一个逻辑任务一条过程入口；最终答案不重复；重开不执行 |
| Z04 | Z02、Z03 | 当前批次持久化、留行、编号、编辑和终态展示 | 两种换批竞态均通过，旧批不占执行权 |
| Z05 | Z01、Z04 | CC 任务流进展判定、限次续推、人工恢复 | 三步仅一次整项结算；无进展最多三次额外发送 |
| Z06 | Z03、Z04、Z05 | 只读任务历史、单项详情、复制与完整性校验 | 跨会话不串项目，失败不借进度，篡改只显示摘要 |
| Z07 | Z01～Z06 | 故障注入、双浏览器、真实 CLI 回环、兼容与回退报告 | 有可复查的通过、失败和未测清单，不用旧验收数字替代 |

建议依次执行 Z01 → Z02 → Z03 → Z04 → Z05 → Z06 → Z07。Z02、Z03 在数据契约确定后可独立开发，但共用的执行桥和历史类型由同一份样例约束。每项先固定失败用例，再改实现，最后验证。没有达到完成条件不要标为完成。

## 三、共用的数据与接口规则

### 3.1 哪个 ID 用在哪里

| 身份 | 生成者与作用域 | 允许用途 | 不可替代 |
| --- | --- | --- | --- |
| `projectId + queueId` | 原生项目和持久会话 | 定位原会话文件、稳定历史和批次 | 当前区域、显示标题、项目路径 |
| `chatArea + generation + subscription` | 当前区域进程与页面订阅 | 接收实时事件，隔离迟到回包；另核对项目和队列 | 不能当永久历史主键；新进程不能沿用旧授权 |
| `contextGeneration` | 当前会话上下文 | 校验图片、重置和内部续推边界 | 不等于 CLI 进程代次 |
| `submissionId + draftRevision` | 提交时冻结 | 去重、查回执、确认是否仍能清稿 | `saved` 不表示写入，更不表示完成 |
| `itemId + revision` | 原生队列 | 一个逻辑任务及其可编辑版本；多步不换 `itemId` | `#2` 不是 ID，`sequence` 不是编辑凭证 |
| `executionId` | 每次认领 | 一次 CLI 输入、停止、工具与结果归属 | 一个工作流可对应多个执行 |
| `modelRequestId` | 中转实际发起上游请求时分配 | 区分同一执行内每次请求及子请求 | 禁止复用授权对话的 `requestId` |
| `segmentId / callId` | 请求内的块与工具调用 | 更新原段、匹配工具结果 | 工具名或文本相同不表示同一次调用 |
| `batchId / number` | 原生接收普通用户任务时分配 | 批次身份与批内展示顺序 | 不能据此执行、停止、编辑或确认任务 |

**命名约定：** 本文 `modelRequestId` 在既有用量组件的适配边界才映射为 `segment.requestId` 和 `requestUsage.context.requestId`。新只读查询用 `queryId`。原 `askUser/request.requestId` 保持原语义。接收方不得把几个同名字段交叉查找。

### 3.2 原生事实、持久化记录和前端投影

建议分三层实现，避免在 `main.js` 再推导一次原生终态：

1. **原生事实**：`Queue.items/head/submissions/results`、步骤检查点、工具控制回执、当前进程 `State`。只有原生队列可认领并写入 CLI。
2. **持久化展示记录**：`messages.jsonl` 保存一次执行的可见片段，`queue.json` 可选 `displayBatch` 保存本批成员和轻量引用。历史列表索引可重建，不能反向生成任务。原文不复制到每个用量、步骤或批次行。
3. **前端投影**：由宿主生成只读 `TaskView` 和 `BatchView`。前端仅保留展开偏好、当前选区、局部时钟和短期预览 token。进程内 `Map` 不是恢复数据源；不将正文或可操作凭证放进浏览器存储。

建议以一组有版本的类型作为 Rust/TS 共用样例。下列是**展示层设计草案**，不是直接替换现有 `Queue` 的定义。示例中 `?` 表示字段可缺省；跨 IPC 的计数和时间均为非负安全整数，未知值不以 `0` 代替。

```ts
type UsageView = {
  input: number | null; cached: number | null;
  cacheWrite: number | null; output: number | null;
};
type RequestView = {
  modelRequestId: string; executionId: string; ordinal: number;
  origin: 'main' | 'child' | 'compaction'; parentCallId?: string;
  state: 'open' | 'completed' | 'failed' | 'incomplete';
  usage?: UsageView; usageRevision?: number;
};
type PartView = {
  segmentId: string; modelRequestId?: string; executionId: string;
  order: number; kind: 'text' | 'code' | 'tool' | 'agent' | 'summary' | 'notice' | 'fileRef';
  text?: string; callId?: string; toolName?: string;
  status?: 'running' | 'succeeded' | 'failed' | 'cancelled' | 'unknown';
  exitCode?: number; language?: string;
};
type TaskView = {
  format: 1; itemId: string; queueId: string; messageId: string;
  viewRevision: number; activeExecutionId?: string;
  phase: 'running' | 'betweenSteps' | 'paused' | 'review' | 'succeeded' | 'failed' | 'cancelled';
  elapsedMs?: number; lastModelResponseAtMs?: number;
  requests: RequestView[]; parts: PartView[]; finalPartIds: string[];
  deliveryPartIds: string[]; truncated: boolean;
};
```

- `PartView` 在落地时改成按 `kind` 区分的联合类型。`fileRef` 只含经过校验的标识和可显示名称；临时网址、绝对路径、权限和 HTML 不属于 `PartView`。`summary` 只接受产品已允许公开的摘要，不能从私有推理中提取。
- 每个 `segmentId` 在任务内唯一，建议由宿主按执行、请求、块索引生成；`order` 取首次出现顺序。替换内容不换序。`finalPartIds` 与 `deliveryPartIds` 引用已有片段，输出时按 `order` 取并集，不能复制正文或重复显示同一张图。
- 保持现有 `cli-user-<executionId>`、`cli-reply-<executionId>`、`image-result-<taskId>` 与 `recovered:<executionId>` 的历史可读性。新多执行任务以首次可见用户行和首次助手行作稳定锚点，后续执行 ID 记录到别名映射，不能每步新增一个可重发的用户气泡。
- 单一投影规则：`visibleFinal = finalPartIds ∪ deliveryPartIds`；`process = 可展示片段 − visibleFinal`，再插入所属请求用量。普通单请求仅有最终答复时，把其唯一统计作为正文脚注，不专为统计生成折叠区。

### 3.3 两套通信层都要接通

[桌面运行时命令](../src-tauri/src/workspace/execution.rs)通过 Tauri Channel 提供 `watch_execution`；[共享聊天协议](../packages/chat-protocol/contract.json)则有独立封包。`layoutHost.history()` 的原生历史入口与示例项目协议路径并不完全相同。不能只改 JSON 契约，也不能仅在一个 Webview 分支拼新字段。

| 路径 | 现有或拟新增 | 实施约定 |
| --- | --- | --- |
| `runtime_states`、`load_area` | 现有，扩展可选字段 | 返回当前任务身份、最近响应、累计时长和已提交批次；不返回可写文件对象或原始队列 JSON |
| `watch_execution` | 现有，扩展原生事件 | `Packet.owner + sequence` 保持有序；给可见事件加请求归属与活动时间，增加请求统计和任务交接信息。旧 `terminal` 仍结束原订阅 |
| `session/init`、`message/append`、`message/patch` | 现有 | 携带同一 `TaskView` 的初始化或更新。新字段缺失走旧展示；`historyOnly` 不改变真实运行状态 |
| `queue/snapshot` | 现有 | 原 `items` 保持可执行语义，另加可选 `batch`；`canManage`、`editableHere`、`unknownId` 不能从批次推导 |
| `queue/activity` | 拟新增，宿主 → 页面 | `queueId, itemId, executionId, generation, activitySeq, lastModelResponseAtMs`；只更新执行中时间，不能变更 `state`、`queueVersion` |
| `request/usage` | 页面已有处理分支，核对契约并补齐 | 只允许更新已绑定请求，带统计修订。每个请求只走一条可见渲染路径，不重复插入旧页脚 |
| `taskFlow/status` | 现有桥接，补齐结构校验 | 增加确认进度、暂停原因、已用额外次数及下一步可用操作，不能携带可直接执行的内部提示 |
| `taskHistory/list`、`taskHistory/detail` | 拟新增，只读 | 对应原生命令 `list_task_history`、`read_task_detail`；请求和返回都带 `queryId`，校验见 Z06 |

同步检查 [TS 编解码](../packages/chat-protocol/index.ts)、[Rust 编解码](../src-tauri/src/protocol.rs)、[协议样例](../packages/chat-protocol/samples.json)、[桌面适配器](../src/bridge/tauri.ts)和 [layoutHost](../src/bridge/layoutHost.ts)。新增类型在双方注册；新增事件不加入首屏五帧集合。外层 `Frame.executionId` 当前只允许指定消息使用，活动更新的执行 ID 放进 `message` 体，避免触发旧校验。`queue/activity` 没有可用目标时丢弃或等权威快照，不推断新队列。

初始集合仍为 `i18n/update → session/init → models/snapshot → queue/snapshot → chat/running`。先处理同代次完整首屏，再处理期间缓存的实时更新。区分 `Frame.seq`、`Packet.sequence`、`queue.version`、`TaskView.viewRevision`、`activitySeq`，不得相互比较。协议能力不足时不发送新操作；如必须变更必填字段或旧端无法理解，升协议版本并明确提示更新，不能静默吞错。

<a id="z01"></a>
## Z01｜按模型请求归属片段、用量和最终答复

**目标：** 同一用户请求中连续调用两次工具再回答，能定位到三个独立请求；每个请求的正文、工具与用量只出现一次。

### Z01.1 先加失败样例

在 `src-tauri/src/runtime/tests/streaming/` 新增 `request_trace.rs`；复用 `streaming.rs` 的 `read_request`、`event`、`until`。固定输入如下：

| 顺序 | 来源 | 事件 | 预期 |
| --- | --- | --- | --- |
| 1 | R1 | 正文「检查文件」→ `Read(c1)` → 统计 U1 | 正文和卡片进过程，U1 仅归 R1 |
| 2 | R1 | `tool_result(c1)` 后重复同结果 | 更新同卡片一次，不刷新模型响应时刻 |
| 3 | R2 | 正文「检查文件」→ `Bash(c2)`、`Read(c3)` | 同文不同请求保留两次；调用按首现顺序排列 |
| 4 | R2 | 先回 `c3` 再回 `c2`，统计 U2 后补 | 不调换两张卡；U2 不落到 R3 |
| 5 | R3 | 正文、代码块、解释文字、U3、CLI 汇总、成功终态 | 最终答复保留完整三段；总计 3 组统计，不加第 4 组 |
| 6 | 原执行 | 重复终态或重复累计统计 | 仍然一个任务结果、一份最终正文；不新增模型调用 |

再构造 R3 只有错误、只有工具、流式截断、空终态和旧执行迟到五个反例，确保不能选中 R2 的进度作最终答复。

### Z01.2 请求身份证据

1. 在 `runtime/relay.rs::dispatch` 校验当前执行、路由和工具续调 ID 成功后，为即将发往模型的请求创建 `modelRequestId` 与请求序号。不要把图片上传、模型发现、连通性检查、CLI 初始化当聊天请求。准备失败可以有错误事件，但不能伪造用量或模型响应。
2. 在 `providers/cli.rs::relay_checked` 关联实际 CLI 消息 ID。转换协议时将宿主生成的 `message_start.message.id` 与本次请求绑定；原生 Messages 读取该次真实 `message_start`，不改写历史。输出任何可供执行的工具帧前先登记工具调用 ID。回调离开区域锁后做网络 I/O，写回时再次核对执行和代次。
3. 在 `runtime/stream.rs` 用「执行 + 响应消息 ID」定位请求，用「执行 + 父子作用域 + 调用 ID」定位工具。相同 ID 被不同请求复用时标记歧义，缺少证明则保留正文但不强关联。不得拿最近一次请求兜底。`stream_event` 与重复 `assistant` 聚合帧先去重再进入展示。
4. 子请求归属父调用卡片，默认展示状态和可公开结果。保留 `process.rs::apply` 对子执行终态的隔离，不把子 `result` 当主任务终态。子请求统计独立标注，禁止把父轮已含子请求的汇总再次相加。
5. 增加原生纯函数 `reduce_request_event` 与 `resolve_final_parts`（建议新增 `runtime/presentation.rs`）。Rust 决定归属和最终片段；TS 不根据最后一个 DOM 节点、最后一段 Markdown 或字数猜答案。

### Z01.3 最终答复判定顺序

1. 每次有新主请求、工具调用或隐藏工具边界时，将上一段连续可见回复记为阶段性候选。工具结果、思考摘要、用量、通知、内部续推和 `relayIssue` 都不是最终正文。
2. 当前主请求以有效的回答结束且没有未闭合工具时，保留最后一组连续正文与代码片段。CLI `result.result` 如果与本请求已流出的答案相同，只确认归属；若带完整同源快照，只补可证实的缺失后缀。内容冲突时保留原片段，记录固定诊断类别，不拼接两份答案。
3. CLI 只返回最终文本且没有正文增量时，须有同执行成功终态和无未决工具的证据才能建立最终段。`is_error`、中转拒绝、未确认断流和工具错误字符串均不能充当答案。
4. `workflow::checkpoint` 表示还有内部步骤时，即使单次 CLI 成功也只保留过程。最后一步成功并由 `settle_head` 确认整项后，才发布最终引用。失败时若存在独立、完整且归属明确的回答可标「失败前的答复」另列，不能取代失败提示或计为成功。
5. 同一可见片段只有一个位置。后到的计量仅修改请求统计，不得改变答案归属、展开状态、停止按钮或当前草稿。

### Z01.4 计量规则

- 优先使用 [providers/decode.rs](../src-tauri/src/providers/decode.rs) 对该请求获得的可信最终统计；已有 `Decoder::finish` 会处理部分协议总输入包含缓存的情况，桌面桥不再扣第二次。合并时区分未提供、真实零和部分累计值；语义不明时不猜。
- `total = input + cached + cacheWrite`，三项齐全且 `total > 0` 时计算 `cached / total × 100%`，保留最多两位小数。`3000 + 22000 + 1000` 得 `84.62%`；`cached=0` 且分母正数为 `0%`；必要字段为 `null` 或分母为零则显示 `—`。
- 同一请求的增量计数按供应商协议合并，累计快照覆盖原值。顺序采用本请求的修订号，已完成统计不能被迟到的半包覆盖。若只有整轮汇总，可明确标为整轮且只显示一次；有逐请求数据时不再显示整轮页脚，不把剩余差额分摊给缺数请求。
- `main.js` 现有 `reconcileRequestUsageHeaders`、`appendUsageFooter` 和 `execution.ts::usageSegment` 存在多个入口。新任务统一走一个请求统计渲染器，复用已有格式化和样式，放在对应请求末尾。直接问答只留一次脚注。旧消息按[旧版用量恢复](verification/reply-usage.md)展示，不能改写历史计数。底部上下文占用仍由原逻辑计算。

**Z01 通过条件：** 同一组 fixture 分别经过原生 Messages、兼容 Chat、Responses，验证文本分段、调用归属、未知值、零、缓存分母、重放、请求冲突和子请求隔离；共享 TS/Rust 样例对非法字段和跨订阅帧给出相同拒绝结果。不得为显示用量增加一次上游请求。

<a id="z02"></a>
## Z02｜最近响应时间与任务执行用时

### Z02.1 时间从哪里来

| 字段 | 创建与更新 | 展示与保存 |
| --- | --- | --- |
| `lastModelResponseAtMs` | 当前任务第一次有效模型输出时由原生端记录 Unix 毫秒；后续有效内容到达更新 | 执行中显示本地 `HH:mm:ss`。随运行快照、现有步骤检查点传递，不逐秒写磁盘 |
| `activitySeq` | 当前执行产生有效活动时递增，同秒允许只发布最后一次 | 同一执行内比较，旧值丢弃。新执行必须先确认当前身份，不跨执行比较 |
| `elapsedMs` | 用单调时钟累计已经结束的执行区间 | `已完成，用时 1 分 13 秒`；终态后固定，不从消息创建时间相减 |
| `completedAtMs` | 整项确认终态时由宿主记录 | 历史排序、详情时间；不代替最近模型响应时间 |

**更新**：当前主请求的非空正文增量、明确可展示的分析摘要、首次已验证模型工具调用。若子请求活动需显示，放在子卡片，不刷新无关主任务。只用模型真实事件，不能随 UI 动画或本地命令输出伪造心跳。

**不更新**：排队、CLI 初始化、输入写入、空块、重复聚合帧、工具执行进度和回包、用户回答、用量包、定时器、历史读取、窗口重挂、自动压缩、标题生成、后台图片任务通知。CLI 生成错误消息不算输出。流式文本同秒多次到达最多绘制一次，同秒最后值可保存在内存。

### Z02.2 实施步骤

1. 在 `runtime/mod.rs::State` 和活动执行增加可选 `activity`，包含项目、区域、队列、`itemId`、`executionId`、`generation`、`activitySeq` 与时间。`stream.rs` 在去重后调用统一的活动更新函数；`runtime_states` 和 `watch_execution` 读取同一来源。单纯时间变化不执行 `commit`。
2. `src/shell/projects.ts` 增加可选类型；修改 `src/bridge/storage.ts::mergeRuntimes` 的相等判断，确保没有 `queueVersion` 变化时也能接收最新活动。`Workspace.tsx` 不提高现有全局轮询频率。前台订阅给实时变化，轮询仅补漏。
3. `src/bridge/execution.ts` 将活动刷新与 `showQueue()` 分开。只有 `queueVersion` 前进才按现有机制读取队列；`activity` 变化只发 `queue/activity`。若队首快照尚未到，最多暂存同一执行最新值；看到不符队首或终态立即删除。不可每个 token 调 `load_area` 或 `showQueue()`。
4. `taskQueue.js` 在执行状态后插入独立 `<time>`。新 `batch` 与旧 `items` 两种行均按同一顺序显示 `#编号 → 状态 → 时间 → 标题`。初次没有响应时不插空占位，首次响应才显示。更新 `textContent` 与可访问名称，不重建 `<li>`、编辑框或列表。
5. 用本地时区的 `getHours()/getMinutes()/getSeconds()` 各补两位，或显式 `hourCycle:'h23'` 与拉丁数字。不得带日期、AM/PM、毫秒或时区字样。`00:00:00` 是真实午夜的合法值，但不可拿作未知值。时区变化时按原始时间戳重新格式化，顺序按事件序号，不按字符串或系统墙钟比较。
6. 用时从队首第一次确认写入开始，逻辑任务连续运行时累计，包括工具执行和等待模型；不计队尾等待、手动暂停、停止后等待人工恢复、应用关闭时间。待授权/待回答标明状态，默认暂停计时，最后一项交互结束再继续。相邻步骤的 4 秒等待不计入执行时间。同一任务下一执行复用累计时长和上次真实响应；新 `itemId` 必须清空。只允许可见任务共用一个刷新用时的 UI 定时器，卸载、终态或无活动项时销毁。

### Z02.3 使用可控时钟的验收脚本

| 时点 | 输入 | 行内期望 | 额外断言 |
| --- | --- | --- | --- |
| 09:08:00 | A 写入、无模型输出 | `执行中` | 不显示提交时间 |
| 09:08:07.050 | R1 首段正文 | `执行中 09:08:07` | 同秒再来 100 个增量，时间节点最多更新一次 |
| 09:08:37 | 工具完成、用量和轮询 | `执行中 09:08:07` | 时间没有跳秒；标题用时可以变化 |
| 09:08:38 | R2 新工具调用 | `执行中 09:08:38` | 只改 A；B 的编辑选区和滚动位置不变 |
| 09:08:40 | 切往并行区再返回 | `执行中 09:08:38` | 按原始快照恢复；没有新增发送 |
| 09:08:41 | A 完成、B 开始，A 的旧包晚到 | B 显示 `执行中` | A 无执行中时间，B 不继承 A 的值 |
| 23:59:59 → 00:00:00 | 同一执行跨午夜 | `执行中 00:00:00` | 不显示年月日，旧序号不能回滚 |

**Z02 通过条件：** 为时间专门增加的 `queue.json` 写入、`queueVersion` 递增、整表重渲染、`load_area` 调用均为 0。测试分别统计时间更新与真实状态变更，不能误把正常结算写入算成计时写入。

<a id="z03"></a>
## Z03｜一项任务一个过程区，成功后仅保留最终答复

### Z03.1 存储与结算顺序

现有 `Queue`、`Event` 使用严格字段校验。建议在 `Event` 增加独立、可缺省的 `presentation` 字段，内部带 `format: 1`；在 `Message` 增加对应的只读投影。可选载荷先限长再按已知版本严格解码；若整个会话基础字段、顺序或结果引用损坏，仍按原错误处理，不能把损坏当作空历史。

**保存粒度：** 每次物理执行结束时记录一份可见增量，而不是每个 token 都写入，也不是每个步骤复制此前全部过程。优先把正文保存在现有 `Event.text`，展示片段通过 `segmentId` 引用；如果实现选择使用文本范围，必须固定为 UTF-8 字节偏移，原生校验字符边界并完成切片，不能由 JS 用 UTF-16 下标直接切。过程与最终区域只引用，不各存一份正文。

| 顺序 | 原生动作 | 出错时如何处理 |
| --- | --- | --- |
| 1 | 在区域锁内核对当前 `queueId/head/itemId/executionId/claimedRevision`，读取当前事实，计算本次执行的候选投影 | 身份不一致不碰新任务，不能向错误窗口发成功 |
| 2 | `submission::record_text` 按执行 ID 幂等追加可见记录。首次写用户正文；内部步骤只追加过程和关联信息 | 追加失败保持待核对，不进入下一步；截断尾行使用现有 `transcript` 规则 |
| 3 | `store.settle_head` 根据同一执行结果提交 `attempts` 或终态 `results`，同事务同步批次；保存后读回版本 | 有正文但队列未确认：只显示已有内容和待核对状态，不能标完成或重发 |
| 4 | `settle_driver` 发布单次执行终态和任务级处置，更新订阅；仅在符合条件时唤醒后继 | 保存成功但未通知：下次 `load_area` 从持久记录恢复，无须再写 stdin |
| 5 | 生成可重建的任务历史索引 | 索引失败只影响查询，不得反向改变已确认结果、重复上报或重新执行 |

`messages.jsonl` 与 `queue.json` 不是一个文件事务。不要把「已写展示片段」解释为「整项已完成」。在 `storage/recovery/history.rs` 中用 `Results` 和对应提交的 `attempts` 联合确认：已退休的内部执行归入同一任务，不另外创建 `recovered:` 成功行；最后一步存在于 `attempts` 且又有整项结果时也只能展示一次。`relay-failed`、`relay-unknown` 仍为单独可本地化提示，不能当正文、计量或最终答案。

### Z03.2 解决现有桥接的三个竞态

1. **先到实时、后到快照。** 将 `painted: Set<id>` 对结构化任务升级为 `Map<messageId, viewRevision>`。未见过才 `append`，修订更新才 `patch`。历史快照不能覆盖更高实时修订；同修订的迟到用量只更新对应字段。
2. **先完成、后订阅。** `watch_execution` 丢失或后继项已开始时，`recoverStream()` 回读已保存执行和任务投影。有终态证据或已提交内部检查点才结束相应占位；没有证据时进入核对，不创建替代任务。不得在看到空 `items` 或 `idle` 时自行判定成功。
3. **内部步骤切换。** `terminal` 只结束该次 `executionId` 的 Channel、旧停止权和提问；新增 `disposition`（可用独立事件或读回快照）区分 `betweenSteps/paused/review/settled`。`betweenSteps` 不结束任务外层，不追加内部用户提示，不在步骤之间闪现「已完成」。交接时无有效执行 ID 就不能把停止请求送给下一步。

### Z03.3 界面和交互

- `main.js::appendMessage` 与 `patchMessage` 共享 `renderTaskView()`。手风琴头复用聊天现有箭头、边框与次要字号，真实 `<button>` 绑定 `aria-expanded`、`aria-controls`；正文和交付物在可折叠节点外。无过程时不渲染标题和空白间距。
- 状态规则：`running` 首次默认展开；`betweenSteps` 保持；`paused` 保持并在外层显示原因；`succeeded` 且有最终交付时只自动收起一次；`failed`、`review` 默认展开；`cancelled` 显示「已停止」并允许展开。授权和问题独立于折叠节点，不能因收起丢失回答入口。
- 展开状态以 `projectId + queueId + itemId` 保存到当前会话的展示缓存，工具组再加 `modelRequestId + groupId`。用户手动展开已完成任务后，迟到补丁、语言切换、刷新不得再次自动折叠。全新启动按确认终态恢复默认状态；不把展开偏好写入执行记录。
- 工具行按同请求、同父级、同类且相邻分组；遇正文、请求切换、交互或子智能体边界就断组。只有一个工具时直接显示名称和短说明。多条命令一条失败时显示「执行了 3 条命令 · 1 条失败」，展开只显示实际可公开状态和有证据的退出码。任务最终成功不抹掉过程中的失败。
- 实时可复用原 `Read` 预览；无可信历史文件引用时只恢复安全工具摘要，禁止按路径重新读取。图片生成完成继续走 `image-result-<taskId>` 独立用户行，不吸入上一项过程、不计入批次、不从任务列表补行。切换与放大均不触发模型请求。
- 搜索命中折叠内容时临时展开并定位，退出搜索恢复用户原选择；`systemControls.ts` 根据执行别名定位外层消息。用户正在选择文本、上翻或查看旧页时保持锚点与相对偏移，只有原本贴底时跟随。复制最终答复只取最终片段，复制中间回复只取所选段。Markdown 导出复用 `runtime/context.rs::history_markdown` 的安全处理，正文只出现一次，不导出过程原始载荷。

**Z03 通过条件：** 直接问答、连续工具、三步任务流、失败、停止、未知、图片结果、重挂和重启分别有用例；同 `itemId` 的外层消息不重复。陌生旧历史保持原样，无内部指令、二次确认或图片重放。

<a id="z04"></a>
## Z04｜当前批次、稳定编号与完成行留存

### Z04.1 数据结构

建议在 `storage/sessions.rs::Queue` 引入可选 `displayBatch`，增加 `storage/batch.rs` 处理生成、验证与投影。`displayBatch` 是摘要，不是另一份 `items`。下例 ID 用短名表示，真实写入采用现有 UUID。`atVersion` 与该次提交后的 `queue.version` 相同。

```json
{
  "format": 1,
  "atVersion": 38,
  "id": "item-A",
  "nextNumber": 4,
  "rows": [
    {"itemId":"item-A","number":1,"title":"准备参考图","attachmentCount":1,
     "terminalRef":{"executionId":"exec-A","completedAtMs":1797408000000},
     "resultPreview":"已保存参考图","previewTruncated":false},
    {"itemId":"item-B","number":2,"title":"生成预览","attachmentCount":0},
    {"itemId":"item-C","number":3,"title":"核对导出尺寸","attachmentCount":0}
  ]
}
```

- `id` 取开批首项 `itemId`，首项被移除也不改；`nextNumber` 单调递增。若支持项目历史检索，在新提交回执内同时记录可选 `displayBatchId`、`displayNumber` 和来源类型，换批后旧详情仍可以核验。新字段不能改变旧提交指纹。
- `title` 只取过滤后的短标题，最多 120 个 Unicode 字符；纯附件取允许显示的文件名及数量，否则使用「附件任务」。不存原始路径、文件内容、预览 token 或编辑租约。`resultPreview` 只取已确认答复前 160 个字符，按字符边界截断，保留是否截断的标志。
- `terminalRef` 指向真实执行，`completedAtMs` 在整项结算时采集，不拿提交时间或查看时间替代。活动状态查权威 `items/head`，成功、失败、取消查 `results`，核对跳过查 `reviewed` 和队首。不得只凭 `terminalRef` 判断成功。
- 只读 `BatchView` 返回 `id, phase, completed, total, currentItemId?, rows[]`，每行含编号、安全标题、状态、附件数、可选摘要和 `canReadDetail`。不得向 JS 返回文件定位符、私有原文、摘要证明或原始 `submissions`。当前 `queue.items` 仍提供现有编辑与停止所需数据。

### Z04.2 开批与变更算法

```text
在原区域锁内读取 q，并完成原有去重、身份、附件和配置校验
若命中 submissionId：返回原回执，不换批、不重写、不发送
若是普通用户提交（包括只入队一次的 CC 任务流）：
    在插入新行之前检查 q 是否有未决的普通任务
    有 → 使用经校验的当前批；缺失时只从可证实的活动项重建
    无 → 新批 id = 新 itemId，nextNumber = 1
    分配批内编号，同时保存本项和对应展示行
若是内部压缩、自动续推、图片投递或斜杠命令：不创建普通展示行
分配一次新队列版本，带上同版展示数据；执行原有原子保存
只有保存成功后才发布快照；若允许派发，走既有 advance/dispatch
```

普通任务定义由宿主保存的来源和执行类型决定。已有普通任务临时进入 `autoCompacting` 时**仍是未决任务**，不能把整个原任务排除而误开新批。仅当 `directOnly`、`imageTaskId` 等确属非用户批次来源时排除。未来受权的共享普通提交与本地普通提交共用入口，不新增远程派发能力。

| 变更点 | 必须同步的展示行为 |
| --- | --- |
| `enqueue` 首项直发、等待追加 | 都在同一次有效提交内获得编号；收据只确认清稿，不负责换批 |
| `QueueAction::Begin/Save/Cancel/Detach` | 仅保存成功才更新标题与附件数，其他保留原摘要。失焦按原租约释放规则，不丢已保存正文 |
| `Remove`、`ClearFlow` | 仅删除获准移除的成员，分母减一，不重排、不复用编号。运行中、未知、已结束行不能通过普通编辑操作移除 |
| `dispatch/written`、授权检查点、自动压缩 | 更新原行状态和版本，不增加行；发出停止前重新核对原执行 |
| `settle_head` 真实终态 | 在移除执行队首前取得标题和结果证据，在同一队列保存中追加终态引用。内部 `checkpoint` 返回保留当前行时不计成功 |
| `Review`、`RetryStep` | 跳过后显示「已跳过，结果未知」，不计成功；保留步骤只释放原未知尝试，仍需显式继续 |
| `hold_previous_work`、`prepare_area`、`hold_interrupted` | 先校验旧版批次，再按实际恢复结果重算状态，保留成功行。旧运行项进入待核对，旧编辑项恢复为已保存版本 |
| `confirm_report` | 只确认已核验的上报，不增加队列版本、换批或使本地编辑过期，不向远端附加展示字段 |

**关键实现点：** 不能只在 `Instance::commit` 回填 `atVersion`，因为 `storage/closing.rs` 和 `storage/recovery.rs` 也直接递增版本并调用 `Session::save_queue`。集中提供 `prepare_display_for_save(old, next)`；比较并验证旧版后，在版本已确定、实际写盘前归一化。避免在持有会话写锁时重入 `session.queue()`、`visit_events()` 或等待网络。生成详情需要的证据在进入保存之前准备好。纯时间更新不经过这里。

### Z04.3 标题和交互决策

| 场景 | 标题与当前行 | 允许操作 |
| --- | --- | --- |
| A 执行，B/C 等待 | `0/3`，执行行有时间 | 折叠仍可暂停、停止；只有等待项可编辑 |
| A 成功、B 执行、C 等待 | `1/3`，A 原位显示摘要 | A 可查看/复制；B 可停止；C 可编辑 |
| 三项全部成功 | `3/3 · 全部完成` | 只读结果；不因显示行存在而认为 CLI 忙 |
| 一项失败、两项成功，无未决 | `2/3 · 已结束，1 项失败` | 失败详情与必要的暂停处理；不显示无效停止 |
| 活动结果未知 | `待核对`，保持原编号 | 显式核对；不得自动放过队首 |
| 已核对跳过、没有余项 | `已结束`，该项「已跳过，结果未知」 | 不能显示成功或替用户重试 |
| 所有可见项均被移除 | 不显示 `0/0` | 若有暂停或错误待处理，保留对应入口 |

新批首次默认展开。用户手动收起后追加、完成和刷新不强制展开；折叠标题显示当前短标题与进度。CC 任务流独立默认折叠，原生待办另行更新。固定标题与 3 px 进度条，列表高度参考 `min(30vh, 240px)`，内部滚动，不裁掉尾部。窄屏优先保留编号、状态、时间和按钮，正文区域允许断行；`min-width: 0`，长文件名有完整可访问提示。

在 `taskQueue.js::render/update` 保留 `itemId → DOM` 映射，按稳定行 ID 复用。同批状态补丁不替换正在编辑的输入框，保留 IME 合成、光标、选区、滚动锚点和详情。`queue/snapshot` 上的 `batch` 缺失时走旧版 `items` 行；切换项目或会话时清除旧查询和预览句柄，不能删除原会话草稿。

**Z04 通过条件：** 受控排列 C 先结算与 D 先受理两种顺序；删除 `#2` 后 `#3` 不变，未结束时新增为 `#4`；D 保存失败保留旧批，D 成功且此前无余项才换新 `#1`。提交重复 ID 不换批。任务历史或摘要损坏不能导致重发。活动、暂停、附件错误、核对与换批分别核对真实 CLI 输入帧数。

<a id="z05"></a>
## Z05｜CC 任务流按步骤提交、有限续推与恢复

### Z05.1 将步骤处置与 CLI 终态分开

当前 `process.rs::apply` 用 `made_progress` 将缺少有效完成回写的成功结果转为失败；`task_mcp::checkpoint` 的成功分支又要求当前步骤已 `completed`。只加倒计时无法实现限次续推。需要同时修改判定、检查点和调度入口。

建议在 `task_mcp.rs` 新增纯函数 `classify_attempt(before, observed, cliOutcome)`，返回结构化处置；`workflow.rs` 根据处置写检查点。保持原 `TurnOutcome` 表达物理执行结果，不把普通用户提交、计量或模型文字当任务工具回执。

| 输入事实 | 处置 | 游标与后继 |
| --- | --- | --- |
| 建流工具成功保存，CLI 成功 | `PlanReady` | `flowDone=0`，进入首步，整项未完成 |
| 建流未成功、计划非法或未调用建流工具 | `CreationFailed` | 暂停，无额外自动请求 |
| 当前步骤首次 `pending → in_progress`，CLI 成功 | `AdvancedState` | 游标不动，重置无进展计数，下一次仍是该步 |
| 精确 ID 回写 `completed`，CLI 成功 | `StepCommitted` | 仅此处使 `flowDone + 1`；末步改为 `TaskSettled` |
| 已建流、CLI 成功，只有文字/无变化/错误 ID | `NoProgress` | 不前进，进入同一份限次计数 |
| 已回写完成但 CLI 失败、停止或未知 | `Hold` | 不提交完成；失败/停止按原处置暂停；未知保留队首和执行 ID |
| 有副作用但未取得安全续推证据 | `NeedsReview` | 不自动再次执行收费、写入、命令或外部操作；提示人工核对 |
| 压缩、子请求、迟到已退休执行或重复结果 | `Maintenance` 或忽略 | 不推进、不消耗额外次数、不重复结算 |

- 宿主认领时冻结 `stepId`、已提交状态与尝试 ID；回写验证 `owner + queueId + itemId + executionId + stepId + callId`。记录本次有效变化，不能只比较回合结束时的字符串。仅当前一步允许更新，禁止 `in_progress → pending` 反复清零。重复同一调用返回原处理结果或拒绝，不重复推进。
- 新建计划沿用 1～128 个唯一非空步骤 ID、全部初始 `pending`。只接受真实 `create_llsccai_task_workflow` 和 `update_llsccai_task_workflow`。手动普通聊天说「测试任务流」不等于带 `@llsccai-task` 的明确建流请求。按钮只准备草稿，确认发送后才开始。
- 步骤提示包含**精确** `taskId`、标题、说明、项目相对计划路径与原始需求。列表序号不是 ID。计划文件只能经现有项目目录校验和受控读取工具取得；没有计划文件也可用明确自定义文字。当前 `workflow` 不接收附件，不得静默丢附件后转文字发送。
- 规划、步骤和压缩继续沿用现有区域模型角色；任务流模型未配置才继承普通模型，显式配置失效就暂停。原始多行普通消息不自动拆任务，旧逐行计划继续走 `workflow::steps`，不套用 CC 自动纠错机制。

### Z05.2 无进展预算和发送限制

只对**已建流、CLI 明确成功、无待确认副作用**的无进展尝试生效。上限是初始一次加最多三次额外模型请求，不是总共三次，也不是所有失败都重试。

| 当前步骤结果 | 界面 | 调度动作 |
| --- | --- | --- |
| 初次无进展 | `未更新步骤，准备第 1/3 次续推` | 原步骤，约 4 秒后复核 |
| 额外第 1 次仍无进展 | `准备第 2/3 次续推` | 仍为原步骤 |
| 额外第 2 次仍无进展 | `准备第 3/3 次续推` | 仍为原步骤 |
| 额外第 3 次仍无进展 | `已暂停：连续 3 次续推未更新步骤` | 取消定时器，只提示一次，保留未完成步骤，不发第五次 |
| 任一轮确实前进 | 当前确认进度 | 清空该步骤连续无进展计数；判断是否进入下一步 |

建议任务行内增加 `continuation = {stepId, epoch, retriesUsed, reason, requiresReview}`，仅保存可复核状态和已认领的额外次数，不保存可执行的计时器。`retriesUsed` 在额外执行**认领落盘时**加一，重复唤醒不重复扣次。真实进展、新建流或用户明确确认手动继续才重置。用户在队尾提交新任务不能重置当前任务的次数。提示明确「自动续推可能产生模型费用」，允许用户暂停。

**调度步骤：**

1. `finish_turn` 原先只返回是否立即 `advance` 的布尔值，建议改为 `Idle | AdvanceNow | WaitForContinuation(ticket) | Hold`。整项成功有后继才立即推进；工作流内部已确认步骤进入下一步或无进展纠正时走唯一延时通道。不要在持锁分支 `sleep`。
2. 同一任务最多一个待触发 `ticket`，含项目、区域、队列、进程及上下文代次、`itemId`、`revision`、上次执行 ID、`stepId` 和 `epoch`。用单调时钟判到期，UI 显示倒计时但不能发起续推。`advance` 的所有入口都要检查该等待条件，防止队尾入队提前唤醒。
3. 到期后重新获得原槽位，重读当前队列。必须还是原队首、当前步骤、合法版本、可用模型、空闲进程，无待写控制、问答、压缩、关闭、人工暂停或不明结果。队尾追加导致队列版本变化时重新核对身份；不得误丢原有效任务，也不能只凭版本变化跳过校验。
4. 配置检查或压缩后重新核对同一组条件；过期票据只失效，不改新任务。所有发送仍走 `dispatch → claimed → written`，不另开 CLI、不通过前端模拟发送。输入帧数包含自动续推，但用户提交数、批次行数和整项结算数不增加。
5. 手动暂停、停止、清除、切换实际会话、重置上下文、关闭项目或进程退出时使票据失效。仅离开当前聊天视图不停止后台任务；回到视图不新建票据。重启有未完成工作时只恢复暂停状态，不自动续推。
6. HTTP 失败、响应中断、授权拒绝、停止、模型不可用、附件损坏、原生工具已产生副作用但缺少可靠完成证明时，不套用自动纠错。已受理的图片生成/编辑绝不为等待结果再次提交。人工核对后保留步骤与继续派发为两个独立动作。

### Z05.3 恢复和操作权限

- 在 `execution.ts::openFlow/flowChoice/submit` 保留「继续／清除／稍后」交互。继续只准备草稿，草稿绑定原 `itemId + revision + version + stepId`；确认时原生重新生成提示。改了目标、步骤、版本或输入包含额外附件时拒绝错误恢复，保留草稿并刷新，不因文字看起来像 `@llsccai-continue` 就取得执行权。
- 当前 `Resume` 只覆盖固定暂停原因。若引入 `noProgress` 等新原因，同步更新 `QueueAction`、共享操作限制、按钮可用性和七语言文案。普通恢复不得越过 `unknown` 或主动解除需要专门核对的状态。禁止通过移除/清除绕开未知执行。
- `RetryStep` 对已核对的未知尝试只退休该执行、保留原步和手动暂停；`Review` 明确跳过时才释放原队首，保留「结果未知」。`ClearFlow` 仅针对原会话已确认且无活动执行的等待行，不隐式启动后继。长工具未返回时不以 4 秒超时自动续推。

### Z05.4 可复现的三步验收样例

在临时项目内准备 `docs/test-three-steps.md`，不要把这段验收数据误当成本文的开发任务：

```md
# 三步回复测试
仅建三个任务，不合并，不增加总结任务。每步调用状态工具回写当前精确 ID；面向用户的可见回复只给出对应数字。
1. ID = reply-one，回复 1。
2. ID = reply-two，回复 2。
3. ID = reply-three，回复 3。
```

通过 CC 任务流入口提交该文件路径。回环模型分别返回建流、精确完成回写和每步的可见数字。正常路径关闭自动压缩，不插入额外询问或重试。

| 验收点 | 必须满足 |
| --- | --- |
| 用户提交和建流 | 1 个 `submissionId`，1 个 `itemId`，1 行当前批次；建流后 `0/3` |
| 物理执行 | 规划 1 次、步骤 3 次，共 4 个不同 `executionId`；每次可能有多次上游请求，不能把 HTTP 次数当 stdin 次数 |
| 步骤回写 | 依次为 `reply-one`、`reply-two`、`reply-three`；`1/3 → 2/3 → 3/3`；完成步骤不回退 |
| 聊天 | 一个过程入口，收起仅显示 `3`；展开过程有 `1`、`2`，最终 `3` 不重复；不出现内部续推用户气泡 |
| 结算和历史 | `1/1 · 全部完成`；整项结果 1 条；任务详情中间回复 `1`、`2` 分别可复制，最终 `3` 仅一次 |
| 再次打开 | 主副区往返、历史查询和重启重读均新增 0 个用户输入帧 |

异常变体：第二步故意回写 `taskId: "2"`，与纯文字、重复状态混合，共用同一额外额度。第一次无进展加三次额外无进展后仍为 `1/3`，整项未结算、第三步和队尾未执行。另测第二步先回写完成再断线，必须进入核对，不能直接显示 `2/3`。

<a id="z06"></a>
## Z06｜项目任务历史、批次结果详情与复制

### Z06.1 数据源和读取顺序

1. 以项目私有会话数据为主。通过 [conversations.rs](../src-tauri/src/storage/conversations.rs) 的受信任会话索引定位原队列，包括当前未挂载会话。不能为了查询临时调用 `change_conversation`，也不能用当前 `store.session(project, area)` 代替旧会话定位。
2. 只对已确认终态且归属可验证的普通任务建立索引。进行中、等待、未核对、删除的未执行项、内部步骤、直接命令、自动压缩和图片投递不生成独立任务历史。已确认取消或失败可保留真实状态；无可靠最终答复显示「无最终答复」，不能借用中间进度。已跳过的未知项仅保留核对说明，不计成功。
3. 建议新增 `storage/task_history.rs`，保存可重建的轻量索引。每条索引包含原项目、来源区域、原会话、批次、任务、最终执行、完成时刻、状态、安全标题与详情引用。不要把历史文件放进用户项目根目录，不依赖扩展的 `.LLSOAI` 目录。
4. 新结果的详情证明绑定 `format + projectId + queueId + batchId + itemId + executionId + completedAtMs + outcome + 标准化详情`。标准化详情包含任务文本、允许的附件名、全部中间回复、最终答复和截断标志。对固定字段顺序的 UTF-8 序列化计算 SHA-256，证明与权威结果一起保存，不与可独立替换的缓存正文互相自证。摘要用于发现错配和损坏，不承诺防御同时篡改所有本地文件。
5. 读取时先核对来源和版本，再校验完整内容，最后应用当前显示过滤规则。相同前 160 字但尾部不同、结果被换、任务或执行不符、旧记录没有证明、文件缺失、超限或链接异常，均只显示可信摘要或不可用提示，不从外部目录自动修复。索引重建不能为无证明记录补签。

### Z06.2 查询接口和授权

建议在 `workspace/execution.rs` 或同层独立模块增加命令，并在 [main.rs](../src-tauri/src/main.rs) 注册。使用现有主窗口 `owner` 核验与后台 I/O 模式，预览子窗口不得调用。下表为语义契约，不是现有接口。

| 命令 | 必要输入 | 输出与拒绝条件 |
| --- | --- | --- |
| `list_task_history` | 当前授权 `projectId`、`queryId`、可选不透明 `cursor` | 每页 10 条，按 `completedAtMs` 降序，同毫秒用稳定 ID 排序。返回只读摘要、来源、状态、下一页游标。游标绑定项目和查询快照，跨项目或过期拒绝 |
| `read_task_detail` 从当前批次打开 | 当前视图身份、`queueId + batchId + itemId + executionId + queryId` | 必须仍属于该批该行，前后两次核验引用，换批或切换后旧回包丢弃 |
| `read_task_detail` 从任务历史打开 | 同项目内宿主签发的只读 `entryId`、`projectId`、`queryId` | 仅查已授权历史索引，不依赖当前恰好选中哪个聊天；客户端不能提供磁盘路径或任意读文件参数 |

页面为每个弹层实例生成独立查询代次。返回时同时验证弹层存活、查询 ID、项目和目标项。展开 A 后快速点 B、关窗、切区或翻页，A 迟到不得覆盖 B。读取超时仅提示一次，重试按钮只重发只读查询。换批不应取消另一处项目历史列表的合法查询。

### Z06.3 展示、复制及容量

- 在「CC 任务流」相邻位置增加「任务历史」，不移动已有语音、自动压缩、远程办公等无关入口。优先复用同端现有弹窗、关闭按钮和下拉样式。选用 React 宿主弹窗时，iframe 只发送 `taskHistory/open`，列表与详情在宿主调用 Tauri；不要再实现第二套 iframe 历史页。若在共享脚本新增模块，必须同步 [资源清单](../packages/chat-ui/assets.js)、入口模板和打包校验。
- 列表显示标题、来源、状态、完成时间。详情按顺序显示「原任务 → 附件名称 → 中间回复 → 最终答复」。只有可复制的正文才显示复制按钮；每条中间回复单独复制，复制最终结果不包含标题、时间、统计或中间回复。复制成功必须收到剪贴板成功回执。
- 批次行内详情和历史详情复用同一服务。原行一次展开一项，保留列表滚动和键盘焦点。无结果、读取中、读取失败、校验失败、已截断各有不同状态。长代码内滚动，文件名可断行，Esc 逐层关闭并归还触发按钮焦点。
- 建议按 Unicode 字符限制：标题 120，预览 160，中间回复最多 200 段且合计 64,000 字符，原任务与最终答复各最多 64,000 字符，最多 32 个安全附件名。单条详情序列化上限 1 MiB；超限按完整字符和片段边界截断并标注。显示或复制截断结果必须明示「复制已保存部分」，不能称为完整答复。原聊天可见内容不因索引限额被删除。
- 列表分页只读取必要索引；详情按需读取。禁止窗口启动时全量扫描所有项目历史。重建缺失索引仅在用户请求时进行，分批、可取消，不能长时间持有区域写锁。归档只读，已失去项目授权则拒绝访问。

**Z06 通过条件：** 两个同名项目、每个两个会话、相同标题和时间戳能正确区分；21 条记录分页为 `10 + 10 + 1`，无重复漏项。完整性反例、迟到详情、跨区归属、索引失败和复制失败均有测试。只读操作前后调度版本、原始聊天、草稿和 CLI 输入次数不变。

<a id="z07"></a>
## Z07｜联合验收、兼容、回退与交付

### Z07.1 必须提前准备的夹具

- 复用 [受控 CLI](../tests/fixtures/runtime-cli.mjs)、[流式测试](../src-tauri/src/runtime/tests/streaming.rs)、[断点测试](../src-tauri/src/runtime/tests/checkpoints.rs)、[FIFO 测试](../src-tauri/src/runtime/tests/fifo.rs)、[存储恢复测试](../src-tauri/src/storage/tests/recovery.rs)。新增可控时钟、可暂停写入的通道、延迟到达的快照和内容相同但 ID 不同的样例。
- 浏览器复用 [execution.spec.ts](../tests/browser/execution.spec.ts)、[shortcuts.spec.ts](../tests/browser/shortcuts.spec.ts)、[conversations.spec.ts](../tests/browser/conversations.spec.ts)、[attachments.spec.ts](../tests/browser/attachments.spec.ts)。新增 `execution-process.spec.ts`、`queue-batch.spec.ts`、`task-history.spec.ts`。模拟 IPC 必须返回独立快照，不能把同一个可变对象同时交给宿主和 UI。
- 使用全新的临时项目，至少两项目、两区域、两个会话。单测和联调不访问真实工作区历史，不读取业务密钥。回环模型只监听本机，使用合成工具调用、命令和非敏感图片。计数日志只记测试编号、状态、时刻、次数与布尔结果，不记录提示原文、原始输出、用户路径或附件。

### Z07.2 最少回归矩阵

| 用例 | 触发与观察 | 通过标准 |
| --- | --- | --- |
| R01 | 单次问答、无工具、重开 | 直接显示答案和至多一份真实用量，没有空折叠区 |
| R02 | 三请求、同文、工具交错、晚到用量 | 三组归属准确；同文不误删；整轮汇总不追加 |
| R03 | 父子请求复用调用名，父任务未结束 | 子回复不成为父答案；子统计不重复相加 |
| R04 | 手动折叠后持续流式输出，再成功、再展开 | 不自动撑开；只在整项成功时自动折一次；可重新查看 |
| R05 | 阶段文本后 400、无效工具参数、断线、停止 | 固定原因只出现一次；无虚构答案或全零统计；未知保留核对入口 |
| R06 | 两区并发，切区、重挂、午夜、静默和迟到活动 | 局部时间准确；不串区、不继承，不多一帧 stdin |
| R07 | A/B/C，删除 B，D 入队，同 ID 重交 | 保留 `#1、#3、#4`，分母正确，重复提交不变 |
| R08 | C 结算与 D 提交交换顺序；D 写入失败 | 分别得到原批 `#4` 与新批 `#1`；失败保留原批和草稿 |
| R09 | A 失败、B 等待、手动暂停、修复损坏附件 | 失败不算成功；未解除暂停前不派发下一项 |
| R10 | `claimed`、`written` 后分别中断重启 | 均不猜成功、不自动重放；操作只绑定原执行 |
| R11 | 保存聊天后队列保存失败，或终态保存后通知丢失 | 前者待核对，后者恢复已提交结果；不生成第二个终态 |
| R12 | 三步 `1/2/3`、同项压缩和普通队尾 | 过程一组，最终仅 `3`；压缩不增任务和步数，队尾不插队 |
| R13 | 纯文字、错误 ID、重复状态、回退状态轮换 | 最多 3 次额外请求；一次暂停提示；当前步骤、计数可恢复 |
| R14 | 等待 4 秒期间暂停、关闭、用户继续、队尾追加 | 同一时刻最多一个有效票据；无多发、漏发、跨会话或复活旧执行 |
| R15 | 工具耗时超过间隔、授权未决、付费任务已受理 | 定时器不替代终态；交互可操作；不自动重复收费调用 |
| R16 | 图片通知、结果投递、Read、缺图、SVG、切回 | 仅投递产生一条 `image-result-`；不换批、不重发、不按历史路径重读 |
| R17 | 详情同前缀换尾、跨项目定位、历史缺失、旧版无证明 | 不显示未核验全文，不把阶段回复当结果，不影响队列 |
| R18 | 搜索隐藏内容、复制、换语言、滚动时后台更新 | 焦点选区和锚点保留；无二次授权；纯时间和统计不计未读 |
| R19 | 原有共享回执确认、旧客户端样例、错误会话订阅 | 无新增桌面私有字段外发；ACK 不增版本；旧订阅不具备控制权 |
| R20 | 旧格式、缺字段、未知展示版本、损坏队列 | 旧消息可读；可选展示降级；核心队列损坏拒绝执行；无静默重建 |

### Z07.3 样式和性能验收

1. **先看参照。** 本地浏览器实际打开扩展隔离参考页、ZoneCode 改前页面和改后目标页。参照相邻工具卡、任务流标题、队列按钮与现有弹窗；用户三张截图分别只用于核对分请求统计、过程收起和时间位置。记录浏览器、主题、语言、聊天容器实际宽度，不只记录窗口宽度。
2. **实际触发。** Chromium 和 WebKit 各测 320 / 760 px 聊天容器、浅色与深色；强制高对比使用支持环境并注明。七语言检查长任务名、德语按钮、长路径、长代码、超过 50 项列表。分别测试悬停、Tab、Enter、Space、Esc、文字选择、复制、输入法、编辑、暂停、继续、停止、切区、图片放大与关闭。
3. **可量化检查。** 时间数字宽度稳定，无日期；状态与时间不分离；列表滚动时标题固定；聊天容器 `scrollWidth - clientWidth ≤ 1px`，代码块可单独横向滚动。时间变化不重建原行，执行中编辑框 DOM 身份、选区和草稿不变。自动折叠前用户上翻时记录首个可见锚点，折叠后优先保持该锚点，不强制滚到底部。
4. **性能测试。** 用 1,000 个正文增量、50 个工具和 55 行队列统计 `load_area`、时间节点写次数、队列保存次数、`message/patch` 字节与渲染耗时。按帧合并可见增量、终态前刷完；不能每个增量克隆全部历史和图片。分别记录改前改后，发现明显回退先定位再交付。
5. **无障碍。** 纯图标按钮必须有本地化可访问名称，折叠状态同步 `aria-expanded`，状态同时有文字和形状。仅关键状态变更进入 `aria-live`，时钟不逐秒播报。切换主题不重建任务或重新请求数据。

### Z07.4 执行命令与证据

以下命令在仓库根目录执行。先确认本机已有锁定依赖和浏览器，缺依赖记录阻塞，不擅自下载、安装或调用真实收费供应商。新增测试文件落地后再运行对应定向命令。

```sh
npm run typecheck
npm test
CARGO_NET_OFFLINE=true npm run test:protocol
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets -- -D warnings
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --offline --all-targets --features lifecycle-probe -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1
npm run test:e2e -- execution.spec.ts shortcuts.spec.ts conversations.spec.ts attachments.spec.ts --workers=2
npm run test:e2e -- execution-process.spec.ts queue-batch.spec.ts task-history.spec.ts --workers=2
npm run test:e2e -- --workers=3
```

真实 CLI 验收先使用已有的 `ZONECODE_TEST_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 隔离夹具，并逐个确认 `#[ignore]` 说明。仅选择依赖本地回环的测试，不运行会联网下载工具的全部忽略用例。需要对照另一版已验证二进制时，仅对支持的测试使用对应夹具，记录实际版本，不用一组结果冒充两版。

```sh
cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib -- --ignored --test-threads=1 installed_toolbar installed_workflow_and_compaction installed_responses_cache installed_image_server installed_read_image installed_relay_failures installed_conversation_handoff
```

新增 `installed_three_step_projection`、`installed_no_progress_budget` 两个隔离联调用例，记录实际 stdin 用户帧、控制帧、上游 HTTP 请求、各类工具调用、提交数、物理执行数及整项结果数。三个步骤不等于三个 HTTP 请求。仅查看或重挂前后专门做计数差分。

建议验收报告写入 `docs/verification/chat-execution-task-flow.md`，截图放同名子目录；临时日志放 `tests/.data/chat-execution-task-flow/`。报告逐项填写，不把计划勾选当验证结果：

```text
用例编号 / 构建与平台 / 入口 / 使用的夹具或真实 CLI 版本
参照对象 / 容器宽度 / 语言与主题 / 实际操作
预期 / 实际 / 用户输入帧增量 / 模型请求增量 / 队列版本变化
结论：通过、失败、阻塞或未测 / 截图或脱敏断言 / 遗留问题与复测结果
```

### Z07.5 兼容和回退

- **先读再写。** 先加入新旧格式样例和兼容读取，再启用写入；新字段可缺省。`serde(default)` 只能保证新版读旧数据，不保证带 `deny_unknown_fields` 的旧程序能读新版。以旧解析器对新样例实测；不兼容时明确禁止直接降级覆盖。
- **分开验证核心和展示。** 批次格式未知、缺行、引用错误、版本过期时，丢弃展示副本，仅从可证实的活动项生成临时清单。旧任务没有原始时间、步骤归属或请求统计时不补造。队列核心归属、版本、结果引用冲突仍然阻止派发。
- **关闭功能不等于回滚数据。** 先停自动续推并撤销尚未认领的票据，保留已认领项的核对要求；再切回兼容渲染和旧队列展示。保留能读新格式的原生版本，不删字段、不清队列、不依据日志回放 CLI。若确需旧二进制，先在隔离副本验证数据兼容及恢复方案，经单独确认再处理。
- **禁止交付的情形。** 跨会话串写、重复发送或收费、未知自动续推、丢草稿、失败冒充成功、授权入口被折叠、历史打开可执行、详情越权、私有内容泄露，任一存在即阻止交付。未验证的平台单列，不宣传全平台通过。

## 四、可直接用于建立实施任务流的说明

以下文字供后续明确启动开发时使用；阅读或编写本文不启动任务。

> 在 ZoneCode 仓库按 `docs/chat-execution-task-flow-implementation.md` 实施。只建立 Z01、Z02、Z03、Z04、Z05、Z06、Z07 七个任务，使用本文标题和依赖顺序。Z05 中的 `reply-one / reply-two / reply-three` 仅为隔离验收数据，不能当成本次开发任务。每步先检查当前源码，补失败用例，再改实现，最后记录真实证据。遇到未知执行、收费风险、数据不兼容或验收阻塞时停止并说明，不通过重发、清空数据或放宽断言绕过。仅修改 ZoneCode，不安装、不推送、不发布。
