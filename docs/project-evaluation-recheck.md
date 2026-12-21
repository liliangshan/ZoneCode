# ZoneCode 修复复查报告（Z24～Z37 独立核验）

> **复查基线**：ZoneCode `0.1.0`（本地工作树，Git `HEAD` 仍为 `75a9362`） · 复查日期：2026-12-19 · 复查对象：[评估报告](project-evaluation-report.md) 落地实施 [实施方案](project-evaluation-implementation.md) 与 [实施验收](verification/project-evaluation-implementation.md) 对应的 Z24～Z37 源码变更。
>
> **总体结论**：主体修复质量高，原 1.3 提交恢复主干与大部分 P0/P1/P2 项均已给出扎实实现；但独立对抗性源码排查仍发现 **4 项高危（含 1 项 Windows 链接失败隐患与 3 项并发/提交状态机死锁或校验缺口）、6 项中危回归或边界缺陷、5 项低危收尾项**。本文仅作复查与问题定位，未修改业务源码。

| 严重度 | 数量 | 编号索引 | 建议处理方式 |
| --- | ---: | --- | --- |
| **高危（High）** | 4 | R-H1、R-H2、R-H3、R-H4 | 优先修正并补入正式回归用例 |
| **中危（Medium）** | 6 | R-M1～R-M6 | 确认范围后分批修正（含共享扩展兼容与解析回归决策） |
| **低危（Low）** | 5 | R-L1～R-L5 | 随相关模块顺手收尾，或作为后续发布前置跟踪 |

---

## 一、本次独立实跑验证范围

| 门禁 / 套件 | 本次结果 | 说明 |
| --- | --- | --- |
| `npm run typecheck` / `npm run typecheck:chat` | 通过 | TS 外壳 + 4 份受检聊天 JS 均 0 错误 |
| `npm test` | 27/27 通过 | 含 Z34 桌面聊天 7 语言词表与协议校验 |
| `node --test tests/verify.test.mjs` | 14/14 通过 | 含 Z27/Z33/Z36 验证器自测 |
| `npm run build` / `node tests/verify.mjs --plan` | 通过 | 生产 Web 构建成功（仍保留 >500 kB 分块警告）；计划含 6 组 22 步 |
| `python3 -I scripts/notices.py --check` | 通过 | 69 npm / 318 Rust crates / 222 去重声明一致 |
| `cargo fmt --check` | 通过 | 0 格式差异 |
| `cargo clippy --locked --offline --all-targets -- -D warnings`（默认 & `lifecycle-probe`） | 双配置通过 | 均 0 告警 |
| 非回环 Rust 专项（`z24_`、`z25_`、`z26_`、`z32_` 非回环子集） | 28/28 通过 | `z24_` 2/2、`z25_` 6/6、`z26_` 3/3、`z32_`（`public_https`/`import`/`poison`/`atomic_saves`）17/17 |
| **本环境未实跑项（不计作通过）** | 未跑 | 绑定 `127.0.0.1` 的 Rust 回环单测（Z29/Z30/Z31/`relay` 3 例，沙箱拦截回环连接）、`isolated_secure_roundtrip`（系统 Keychain）、Playwright 双引擎回归、Windows 实机编译与测试 |

---

## 二、已验证修复扎实的核心部分

1. **Z28 聊天正文 HTML 注入面清零**：聊天正文、Markdown、工具结果与 Diff 已改用纯 DOM 节点构建（无用户/模型文本进入 `innerHTML`）；[main.js](../packages/chat-ui/legacy/main.js#L3035-L3080) 的 `webLink`/`fileLink` 有效拦截 `javascript:`、`vbscript:`、`data:`、`blob:`、`file:`、`//`、`\\`、控制字符与双引号属性注入；[chatImages.ts](../src/bridge/chatImages.ts#L8-L62) 按挂载 UUID 隔离图片令牌并校验 PNG/JPEG/GIF/WebP 魔数，阻断伪装 SVG。
2. **Z24/Z25 提交后读回与直接命令未受理恢复主干**：[submission.rs](../src-tauri/src/runtime/submission.rs#L598-L687) 将入队后读回失败稳定映射为 `Error::DurabilityUncertain`；[unadmitted.rs](../src-tauri/src/runtime/queue/unadmitted.rs#L6-L171) 的 `PendingClaim` 完整绑定 `owner`/`queue`/`version`/`item`/`submission`/`draft`/`origin`/`revision` 及全量队列指纹，覆盖 `expected.1` 与 `expected.1 + 1` 两阶段防篡改；`Dispatch::Initial` 已切为 `Publication::Guarded`。
3. **Z29/Z30/Z31 进程与并发主干**：macOS [launch.rs](../src-tauri/src/runtime/launch.rs#L298-L315) 用 `waitid(..., WEXITED | WNOHANG | WNOWAIT)` 探测而不提前回收僵尸，避免 `kill(-pgid)` 前 PID 复用；[vault/mod.rs](../src-tauri/src/storage/vault/mod.rs#L357) 使用独立 OS 线程解锁，不阻塞单线程代理运行时；[providers/images/mod.rs](../src-tauri/src/providers/images/mod.rs#L458-L496) 退出可即时中止在途请求且 `retry(never)` 不重发计费调用；[sessions.rs](../src-tauri/src/storage/sessions.rs#L496-L766) 的报告 ACK witness 与普通队列写隔离严谨。
4. **Z32 SSRF / Relay / Import**：[public_https.rs](../src-tauri/src/public_https.rs#L11-L69) 逐条对照 IANA IPv4/IPv6 特殊用途地址表全部准确；[relay.rs](../src-tauri/src/runtime/relay.rs#L51-L185) 改用 `ring::hmac::verify` 恒定时间校验并拒绝重复或冲突头；[import.rs](../src-tauri/src/storage/import.rs#L94-L222) 双端 TOCTOU 防护逻辑及 `windows-sys-0.61.2` 类型核对均正确。
5. **Z27/Z33/Z36 门禁、接口与文档**：[`.gitignore`](../.gitignore#L1-L2) 已排除任意深度 `.LLSOAI/`；`npm run verify` 与 [verify-inventory.mjs](../tests/verify-inventory.mjs)（540 候选文件、101 篇文档、2343 处本地链接）闭环；[index.d.ts](../packages/chat-ui/index.d.ts#L43-L45) 与 [index.js](../packages/chat-ui/index.js#L48-L116) 接口对齐并阻断卸载后迟到回调；[ARCHITECTURE.md](ARCHITECTURE.md) 与 [verification-ci.md](verification-ci.md) 与源码吻合。

---

## 三、独立复查发现的残余缺陷与回归

### 🔴 高危（High）

#### R-H1. 【Z29 Windows 链接隐患】`NtResumeProcess` 静态链接 `ntdll.lib` 在标准 Windows SDK 下极易失败
- **位置**：[固定符号解析](../src-tauri/src/runtime/launch/job.rs#L23-L46)、[挂起创建和绑定](../src-tauri/src/runtime/launch/job.rs#L86-L105)、[失败回收](../src-tauri/src/runtime/launch/suspended.rs#L5-L36)、[Cargo.toml](../src-tauri/Cargo.toml#L54-L61)。见[本轮修补验收及 Windows 未测项](verification/project-evaluation-recheck.md#rh1)。
- **问题事实**：
  - `job.rs:24-27` 直接声明 `#[link(name = "ntdll")] unsafe extern "system" { fn NtResumeProcess(process: HANDLE) -> i32; }`。
  - 经对照本地 `windows-sys-0.61.2`，该 crate 无 `NtResumeProcess` 声明；标准用户态 Windows SDK（非 WDK）附带的 `ntdll.lib` 在多个 MSVC 工具链版本中不导出该未公开符号，Windows 原生构建时极易报 `LNK2019: unresolved external symbol NtResumeProcess`。
  - 其余 Windows 条件编译（`JOBOBJECT_EXTENDED_LIMIT_INFORMATION`、`AssignProcessToJobObject`、`SetInformationJobObject`、`TerminateJobObject`、`CREATE_NO_WINDOW | CREATE_SUSPENDED`、`Job(OwnedHandle)` 句柄所有权与 `Send + Sync`）均已核对可编过；但 `CreateJobObjectW` 依赖 `Win32_Security`，当前仅靠 `Win32_Security_Credentials`/`Win32_Security_Authorization` 传递启用。
- **建议修复**：在 `Cargo.toml` 显式启用 `Win32_Security` 与 `Win32_System_LibraryLoader`，改用 `GetModuleHandleW("ntdll.dll")` + `GetProcAddress("NtResumeProcess")` 动态解析（解析失败按 fail-closed 终止已挂起子进程并返回错误）。

---

#### R-H2. 【Z30 并发预留泄漏】`registry.starting` 缺少 RAII 清理守卫，异常早退将永久锁死区域与退出
- **位置**（链接指向修补后实现）：[启动预留](../src-tauri/src/runtime/mod.rs#L492-L538)、[切代](../src-tauri/src/runtime/mod.rs#L551-L589)、[私有槽发布](../src-tauri/src/runtime/mod.rs#L591-L631)、[预留回滚](../src-tauri/src/runtime/reservation.rs#L174-L232)、[关闭盘点](../src-tauri/src/runtime/closing.rs#L155-L165)。见[本轮修补验收](verification/project-evaluation-recheck.md#rh2)。
- **触发路径与后果**：
  - `ensure()` 移出旧 `slot` 并向 `registry.starting` 写入 `StartPhase::Recover` 预留后释放注册表锁，随后在 [L515](../src-tauri/src/runtime/mod.rs#L519) 执行 `let mut current = previous.lock().ok()?;`。
  - 一旦 `previous` 遇锁中毒直接 `?` 早退（或 `reconcile_retry` / `replace_slot:574` `finish_idle` / `start_reserved:600` `start` 发生 panic），`registry.starting` 中的预留永远不会被移除。
  - 残留的 `Recover`/`Spawn` 预留会导致该区域后续所有 `ensure`/`open`/`retry` 永久返回旧快照无法重建，且 `Registry::begin`（[closing.rs](../src-tauri/src/runtime/closing.rs#L159-L165)）因 `phase != Prepare` 永久返回 `ProjectBusy`，导致项目无法关闭/归档，甚至阻塞全应用 `begin_exit`。
- **建议修复**：为 `registry.starting` 引入 RAII `Drop` guard（正常提交时 `defuse`/`commit`，任意早退或 panic 自动清理对应代次预留；若 `previous` 未恢复则按规则回插或隔离）。

---

#### R-H3. 【Z26 前端永久锁死】不确定提交落入非 `'manual'` 暂停或跨代 `null` 查证无法解锁
- **位置**（行号保留复查时基线，链接指向修补后实现）：[跨代查无](../src/bridge/submissionEvidence.ts#L87-L102)、[队首管理](../src/bridge/execution.ts#L514-L530)、[窗口级待提交表](../src/bridge/layoutHost.ts#L364-L365)。见[本轮修补验收](verification/project-evaluation-recheck.md#rh3)。
- **触发路径**：
  1. **非 `manual` 预检暂停死锁**：空队列普通提交（`g1`）在 `commit_user` 保存 v2 后，`Dispatch::Initial` 命中附件损坏或模型失效预检暂停为 `paused="attachment"|"failed"` 并遇 `DurabilityUncertain`；重试 CLI 换代至 `g2` 确认 v3 后，`reconcileSend`（[L69-L70](../src/bridge/submissionEvidence.ts#L131-L141)）因 `runtime.generation !== p.generation` 且 `q.paused !== 'manual'` 返回 `undefined`。随后 `canResolveSend` 返 `false`（`owner()` [L384](../src/bridge/execution.ts#L396-L401) 也硬编码 `queue.paused !== 'manual'`），结果 `canManage=false`、输入和发送按钮永久禁用；由于 `sends` 绑定整个窗口生命周期（[layoutHost.ts](../src/bridge/layoutHost.ts#L364-L365)），**切区再切回仍永久锁死**。
  2. **未落盘超时跨代死锁**：`submitOnce` 超时且后端未落盘（`lookup_submission` 返回 `null`），即使旧代 `g1` 已终止并切到 `g2 > p.generation`（旧代不可能再写入），`reconcileSend` 缺少 `r === null` 的跨代释放分支，`waiting` 永久滞留窗口级 `sends`。
- **建议修复**：核实 `paused="attachment"|"failed"|"restarted"` 在跨代查证时的合法处置释放条件（允许显式管理队列解锁，同时保持不自动重发）；对 `r === null` 且确认 `runtime.generation > p.generation`、无待恢复状态及同 ID 队列项时提供明确的释放/保留草稿路径，并补双引擎回归测试。

---

#### R-H4. 【Z24/Z25 后继认领缺守卫 + `flow_delay.rs` 同版校验缺口】
- **位置**（行号保留复查时基线，链接指向修补后的对应实现）：[queue.rs](../src-tauri/src/runtime/queue.rs#L1224-L1248)、[flow_delay.rs](../src-tauri/src/runtime/flow_delay.rs#L14-L65)、[L582-L626](../src-tauri/src/runtime/flow_delay.rs#L511-L557)、[L690-L694](../src-tauri/src/runtime/flow_delay.rs#L523-L537)
- **问题事实**：
  1. **`Dispatch::Successor` 仍走 `Publication::Ordinary`**：`advance_committed`（Resume/Review 后）与 `prepare_successor`（上轮结束后）派发的后继项在 [queue.rs](../src-tauri/src/runtime/queue.rs#L1224-L1248) 落入 `Publication::Ordinary`，目录同步失败时不会写入 `writer.uncertain`——`view_snapshot` 仍会以 `queuePending=false` 提前暴露未确认 v3，且恢复时 `session.confirm_queue(&q)`（[flow_delay.rs](../src-tauri/src/runtime/flow_delay.rs#L511-L557)）因无 witness 沦为空操作。
  2. **`flow_delay.rs` 四处同版校验缺口**：
     - [L612-L622](../src-tauri/src/runtime/queue/unadmitted.rs#L69-L103)：`Boundary::Waiting` 漏检 `item["state"] == "dispatching"`（对比 `Boundary::Flow` L610 有 `(held || item["state"] == "dispatching")`），且两者在 `head.is_some()` 分支均未校验 `target.proof`/内容摘要；
     - [L137-L141](../src-tauri/src/runtime/flow_delay.rs#L33-L65)：`waiting_proof` 仅哈希 `q.items`，未覆盖 `submissions`/`results`/`pending_reports`/`continuation`；
     - [L583-L585](../src-tauri/src/runtime/flow_delay.rs#L511-L521)：`q.items.is_empty()` 在校验 `q.queue_id`/`q.head`/`q.version` 前直接返回 `Ok(())`；
     - [L690-L694](../src-tauri/src/runtime/flow_delay.rs#L523-L537)：`q.head.is_none() && q.paused.is_some()` 分支直接穿透返回 `Ok(())`，跳过版本与内容核对。
- **建议修复**：将 `Dispatch::Successor` 纳入与 `Dispatch::Initial` 一致的守卫与 witness 保护；补齐 `flow_delay.rs` 上述四处状态、摘要与早返分支校验并加反例单测。见[本轮修补验收](verification/project-evaluation-recheck.md#rh4)。

---

### 🟠 中危（Medium）

#### R-M1. 【Z35 潜在异常】`layout.js` `readingLine` 节点校验顺序错误
- **位置**：[阅读行定位](../packages/chat-ui/layout.js#L22-L56)。见[本轮修补验收](verification/project-evaluation-recheck.md#rm1)。
- **问题事实**：L25 `if (caret) range.setStart(caret.offsetNode, caret.offset);` 写在 L26 校验 `nodeType !== 3` 之前。当 `(x, y)` 命中 `offsetNode === null` 或 `<textarea>`（如展开的重发编辑框，其 `caret.offset` 为文本字符索引而非子节点索引）时，`range.setStart` 会直接抛出未捕获的 `TypeError` / `IndexSizeError`。
- **建议修复**：先判断 `if (caret) { if (!caret.offsetNode || caret.offsetNode.nodeType !== 3) return row; range.setStart(caret.offsetNode, caret.offset); }`。

---

#### R-M2. 【Z28 Markdown 解析回归与共享扩展工具链接冲突】
- **位置**（行号保留复查时基线，链接指向修补后实现）：[目标与宿主条件](../packages/chat-ui/legacy/main.js#L3041-L3111)、[标题和未完成目标](../packages/chat-ui/legacy/markdownLinks.js)、[行内解析](../packages/chat-ui/legacy/main.js#L3346-L3430)、[工具路径](../packages/chat-ui/legacy/main.js#L5176-L5208)。见[本轮修补验收](verification/project-evaluation-recheck.md#rm2)。
- **问题事实**：
  1. **合法 Markdown 退化**：
     - [L3319](../packages/chat-ui/legacy/main.js#L3397-L3400) `marks.has(text[start - 1])` 按单字符查表，但 `marks` 存的是 `'**'`/`'__'`/`'~~'`，导致 `**https://example.com**` 无法识别为链接；
     - [L3295](../packages/chat-ui/legacy/main.js#L3372) 与 [L3323](../packages/chat-ui/legacy/main.js#L3348-L3365) 未排除/剥离尾随 `*`/`]`/`}`，`*https://example.com/a*` 会把尾 `*` 拼入 `href`；
     - [L2998](../packages/chat-ui/legacy/main.js#L3041-L3046) `webLink` 拒绝空白与双引号，合法带标题语法 `[a](https://example.com "title")` 被降级为纯文本；
     - [L3309-L3313](../packages/chat-ui/legacy/main.js#L3378-L3384) 行内出现单个未配对 `]` 紧接 `(`（例如在合法链接 `[real](https://example.com)` 之前出现孤立的 `](` 片段）时直接跳到行尾，使同行后续合法链接和强调全部失效。
  2. **共享扩展工具路径自相矛盾**：`isLikelyLocalFilePath`（[L5132](../packages/chat-ui/legacy/main.js#L3064-L3072)）仅匹配 `/`、`~`、`./`、`../`、`A:\`，而 `createToolFileLink` 调用的 `projectFile()`（[L3012-L3014](../packages/chat-ui/legacy/main.js#L3056-L3060)）明确拒绝 `/`、`~`、`:`、`\`、`..`，两者交集只剩 `./...`。桌面端虽未消费 `file/open`，但共享给扩展宿主时，CLI 工具输出的绝对路径链接将全部退化为纯文本。
- **建议修复**：修正裸 URL 边界判断、尾部标点/强调符号剥离、Markdown 链接标题分离及未配对 `](` 处理；明确 `createToolFileLink` 在扩展与桌面两端的路径策略（如仅在项目相对路径或按宿主约定转换，消除 `isLikelyLocalFilePath` 与 `projectFile` 的内部矛盾）。

---

#### R-M3. 【Z26 前端 `blocked` 单向永久锁与旧挂载 `canManage` 漏检】
- **位置**（行号保留复查时基线，链接指向修补后的对应实现）：[execution.ts](../src/bridge/execution.ts#L208-L220)、[L461-L467](../src/bridge/execution.ts#L478-L513)、[L498](../src/bridge/execution.ts#L524-L531)、[L677](../src/bridge/execution.ts#L742-L778)、[L1181](../src/bridge/execution.ts#L1247-L1265)、[L1277-L1281](../src/bridge/execution.ts#L1357-L1367)
- **问题事实**：
  - `blocked` 全文件无重置为 `false` 的路径，例如 `stop_execution` 失败触发 `review()`（L1181）后当前挂载永久锁死输入与 `checkSend`；
  - `review()`（L465）派发 `execution/input { enabled: false }` 未携带 `submissionPending: !!waiting`，会清除 DOM 上的 `data-submission-pending`；
  - `canManage`（L498）与 `change()`（L677）未检查 `blocked`，当 L1277-1281 检测到 `conversationId !== queue.queueId` 置 `blocked=true` 并 `showQueue()` 时，旧会话挂载的 `canManage` 仍为 `true`。
- **建议修复**：将 `blocked` 纳入 `canManage` 与 `change()` 守卫，`review()` 保留 `submissionPending` 标记，并明确 `stop_execution` 等可恢复故障对应的重新读取与解除条件。见[本轮修补验收](verification/project-evaluation-recheck.md#rm3)。

---

#### R-M4. 【Z31 远程 `Intent::Stop` 未受 `access.deadline` 约束】
- **位置**（问题描述保留复查时基线）：[停止请求](../src-tauri/src/remote/registration/operations.rs#L469-L497)、[原会话复核](../src-tauri/src/remote/registration/operations.rs#L513-L547)、[共享授权](../src-tauri/src/runtime/shared.rs#L350-L485)、[停止与结算](../src-tauri/src/runtime/shared.rs#L997-L1108)、[管道准入](../src-tauri/src/runtime/stream.rs#L1320-L1347)、[等待与超时处置](../src-tauri/src/runtime/stream.rs#L1544-L1649)。见[本轮修补验收](verification/project-evaluation-recheck.md#rm4)。
- **问题事实**：`answer`、`with_photos`、`send_preview` 均以 `timeout_at(a.deadline.into(), ...)` 限时；唯独 `Intent::Stop` → `shared_stop` 直接等待 `stop_checked` 的硬编码 6s 超时。即使 `access.deadline` 已过或账号已登出，若 CLI 未及时回终态，`stream.rs:1477` 仍会执行 `instance.fail(Failure::Timeout)` 强杀 CLI 进程；且 `stop_checked` 未检 `registry.closed/exiting/closing`。
- **建议修复**：将 `shared_stop` 接入 `access.deadline` 截止约束并在超时/降级前复查授权与关闭状态。

---

#### R-M5. 【Z24 `submission.rs` 漏检 `q.head` 与 `q.items[0]` 位置一致】
- **位置**：[队首与索引](../src-tauri/src/runtime/submission.rs#L74-L144)、[处置判定](../src-tauri/src/runtime/submission.rs#L156-L310)、[最终读回](../src-tauri/src/runtime/submission.rs#L634-L687)。见[本轮修补验收](verification/project-evaluation-recheck.md#rm5)。
- **问题事实**：`disposition` 用 `q.items.iter().filter(same)` 查任意下标后只核对 `q.head == Some(r.item_id)`，未验证 `q.items.first() == Some(item)`；`final_receipt`（L504）只检查 `saved.items.first()` 的字段而未确认 `row["itemId"] == json!(r.item_id)`；`waiting` 分支未拒绝 `q.head == Some(r.item_id)`，且存在 `item` 时未检 `q.results` 冲突。
- **建议修复**：强制队首位置 `q.items.first()` 与 `r.item_id` 对齐，并在 `waiting` 分支拒绝 `q.head == Some(r.item_id)` 及结果表冲突。

---

#### R-M6. 【Z29/Z30 退出时 `StartPhase::Spawn` 并发拉起孤儿竞态】
- **位置**（问题描述保留复查时基线）：[预留守卫](../src-tauri/src/runtime/reservation.rs#L94-L124)、[Relay 与子进程](../src-tauri/src/runtime/mod.rs#L715-L739)、[管道接管](../src-tauri/src/runtime/process.rs#L165-L195)、[关停协调](../src-tauri/src/runtime/shutdown.rs)、[退出重试](../src-tauri/src/runtime/closing.rs#L567-L635)、[桌面审批](../src-tauri/src/workspace/background.rs#L174-L254)。见[本轮修补验收](verification/project-evaluation-recheck.md#rm6)。
- **问题事实**：`shutdown()` 置 `closed = true`、清空 `starting` 并回收已发布 `slots` 后即返回，不等待正在 `StartPhase::Spawn` 中执行 `launch::spawn` 的线程进入发布检查；macOS 上随后执行 `app.exit(0)` 时，刚拉起的子进程可能尚未触发 `Drop` 即沦为孤儿。另 [runtime/mod.rs](../src-tauri/src/runtime/mod.rs#L715-L724) 在关停检查（L713-725）前即提前启动 `Relay`，顺序可后移。
- **建议修复**：在 `shutdown()` 中等待在途 `StartPhase::Spawn`（带短上限预算）或在 `launch::spawn` 前后检查 `closed` 并收敛已创建句柄；同时将 `Relay` 启动移到关停检查之后。

---

### 🟢 低危（Low）

#### R-L1. 【Z34 焦点与文案收尾遗漏】
- **位置**（问题描述保留复查时基线）：[供应商开关和删除](../src/settings/ProviderDetails.tsx#L159-L171)、[模型开关](../src/settings/ProviderDetails.tsx#L182-L186)、[历史操作](../src/shell/HistoryActions.tsx#L40-L69)、[采样](../src/settings/ModelEditor.tsx#L56-L62)、[工具词表](../packages/chat-ui/legacy/main.js#L619-L657)、[桌面恢复按钮](../packages/chat-ui/legacy/main.js#L749-L751)、[共享模板](../packages/chat-ui/legacy/index.html#L148)、[缓存切语](../packages/chat-ui/legacy/main.js#L2123-L2142)。见[本轮修补验收](verification/project-evaluation-recheck.md#rl1)。
- **问题事实**：
  1. `ProviderDetails.tsx:166` “删除供应商”按钮调 `openEditor({ kind: 'deleteProvider' })` 未传 `e.currentTarget`，取消删除时失焦；L177-178 单模型开关保存禁用自身后未记录复焦目标（L154 供应商开关另缺 `role="switch"`/`type="button"`）。
  2. `HistoryActions.tsx:106-107` 键盘激活“导出 Markdown”/“重置上下文”关闭菜单后未将焦点归还 `trigger.current`。
  3. `ModelEditor.tsx:9-12` `sampling` 四个下拉项硬编码英文；`main.js:4828-5027` 桌面工具详情若干字段名（`desc`/`timeout`/`mode`/`size` 等）仍硬编码英文。
  4. `main.js:2157` 桌面动态把 `task-restore-clear` 设为 `t('flowNew')`，但 `index.html:148` DOM 保留 `data-i18n="restoreClear"`，弹窗打开时切语会被 `applyI18n()` 覆写回 `restoreClear`；`showCacheSolutionDialog`（[main.js](../packages/chat-ui/legacy/main.js#L2132-L2142)）切语不刷新步骤文案。

#### R-L2. 【Z33 扩展适配器释放守卫微缺口】
- **位置**（问题描述保留复查时基线）：[直接端口守卫](../packages/chat-ui/adapters/vscode.js#L47-L57)、[挂载守卫](../packages/chat-ui/index.js#L114-L116)、[局部检查清单](../tsconfig.chat.json#L5-L16)、[源码注错及释放反例](../tests/verify.test.mjs#L70-L155)。见[本轮修补验收](verification/project-evaluation-recheck.md#rl2)。
- **问题事实**：`postMessage`/`setState` 均检查 `if (live)`，唯独 L50 `getState: () => api.getState()` 在 `dispose()` 后未拦截（经 `mountChat` 调用会被 `index.js:114` 拦住，直接调适配器则穿透）。另 `layout.js`、`taskEvidence.js` 尚未纳入 `tsconfig.chat.json`。

#### R-L3. 【Z32 锁中毒后的状态视图残留】
- **位置**（问题描述保留复查时基线）：[注册表隔离](../src-tauri/src/runtime/mod.rs#L349-L354)、[计划失效](../src-tauri/src/runtime/reservation.rs#L24-L35)、[状态快照](../src-tauri/src/runtime/mod.rs#L759-L801)、[关闭确认](../src-tauri/src/runtime/closing.rs#L324-L339)、[在途停止](../src-tauri/src/runtime/closing.rs#L361-L431)。见[本轮修补验收](verification/project-evaluation-recheck.md#rl3)。
- **问题事实**：`Registry::quarantine()` 未清空 `self.closing`（提交仍被拦截，但 `pending_close`/`live_confirmation` 仍返回旧 `ClosePlan`）；`Runtimes::states()` 未在 `registry.closed` 时返回空列表，仅 `registry` 中毒时 UI 仍看到旧槽位存活。

#### R-L4. 【Z30 残留测试标准错误输出】
- **位置**（问题描述保留复查时基线）：[公共重试预留](../src-tauri/src/runtime/mod.rs#L462-L521)、[独立跨区测量](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency/submissions/peer.rs)。见[本轮修补验收](verification/project-evaluation-recheck.md#rl4)。
- **问题事实**：`#[cfg(test)]` 内的 `eprintln!("Z30 retry_reserve_us=...", ...)` 留在公共路径中，导致所有 Rust 单测运行时刷屏打印，建议移除或限定在专属基准用例内。

#### R-L5. 【Z29/Z36 未覆盖外部前置与待定事项】
- **本轮核对**：[组外持管道与关停重试](../src-tauri/src/runtime/tests/closing/ownership.rs#L330-L427)、[原页重试](../tests/browser/closing.spec.ts#L230-L252)、[联合验收及外部限制](verification/project-evaluation-recheck.md#rl5)。以下保留复查时基线。
- **问题事实**：
  1. macOS 进程组依赖 `process_group(0)`，若孙进程主动 `setsid()`/`setpgid()` 且继承 `stdout`，`reader` 仍可能阻塞至关闭超时（属 Unix 进程组固有边界，文档已注明，但需关注关闭重试出口）。
  2. 源码仍未入库（`HEAD` 为 `75a9362`），[inventory.md](verification/project-evaluation-implementation/inventory.md) 检出 207 张历史/参考 PNG 含路径/标识/元数据待人工核定；Windows 实机编译与验证、托管 CI 及 [M5.2](verification/m5-2.md) 中控归属仍为待满足前置条件。

---

## 四、建议修补顺序（待你审定）

| 批次 | 编号 | 内容摘要 | 验收重点 |
| --- | --- | --- | --- |
| **批次 1（状态机与崩溃/锁死止血）** | R-H2、R-H3、R-H4、R-M3、R-M5 | `registry.starting` RAII guard；`submissionEvidence.ts` 非 `manual` 暂停与跨代 `null` 解锁；`Dispatch::Successor` 守卫 + `flow_delay.rs` 四处校验；`blocked` 守卫；`submission.rs` 队首位置对齐 | 补齐对应 Rust 故障注入与双引擎浏览器反例 |
| **批次 2（跨平台编译、退出与前端回归）** | R-H1、R-M1、R-M2、R-M4、R-M6 | `job.rs` 改动态解析 `NtResumeProcess` + 显式特征；`layout.js` 节点类型前移；Markdown 解析与工具链接边界修正；`Intent::Stop` 绑定 `deadline`；退出等待 `StartPhase::Spawn` | 双配置 Clippy + 离线单测 + 双引擎 `chat-content`/`long-conversation`；Windows CI/实机验证 `job.rs` |
| **批次 3（体验收尾与清理）** | R-L1、R-L2、R-L3、R-L4 | 3 处焦点/文案遗漏、`vscode.js` `getState` 守卫、中毒态 `closing`/`states` 清理、删 `Z30 retry_reserve_us` 打印 | `desktop-language` / `providers` / `poison` 回归全绿 |
