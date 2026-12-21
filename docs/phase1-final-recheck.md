# ZoneCode 一期收口复查报告（Z54～Z69）

> **复查日期**：2026-12-21 · **复查对象**：[extension-fixes-recheck-implementation.md](./extension-fixes-recheck-implementation.md)（`Z54`～`Z69`）及对应源码改动（对照 [verification/extension-fixes-recheck-implementation.md](./verification/extension-fixes-recheck-implementation.md)）。
>
> **总体结论**：`Z54`～`Z69` 已把上一轮复查的核心问题基本全部闭环，一期架构底盘已趋稳固。独立源码复核后仅剩 **3 项值得补齐的局部真实缺陷（`P1-1`～`P1-3`）** 与 **3 项小边界补丁（`P1-4`～`P1-6`）**，收完即可作为一期封板基线转入二期开发。

| 分类 | 数量 | 说明 |
| --- | ---: | --- |
| **建议补齐的局部真实缺陷（`P1-1`～`P1-3`）** | 3 | `markdownLinks.js` 纯文本反引号奇偶翻转与 `span.file` 残栈、`change_area` 拆锁期并发改模型假失败与重置误报、原生 `Anthropic` 透传 `self.done` 前裸 `\r` 帧走私 |
| **小边界补丁（`P1-4`～`P1-6`）** | 3 | 故障槽 `conversation_id == None` 致图片事件永久空转、裸链漏中文右单引号 `’` 与无索引 `output_text.done` 待核验、`caughtUp` 普通跨代覆盖与损坏磁盘队列纵深一致 |
| **已验证闭环项** | 10 组 | `Z54`、`Z56`、`Z57` 主干、`Z58`、`Z59`、`Z61`、`Z62`、`Z63` 主干、`Z65`、`Z66` |
| **按约定维持不变** | 3 项 | 单槽中毒不放开 `LocalCleanup`（`F-M2`）、Mac IME 两段 `< 1000 ms` 规则（`F-M3`）、Responses 生产布局不变（`Z49`） |

---

## 一、本地验证覆盖边界

- **已在当前环境实测通过**：
  - `npm run typecheck`、`npm run typecheck:chat`、`npm test`（27/27）、`node --test tests/verify.test.mjs`（16/16）、`npm run build`（主包 `775.80 kB`，保留既有 Vite 分块体积提示）、`python3 -I scripts/notices.py --check`（69 npm / 318 Rust / 222 份声明）；
  - `cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings`（含 `--features lifecycle-probe`）；
  - Rust 非回环定向单测：`providers::tests::terminal_tests`（8/8）、`providers::cli::output`（3/3，含 `z65_`）、`providers::tests::model_tests::layout::slots`（3/3，`z66_`）、`providers::tests::tail_tests::z63_`（3/3）、`runtime::tests::reservations`（8/8），以及应用单测 `z38_only_unattempted_images_stay_in_backlog`（1/1）、`z41_*`（2/2）。
- **未在当前沙盒运行（不得按已验证通过计）**：所有需本机回环 TCP 的 Rust 集成测试（`z54`～`z62`、`z64`、`z65` 回环用例）、依赖 macOS Keychain 的测试、Playwright 双引擎回归及 Windows 原生编译与单测。

---

## 二、`Z54`～`Z69` 核心项闭环核实

- **`Z54`（`F-H1`）**：`output_scope()`（`owns_turn()` + 完整 `CallbackScope` 校验）与 `callback_scope()`（`matches()`）彻底解耦，排空期缓冲帧正常结算且不放宽新回调授权。
- **`Z56`（`F-H3`）**：`Registry::begin` 在循环内逐槽按 `unconfirmed || flow_recovery` 重算 `recovery_pending`，无剩余依据不再拒写、有残留继续阻断。
- **`Z58`（`F-H4`）**：`markdownLinks.js` 奇偶反斜杠消费配合 `main.js` `!(?=\[)` 前瞻，已对齐 `\![` 偏移且无死循环。
- **`Z59`（`F-M5①`）**：同语言 `setChatLanguage` 直接 `return` 零 DOM 写入，切语同步刷新 `composerEl.title`、`compactionToast` 和压缩用量指示器。
- **`Z57` / `Z61` / `Z62`（`F-H6` / `F-L1`）**：`Intent::Stop` 早退路径补齐 `can_publish()`；`shared/controls.rs` 统一队首逻辑停止校验并保留合法终态 `hold_stranded`；`bound_receipt()` 拒绝冲突 `sharedScope` 且保留桌面私有改写后的原号去重；`authorization_deadline_with()` 维持先单调钟后墙钟。
- **`Z63` / `Z65` / `Z66`（`F-H5` / `F-L2` / `F-L3`）**：三协议压缩统一读至 HTTP EOF 并走 `tail_byte()`；`ResponseProgress` + `Tracked` 实现同步 `poll_write` 真实字节计数与三段式错误出口（0 字节 422 / 部分头静音关连 / 完整头后 SSE 错误）；`normalize_system` 移除空系统占位后保留原 `body["system"]` 语义。

---

## 三、建议本轮收尾补齐的缺陷清单

### 🔴 优先修补（3 项真实缺陷）

#### P1-1. `Z68` 纯文本用户消息中，带 `[` 的闭合反引号对触发奇偶翻转与 `span.file` 残栈
- **位置**：[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L34-L75)、[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L89-L95)、[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L126-L132)。
- **触发路径与后果**：
  1. **反引号奇偶翻转**：当 `markdown = false` 且闭合反引号对内打开了目标左括号使 `targetDepth > 0` 时，扫描走到该对的闭合反引号（`i === span.end - 1`），第 37 行因 `!targetDepth` 为假而未跳过，将其当成**新反引号对的开头**向后与下一对反引号的开头配对，翻转整行反引号奇偶性。结果：后续反引号对内部的网址会暴露成可点击 `<a href>`，或末尾独立合法网址被误截断。
  2. **`span.file` 残栈**：当文件示例反引号对（`span.file === true`）内部压入了未闭合的 `(` 到 `parens`/`destinations` 并使 `targetDepth = 1`，退出 `span`（包括第 72 行遇到未闭合引号跳到 `span.end - 1`）时未清理对应栈帧和 `targetDepth`。此后同行只要出现任意带前导空格的引号（例如普通文本里的 `text "quote`），第 66–73 行会误判为仍在目标标题中并跳至行尾放弃扫描，导致其后同一行中的 Markdown 图片或被拒协议链接未入 `links`，内部 URL 退化为可点击裸链。
- **修复建议**：
  - 无论 `targetDepth` 是否为 0，碰到当前 `span` 的闭合反引号（`span && i === span.end - 1`）时都不得将其作为新反引号对的起点重新匹配；
  - 进入 `span` 时记录 `brackets`/`parens`/`targetDepth` 基准水位，在退出 `span.file`（或结束该示例跨度）时恢复残留的未闭合目标栈帧并清空 `span`，确保既不吞掉后续独立链接也不破坏后续图片/非法目标的保护。

---

#### P1-2. `Z60` `change_area` 拆锁进入 1.2 s `finish_idle` 期间，并发改模型/策略致切会话假失败；`reset_context` 落盘后被中断误报“上下文未重置”
- **位置**：[conversations.rs](../src-tauri/src/runtime/conversations.rs#L24-L35)；[mod.rs](../src-tauri/src/runtime/mod.rs#L663-L710)；[workspace/providers.rs](../src-tauri/src/workspace/providers.rs#L73-L130)；[workspace/execution.rs](../src-tauri/src/workspace/execution.rs#L152-L158)。
- **触发路径与后果**：
  1. **配置快照过期假失败**：`change_area` 在 `recovery.write()` 内更新 `startup.areas[key]` 后将含旧配置 `P1` 的 `PreparedArea` 克隆进 `Replacement.prepared`，随后释放 `recovery.write()` 进入最长 1200 ms 的 `finish_idle`。期间若并发调用 `select_models`、`select_image_model` 或 `select_area_policy` 将配置更新为 `P2`，随后 `start()` 调用 `store.runtime_inputs(&prepared)` 用旧克隆 `P1` 比对磁盘 `P2`，报 `Err(Error::StaleRevision)` → `Failure::Preparation`，导致原本正常的切换或重置发布为失败槽（拆分 `recovery.write()` 之前无此竞态）。
  2. **重置结果未区分三态，易致用户误判**：`reserve_reset` 已执行 `save_context` 更新磁盘与 `Startup` 并退役旧槽；若锁外 `retire_and_start` 因并发退出/关闭或回收超时返回 `None`，`mod.rs` 第 681 行返回 `Err(Error::ProjectBusy)`，被 `workspace/execution.rs` 第 156 行映射为「当前区域仍有未结束的任务，上下文未重置。」，与磁盘已重置的事实直接矛盾；同时 `DurabilityUncertain` 与启动失败（`Error::Io`）均被折叠到 `STALE`，用户无法分辨磁盘是否已改写。
- **修复建议**：
  - 在 `finish_replacement` 结束 `finish_idle` / `retire` 进入 `start_reserved` 前，以当前 `recovery.read()` 重新获取该区最新的 `PreparedArea`（核对仍属同一 `queue_id` 与 `context_generation`），或在 `select_models` / `select_area_policy` 与 `runtime_inputs` 中以最新持久化偏好为准而不因并行的偏好更新使切会话失败；
  - 对 `reset_context` 明确区分三类结果（不在 `mod.rs:681` 简单替换错误码了事）：
    1. **重置前拒绝**：磁盘与 `Startup` 未变化（如任务忙或版本陈旧）；
    2. **重置已落盘、新进程启动失败或被中断**：明确告知上下文已重置，仅新进程未就绪需重试；
    3. **持久化结果尚未确认**（`DurabilityUncertain`）：明确提示落盘待核对，避免与前两类混淆。

---

#### P1-3. `Z63` 同源盲区：原生 `Anthropic` 透传在 `self.done` 之前未拦截注释/未知行中的裸 `\r`
- **位置**：[decode.rs](../src-tauri/src/providers/decode.rs#L550-L556)；对照 [decode/summary.rs](../src-tauri/src/providers/decode/summary.rs#L21-L25)。
- **触发路径与后果**：
  - `Z63` 已在 `summary.rs` 第 22–25 行明确拦截终态**之后**注释中的裸 `\r` 走私（防止隐藏额外 SSE 字段），但终态**之前** `decode.rs` 第 550–556 行仍仅按 `\n` 切行并只弹出末尾单个 `\r`，非 `data:`/`event:` 行（如 `: comment`）直接丢弃。
  - 若原生 `Anthropic` 上游在 `message_stop` 之前发送含裸 `\r` 的注释行（如 `: keepalive\rdata: {...}\r\n`），`Decoder` 与 `verify_summary` 均按注释忽略并通过，但 `cli.rs` 将原始字节原样透传给遵循 WHATWG SSE（按 `\r\n`、`\r`、`\n` 切行）的 CLI，可能绕过压缩摘要正文校验或工具调用校验。
- **修复建议**：在 `decode.rs` 第 550–556 行（或按协议在原生透传/压缩解码中）拒绝行内非末尾 `\r\n` 的裸 `\r`（或统一按 WHATWG SSE 换行规范切行），使解码器与下游 CLI 的帧边界严格一致，并补对应单测。

---

### 🟠 小边界补丁（3 项，改动极小）

#### P1-4. `Z55` 故障槽 `conversation_id == None` 致图片事件永久每 400 ms 空转
- **位置**：[image_delivery.rs](../src-tauri/src/runtime/image_delivery.rs#L44-L66)。
- **触发路径与后果**：
  - 第 59 行先判断 `area.state.conversation_id != Some(scope.queue_id)`，再于第 64 行判断 `!area.can_send_direct()`。若槽位因切换目录同步失败或冷启准备失败处于 `Status::Failed` 且 `conversation_id == None`，`None != Some(id)` 恒为真并持续返回 `Ok(false)`，后台通知线程每 400 ms 无限空转且永不发出 `Signal::ImageDeliveryFailed`。
  - 另第 44–55 行中，若对端会话 C2 的故障槽正在 `retry_runtime` 回滚并把同一个 `Arc` 槽位放回 `slots`，`Arc::ptr_eq(&current, &slot)` 为真会返回 `Err(ProjectBusy)`，误将等待切回 C1 的未尝试图片事件判为失败丢弃。
- **修复建议**：在 `deliver_image` 中当 `area.state.status == Status::Failed && area.state.conversation_id.is_none()` 时返回 `Err(Error::ProjectBusy)` 及时消费并提示失败；`retiring` 复查命中原 `Arc` 且已复位 `retiring == false` 时，先复核会话是否匹配再决定等待还是失败。

---

#### P1-5. `Z68` 裸链漏中文右单引号 `’`；`Z64` 无索引 `output_text.done` 行为待独立核验
- **位置**：[main.js](../packages/chat-ui/legacy/main.js#L3388)、[main.js](../packages/chat-ui/legacy/main.js#L3416)；[decode/summary.rs](../src-tauri/src/providers/decode/summary.rs#L288-L304)（对照既定约束 [events.rs](../src-tauri/src/providers/tail_tests/events.rs#L30-L58) 与 [Z64 验收](./verification/extension-fixes-recheck-implementation.md#L361)）。
- **触发路径与后果**：
  1. `main.js` 第 3416 行裸链前导允许集漏了中文右单引号 `’`（U+2019，对比第 3388 行停止集已有 `‘’`），导致 `‘注释’https://example.com` 无法自动识别链接。
  2. `summary.rs` 第 288–304 行无 `output_index` 旧式流中，`output_text.delta` 刻意跳过 `bind(0, "message")` 以兼容 `[reasoning, message]`，但同流的 `output_text.done` 在第 291 行仍无条件 `bind(0, "message", None)`，可能引发类型冲突，值得单独构造最小反例核验。
  3. *（修正说明：`response.content_part.{added,done}` 拒绝 `reasoning_text` 属于 [Z64 验收](./verification/extension-fixes-recheck-implementation.md#L361) 与 [events.rs](../src-tauri/src/providers/tail_tests/events.rs#L30-L58) 明确锁定的反向约束，并非遗漏，本项不推翻该约束。）*
- **修复建议**：在 `main.js:3416` 补上 `’`；对无 `output_index` 的 `output_text.done` 单独补对照验证，保持 `content_part` 既有严格规则不变。

---

#### P1-6. `Z67` / `Z57` 两处轻度边界
- **位置**：[src/bridge/execution.ts](../src/bridge/execution.ts#L426-L447)、[src/bridge/execution.ts](../src/bridge/execution.ts#L1444-L1448)；[shared.rs](../src-tauri/src/runtime/shared.rs#L608-L660)、[shared.rs](../src-tauri/src/runtime/shared.rs#L1208-L1215)。
- **触发路径与后果**：
  1. `execution.ts` 的 `caughtUp` 仅针对 `waitingFlow()`（`stopped`/`noProgress`）暂缓并补查；普通跨代提交超时（`r === null` 或 `manual`/`attachment`）若 `load_area` 比 poll 早一个版本，仍会消耗唯一查证机会并落入手动「重新读取」。
  2. 远程损坏磁盘队列纵深一致：`shared.rs:608-660` 行循环的 `canEdit`/`canRemove` 未受 `controls()` 与 `revision ∈ 1..SAFE` 约束，`shared_owner()`（`shared.rs:1208-1215`）仍直调 `live_run()` 未统一走 `controls()`（正常运行时不会触发，仅在磁盘 `queue.json` 已被篡改/损坏时出现权限展示与执行不一致）。
- **修复建议**：将 `caughtUp` 的版本追平保护扩展至 `replaced` 下的其余要求同版 `reconcileSend` 场景；远程 `shared_owner()` 复用 `controls().live`，并补齐损坏队列下 `snapshot` 行操作与 `Begin` 入口的最小一致性检查。

---

## 四、一期封板建议

1. 优先用一小轮补丁收掉 **`P1-1`**、**`P1-2`**、**`P1-3`**（含顺手合入 **`P1-4`** 与 **`P1-5`** 的 `’` 及 `summary.rs` 对称修正），按需带上 **`P1-6`**。
2. 补跑一次本机全量 `npm run verify`（含回环 Rust 与双引擎 Playwright）通过后，一期即可正式封板，转入 [phase2-roadmap.md](./phase2-roadmap.md) 的二期功能开发。
