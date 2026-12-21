# Z07 联合验收：聊天执行、队列与 CC 任务流

2026-12-16 至 12-17（本机时间） · ZoneCode 0.1.0 · macOS arm64 · [实施方案 Z07](../chat-execution-task-flow-implementation.md#z07)

**结论：本机验收范围内通过，禁止直接用旧版覆盖新数据。** 最终 Chromium / WebKit 合计 340 项通过，Rust 库 213 项、应用 6 项通过。另选 10 项真实 CLI 本地回环通过。三步任务只产生一条整项结果；无进展的当前步最多额外认领三次。未发现仅查看、复制、重挂或确认共享回执导致重复派发。未安装、未推送、未发布；这不是跨平台发布批准。

## 1. 环境与证据口径

- Node 25.8.1、Rust / Cargo 1.99.1、Chromium 149.0.7827.55、WebKit 26.5。使用本机已有依赖与锁文件，未下载工具。CLI 2.1.141 使用已有隔离 Node / npm 包、临时私有配置和本机回环模型。未连接生产中控、真实收费图片服务或在线模型，未读取用户工作区历史或业务密钥。
- 浏览器使用真实共享渲染器、桌面页面及模拟 IPC。原生调度使用临时目录、受控子进程、故障注入；真实 CLI 单列。浏览器的提交计数不是物理输入帧，物理输入也不等于 HTTP 请求。
- 下表「增量」只针对所述观察窗口。`U` 为 CLI 用户帧，`H` 为模型 HTTP 请求，`V` 为队列版本。数字取自相应夹具；未接入的通道不填 0。展示观察不包含实际提交、授权、编辑、终态提交或恢复暂停所需写入。
- 日志在 `tests/.data/chat-execution-task-flow/`，截图在[同名目录](chat-execution-task-flow/)。专项证据：[请求归属](request-trace.md) · [时钟](queue-timing.md) · [执行过程](task-process.md) · [当前批次](queue-batch.md) · [CC 续推](cc-flow.md) · [任务历史](task-history.md)。

## 2. R01–R20 故障与联合回归

各行均在上述平台运行；“分项”表示组合行为分别在不同夹具中核验，不把多次运行算作一次端到端录制。

| 编号 | 入口、注入与预期 | 实测结果、增量或断言 | 结论 |
| --- | --- | --- | --- |
| R01 | [执行过程](../../tests/browser/execution-process.spec.ts)：无工具直答，整轮或分请求用量，重挂 | 直接显示答复，至多一份真实统计，无空过程区。恢复后没有二次提交。 | 通过 |
| R02 | [三协议回环](../../src-tauri/src/runtime/tests/streaming/request_trace.rs)及[用量页脚](../../tests/browser/execution.spec.ts)：同文、工具交错、迟到用量 | 每种协议的三次 POST 独立归属；迟到修订只更新对应统计，答案不移动，不重复追加整轮汇总。[截图](chat-execution-task-flow/scoped.png) | 通过 |
| R03 | 父子请求、重复工具名、消息 ID 冲突，父任务未结束 | `request_trace_child_calls_and_message_collisions_do_not_rebind`、`installed_toolbar`：保留调用归属，子回复不会被提升成父答案，统计不重复并入。 | 通过 |
| R04 | [过程折叠](../../tests/browser/execution-process.spec.ts)：手动收起后继续输出，展开后成功 | 手动选择不被流式更新撑开；成功后只自动收起一次，可重开。选中文本仍可复制，最终答案仅一处。[展开](chat-execution-task-flow/process-open.png) / [终态](chat-execution-task-flow/process-final.png) | 通过 |
| R05 | [回环错误](../../src-tauri/src/runtime/tests/streaming/relay_write.rs)、失败、停止与断流 | HTTP 400、错误工具输入、未知、取消等不借用阶段正文作答案。错误落在原回复，不伪造零用量、授权或自动重试。 | 通过 |
| R06 | [双区时钟](../../tests/browser/fifo.spec.ts)、[原生时钟](../../src-tauri/src/runtime/tests/fifo/timing.rs)：午夜、静默、迟到旧代次与切区 | 时间为 `HH:mm:ss`；静默、排队、等待授权与旧执行不刷新响应时间。原生 100 次状态读取 V+0，文件内容及修改时间不变，输入仍仅原始一帧。 | 通过 |
| R07 | [批次测试](../../src-tauri/src/runtime/tests/fifo/batch.rs)：A/B/C 删除 B、编辑 C、加入 D、重交同 ID | 留号 `#1、#3、#4`，分母 3。执行 A、编辑后的 C、D 各一次；直接命令不计入批次，重复提交 U+0。 | 通过 |
| R08 | C 结算前后分别保存 D，注入磁盘满、原子替换失败 | 前者原批 `#4`，后者新批 `#1`，最终两条路径各 4 个普通输入。失败保存时仍为 A/B/C，V+0，保留原批、输入草稿和焦点。[完成行](chat-execution-task-flow/batch-success.png) | 通过 |
| R09 | [FIFO](../../src-tauri/src/runtime/tests/fifo.rs)、[附件](../../src-tauri/src/runtime/tests/attachments.rs)：失败、暂停、损坏附件、替换 | 失败不算成功，暂停或附件不可用时后项 U+0。恢复使用当前修订；保存替换失败保留原说明和草稿。 | 通过（分项） |
| R10 | [认领与写入断点](../../src-tauri/src/runtime/tests/checkpoints.rs)：`claimed`、`written` 后中断重开 | 中断前分别已输入 0、1 帧。原执行和阶段保留，进入 `unknown`，普通恢复被拒绝；重开、重交原 ID 均 U+0。 | 通过 |
| R11 | [落盘保护](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs)：结算保存失败再关窗；终态已保存但未通知 | 前者不提交步骤，原执行待核对；后者 `after_settlement` 保留 1 条结果，队尾暂停。恢复输出不产生第二次终态或输入。 | 通过 |
| R12 | [三步回环](../../src-tauri/src/runtime/tests/toolbar/cc_flow.rs)、[同项压缩](../../src-tauri/src/runtime/tests/shortcuts.rs)、普通队尾 | 三步路径 U=4、H=9、结果=1；仅 `3` 为最终答复。[数字投影](chat-execution-task-flow/cc-digits.png)。独立压缩用例 3 次尝试中第 2 次是压缩，不多算一步；队尾不抢占。 | 通过（分项） |
| R13 | 精确 ID、错误 ID、纯文字、重复状态、无有效回写 | 第二步首次加 3 次额外认领后停于 `1/3`；真实 CLI 共 U=6、H=8、结果=0。错误 ID 不消耗另一份预算，不允许凭序号推进。[额度耗尽](chat-execution-task-flow/cc-held.png) | 通过 |
| R14 | [延时保护](../../src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs)：旧票据、暂停、清除、关闭、手动继续、追加 | 约 4 秒间隔，重复或旧唤醒不多发。未确认仍 6 帧，正确步骤显式继续才发第 7 帧。重启不创建旧计时器，清除不唤醒队尾。[等待](chat-execution-task-flow/cc-wait.png) | 通过 |
| R15 | 长工具、授权待决、受理后未回写的收费操作夹具 | 等待超过 4 秒未发下一轮；拒绝、断流或冲突进入核对。`installed_cc_paid_call_never_repeats` 仅 1 次本地模拟图片请求，后续额外 H+0，未真实扣费。 | 通过 |
| R16 | [图片投递](../../src-tauri/src/runtime/tests/image_mcp.rs)和[桌面](../../tests/browser/execution.spec.ts)：重复通知、Read、缺图、SVG、放大、切回 | 仅投递新增独立用户图像行；切区不重发、不读外部历史路径，不把图片任务算作批次普通项。真实 CLI 两项 `installed_image_server`、`installed_read_image` 通过。 | 通过 |
| R17 | [详情完整性](../../src-tauri/src/storage/task_history/tests.rs)、[历史查询](../../tests/browser/task-history.spec.ts)：同前 180 字换尾、旧记录、跨项目、链接、迟到回包 | 两个同名项目各两个会话、各 21 条，`10+10+1` 无重复漏项。错配、无证明、缺失和异常链接不返回未经核验的正文。只读 U+0、V+0；草稿和聊天字节相同。[窄屏](chat-execution-task-flow/history-detail.png) / [长代码](chat-execution-task-flow/history-code.png) | 通过 |
| R18 | [共享聊天](../../tests/browser/chat-probe.spec.mjs)与[输入](../../tests/browser/composer.spec.ts)：搜索、复制、切语言、上翻、更新统计 | 长列表首行身份、相对位置、标题位置及输入选区保留；纯时钟走 `queue/activity`，统计走原行补丁，不新增消息或授权。此版本没有单独可读的未读计数器，按消息数与事件路径核验。 | 通过（可观测范围） |
| R19 | [共享回执](../../src-tauri/src/runtime/tests/fifo/reports.rs)与[协议](../../src-tauri/src/protocol.rs)：错误租约、重复 ACK、失败后重启、旧订阅 | 本地投递对象只含既有 9 个元数据字段，不含正文、批次或详情证明。错误租约拒绝，ACK 失败保留，正确 ACK 后结果与批次不变、V+0；全程只有原始 1 帧。A→B→A 的旧订阅不能操作新视图。 | 通过（本地原生与协议） |
| R20 | [新旧队列](../../src-tauri/src/storage/batch.rs)、[恢复](../../src-tauri/src/storage/tests/recovery.rs)：缺字段、陌生展示版本、错误引用、核心损坏 | 新读者接受旧快照，坏展示退回可信活动行；不补造历史、统计或时间。错误核心 ID、冲突结果或无效发件箱拒绝。旧严格解析器拒绝新顶层字段，详见第 6 节。 | 通过；禁止直接降级 |

## 3. 真实 CLI 计数

[写管道](../../src-tauri/src/runtime/process.rs)仅在 `cfg(test)` 下、成功 flush 后分类计数，不记录帧内容。`control_request` 包括启动握手，`control_response` 不是用户提交。HTTP 数来自本机回环实际接受并校验的 POST；工具数按脚本发出的调用分类，不拿控制帧数推算。

| 夹具 | 用户帧 | 控制请求 / 应答 | HTTP | 工具调用 | 提交 / 物理执行 / 整项结果 | 终态版本 |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| `installed_three_step_projection` | 4 | 1 / 14 | 9 | Read 1、建流 1、回写 3 | 1 / 4 / 1 | 18 |
| `installed_no_progress_budget` | 6 | 1 / 12 | 8 | 建流 1、回写 1 | 1 / 6 / 0 | 22 |

- 规划及步骤 `0/3 → 1/3 → 2/3 → 3/3`，整项结果数 `0 → 0 → 0 → 1`。确认间隔均不低于 3.9 秒。查看历史前后主区写帧计数一致；重启主区握手为 `[0,1,6]`，其后主→副→主只读的主区三类帧增量均为 0，队列版本不变，回环额外请求 0。
- 无进展时第二步预算依次为 `0/1/2/3`，原任务未结束、没有历史成功项。再观察 4.3 秒并读列表、视图，三类写帧、额外 HTTP 和 V 均无增加。错误 ID、重复状态及队尾另用受控进程验证，未把它们冒充真实 CLI 的纯文字路径。

## 4. 视觉、交互和无障碍

在本地 Chromium、WebKit 分别打开扩展 `media/chat/taskQueue.js` 和对应样式组成的独立参照页、Z07 改前 `dist` 副本和改后构建。仅装载参照组件，未启动扩展宿主；注入同样的 A 完成、B 运行、C 等待样本。对照相邻快捷按钮、工具卡、队列标题及已有恢复弹窗。改后保留桌面原来的间距、状态徽标及操作区，未直接搬用扩展主题。扩展窄屏标题可换行，桌面保留省略及悬停全文；执行时间紧随状态，不含日期。

| 聊天容器 | 扩展参照 | 桌面改前 | 桌面改后 | 两引擎结果 |
| --- | --- | --- | --- | --- |
| 320 px 浅色 | [参照](chat-execution-task-flow/extension-320.png) | [改前](chat-execution-task-flow/before-320.png) | [改后](chat-execution-task-flow/after-320.png) | 队列内部宽分别 300 / 298 / 298 px，横向溢出均 0 |
| 760 px 深色 | [参照](chat-execution-task-flow/extension-760.png) | [改前](chat-execution-task-flow/before-760.png) | [改后](chat-execution-task-flow/after-760.png) | 队列内部宽分别 732 / 730 / 730 px，横向溢出均 0 |

- 两引擎在 **320 / 760 px × 浅 / 深 × 简中、繁中、英、日、韩、法、德** 共 56 种组合检查 55 行长标题，末行可滚到、头部固定、横向溢出 0 px。[德语窄屏](chat-execution-task-flow/batch-long.png)。长代码独立横滚，附件名断行，队列时钟不替换正在编辑的输入节点。
- 已触发悬停、Tab、Space、Enter、Esc、文字选择及复制、输入法组合、编辑、暂停、确认继续、停止、两个区域切换、放大/关闭图片。核对折叠 `aria-expanded`、焦点归还、进度名称和计时可访问名称。按秒更新不播报；失败提示不误报复制成功。
- 初检 `<time>` 的可访问名称为空；[队列组件](../../packages/chat-ui/legacy/taskQueue.js)指定 `timer` 与 `aria-live=off` 后通过。Chromium 强制色模式还暴露停止方块、状态点和进度填充消失，[局部样式](../../packages/chat-ui/legacy/style.css)改用系统色并复查图像：[问题](chat-execution-task-flow/contrast.png) / [修复](chat-execution-task-flow/contrast-fixed.png)。未把 Chromium 的强制色结果算作 WebKit 或真实系统读屏器验收。

## 5. 性能：同一突发样本前后对照

[浏览器用例](../../tests/browser/execution-process.spec.ts)在 55 行队列内一次注入 1,000 个正文增量、50 对工具开始和返回，下一帧前再提交终态。`bytes` 是渲染器入口 `message/patch` 的 UTF-8 JSON 累计量，不是网络传输量；`render` 是同步接收处理累计时间，`wall` 是突发开始至等待两个绘制帧的观察时长。为本机单次观察，不作为跨设备延迟承诺。

| 引擎与阶段 | 补丁次数 | 字节 | render / wall（ms） | 流式 `load_area` / 新命令 | 时间节点写入 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Chromium 改前 | 1,102 | 10,187,993 | 454 / 515 | 0 / 0 | 1 |
| Chromium 最终 | 2 | 35,260 | 4 / 13 | 0 / 0 | 1 |
| WebKit 改前 | 1,102 | 10,187,993 | 851 / 901 | 0 / 0 | 1 |
| WebKit 最终 | 2 | 35,260 | 8 / 20 | 0 / 0 | 1 |

改前两个引擎都超过最多 3 个补丁的断言。修复在[执行桥](../../src/bridge/execution.ts)逐包校验和累积、每帧合并绘制，授权和终态不等下一帧。确认 1,000 个字符、50 个工具和最后一段齐全，原队首 DOM 未替换。补丁字节减少约 **99.65%**。浏览器统计区间不含结算后正常刷新。

另用原生 `streaming_burst_does_not_replace_queue_or_write_input` 做相同规模事件注入：受理 55 项之后、结算之前，1,100 个事件到达，`queue.json` 字节、修改时间及版本均不变，没有队列保存迹象，三类写帧增量 0。此断言独立于浏览器模拟 IPC；未将浏览器命令次数当原生文件系统调用次数。

## 6. 兼容与回退

**新版读旧记录可行，反向不成立。** `strict_legacy_reader_rejects_new_batch_but_current_reads_both` 在隔离数据上按旧队列字段及 `deny_unknown_fields` 重建严格读者，先读原样例，再读实际生成的新批次。旧样例可往返；新样例因顶层 `displayBatch` 被拒绝。这是旧格式解析契约实测，不是实际安装旧应用的降级演练。无法把 `serde(default)` 当作双向兼容保证。

1. 若需停用，先暂停受影响队列并撤销未认领延时票据；在途执行保留原认领和核对要求，不通过重发验证结果。确认待结算和共享回执状态，保留原始会话及版本一致的隔离副本。
2. 保留能读取当前格式的原生层，优先回退展示或停用自动续推。批次/历史为只读派生视图，不反向写权威状态；旧详情没有证明不补签。禁止删字段、删队列、补造成功或按日志重放。
3. 必须使用旧二进制时，先在隔离副本验证旧读者、原始聊天、草稿、结果及回执，再单独审批恢复方案。**本次旧读者已拒绝新样例，不能直接覆盖。** 若出现串项目、越权、丢草稿、错误结算、重复收费或未知自动恢复，停止交付并保留证据。

## 7. 命令、失败复测与范围

| 检查 | 最终结论 | 本地日志 |
| --- | --- | --- |
| `npm run typecheck`、`npm run build`、`npm test` | 类型与 Vite 构建通过，Node 19 项通过 | `z07-gates.log`、`z07-contrast.log` |
| `CARGO_NET_OFFLINE=true npm run test:protocol` | JS 7 项、Rust 筛选 7 项通过；与默认套件有交集，不重复相加 | `z07-gates.log` |
| Rust `fmt --check`、`clippy --locked --offline --all-targets -- -D warnings` 及 `--features lifecycle-probe` | 格式和两套严格 Clippy 均通过 | `z07-final-native.log` |
| `cargo test --manifest-path src-tauri/Cargo.toml --locked --offline -- --test-threads=1` | 库 213 项、应用 6 项通过；默认忽略 30 项 | `z07-final-native.log` |
| 真实 CLI 白名单 | 既有 8 项与两项专项各自通过。会话切换、图片服务、工作流与压缩、Responses 缓存、拒绝工具前失败、模拟计费、Read 图片、工具栏及父子请求；另测三步和预算 | `z07-cli-existing.log`、`z07-cli-counts.log` |
| 方案两组浏览器专项（2 workers） | 执行 / 快捷栏 / 会话 / 附件 50 项；过程 / 队列 / 历史 34 项通过，包含在全量内 | `z07-targeted.log` |
| `npm run test:e2e -- --workers=3` | 最终 **340 通过、0 失败** | `z07-final.log` |
| 独立参照与性能 | 双浏览器参照通过；Chromium 强制色通过；合帧前失败、修复后通过 | `z07-visual.log`、`z07-contrast.log`、`z07-baseline.log`、`z07-after.log` |

**失败与复测：** 首轮全量 340 项通过。无障碍修复后的中间轮 339 通过、1 失败：WebKit 的 `projects.spec.ts:318` 在 5 秒内未找到预期聚焦的重命名菜单项。未改项目抽屉代码、未放宽断言，单独按原断言重复 5 次全部通过，最终全量亦通过。保留为偶发时序问题，根因尚未确定；见 `z07-release-check.log`、`z07-drawer.log`、`z07-final.log`。性能与强制色初检失败及修复见上文。

**阻塞和未测：** 本次本机验收无未解决的必测阻塞；旧版直接覆盖不允许。未验证 Windows / Linux 实机、其他 CLI 版本、系统读屏器、旧发行包原地降级、签名安装包、生产中控或真实收费。共享协议只验证原生本地和旧客户端样例，未运行外部 Go 中控联调或其余依赖外部条件的忽略用例。未改动已安装扩展、其他仓库或真实用户数据。
