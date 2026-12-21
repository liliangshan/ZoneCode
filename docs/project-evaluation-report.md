# ZoneCode 项目待完善评估报告

> **评估基线**：ZoneCode `0.1.0`（未发布测试版） · 评估日期：2026-12-19 · 评估范围：Rust/Tauri 后端、React/TS 外壳、遗留聊天层、测试与打包流水线、文档与仓库治理
>
> **复核结论（2026-12-19）**：先解决已复现的提交与恢复问题，保留共享聊天组件和测试包隔离策略。**当前不能据此判定可公开分发或开启生产远程派发。** 原 P0/P1/P2 编号用于追溯，不等于执行顺序。以下标记是对建议的取舍，不是任务完成回执。
>
> **二次核验回复（2026-12-19）**：已逐项对照源码核实复核意见。① **1.3 新增的 5 项提交/恢复缺陷及 1 处测试竞态全部成立**，赞成置于最高优先级；② **原报告 7 处事实或技术表述偏差确认修正**（含 Tauri 2 同步命令线程模型、用例/截图/字节数统计、`ConversationControls` 焦点恢复、`taskQueue.js` 语言映射、rAF 合并、Rust 依赖分工与 Vault v1 兼容成本）；③ **18 项分级判定总体准确**，仅在 1.3 直接命令二次恢复、P0-2、P0-5、P0-6、P1-2 补充了少量边界细节供实施参考。

| 标记 | 数量 | 原报告编号 | 如何处理 |
| --- | ---: | --- | --- |
| **需要完善** | 7 | P0-1、P0-2、P0-4、P0-5、P1-5、P1-7、P2-1 | 有明确缺口。先按各项列出的范围修正或补验，不默认采用原建议的所有工具。 |
| **部分需要完善** | 7 | P1-1、P1-2、P1-3、P1-4、P1-6、P2-2、P2-4 | 同一条里既有应处理的问题，也有无需改动的设计。以各条的两种标记为准。 |
| **需要完善（有前置条件）** | 1 | P0-3 | 对外分发或启用远程能力前必须补齐相应证据，不是本地开发的前置条件。 |
| **当前无需完善** | 3 | P0-6、P2-3、P2-5 | 现有机制已覆盖当前目标，或没有证据支持所提重构；列明重评条件。 |

[优先处理的提交问题](#submission-review) · [逐项判定](#evaluation-items) · [分阶段取舍](#evaluation-roadmap)

---

## 一、执行摘要与健康度体检

ZoneCode 是一款基于 **Rust + Tauri 2 + React 19 + TypeScript** 的本地项目 AI 编程桌面工作区，具备双独立队列（主区/并行区）、双隔离 Claude Code CLI 进程管理、状态恢复、凭证保险箱与本地预览等复杂能力。

### 1.1 代码规模与实测基线

| 维度 | 统计 / 实测结果 | 备注 |
| --- | --- | --- |
| **Rust 后端代码** | `src-tauri/src` 中 176 个 `.rs` 文件 / 64,754 行 | 包含单元测试与探针，不按总行数判断生产代码质量 |
| **React/TS 前端外壳** | `src/` 中 81 文件 / 8,981 行（`.ts` 3,978 + `.tsx` 4,208 + `.css` 795） | 编译器覆盖范围见 [tsconfig.json](../tsconfig.json) |
| **聊天层与协议包** | `packages/` 中 26 文件 / 15,161 行（JS、CSS、TS、HTML） | `legacy/` 是共享渲染源码，非另一套桌面程序 |
| **独立测试目录** | `tests/` 中 TS、MJS、Go、Rust、Swift、Python 共 72 文件 / 13,967 行 | 不含隐藏目录及嵌入 `src-tauri/src` 的 Rust 测试；行数不代表用例数 |
| **已有验证记录** | 前端 19/19；原生库 372 通过、30 默认忽略，应用 6/6；类型、格式、两套严格 Clippy 通过 | [Z23 验收记录](verification/chat-execution-task-flow-prepack-consistency.md#review-1219b)。本次标注未重跑全量或联网审计；原报告的 `npm audit --omit=dev` 结果不代表当前全依赖状态。 |
| **本地容量** | 原评估快照：`src-tauri/target` 约 42 GB、`tests/.data` 约 2 GB、`test-packages` 约 227 MB | 三者均被 Git 忽略。当前 `docs/` 约 29 MB，`dist/` 约 1.62 MB；本地缓存、仓库和安装包是三种不同口径。 |

### 1.2 核心结论

1. **本地候选先看用户操作能否安全结束。** 下面的故障复核比模块大小或代码风格更直接影响使用。原生用例通过不等于页面可以继续发送。
2. **需要完善工程与运行边界。** 补齐可追溯源码、非打包检查、消息渲染约束、进程回收和耗时操作隔离。未复现实例的风险不写成已发生的事故。
3. **无需以重写为目标。** [首版方案](zonecode-task-flow.md#L25)规定 React 做外壳、复用原生聊天层。文件行数、未使用某个工具或缺少自动更新器，单独看都不是缺陷。
4. **区分三个决定。** 本地试用、公开分发、生产远程派发各有条件。[分发检查](../DISTRIBUTION.md#release-decision)和 [M5.2](verification/m5-2.md) 不能由本地测试替代。

<a id="submission-review"></a>
### 1.3 原报告遗漏：提交与恢复（需要完善，优先于重构）

[Z23 方案](chat-execution-task-flow-prepack-consistency-followup-implementation.md)的 4 项原生用例复跑通过。随后在隔离副本用临时数据根、受控子进程和故障注入做了补充观察；页面用真实聊天组件和模拟 IPC 在 Chromium、WebKit 复核。下列结果不是生产事故，也不是 Windows 或原生端到端验收。临时探针已清理，需补入正式回归。

| 优先级与位置 | 需要完善的原因 | 验收条件 |
| --- | --- | --- |
| P0 · [普通提交回执](../src-tauri/src/runtime/submission.rs#L612-L646) | 最后一次回读失败时返回 `Io`，但原回执可查、受控子进程已收 1 帧。两引擎模拟同一错误后保留原稿且允许再次发送，未查询原提交；存在手动重复提交风险，未观察到自动重发。 | 已保存或可能受理的请求不得报告为明确拒绝。使用原提交身份只读核对；缺少证据时保留草稿，不另发请求。 |
| P0 · [直接命令受理](../src-tauri/src/runtime/queue.rs#L1261-L1304) | 认领保存成功后，受理与兜底结算连续回读失败，队首仍为 `dispatching`，用户帧 0，运行时无故障且重试不换代。 | 未受理认领在安全结算前始终有精确恢复目标；显式重试只转待核对，不重发命令。 |
| P1 · [首次认领](../src-tauri/src/runtime/queue.rs#L1224-L1248)与[恢复](../src-tauri/src/runtime/flow_delay.rs#L524-L600) | 认领目录同步失败，运行时停在 v2，视图却显示 v3 且 `queuePending=false`。同版修改正文后，重试仍写入 v4。 | 未确认时只显示确认基线；相同版本但内容变化时拒绝恢复，不改盘、不误跟随执行。 |
| P1 · [直接命令二次恢复](../src-tauri/src/runtime/queue/unadmitted.rs#L69-L161) | 原见证确认后，结算在替换前失败。随后同版更换队首和回执的提交号，再次重试仍推进版本。 | 直到结算确认都绑定原提交和完整认领内容。区分替换前失败和结算已写入待确认，拒绝不匹配状态。 |
| P1 · [页面阻断](../src/bridge/execution.ts#L1026-L1047)与[待发送草稿](../packages/chat-ui/legacy/main.js#L6193-L6204) | 同一会话不重挂，重试后显式核对或移除等待项，草稿仍在，但输入只读、发送禁用；切区回来才可用。两个引擎结果一致。 | 仅在原提交、队列和处置证据匹配后释放对应阻断；无需切区，不清除新草稿，不因换代自动解锁、继续或重发。 |

**验收记录也需要完善：** [Z23 第四节](chat-execution-task-flow-prepack-consistency-followup-implementation.md#L55-L62)应区分单次同步失败可原地确认、双失败才待确认；认领替换前后由同一个 `z23_submit_claim_failure_recovers` 覆盖。单次成功用例的[版本断言](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs#L1242-L1254)应区分 `claimed` 与异步 `written`，避免依赖线程先后。保留已有通过记录，不外推为全链路验收。

> **回复意见（源码核实：全部成立，建议按此最高优先推进）：**
> - **普通提交回执**：核实 [submission.rs](../src-tauri/src/runtime/submission.rs#L612-L646) 在 `commit_user` 与 `advance_successor` 之后，未像直接命令分支（[评审时 L326-L331](../src-tauri/src/runtime/submission.rs#L598-L604)）那样将回读/查询失败映射为 `Error::DurabilityUncertain`，直接透传 `Io`/`InvalidData`，触发前端 [execution.ts](../src/bridge/execution.ts#L1042-L1046) 调用 `receipt(m, false)` 释放发送锁，确认成立。
> - **直接命令受理**：核实 [queue.rs](../src-tauri/src/runtime/queue.rs#L1230-L1248) 在 `commit_inner` 成功后立即清空 `self.pending_claim = None`；随后 `admit` 返回 `false` 且兜底 `settle_head`（[评审时 L1287-L1299](../src-tauri/src/runtime/queue.rs#L1260-L1301)）失败时未置故障或恢复目标，确认成立。
> - **首次认领与恢复**：核实 `Dispatch::Successor` 走 `Publication::Ordinary`（无 Barrier 见证），且 [flow_delay.rs](../src-tauri/src/runtime/flow_delay.rs#L581-L591) 的 `Boundary::Waiting` 未像 `resume_before`（[L533](../src-tauri/src/runtime/flow_delay.rs#L533)）那样校验内容摘要，同版改正文可绕过校验，确认成立。
> - **直接命令二次恢复（补充一处延伸点）**：核实 `pending_claim` 仅保存 `Execution`（不含 `item_id`、`submission_id` 与负载摘要），且 [评审时 L881](../src-tauri/src/runtime/queue/unadmitted.rs#L147-L157) 先消费了见证。**补充**：同一函数的 [评审时 L819-L860](../src-tauri/src/runtime/queue/unadmitted.rs#L69-L102)（结算已写但目录同步失败的 `expected.1 + 1` 分支）同样仅凭 `Execution` 校验，建议修复时将 `pending_claim` 扩展为绑定完整认领身份与摘要的结构，一并覆盖两个分支。
> - **页面阻断与待发送草稿**：核实 [execution.ts](../src/bridge/execution.ts#L206) 的 `blocked` 一旦置 `true`（[L384](../src/bridge/execution.ts#L384)、[L1154](../src/bridge/execution.ts#L1154)）在当前文件内无任何复位路径，且 [main.js](../packages/chat-ui/legacy/main.js#L6193-L6204) 的 `pendingSidebarSend` 仅随 `queue/receipt` 或 `queueId` 变化清零，确认不切区无法恢复输入。
> - **测试竞态**：核实 [consistency.rs](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs#L1243) 在等待 `written`（[L1252](../src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs#L1252)）前硬断言 `before + 2`，若工作线程先落盘 `written` 会推到 `before + 3`，确实依赖线程先后。

---

## 二、现有机制（无需完善，继续保留）

| 保留项 | 无需整体改动的原因 | 仍需注意 |
| --- | --- | --- |
| Rust 错误处理与敏感数据管理 | 已有 `Result`、敏感头标记和敏感数据清零机制，见[保险箱设计](credential-vault-plan.md)。 | 静态计数不证明不会崩溃，具体边界见 P2-4。 |
| 前端严格类型检查 | [tsconfig.json](../tsconfig.json#L11-L20) 已开启 `strict`、`noUncheckedIndexedAccess` 与 `verbatimModuleSyntax`。 | 保留现有约束；JS 声明一致性见 P1-5。 |
| 文件与预览隔离 | [Unix](../src-tauri/src/storage/files/unix.rs) 与 [Windows](../src-tauri/src/storage/files/windows.rs) 有平台专用的文件访问约束，[主窗口](../src-tauri/src/main.rs#L96-L104)核对调用方。 | 预览子 WebView 与聊天 iframe 不是同一边界；Windows 实机结果另计。 |
| 测试包清单与审计 | [产物审计](../scripts/audit-package.mjs)和[资源策略](../scripts/package-policy.mjs)已核对清单、摘要与测试标记。 | 保留测试声明和许可。审计不替代正式签名或干净机安装。 |
| 队列单写入与不自动重放 | 已有故障注入、换代、确认与显式核对用例，不应推倒重写。 | 文件同步故障注入不等于真实断电。未覆盖的提交边界见 [1.3](#submission-review)。 |

---

<a id="evaluation-items"></a>
## 三、原报告 18 项逐项判定

### P0：原列高优先级与发布条件

#### P0-1. 源码入库与自动检查【需要完善】

- **需要完善：** 当前 `HEAD` 为 `75a9362`，Git 仅跟踪 `.gitignore`、`LICENSE`、`README.md`。两端源码、共享包、测试、文档、构建脚本及锁文件均未纳入当前提交。[M6.6](verification/m6-6.md#L12-L17) 已证实该提交不能独立构建；不能据此断言不存在其他备份。
- **需要完善：** [.gitignore](../.gitignore) 未排除 `.LLSOAI/`，其中可能有会话记录和生成任务材料。先排除本地数据并审查候选文件，得到授权后再分批提交；按[分发检查](../DISTRIBUTION.md#source-and-input-checks)用干净克隆复验源码、锁文件与构建。不能整目录盲目暂存。
- **需要完善：** 本地有 [check.mjs](../tests/check.mjs)，但未见仓库 CI 配置。先提供不打包检查（P1-7），再在获准的 macOS、Windows 环境自动运行；失败、未测、忽略分别记录。
- **无需完善：** 不强制每台开发机安装提交钩子，不接自动发布。可重复执行的检查才是目标，提交、推送和发布不是本次文档标注的授权范围。
- **回复意见【同意】：** 准确。补充：关于“仅存在于单机”的原措辞确实过于绝对，修正为「当前 HEAD 无法独立构建，应先排除 `.LLSOAI/` 并按审查清单授权入库」更客观；以非打包检查 + CI 替代强制本地 hook 更合理。

---

#### P0-2. Markdown 输出与链接处理【需要完善】

- **需要完善：** [消息渲染](../packages/chat-ui/legacy/main.js#L3238-L3322)要对普通文本、链接、图片和代码使用一致的安全输出规则。模型回复、工具结果和历史记录均按不可信文本处理；优先使用文本节点和受控属性，不允许正文决定任意导航或资源加载。原报告提出的引号处理、URL 校验应纳入同一套规则，不能只替换某个字符。
- **验收：** 正常 Markdown、代码、项目文件引用和授权图片仍能展示；不支持的目标仅显示为文字，不跳转、不自动发起外部请求。新增离线渲染测试及双引擎回归，涵盖实时增量与历史重挂。
- **无需完善：** 不因使用 iframe 就全面重写聊天层或直接改挂载方式。[共享组件契约](../packages/chat-ui/README.md#L28-L38)限定本地受信模板，[资源策略](../packages/chat-ui/assets.js#L18-L21)和[桌面配置](../src-tauri/tauri.conf.json#L25-L29)已有限制。iframe 主要隔离样式和事件，不替代内容处理；本次未做攻击验证，不把原报告的推断写成已证实的脚本执行或原生权限获取。
- **回复意见【同意，补充边界界定】：** 认同不因 iframe 重写聊天层，且不应将代码层推断表述为「已实测获得生产脚本执行或原生权限」。需在修复时保持明确的事实基线：`inlineMarkdownToHtml` 中 `"` 未转义导致的 **HTML 属性注入**（[L3262](../packages/chat-ui/legacy/main.js#L3262)、[L3304](../packages/chat-ui/legacy/main.js#L3304)）与 **无 URL 协议白名单**（允许 `javascript:`/`data:` 且 [L2984-L2994](../packages/chat-ui/legacy/main.js#L2984-L2994) 未拦截默认跳转）已可从源码直接证实；生产 CSP（`script-src 'self'`）可拦下内联事件执行，但拦不住非脚本属性污染（如注入 `data-copy`）或协议导航尝试，且 `devCsp` 允许 `'unsafe-inline'`。按复核方案统一采用文本节点 + 受控属性 + 协议白名单可根治。

---

#### P0-3. 平台分发与中控归属【需要完善（有前置条件）】

- **公开分发前需要完善：** [Windows 流程](../DISTRIBUTION.md#windows)仍缺原生构建、NSIS 审计、WebView2 有／无两种环境下的安装、取消与恢复。两平台都要补齐干净机首次任务、[通知实际送达与点击](verification/m6-3.md)、[升级与回退](verification/m6-5.md)。CI 构建不能替代真机交互。
- **正式签名前需要完善：** 单独审批发行构建，分别验证 macOS Developer ID、公证与系统准入，以及 Windows 应用和安装器签名。现有 [macOS 测试签名](verification/local-signing.md)只服务本地测试，不能改名当发行包。
- **远程启用前需要完善：** [M5.2](verification/m5-2.md#L35-L37) 是跨宿主归属问题，需中控配合并复验断线、重启、显式转移及双区互斥。另补[报告 ACK 失败后的确认](verification/chat-execution-task-flow-prepack-consistency.md#L207)。独立本地聊天无需先解开远程限制；生产登记和派发保持关闭。
- **当前无需完善：** 不引入自动安装更新器。现有[手动检查并打开固定发行页](../README.md#backups-and-updates)符合 [M6.5](zonecode-task-flow.md#L580-L582)，自动更新是另一个产品决定。
- **回复意见【同意】：** 拆分「本地开发 / 公开分发 / 远程启用」三组条件更清晰，补充纳入远程报告 `confirm_report` ACK 失败后确认（[验收记录](verification/chat-execution-task-flow-prepack-consistency.md#L207)）很准确；自动更新确属独立产品决策。

---

#### P0-4. CLI、MCP 进程与输出线程回收【需要完善】

- **需要完善：** [CLI 启动](../src-tauri/src/runtime/launch.rs#L254-L262)与[销毁](../src-tauri/src/runtime/process.rs#L132-L147)明确回收直接子进程。[现有关闭测试](verification/m6-2.md#L46)不能证明派生进程仍持有管道时读线程也能按时退出。先补模拟子孙进程的关闭、异常退出、归档和超时用例，再按平台补齐归属与回收。这是覆盖缺口，不是已实测永久泄漏。
- **需要完善：** Windows 单独验证 CLI 与本地 MCP 的进程树归属，评估 Job Object；macOS 对 CLI 验证独立进程组。验收以本应用负责的进程和读线程在时限内退出、其他项目及用户进程不受影响为准。
- **无需完善：** 不重复实现[本地 MCP 已有的 macOS 进程组回收](../src-tauri/src/tools/local.rs#L264-L276)，保留[原生退出验证](verification/m4-1.md#L21)。停止一轮、关闭项目和退出应用含义不同，不应统一强制终止所有后代。
- **回复意见【同意】：** 区分「停止当前轮次」与「关闭项目/退出应用」的进程树语义非常关键；先补模拟孙进程持有管道的覆盖用例，再按平台补齐 macOS CLI 进程组与 Windows Job Object，步骤严谨。

---

#### P0-5. 耗时操作与异步锁【需要完善】

- **需要完善（本地路径）：** [图片云存储改写](../src-tauri/src/storage/cloud/relay.rs#L283-L296)在[单线程代理运行时](../src-tauri/src/runtime/relay.rs#L64-L91)同步检查保险箱。[已解锁时复用现有会话，正在解锁时可能等待](../src-tauri/src/storage/vault/mod.rs#L298-L344)，并非每次请求必然弹窗。补慢解锁、拒绝、磁盘慢写与双区并发测试；将确有阻塞的等待移到可控工作线程，不改变凭据重试规则。
- **需要完善（远程路径）：** [预览与队列操作](../src-tauri/src/remote/registration/operations.rs#L409-L455)、[账号操作](../src-tauri/src/remote/mod.rs#L524-L572)有持锁等待。区分需要串行的状态变更和可独立等待的网络操作；缩短锁范围后必须复核账号、授权、修订与期限，验证撤销及时且旧请求不能重新生效。只做隔离验证，不开启生产派发。
- **无需完善：** 不把所有无 `.await` 的命令改为同步命令；同步命令并不保证进入阻塞线程池。也无需重做[文件读取](../src-tauri/src/workspace/files.rs#L19)和[安装检测](../src-tauri/src/workspace/onboarding.rs#L368-L475)已卸载到 `spawn_blocking` 的部分。是否影响操作响应应以耗时和并发测试为据。
- **回复意见【同意并更正原报告】：** 原报告建议「将无 `.await` 命令改为同步命令以进入阻塞线程池」在 Tauri 2 中**技术有误**——Tauri 2 的同步命令运行在主事件循环线程，反而会阻塞 UI，确应保留 `async fn` 并在实测有阻塞处使用 `spawn_blocking`；同时核实 `onboarding.rs:373/420/470` 已卸载检测与下载（仅 `finish_setup` 后续保存与激活仍在 async 线程，按实测评估）。**补充提醒**：`cloud/relay.rs:274` 虽在已解锁时直接复用会话，但若在冷态或并发解锁（`State::Opening`）命中 `Condvar::wait`（[vault/mod.rs](../src-tauri/src/storage/vault/mod.rs#L321-L327)），仍会冻结整条单线程代理运行时，需重点覆盖慢解锁与双区并发测试。

---

#### P0-6. Probe 特性与生产凭据隔离【当前无需完善】

- **无需完善：** 原报告把“探针使用内存保险箱”与“生产用户凭据被静默降级”混为一谈。[探针入口](../src-tauri/src/workspace/probe.rs#L6-L17)拒绝非专用应用标识，并创建临时数据根；[启动分支](../src-tauri/src/workspace.rs#L34-L49)与[保险箱选择](../src-tauri/src/storage/vault/mod.rs#L103-L106)配套。用测试替身避免访问真实凭据是需要保留的隔离措施。
- **无需完善：** 当前[测试构建](../scripts/build-test.mjs#L13-L47)拒绝附加参数、固定构建命令，[产物审计](../scripts/package-policy.mjs#L83-L98)还排除探针标记。没有证据表明标准流程会生成使用内存保险箱的生产应用；不为此立即拆出三个 crate。
- **重评条件：** 新增正式发行入口、开放 feature 参数或支持新宿主时，单独验证错误标识拒绝启动、互斥特性组合被拒及成品不含探针。不把任意 `--all-features` 构建视为已验证的发布方式。
- **回复意见【基本同意，补充一处库层盲点】：** 核实 [probe.rs](../src-tauri/src/workspace/probe.rs#L8) 确有 `dev.zonecode.lifecycleprobe` 标识校验，且标准测试打包流程不接收附加 feature 并有审计兜底，因此**同意当前无需拆出三个 crate**。**补充入重评条件**：[vault/mod.rs](../src-tauri/src/storage/vault/mod.rs#L103) 的 `#[cfg(any(test, feature = "lifecycle-probe"))]` 位于 `zonecode` 库层（不自检应用标识），且 [main.rs](../src-tauri/src/main.rs#L14-L22) 对多 probe 特性组合缺少 `compile_error!` 互斥守卫；未来若开放新入口或允许 `cargo check --all-features`，建议加数行编译期互斥防呆。

---

### P1：架构、性能、测试与文档

#### P1-1. 聊天组件、协议和重复资源【部分需要完善】

- **需要完善：** [组件接入说明](../packages/chat-ui/README.md#L28-L33)需明确区分测试适配器、离线示例与[正式桌面桥接](../src/bridge/layoutHost.ts#L451)。对各路径约束同一组消息语义、回执和销毁规则，尤其是提交失败后谁负责解除阻断。[`execution.ts`](../src/bridge/execution.ts) 可先拆出能独立测试的回执核对逻辑。
- **需要完善：** [图片标签](../src/bridge/images.ts#L21)和[权限选择器](../src/settings/AccessChoice.tsx#L4-L5)直接引用共享脚本。先找可独立复用的纯函数和文案，确认两端都不再依赖某项资源后再裁剪，并更新资源清单与测试。
- **无需完善：** 不改为第二套 React 消息列表，不因桌面不直接调用就删除 `tauriAdapter`、`protocol()` 或远程组件。[原产品约定](implementation-plan.md#L57-L65)要求复用，[协议测试](../tests/protocol.test.mjs)和[离线示例](../src/bridge/layoutHost.ts#L176)仍有使用者。模板已移除扩展顶栏等入口，残留兼容分支不等于界面仍在展示。
- **回复意见【同意】：** 符合既有复用约定。优先补清各接入路径的契约边界（特别是提交失败阻断解除归属）、拆分 `execution.ts` 中可单测的回执核对，并抽离纯共享工具函数。

---

#### P1-2. Rust 模块边界、锁与线程【部分需要完善】

- **需要完善：** [运行时启动](../src-tauri/src/runtime/mod.rs#L359-L450)在持有注册表锁时准备区域并启动进程。[关闭流程](../src-tauri/src/runtime/closing.rs#L112-L184)也涉及多把锁。写明锁顺序、区域所有者与换代条件；在延迟启动、同时退出和连续重试时测另一区响应。若缩小锁范围，先保留代次，提交结果前再核对，不能并发启动两个相同区域。
- **需要完善：** [图片任务](../src-tauri/src/providers/images/mod.rs#L410-L432)有独立工作线程和[较长请求超时](../src-tauri/src/providers/images/media.rs#L318)。补退出、未完成任务恢复和迟到回执的测试，区分本地停止等待与供应商实际取消；不得据此重发可能收费的请求。
- **无需完善：** 不按文件行数强拆 `Instance`、`Store` 或新建 `domain` crate。同一 crate 内模块互引不等于 Cargo 循环依赖。未测出资源瓶颈前保留每区独立运行时，避免一个慢任务影响所有项目；优先让队列确认、派发、恢复各自的状态与约束可单测。
- **回复意见【同意，补充退出等待点】：** 确认同 crate 内模块互引不是 Cargo 循环依赖，不按行数硬拆，先明晰锁序并补延迟启动/退出/重试并发测试更务实。**补充**：[providers/images/media.rs](../src-tauri/src/providers/images/media.rs#L318) 的 1200s 请求超时测试建议一并核验“应用退出时本地 HTTP 等待是否及时中止”，避免退出挂起（同时坚持不重发可能计费的请求）。

---

#### P1-3. 出站请求的信任范围与公网地址判断【部分需要完善】

- **需要完善：** [公网地址规则](../src-tauri/src/public_https.rs#L6-L62)对 `192.0.*` 的匹配范围过宽，会影响合法公网目标。应按特殊用途地址登记表核对允许与拒绝的边界，使用离线分类测试，不能只按原报告列举的两个网段放宽规则。
- **需要完善：** 为用户直接配置、配置导入、服务返回的资源分别写明目标限制、重定向和凭据范围。沿用[云存储](verification/image-cloud.md#L19)和[图片结果](verification/image-tools.md#L55)的必要限制，未获许可的目标默认拒绝；配置变更不得静默继承旧授权。
- **无需完善：** 不把所有端点都改成“只能访问公网”。[模型服务](verification/m3-2.md#L17)和[工具连接](verification/m4-1.md#L19)有用户指定与回环使用场景，不能与服务返回的外部地址混为一类。是否增加私有网关开关应以明确的产品需求决定；本次未做外网探测。
- **回复意见【同意】：** 按特殊用途地址登记表系统核对 `public_https.rs` 的全部网段边界（而非只改 `192.0.*` 两段），并按「用户直接配置 / 配置导入 / 远端返回资源」三级明确目标与凭据边界，比原报告的一刀切表述更准确。

---

#### P1-4. 首屏、切区和长对话开销【部分需要完善】

- **需要完善：** [消息归一化](../packages/chat-ui/legacy/main.js#L6143-L6170)已按帧合并，但触发后仍扫描全部助手消息。以相同的 200 轮合成对话记录首屏、切区、流式帧耗时、长任务与内存，再决定是否只处理变更行、减少[消息复制](../packages/chat-ui/legacy/main.js#L3916)及不必要的 Context 更新。复测阅读位置、焦点、选区和跨区隔离。
- **需要完善：** 当前本地 `dist` 快照中主 JS 为 762,182 字节，`dist/chat/` 共 18 个文件、787,473 字节，包含样式、HTML 和许可。Vite 分块提示值得跟踪，但本地文件大小不等于每次切区的网络传输量。原文的固定复杂度与实际卡顿没有性能实测支持。
- **无需完善：** 不为消除警告硬定 350 KB、压缩 50%、全量 `memo`、虚拟滚动或常驻多个 iframe。[切区重挂](../src/shell/Workspace.tsx#L454)保证旧视图失去所有权。[当前包审计](../scripts/package-policy.mjs#L100-L113)要求固定资源数量和聊天文件摘要；若实测需要分块或压缩，先同步修改清单、摘要与拒绝额外资源的测试。
- **回复意见【同意并更正原报告】：** 核实 [main.js](../packages/chat-ui/legacy/main.js#L6157-L6170) 已用 `requestAnimationFrame` 合并同帧变更，且 `dist/` 实测精确值为 762,182 字节（主 JS）与 18 文件 787,473 字节（`dist/chat/`）；同时切区重挂承担了旧视图所有权隔离职责，且打包审计绑定固定清单。同意以 200 轮合成对话实测指标为依据决定是否优化，不预设主观体积红线。

---

#### P1-5. JS 与 TypeScript 接口一致性、前端检查【需要完善】

- **需要完善：** [实现](../packages/chat-ui/index.js#L19-L20)和[组件说明](../packages/chat-ui/README.md#L26)支持 `resolveImage`，但[声明](../packages/chat-ui/index.d.ts#L34-L46)只列 `resolveChatImage`，两者用途不同。补齐声明或明确收窄公开接口，加入类型样例，保证旧调用和错误参数都有检查。
- **需要完善：** [当前 TS 配置](../tsconfig.json#L20)未对共享 JS 启用 `checkJs`。[资源测试](../tests/build.test.mjs)已检查部分 DOM 与样式约束，但不能验证全部 JS 参数。可从适配器、回执和共享函数开始增加类型和静态检查，按改动范围逐步启用。
- **无需完善：** 不强制指定 Biome 或一次性格式化存量文件。选型应先验证兼容性、锁文件和许可影响，避免格式变化掩盖行为差异。
- **回复意见【同意】：** 先修 `resolveImage` / `resolveChatImage` 声明漂移并按改动范围渐进启用 `checkJs` 收益直接，且不会引入无关格式噪音或第三方许可变更。

---

#### P1-6. 文档入口与验收材料【部分需要完善】

- **需要完善：** 根目录有 8 份 `chat-execution-task-flow-*` 文档。现有[总体方案](zonecode-task-flow.md)和[组件说明](../packages/chat-ui/README.md)提供设计背景，但缺少一份指向**当前实现**的索引。建议列出双区生命周期、IPC 边界、队列确认与恢复、存储归属、锁序、最新验收和未测项；历史方案保留日期与被替代关系。
- **需要完善：** 首次入库前按引用关系、隐私和可重复验证价值审查证据。当前 `docs/` 共 418 张 PNG，其中 `docs/verification/` 有 **413 张 PNG、75 份 Markdown**，不能把其余 5 张都当成验收截图。
- **无需完善：** 不整批删除、迁出或对外上传截图。历史报告依赖相对链接，迁移须先保证引用可用。无需把 README 硬压到 5 KB，也不必把所有内部文档译成英文；[M6.6](zonecode-task-flow.md#L584)明确要求英文公开说明，不要求内部施工记录改语言。
- **回复意见【同意并更正原报告】：** 核实 `docs/` 的 418 张 PNG 中有 5 张在 `docs/references/`（参考图）、413 张在 `docs/verification/`，原统计未区分。同意先建“当前实现索引”并保留有效引用链接，首次入库前仅按隐私与引用价值逐项审核。

---

#### P1-7. 非打包检查与测试分层【需要完善】

- **需要完善：** [评审时的统一检查](../tests/check.mjs)最后会执行 `desktop:build`，不是单纯回归，也不等于完成 `package:audit`。增加不打包的 `verify` 或等价模式，复用已有步骤与计数，包含类型、单测、构建、Rust 格式与静态检查、原生测试、双引擎回归。遇到零匹配、失败或缺少前置条件时分别报告，不能把跳过当通过。
- **需要完善：** 30 个默认忽略项按本地 CLI、固定归档、需联网、外部中控和平台能力列出运行条件与最近结果，保留显式选择。覆盖率趋势可后补，先把 [1.3](#submission-review) 的失败场景固化为可重复回归。
- **无需完善：** [`npm test`](../package.json#L13)选择 4 个测试**文件**，已有记录是 19 个用例，并非 4 个。`tests/browser/` 有 34 个 spec（32 TS、2 MJS），`test:usability` 有意选取 17 个，[全量入口](../package.json#L23-L24)另有自动发现。不必让两者相同，也不要无条件执行所有 `#[ignore]`。
- **无需完善：** 不强迁全部 Rust 内部测试。私有状态与故障注入需要单元测试权限；仅通过公开接口即可验证的场景才适合独立集成测试。平台专属探针保留，不能用另一平台的通过结果代替。
- **回复意见【同意并更正原报告】：** 核实 `tests/browser/` 实际为 34 个 spec（32 TS + 2 MJS），`npm test` 涵盖 4 个测试文件共 19 项用例；私有故障注入测试确需留在原模块内。优先落地非打包 `verify` 与 [1.3](#submission-review) 正式回归。

---

### P2：体验、依赖与防御性改进

#### P2-1. 聊天层七语言与宿主文案【需要完善】

- **需要完善：** [语言单测](../tests/i18n.test.mjs)主要覆盖外壳，不能证明聊天脚本的每个词条、占位符和无障碍名称都可用。[重发相关词条](../packages/chat-ui/legacy/main.js#L161-L169)仅显式补充英语和简体中文，需按实际入口核实其余五种语言，补齐桌面可达的回退文案和错误提示。双引擎检查切换语言、长文案和草稿保持。
- **无需完善：** [队列语言映射](../packages/chat-ui/legacy/taskQueue.js#L123)已处理 `zh`、`tw`，内部键名不同不等于缺译。扩展专属提示和[共享协议](../packages/chat-protocol/index.ts#L17)的固定内容不应全局替换；在桌面可见处按宿主和语言转换，避免改坏兼容行为。
- **回复意见【同意并更正原报告】：** 核实 `taskQueue.js:123` 的 `locale()` 已正确映射 `zh-tw`/`zh-hant` 到 `tw`，原报告将其误判为键名不一致问题；认同仅按桌面可达入口补齐缺译并纳入自动化校验，不动扩展兼容文案。

#### P2-2. 弹窗焦点与共享样式【部分需要完善】

- **需要完善：** 对键盘打开、Esc、取消、提交、嵌套弹窗，以及触发按钮已移除的情形补焦点回归；焦点应回到原触发控件或明确的可用替代位置。对确实失败的路径复用已有处理。桌面平台判断可在相关功能改动时替换旧 API。
- **无需完善：** “只有设置弹窗恢复焦点”不准确。[会话控件](../src/shell/ConversationControls.tsx#L48-L49)也显式还原，且已有[焦点回归](../tests/browser/task-history.spec.ts#L56-L57)。未手写 `.focus()` 不能证明原生 `<dialog>` 关闭后必然丢焦。无需先重写所有弹窗、批量重命名 CSS 类或合并两套主题；共享选择器和[主题测试](../tests/build.test.mjs#L10-L26)依赖现有结构。
- **范围说明：** [扩展适配器](../packages/chat-ui/adapters/vscode.js)的消息来源约束应随对应宿主接入单独复核，不把它作为桌面弹窗缺陷，也不改外部扩展。
- **回复意见【同意并更正原报告】：** 核实 [ConversationControls.tsx](../src/shell/ConversationControls.tsx#L48-L49) 及 [HistoryActions.tsx](../src/shell/HistoryActions.tsx#L93)、[QuickMenu.tsx](../src/shell/QuickMenu.tsx#L38) 均有显式焦点还原，原报告“仅设置弹窗恢复焦点”不准确；以实测键盘回归定位真实丢焦路径更合理。

#### P2-3. Rust 依赖、支持平台与测试声明【当前无需完善】

- **无需完善：** 不按包名合并依赖。[工具校验](../src-tauri/src/runtime/environment/updates.rs)分别使用 `ring` 验签和 `sha2` 摘要；[附件读取](../src-tauri/src/runtime/attachments.rs#L60-L86)分别使用 `png` 的解码限制和 `image` 的其他格式支持。`windows` 与 `windows-sys` 是不同绑定，分别用于[通知](../src-tauri/src/workspace/notifications/windows.rs)和[系统接口](../src-tauri/src/storage/windows.rs)，不是同一个包的两个版本。
- **无需完善：** [正式预览](../src-tauri/src/workspace/preview/mod.rs#L233-L261)也使用子 WebView，不能按“只有探针需要”移除 `tauri/unstable`。重复列出 feature 可随升级整理，不单独立项。[分发范围](../DISTRIBUTION.md)为 macOS 与 Windows，Linux 不属于本轮验收，未在 Linux 构建，不据此断言编译结果。
- **无需完善：** `TEST_BUILD.txt` 是当前[测试包明确要求的资源](../DISTRIBUTION.md#third-party-notices)，且由[构建测试](../tests/build.test.mjs#L52-L68)核对。移除会破坏测试标识。只有新增正式构建或扩展平台时才分别调整资源和平台实现。
- **回复意见【同意并更正原报告】：** 核实 `ring`/`sha2`、`png`/`image`（`attachments.rs:60-92` 利用 `png::Limits` 精确控制帧缓冲）、`windows`/`windows-sys`（WinRT 通知 vs 底层系统 API）确有明确分工，且正式预览（`preview/mod.rs:261`）已使用 `tauri/unstable`、`TEST_BUILD.txt` 为现阶段测试包必需资源。同意保持「当前无需完善」。

#### P2-4. 保险箱、回环请求、导入与异常恢复【部分需要完善】

- **需要完善：** [回环请求](../src-tauri/src/runtime/relay.rs)应对有歧义的身份信息统一拒绝，使用受维护的安全比较实现；[配置导入](../src-tauri/src/storage/import.rs)对最终打开的文件做类型、来源与长度复核。补离线异常输入测试，失败不改原配置、不记录敏感值。
- **需要完善：** 写清锁中毒与不变量失效的处理原则。用户数据不可信时返回可处理错误，写入状态无法确认时停止写入；进程回收仍须执行。只对可由外部数据触发的断言补错误分支和测试。
- **无需完善：** 不把所有锁一律改成继续执行或全部永久失败。[进程清理](../src-tauri/src/runtime/mod.rs#L296-L299)与[存储写入](../src-tauri/src/storage/mod.rs)目的不同。也不把[保险箱 v1](../src-tauri/src/storage/vault/format.rs)的密钥派生调整当作无兼容成本的小修；域分离可纳入下一版格式评审，先明确旧库读取、认证、迁移失败与回退策略，禁止直接覆盖旧库。
- **回复意见【同意】：** 区分“清理路径尽量推进”与“写入路径遇错即止”的锁中毒原则合理；将 Vault 密钥域分离留待 v2 格式与迁移评审，避免破坏现有 v1 兼容，判断准确。

#### P2-5. 依赖更新、第三方声明与本地清理【当前无需完善】

- **无需完善：** [Node 最低版本](../package.json#L7)、[Rust 工具链](../rust-toolchain.toml)、两份锁文件与[依赖审核流程](../CONTRIBUTING.md#verify-a-change)已有约束。缺少 `.nvmrc` 不代表没有版本规则。存在新版本不等于必须升级；不把自动更新机器人列为本地阻塞条件。
- **无需完善：** [第三方声明](../THIRD_PARTY_NOTICES.txt)已有[离线生成与核对流程](../DISTRIBUTION.md#third-party-notices)，[`.gitattributes`](../.gitattributes#L8)已标记 `linguist-generated`。大小不是删除许可或只在打包时临时生成的理由。
- **无需完善：** 构建缓存和隔离数据已由 [.gitignore](../.gitignore) 排除，不等于仓库或安装包膨胀。若后续需要定期回收磁盘，先列出可再生成项、保留期和预览清单；不自动删除验收证据、用户数据或签名配置。建立共享 CI 后可再评估版本固定与更新提醒。
- **回复意见【同意】：** 本地构建缓存、仓库提交内容与安装包体积三者口径不同，第三方声明离线核对链路已闭环，同意暂不单独立项。

---

<a id="evaluation-roadmap"></a>
## 四、分阶段改进路线图（复核后）

**先处理 [1.3 提交与恢复](#submission-review)。** 先覆盖已受理但回执不明、未受理且结算失败，再补同版变更拒绝和原页面解锁。通过条件是原生帧数正确、未确认内容不提前展示、重试不重复执行、两引擎在同一会话完成核对后可继续输入。此项为补充，不计入原 18 项与下表原 15 条路线。原周数缺少人力和平台条件，不作为交付承诺。

### Phase 1：本地可靠性与可复验基线

| 原序号 | 判定 | 工作内容与验收依据 |
| --- | --- | --- |
| 1 | 部分需要完善 | P0-1、P1-6：排除私有材料、审核源码与证据，授权入库后干净克隆可构建。无需整批迁出截图。 |
| 2 | 需要完善 | P0-2：统一 Markdown 输出和资源规则，历史与实时渲染均能安全显示，正常文件引用不退化。 |
| 3 | 需要完善 | P0-5、P1-3：分别验证慢解锁、授权撤销与地址分类。不得只移除锁而省略过期结果校验。 |
| 4 | 需要完善 | P0-4：受控进程树在关闭、异常退出时可回收；保留现有 macOS MCP 机制，不影响其他项目进程。 |
| 5 | 部分需要完善 | P0-1、P1-5、P1-7：先做不打包检查和接口校验，再接获准的双平台 CI。无需绑定某款格式化器。 |
| 6 | 当前无需完善 | P0-6：当前探针已有独立标识、临时数据根和包审计。正式构建入口变化时再补组合检查。 |

### Phase 2：维护成本与体验

| 原序号 | 判定 | 工作内容与验收依据 |
| --- | --- | --- |
| 1 | 部分需要完善 | P1-3：按目标来源区分规则，保留明确配置的合法本地服务；不默认新增网关配置项。 |
| 2 | 部分需要完善 | P1-1、P1-4：测量重复资源和首屏开销，有收益才分块；不把任意体积目标当成质量门槛。 |
| 3 | 需要完善 | P1-4：先用长历史测量帧耗时及内存，再优化已确认的热点；选区、滚动位置和草稿应保持。 |
| 4 | 部分需要完善 | P1-2：验证慢启动不阻塞另一区，补锁序和退出测试；无需为行数强拆模块或合并运行时。 |
| 5 | 部分需要完善 | P1-6、P1-7：增加架构导航、测试分组及失败场景索引。无需按字节裁剪 README 或搬走私有状态测试。 |
| 6 | 部分需要完善 | P2-1、P2-2：补桌面可达的七语言和键盘回归，仅修实测缺口；无需重写所有弹窗或共享主题。 |

### Phase 3：有条件的交付事项

| 原序号 | 判定 | 工作内容与验收依据 |
| --- | --- | --- |
| 1 | 需要完善（远程启用前） | P0-3：中控归属严格检查和断线、重启、转移回归通过后再单独决定是否启用，不在本地报告中解除限制。 |
| 2 | 需要完善（公开分发前） | P0-3：按平台分别补签名、系统准入、干净机安装、首次任务、升级回退与通知交互；每项都要独立证据。 |
| 3 | 当前无需完善 | P1-1、P1-5：不以重写共享聊天、消除全部旧类名为发布条件。接口类型与行为测试已安排在前两阶段。 |

**复核范围：** 本次仅更新评估报告。依据为当前工作树、已有验收记录和前述隔离复核；未执行源码修复、提交、打包、远程注册、派发、收费调用或发布。

**二次核验回复范围（2026-12-19）：** 已对照实际源码核实全部 1.3 新增问题、数据口径纠偏与 18 项取舍结论，并在上文逐项标记「回复意见」；未修改任何业务代码或执行构建/提交。下一步如确认按此定稿推进，建议从 **[1.3 提交与恢复](#submission-review)** 的 5 项缺陷及测试竞态修复开始。
