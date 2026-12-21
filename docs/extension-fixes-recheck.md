# ZoneCode 扩展差异修补（Z38～Z53）独立复查报告

> **复查日期**：2026-12-20 · **复查对象**：[extension-fixes-gap-implementation.md](./extension-fixes-gap-implementation.md)（`Z38`～`Z53`）及对应源码改动（对照 [verification/extension-fixes-gap-implementation.md](./verification/extension-fixes-gap-implementation.md)）。
>
> **复查方法**：独立阅读改动后的 Rust / TypeScript / JavaScript 源码并运行当前环境可执行的静态检查、构建与非回环单测，不直接采信验收文档结论。

> **评审批注｜不采纳「6 项高危真实缺陷」作为排期依据。** 下表及各节保留原报告的分级和建议，批注另列判断。优先核对 F-H1 的终态、F-H2 的未认领事件、F-H3 的恢复标志和 F-H6② 的写入结果。F-H4 已复现提前起链，但没有证据表明发生了数据外发。F-M2、F-M3① 涉及改变原约定；F-L1 不建议按原文修改。
>
> **证据范围**：本次评审核对源码、实施方案及既有测试，另用 Chromium、WebKit 离线挂载当前聊天组件，沿用[适配器夹具](../tests/browser/chat-adapter.spec.mjs#L6-L69)的挂载方式，定向检查 F-H4、F-M3、F-M4、F-M5①。两引擎结果一致，外部请求及页面错误均为 0。输入法为合成事件，未测系统候选窗；未重跑 Rust 故障场景或全量回归。下面的 ✅ / ❌ 是原作者判断，不代表各场景均已实测。

**原报告分级（未按批注重计）**

| 分类 | 数量 | 说明 |
| --- | ---: | --- |
| **高危真实缺陷（`F-H1`～`F-H6`）** | 6 | 排空期丢缓冲帧致取消误判失败、切会话误丢待投递图片、关闭盘点补写暂停后漏清 `recovery_pending`、`\![` 链接偏移失配漏裸链、`V1Response` 压缩误杀与 TCP 粘包非确定性、远程停止超时漏调 `can_publish()` 及快照/`StopItem`/已结算收据校验盲区 |
| **中危交互与集成缺口（`F-M1`～`F-M5`）** | 5 | 切会话持 `recovery.write()` 阻断退出取消 `finish_idle`、单槽中毒后无退出通道、Mac IME 多步翻页与重发框 `Escape` 边缘问题、双反引号/用户消息反引号/CJK 右括号前裸链、同语言 `i18n/update` 覆盖动态提示与 `update(next)` 漏刷字段 |
| **低危细节（`F-L1`～`F-L3`）** | 3 | `authorization_deadline` 时钟采样顺序、压缩首字节写出前早置 `*started`、`normalize_system` 空系统块转空数组 |
| **产品状态提醒** | 1 | `Z49`（`E-1` Responses `developer` 前缀布局）本轮仅在测试内对照，**未切到生产代码** |

---

## 一、本地验证覆盖边界

- **已在当前环境实测通过**：
  - `npm run typecheck`、`npm run typecheck:chat`、`npm test`（27/27）、`node --test tests/verify.test.mjs`（14/14）、`npm run build`（主包 `775.33 kB`，保留既有 Vite 分块体积提示）、`python3 -I scripts/notices.py --check`（69 npm / 318 Rust / 222 份声明）；
  - `cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings`（含 `--features lifecycle-probe`）；
  - Rust 非回环定向单测：`providers::tests::terminal_tests`（8/8）、`providers::cli::output`（2/2）、`providers::tests::model_tests::layout`（6/6）、`providers::tests::sse_tests` 纯解码用例（9/9）、`runtime::tests::reservations`（8/8）、`flow_generation`（6/6），以及应用单测 `z38_only_unattempted_images_stay_in_backlog`（1/1）、`z41_*`（2/2）。
- **未在当前沙盒运行（不得按已验证通过计）**：所有需本机回环 TCP 的 Rust 集成测试（`z38`～`z42`、`z47_native_*`、`z50`～`z53`、`gateway_explicit_cache_and_reasoning`）、依赖 macOS Keychain 的测试、Playwright 双引擎浏览器回归，以及 Windows 原生编译与单测。

---

## 二、产品状态提醒：`Z49`（`E-1`）未切生产

- 核对 [cli.rs](../src-tauri/src/providers/cli.rs#L360-L394) 与 [relay.rs](../src-tauri/src/runtime/relay.rs#L234-L266)：`developer` 角色前缀布局与历史 `system` 原位映射仅存在于 `#[cfg(test)]` 的 [response_layout_tests.rs](../src-tauri/src/providers/response_layout_tests.rs#L63-L80) 中作候选对比；生产请求仍使用顶层 `instructions` 并将中段 `role == "system"` 抽离拼接到前缀末尾。
- 本轮未引入生产回归，但也意味着 **`E-1` 针对 Responses 中段系统提醒击穿缓存的改动尚未在生产生效**；若决定切到生产，需先统一显式缓存契约与既有 `model_tests` 断言后再上线。

---

> **评审批注｜Z49 是按约交付，不是漏做。** [验收条件](./extension-fixes-gap-implementation.md#z49)明确要求契约未允许时仅做测试对照。生产也不是一律使用 `instructions`：[未启用显式缓存的透传模式](../src-tauri/src/providers/cli.rs#L360-L369)走结构化输入，其他模式仅在指令非空时写顶层字段。[已有对照](./verification/extension-fixes-gap-implementation.md#z49)证明的是前缀及发键条件有差异，未测真实命中率，不能据此认定缓存必然失效。

## 三、`Z38`～`Z53` 复查总览

| 编号 | 主干评价 | 复查发现 |
| --- | --- | --- |
| **Z38** | ✅ `PendingClaim` 前像指纹与双阶段回滚主干扎实 | ⚠️ 切会话期间槽位在 `starting`，400 ms 轮询误丢待投递图片（**`F-H2`**） |
| **Z39** | ✅ 350 ms 排空与 `failed_process` 句柄保留无自 join 死锁 | ❌ 排空窗口内 `apply()` 调 `callback_scope()` 静默丢弃缓冲 `user`/`tool_result` 帧（**`F-H1`**） |
| **Z40** | ✅ 中毒 `wait_for_owners` 单截止循环与可取消 `finish_idle` 主干正确 | ⚠️ 桌面端 `change_conversation`/`reset_context` 持 `recovery.write()` 跨越 1.2 s 优雅期（**`F-M1`**） |
| **Z41** | ✅ `exit.rs` 隔离审批与 5 处观察口封闭唤醒扎实 | ⚠️ 单 slot 中毒时关完健康项目后仍无正常退出路径（**`F-M2`**） |
| **Z42** | ✅ `cancel_flow_close` 安全移交 `advance_on_cancel` | ❌ `Registry::begin` 代为完成恢复后漏清 `recovery_pending`（**`F-H3`**） |
| **Z43** | ✅ `waitingPause()` / `flowOwner()` / `canManageWaiting()` 门控严格 | ⚠️ `update(next)` 漏检 `flowOwner` 依赖字段，另有少量弹窗/列表按钮与 `change()` 不一致（**`F-M5`**） |
| **Z44** | ✅ `AbortSignal` 监听器回收与基本选区守卫正确 | ⚠️ Mac 多步方向键翻页超 1 s 失效、重发框候选态 `Escape` 误关编辑器（**`F-M3`**） |
| **Z45** | ✅ 协议白名单与基础行内代码/标点对称已补齐 | ❌ `\![` 转义偏移失配漏裸链且绕过 `unfinished`（**`F-H4`**）；双反引号、用户消息反引号与 CJK 右括号前裸链缺口（**`F-M4`**） |
| **Z46** | ✅ `showCacheSolutionDialog()` 局部刷新主干正确 | ⚠️ 同语言 `i18n/update` 与另一弹窗仍调全页 `applyI18n()`，切语漏刷 `composerEl.title`（**`F-M5`**） |
| **Z47** | ✅ 跨分片流首 UTF-8 BOM 状态机与原生透传切片一致，未发现漏洞 | 无新增阻塞项 |
| **Z48** | ✅ 三协议压缩延迟发送、双重体积上限与基础非法输出拦截扎实 | ❌ `"output_text": null` / `reasoning_text` 误杀、非原生协议 `done` 后粘包非确定性（**`F-H5`**）；写首字节前早置 `*started`（**`F-L2`**） |
| **Z49** | ℹ️ 仅测试对照，未切生产 | 生产未生效（见第二节）；既有空系统块转空数组细节（**`F-L3`**） |
| **Z50** | ✅ 入口与首次拿锁后单请求超时已与 `invalidate()` 解耦 | ❌ `Intent::Stop` 超时/过期分支漏调 `can_publish()`（**`F-H6`**）；时钟采样顺序细节（**`F-L1`**） |
| **Z51** | ✅ `shared_read(Some)` / `photo_check` 与 ACK/队列 witness 区分扎实 | ❌ `shared_read(None)` 快照与 `StopItem` 缺一致性校验，已 `settled` 收据漏验 `sharedScope`（**`F-H6`**） |
| **Z52** | ✅ `N-7` 未放松边界、`N-12` 单次有界复核锁序严格、`N-9` 已补 Windows `SystemRoot` | 共享停止超时入口归并至 **`F-H6`** |
| **Z53（评审补列）** | 原表止于 Z52，缺少联合验收项 | [原验收记录](./verification/extension-fixes-gap-implementation.md#z53)列有六组交叉、11 项对照、双引擎视觉及非打包检查；独立复查未重复全套，不能据此判定新增反例通过或失败。 |

---

## 四、新发现问题清单

### 🔴 高危（6 项）

#### F-H1. `Z39` 350 ms 排空窗口内静默丢弃缓冲 `user`/`tool_result` 帧，可致 `Cancelled` 误判为 `Failed`

> **评审批注｜丢帧路径成立，误判有前提。** [中断标记](../src-tauri/src/runtime/stream.rs#L1136-L1148)只在停止中生效；[终态判定](../src-tauri/src/runtime/process.rs#L696-L722)要求中断已获 ACK 且收到标记，才把通用执行错误认作取消。明确的 `cancelled` / `interrupted` 不受此影响，传输丢失还可能判为 `Unknown`。应补「已确认停止＋仅标记落入排空期」对照。赞成分开处理输出与授权，但 `owns_turn()` 不能替代[信封及逐项归属检查](../src-tauri/src/runtime/image_mcp.rs#L33-L102)，也不能放宽新工具回调。

- **位置**：[process.rs](../src-tauri/src/runtime/process.rs#L380-L390)、[process.rs](../src-tauri/src/runtime/process.rs#L527-L547)；[image_mcp.rs](../src-tauri/src/runtime/image_mcp.rs#L87-L102)；[stream.rs](../src-tauri/src/runtime/stream.rs#L1284-L1293)。
- **触发路径与后果**：
  1. CLI 组长写出 `user`（携带 `tool_result` 或中断标记 `[Request interrupted by user]`）与紧随的 `result` 帧后退出，组外后代继续持有 `stdout`。
  2. `watch` 先于 `reader` 读完缓冲区观察到组长退出，设置 `instance.exit_seen = Some(seen)` 并开启 350 ms 排空窗口。
  3. 排空期内 `reader` 读到缓冲的 `user`/`tool_result` 帧进入 `apply()`，第 539 行调用 `self.callback_scope()`；而 `image_mcp.rs` 第 90 行调用 `self.matches(owner)`，其第 1292 行要求 `self.exit_seen.is_none()`，导致 `callback_scope()` 返回 `None`，`apply()` 直接 `return Ok(())` 静默丢弃整帧。
  4. 后果：丢失缓冲的工具结果与文件撤销快照；若是被用户中断的回合，丢掉 `[Request interrupted by user]` 后 `stream.interrupted` 保持 `false`，随后读到的 `error_during_execution` 缓冲 `result` 会被误判为 `TurnOutcome::Failed` 而非 `TurnOutcome::Cancelled`，并破坏 `stream.results` 完整性校验。
- **修复建议**：区分“授予新工具/中继权限（必须 `matches()` 且 `exit_seen.is_none()`）”与“排空期消费已发出回合的缓冲输出帧（使用 `owns_turn()` 校验身份）”，并补充「组长先退 + 组外持管道 + 缓冲 `user` 中断/工具结果 + 缓冲 `result`」回归测试。

---

#### F-H2. `Z38` 切会话期间 `deliver_image` 未检查 `registry.starting`，会误丢待投递图片并报错

> **评审批注｜保留竞态，限定丢失对象。** 轮询命中换槽空档时，确会把尚未认领的完成事件按失败消费，失去本次自动投递机会。不是图片文件被删除：[任务保存](../src-tauri/src/providers/images/mod.rs#L507-L528)先于发事件，[通知线程](../src-tauri/src/workspace/notifications.rs#L240-L249)还会发出失败信号。400 ms 是等待超时，1200 ms 是优雅等待上限，并非每次切换必定碰撞。只允许未认领事件等待可发布的新槽，不能重放已失败的投递或重新生图。

- **位置**：[image_delivery.rs](../src-tauri/src/runtime/image_delivery.rs#L20-L30)；[mod.rs](../src-tauri/src/runtime/mod.rs#L626-L651)；[notifications.rs](../src-tauri/src/workspace/notifications.rs#L241-L249)、[notifications.rs](../src-tauri/src/workspace/notifications.rs#L275-L291)。
- **触发路径与后果**：
  1. 会话 A 生图期间用户切到会话 B，图像完成后 `deliver_image` 因 `conversation_id != Some(A)` 返回 `Ok(false)`，留在 `notifications.rs` 的 `pending` 队列中每 400 ms 轮询等待。
  2. 用户切回会话 A（`change_conversation -> replace_slot`），`mod.rs` 第 626–636 行将 `key` 从 `registry.slots` 移除并插入 `registry.starting`，随后在 `child.finish_idle(revoked)` 阻塞最多 1200 ms 再 reap 和 spawn。
  3. 期间 400 ms 轮询调用 `deliver_image`，因 `image_delivery.rs` 第 25–29 行只查 `registry.slots.get(&key)` 未检查 `registry.starting`，直接返回 `Err(Error::UnknownProject)`；`keep_image` 将其视为终态失败，发出 `Signal::ImageDeliveryFailed` 并永久丢弃该尚未尝试投递的完成事件（从 A 切走瞬间或显式重试重启槽位期间同样触发）。
- **修复建议**：在 `deliver_image` 中，当 `registry.slots` 未命中但 `registry.starting.contains_key(&key)`（且未 `closed`/`exiting`/`closing`）时返回 `Ok(false)` 继续等待，待新代就绪后再核对会话与上下文代决定投递或消费。

---

#### F-H3. `Z42` `Registry::begin` 代为完成 `restore_hold`/`recover_execution` 后漏清 `recovery_pending`，取消关闭后槽位持续拒写

> **评审批注｜优先保留，修正验收预期。** 恢复依据已清空但标志未同步的路径成立。[`recover_execution`](../src-tauri/src/runtime/flow_delay.rs#L433-L495)返回成功也可能仍保留 `unconfirmed` 或产生新的暂停目标，不能无条件清零。应分别断言「无待恢复证据时不再误报未确认」「仍有证据时继续阻断」。原 CLI 故障和手动暂停仍有效，清标志不等于运行时已就绪，更不应自动发出后继帧。

- **位置**：[closing.rs](../src-tauri/src/runtime/closing.rs#L199-L206)；[flow_delay.rs](../src-tauri/src/runtime/flow_delay.rs#L661-L664)；[queue.rs](../src-tauri/src/runtime/queue.rs#L616-L618)。
- **触发路径与后果**：
  1. Z42 场景下，取消关闭将 `advance_on_cancel` 移交至 `Main.flow_recovery = Some(Waiting)` 并置 `Main.state.recovery_pending = true`。
  2. 用户未先点 Retry，再次点关闭项目（且对端运行中或后续回滚），`Registry::begin` 在 `closing.rs` 第 202–206 行取走 `flow_recovery` 并成功执行 `restore_hold`（将队列写为 `paused = "manual"`），但**未重新同步清除 `slot.state.recovery_pending`**（第 199–201 行 `recover_execution` 成功清除 `unconfirmed` 后同理）。
  3. 若此次关闭随后被用户取消或 `begin_exit` 回滚，`Main` 所有待恢复字段已全空，但 `state.recovery_pending` 永久残留 `true`，导致所有 `with_queue` 操作一律报 `Error::DurabilityUncertain`、切换会话报 `ProjectBusy`，直到点 Retry。
- **修复建议**：在 `closing.rs` 第 199–206 行成功完成 `recover_execution` 或 `restore_hold` 后，统一按剩余待恢复字段（`pending_queue`/`pending_review`/`unconfirmed`/`flow_recovery`）重算 `slot.state.recovery_pending`，并补「异常取消关闭 → 再次打开关闭确认再取消 → 原区队列可正常操作」测试。

---

#### F-H4. `Z45` `\![` 转义感叹号致扫描器与渲染器偏移失配，正常链接断裂且绕过 `unfinished` 保护泄漏裸 URL

> **评审批注｜双引擎复现，建议改称「未闭合目标提前可点击」。** 同一网址经 `message/patch` 从未闭合到完成：普通链接为 0 → 1 个带标签链接，图片为 0 → 0，转义感叹号组为 1 → 1 个裸链接，均无预期标签。违反 [Z45](./extension-fixes-gap-implementation.md#z45) 的未完成目标规则，值得修；[网页目标校验](../packages/chat-ui/legacy/main.js#L3040-L3053)仍生效，未点击、未观察到自动外发，不宜据此定为高危信息泄露。

- **位置**：[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L34)、[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L79-L80)；[main.js](../packages/chat-ui/legacy/main.js#L3372)、[main.js](../packages/chat-ui/legacy/main.js#L3378-L3386)。
- **触发路径与后果**：
  1. 输入反斜杠转义感叹号前缀 `\![` 后接常规链接语法（桌面导出本身就会产出 `\![`）或流式未闭合目标后接裸网址。
  2. `scanMarkdownLinks` 在第 34 行将 `\!` 记入 `escaped`，第 79–80 行据此设 `image = false` 并输出 `link.start = 2`（或 `unfinished.add(2)`，指向 `[`）。
  3. 但 `appendInline` 第 3372 行正则 `!?\[` 在索引 `1` 匹配整段 `![` 并把 `tokens.lastIndex` 推进到 `3`，`unfinished.has(1)` 与 `link.start !== 1` 均失配且直接跳过索引 `2`。
  4. 后果：合法转义链接无法按链接渲染，其内部网址退化为裸链接泄漏；更严重的是未闭合目标后的文本不再被行尾抑制，流式截断阶段会提前暴露可点击裸 URL。
- **修复建议**：`appendInline` 在匹配到 `token === '!['` 且前一个字符构成未转义的 `\!`（或 `links`/`unfinished` 命中 `start + 1`）时，仅消耗 `!` 作为纯文本并将 `tokens.lastIndex` 回退到 `start + 1`（让 `[` 正常匹配扫描器偏移），并补合法 `\![` 与流式未闭合 `\![` 双引擎用例。

---

#### F-H5. `Z48` `V1Response` 压缩对 `"output_text": null` / `reasoning_text` 误杀，且 `done` 后尾随字节检查对 TCP 粘包非确定

> **评审批注｜拆分为分片一致性与协议兼容性。** 同一尾随内容在同一读取块被拒、下一块不再读取，源码支持这一差异；`upstream.chunk()` 不是 TCP 包。Chat 的 `[DONE]` 本身是[终止标记](../src-tauri/src/providers/decode.rs#L349-L355)，而 Responses 以 `response.completed` 结束。应分协议比较注释、重复终态与意外数据，不宜直接豁免全部非原生尾帧。
>
> 显式 `null` 被拒属实，但字段缺省不等于允许 `null`；`reasoning` 项与 `response.content_part.*` 中的 `reasoning_text` 也不是一回事。未提供受支持网关的契约或合成兼容样本，不能统称「合法摘要误杀」。尤其 [item status 检查](../src-tauri/src/providers/decode.rs#L244-L261)与普通请求共用，直接放宽会超出 [Z48 专用压缩范围](./extension-fixes-gap-implementation.md#z48)。

- **位置**：[decode.rs](../src-tauri/src/providers/decode.rs#L258)、[decode.rs](../src-tauri/src/providers/decode.rs#L287-L293)、[decode.rs](../src-tauri/src/providers/decode.rs#L555-L567)；[summary.rs](../src-tauri/src/providers/decode/summary.rs#L123)、[summary.rs](../src-tauri/src/providers/decode/summary.rs#L145-L153)；[cli.rs](../src-tauri/src/providers/cli.rs#L535-L537)。
- **触发路径与后果**：
  1. **`null` 字段误杀**：`decode.rs` 第 289–290 行 `v.get("output_text").is_some_and(|aggregate| aggregate != &text)` 未过滤 `Value::Null`；若兼容 OpenAI Responses 的代理显式序列化 `"output_text": null`（或 `item` 中输出 `"status": null`），合法压缩摘要会被误拒为 `Failure::Upstream`。
  2. **TCP 粘包非确定性**：`decode.rs` 第 557–565 行检查 `self.done` 后的尾随非空白字节时，条件 `self.summary_check.is_some()` 未限定 `self.protocol == Protocol::Anthropic`。当 Responses / Chat 网关在终结帧后追加 `data: [DONE]\n\n` 或 `: keepalive\n\n` 时：若在下一个 TCP chunk 到达，`cli.rs` 第 535 行已 `break` 而**成功**；若粘在同一 TCP chunk，则被第 564 行判为 `Failure::Upstream` **失败**（且非 Anthropic 协议根本不做原生字节透传）。
  3. **推理分片误杀**：`summary.rs` 第 145–153 行要求所有 `response.content_part.added`/`done` 的 `part["type"] == "output_text"`，遇到为 `reasoning` item 发送 `part["type"] == "reasoning_text"` 的 Responses 网关时会误拒压缩（同期 `summary.rs` 第 117 行对 `reasoning` item 也跳过了第 123 行的 `status != "completed"` 校验）。
- **修复建议**：对可选 `output_text` / `status` 增加 `!is_null()` 过滤；将 `decode.rs:557` 尾随字节拦截限定到原生转发协议（并明确注释行处理策略）；在 `summary.rs` 中放行隶属推理项的 `reasoning_text` 分片并对 `reasoning` 项补齐终态 `status` 校验。

---

#### F-H6. `Z50` / `Z51` 远程 `Intent::Stop` 超时漏调 `can_publish()`；快照/`StopItem` 与已结算共享收据存在校验盲区

> **评审批注｜三条不能合并定高危，尤其不建议照搬第③条。**
>
> ① **登记清理时机。** 两个提前返回分支确实未复核登记，但当前请求已拒绝；[租约有效性](../src-tauri/src/runtime/shared.rs#L42-L52)和[下次入口检查](../src-tauri/src/remote/registration/operations.rs#L387-L434)仍在。应分别验证登记是否及时清理、旧权限能否实际生效，不能从前者推出后者。
>
> ② **快照与写入分测。** `stranded()` 对索引仅检查存在性，仍应查重复和错代。但 [StopItem](../src-tauri/src/runtime/shared.rs#L856-L869) 已核队首、版本和修订；[hold_stranded](../src-tauri/src/runtime/shared.rs#L507-L538) 拒绝同执行重复结果，无结果时 [record_shared 的 owner](../src-tauri/src/storage/reports.rs#L31-L48) 拒绝同条目重复索引，且[发布层](../src-tauri/src/storage/sessions.rs#L503-L510)会检查移除证明。快照显示按钮不等于写入成功。应按异常类型分别核对按钮、调用返回及落盘前后版本，不能笼统断言都会提交。也不能用完整 `disposition()` 直接拦掉原本允许核对已有终态的分支。
>
> ③ **缺失与冲突分开。** [桌面改写](../src-tauri/src/runtime/queue.rs#L701-L713)会移除条目的共享字段，随后可[合法写入无 scope 的私有结果](../src-tauri/src/storage/closing.rs#L396-L400)。[原提交查询](../src-tauri/src/runtime/shared.rs#L128-L184)仍绑定范围及客户端提交号，[对外收据](../src-tauri/src/runtime/shared.rs#L217-L219)不返回结果正文。应拒绝明确矛盾的作用域，并覆盖「共享提交 → 桌面改写 → 私有结算 → 原号查证」；一律强求结果带原 scope 可能误拒合法去重。

- **位置**：[operations.rs](../src-tauri/src/remote/registration/operations.rs#L475-L496)；[shared.rs](../src-tauri/src/runtime/shared.rs#L128-L185)、[shared.rs](../src-tauri/src/runtime/shared.rs#L488-L503)、[shared.rs](../src-tauri/src/runtime/shared.rs#L856-L870)；[submission.rs](../src-tauri/src/runtime/submission.rs#L273-L307)。
- **触发路径与后果**：
  1. **`Intent::Stop` 漏清过期/撤权登记**：`operations.rs` 第 475 行 `access.stop_deadline()` 为 `None` 或第 493 行 `timeout_at(access.deadline.into(), stop)` 超时丢弃 `stop` Future（跳过第 488 行 `recheck`）时，直接返回 `STALE_TARGET` 而未调用 `self.can_publish()`；若此时实际是 `self.expires` 到期或 Epoch 已被围栏，登记不会及时 `invalidate()`。
  2. **快照与 `StopItem` 缺少一致性校验**：`shared_read(..., None)` 快照与 `Intent::StopItem` 均未调用 `check_head`、`check_removals` 或 `disposition()`，`stranded()` 仅用 `q.submissions.iter().any(...)`。面对重复 `submissions`、错 `generation` 或冲突 `results` 的损坏队列，快照仍放出 `canStopItem`/`reviewId`/`canControl`，且 `StopItem` 会真实修改并提交队列。
  3. **已 `settled` 共享收据漏验 `sharedScope`**：`submission.rs` 第 276 行与 `shared.rs` 第 128–185 行在项已结算移出 `q.items` 后，未校验 `result["sharedScope"] == self.lease.scope`（对比 `shared_stop` 第 1079 行与 `Report::checked` 均有校验），被篡改或缺作用域的 `q.results` 仍会通过 `shared_read(Some)` 与 `photo_check(Submit)`。
- **修复建议**：在 `operations.rs` 第 476 行和第 493 行超时分支补 `let _ = self.can_publish();`；为 `shared_read(None)` 快照与 `StopItem` 补齐 `check_head`/`disposition` 一致性校验；在 `Access::receipt` 对已结算结果补齐 `result["sharedScope"] == self.lease.scope` 校验。

---

### 🟠 中危（5 项）

#### F-M1. `Z40` 桌面端 `change_conversation` / `reset_context` 持 `recovery.write()` 跨越 1.2 s `finish_idle`，阻断退出取消优雅等待

> **评审批注｜保留集成问题，限定为并发窗口。** 持锁期间退出确会在 `try_write()` 被拒；[1200 ms 是上限](../src-tauri/src/runtime/process.rs#L464-L480)，子进程可提前退出。这是当次退出失败，不是死锁。拆锁前要证明 `Startup` 更新和预留登记间不存在可被退出盘点遗漏的间隙，验收需经过桌面缓存锁。

- **位置**：[workspace/execution.rs](../src-tauri/src/workspace/execution.rs#L126-L155)；[exit.rs](../src-tauri/src/runtime/exit.rs#L58-L68)；[shutdown.rs](../src-tauri/src/runtime/shutdown.rs#L62-L65)。
- **触发路径与后果**：Tauri 命令 `change_conversation` 和 `reset_context` 持有全局 `recovery.write()` 锁跨越 `replace_slot -> finish_idle(1200ms) + reap + spawn`。用户在此 1.2 s 窗口内点击退出，`settle_exit` 在 `exit.rs` 第 58 行先试取 `recovery.try_write()` 立即 `WouldBlock -> Err(ProjectBusy)` 并弹窗报错，桌面实际链路根本无法到达 `gate_exit()` 去 drop `Reservation.idle` 取消 `finish_idle`（单测绕过 `Recovery` 直接调 `Runtimes` 未覆盖此路径）。
- **修复建议**：参照 `retry_runtime` 将磁盘会话/上下文切换更新 `Startup` 与后续 `finish_idle`/reap/spawn 拆开，在进入 `finish_idle` 前释放 `recovery.write()` 锁（由 `StartGuard` 负责代次独占）。

---

#### F-M2. `Z41` 仅单个 slot 中毒时，关完健康项目后桌面端仍无正常退出路径

> **评审批注｜改列产品决策，不计 Z41 回归。** 无法正常退出是实际可用性问题，但 [Z41](./extension-fixes-gap-implementation.md#z41) 只允许已隔离的注册表进入清理退出；[单槽反例](../src-tauri/src/runtime/tests/poison/isolated_exit.rs#L167-L202)明确要求返回 `Io`、不弹清理确认，并允许健康项目单独关闭。即使其他项目都已关闭，故障项目仍可能有健康区域及未结算任务。扩大清理权限前要另定这些任务的确认和恢复规则。

- **位置**：[exit.rs](../src-tauri/src/runtime/exit.rs#L44-L68)；[closing.rs](../src-tauri/src/runtime/closing.rs#L98-L108)；[background.rs](../src-tauri/src/workspace/background.rs#L260-L315)。
- **触发路径与后果**：单 slot panic 致 `slot.is_poisoned() == true`（`registry` 自身未中毒）。用户可先正常关闭其余健康项目，但剩余该项目的 `begin_close` 与全应用 `settle_exit -> begin_exit` 均在 `check_close` 恒返 `Err(Error::Io)`，同时 `ExitRequested` 持续阻止退出，用户除强杀进程外无法退出。
- **修复建议**：在所有健康项目已结算、仅剩明确检测到 `slot.is_poisoned()` 的项目阻断常规审批时，评估受限放开 `ExitPrompt::LocalCleanup`（要求确认、保留磁盘标记、仅在 `shutdown() == true` 时放行退出），避免与普通存储 `Error::Io` 混淆。

---

#### F-M3. `Z44` Mac IME 多步翻页超 1 s 失效；重发框候选确认态按 `Escape` 误销毁编辑框

> **评审批注｜① 符合原约定；②③ 是待确认的交互边界。** [Z44](./extension-fixes-gap-implementation.md#z44)要求从合成结束到方向键、从方向键到回车各小于 1 秒。[边界测试](../tests/browser/ime-enter.spec.ts#L166-L228)也明确超窗应提交。双引擎模拟 Mac 连按两次方向键，末次距合成结束 999 / 1000 ms，随后回车分别提交 0 / 1 次。每次方向键续期会改变该规则。
>
> 重发框合成中按 Escape 不关闭；合成结束、方向键未移动选区后按 Escape 会关闭，未提交。模拟先移动再触边、或修饰方向键且选区不变，回车均未提交。以上能证明事件处理，不能证明原生候选窗仍打开或用户意图；先核实系统输入法事件顺序，再决定是否调整取消和续期。

- **位置**：[main.js](../packages/chat-ui/legacy/main.js#L2507-L2519)。
- **触发路径与后果**：
  1. Mac 候选窗多步翻页：第 2507 行只检查 `recent(timeStamp, committedAt)` 而未按驻留的 `arrow.at` 续期，若用户多次按方向键挑选候选词耗时超过 `compositionend` 后 1 s，下一次方向键会触发 `forget()`，紧接的 `Enter` 直接误发送。
  2. 重发框取消候选：重发编辑器内 `confirming === true` 时按 `Escape` 想收起输入法候选窗，第 2514 行未判断 `!confirming`，直接调用 `onCancel()` 关闭并丢弃正在编辑的内容。
  3. 另第 2507 行未排除 `metaKey`/`ctrlKey`/`altKey`/`shiftKey` 修饰键组合，且前次方向键已真实移动光标后再二次触边方向键时直接覆盖 `arrow`，可能误吞随后的 `Enter`。
- **修复建议**：第 2507 行排除修饰键，仅在首次进入或前次 `arrow` 仍未引起选区位移时按 `recent(timeStamp, arrow?.at ?? committedAt)` 续期；第 2514 行在 `confirming` 为真时不调用 `onCancel()`。

---

#### F-M4. `Z45` CommonMark 双反引号、纯文本用户消息反引号及 CJK 右括号前裸链缺口

> **评审批注｜行为可复现，不能统一算中危回归。** 双引擎历史回放：单反引号闭合后网址可点击，双反引号样本及用户消息中未配对反引号后的网址不可点击；用户消息中成对反引号**之后**的网址仍可点击。`】` 紧邻网址时为 0 链，加空格为 1 链。[原验收范围](./verification/extension-fixes-gap-implementation.md#z45)仅覆盖非空单反引号和指定标点，没有承诺完整 CommonMark。多反引号和右括号可列兼容增强；修用户消息时不要连带取消未完成目标的保护，否则可能让目标内网址提前可点。

- **位置**：[markdownLinks.js](../packages/chat-ui/legacy/markdownLinks.js#L15-L34)；[main.js](../packages/chat-ui/legacy/main.js#L3372)、[main.js](../packages/chat-ui/legacy/main.js#L3378-L3399)。
- **触发路径与后果**：
  1. 常见双反引号行内代码（两个反引号包裹代码）或反斜杠转义反引号无法匹配 `codeSpan`，扫描器与渲染器直接跳至行尾，吞掉该行之后全部链接与格式。
  2. 用户消息以 `markdown = false` 调用 `appendInline`，但第 3378 行和第 3393–3395 行未判断 `if (markdown)` 就执行反引号跳行或跳过整个代码跨度，导致纯文本用户消息含反引号时同行裸 URL 丢失链接。
  3. 裸链前导允许集（第 3399 行）仅含中文左括号/左引号，不含闭合符号 `】）”」』》`，常见中文排布如 `【官网】https://example.com`、`（详见）https://example.com`、`「文档」https://example.com` 无法自动识别为链接。
- **修复建议**：`markdown === false` 时跳过反引号代码跨度与未完成链接抑制逻辑；扩展 `codeSpan` 支持成对多反引号与转义反引号；在裸链前导允许集中补入闭合中文标点 `】）”’」』》`。

---

#### F-M5. `Z46` / `Z43` 同语言 `i18n/update` 仍覆盖动态状态；`update(next)` 漏检 `flowOwner` 依赖字段

> **评审批注｜① 已复现，② 需独立事件序列。** 两引擎重放同语言后，压缩提示和模型提示被静态文案覆盖；非队列运行时按钮仍为 `stop`，但标题与无障碍名称均变为发送。英切法时压缩输入框标题仍为英文。建议修复动态文案；[另一弹窗](../packages/chat-ui/legacy/main.js#L1444-L1480)需宿主声明支持且未启用，并非缓存说明弹窗，未证实桌面端可达。
>
> ② [刷新条件](../src/bridge/execution.ts#L1392-L1427)比较的是是否领先，落后追平不会改变该值；[flowOwner](../src/bridge/submissionEvidence.ts#L50-L69)却要求版本相等，确有漏刷嫌疑。要区分界面未刷新、点击被拒与错误执行：[等待项判定](../src/bridge/submissionEvidence.ts#L26-L38)已排除待复核和任务流附件暂停，[选择时](../src/bridge/execution.ts#L1300-L1325)还会复核；失败行的复制不经过 `change()`。请给出可达的快照顺序、具体按钮与 IPC 次数，再认定哪一项需要改。

- **位置**：[main.js](../packages/chat-ui/legacy/main.js#L886-L913)、[main.js](../packages/chat-ui/legacy/main.js#L1473-L1481)、[main.js](../packages/chat-ui/legacy/main.js#L7170-L7179)；[execution.ts](../src/bridge/execution.ts#L1306-L1317)、[execution.ts](../src/bridge/execution.ts#L1417-L1427)；[taskQueue.js](../packages/chat-ui/legacy/taskQueue.js#L524-L533)。
- **触发路径与后果**：
  1. `Z46` 同源遗漏：压缩中或非队列运行中收到同语言 `i18n/update` 时，`setChatLanguage()` 第 888–890 行只调全页 `applyI18n()` 即返回而不调 `rerenderLocalizedChatUi()`，仍会覆盖 `sendEl.title`/`aria-label` 与模型芯片提示；压缩中真正切语时 `rerenderLocalizedChatUi()` 未刷新 `composerEl.title`（第 7174 行）；`openBrowserAutoApproveConfirm()`（第 1479 行）也仍调用全页 `applyI18n()`。
  2. `Z43` 状态同步细节：`execution.ts` 第 1417–1427 行 `update(next)` 未监听 `contextGeneration`、`outcome`、`execution?.executionId` 以及 `queueVersion` 从落后追平至 `queue.version` 的变化，极端轮询顺序下可能卡在手动“重新读取”或残留过期按钮；`openFlow()` 第 1313–1316 行未排除 `paused === 'attachment'` 与 `requiresReview`，`taskQueue.js` 第 529–533 行对 `failed` 项未检查 `!resolving`，点击后会被 `change()` 拒绝。
- **修复建议**：同语言 `setChatLanguage` 直接跳过重刷（或仅在真正变化时重刷），`rerenderLocalizedChatUi()` 补齐 `composerEl.title` 同步，`openBrowserAutoApproveConfirm()` 改局部刷新；`execution.ts` 补齐 `update(next)` 依赖字段与 `openFlow`/`taskQueue.js` 按钮启用条件对齐。

---

### 🟢 低危细节（3 项）

> **评审批注｜F-L1 不采纳换序。** 先取单调时钟，若中间被抢占，换算出的账号截止只会偏早；反过来会把抢占时间加到授权等待预算上。提前停止等待时账号尚未过期，不执行失效是合理的。[入口超时分支](../src-tauri/src/remote/registration/operations.rs#L409-L434)仍会检查 `can_publish()`；停止分支漏复核是 F-H6①，不是换序能解决的。
>
> **评审批注｜F-L2 保留为待验证的写入边界。** [压缩缓冲](../src-tauri/src/providers/cli/output.rs#L18-L60)包含响应头，校验完成才尝试写出。`started` 表示可能已写，不是首字节回执。[取消与错误出口](../src-tauri/src/runtime/relay.rs#L383-L390)确实可能中断 `write_all`，但裸 SSE 还要求首写零字节、随后错误帧却可写。应区分零写、部分写和断连；不能简单把标志移到整段写完后，否则部分写后可能追加第二个 HTTP 状态行。
>
> **评审批注｜F-L3 缩小适用范围。** 空占位转空数组成立，但若 `messages` 真的只有该系统行，归一化后数组为空，[主请求准入](../src-tauri/src/providers/cli.rs#L206-L219)会拒绝，不能下发。应补充一条匹配的末尾用户消息，再区分 [Chat、Responses 透传与非透传](../src-tauri/src/providers/cli.rs#L72-L90)；后者不生成这条系统消息。

- **F-L1（`Z50`）**：[shared.rs](../src-tauri/src/runtime/shared.rs#L70-L75) `authorization_deadline()` 先采 `Instant::now()` 再采 `SystemTime::now()`，线程抢占可能导致 `login_until` 略早于墙钟 `self.expires` 到期从而跳过一次 `can_publish()` 失效；改为先采 `SystemTime::now()` 再采 `Instant::now()` 即可消除早触发偏差。
- **F-L2（`Z48`）**：[cli.rs](../src-tauri/src/providers/cli.rs#L581-L587) 压缩 `tail` 在 `output.write_all(&tail).await` 真正写出首字节之前已先置 `*started = true`，若本地 socket 写缓冲满且取消恰好抢先触发，可能向尚未发 HTTP 状态行的连接写入裸 SSE 错误帧。
- **F-L3（`Z49` 既有）**：[relay.rs](../src-tauri/src/runtime/relay.rs#L257-L264) `normalize_system` 在 `body["system"] == null` 且 `messages` 仅含空 `{"role":"system","content":[]}` 时，会将 `body["system"]` 写为 `[]` 而非保持 `null`，导致透传或 OpenAI 兼容协议下发一条空系统消息。

---

## 五、建议收口顺序

> **评审批注｜不建议照原分级整批修改。** 先给 F-H1～F-H3、F-H6② 补能判定终态、投递次数和落盘结果的最小反例；F-H4、F-M5① 可直接把已复现的页面行为写入回归。F-H5 先固定各协议对同一字节流的判定，F-M1 用桌面锁路径复核。涉及退出权限、输入法时间窗、私有化后的去重或生产缓存布局的改动，分别确认行为约定后再排期。以下保留原建议供对照。

1. **第一批（先消 6 项高危逻辑与协议缺陷）**：
   - Rust 运行时与中继：**`F-H1`**（排空期用 `owns_turn()` 保留缓冲 `user`/`tool_result`）、**`F-H2`**（`deliver_image` 识别 `starting` 等待）、**`F-H3`**（`Registry::begin` 补清 `recovery_pending`）、**`F-H5`**（`V1Response` 压缩 `null`/粘包/`reasoning_text` 修复）、**`F-H6`**（`Intent::Stop` 补 `can_publish()` + 快照/`StopItem`/`settled` 作用域校验）；
   - 前端安全与渲染：**`F-H4`**（修复 `\![` 偏移失配与 `unfinished` 保护）。
2. **第二批（顺手收口 5 项中危 + 3 项低危，并确认 `Z49` 产品取舍）**：
   - **`F-M1`**、**`F-M2`**、**`F-M3`**、**`F-M4`**、**`F-M5`** 及 **`F-L1`**～**`F-L3`**；
   - 明确 **`Z49`（`E-1`）** 是否在一期切生产（还是保留至二期与网关缓存策略统一切换）。
