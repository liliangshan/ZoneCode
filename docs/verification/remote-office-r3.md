# 远程办公 R3 · 手机文字任务

2026-12-26 至 2026-12-27 · 对应[开发清单](../phase2-remote-office-methods.md#r3)和[验收矩阵](../phase2-remote-office-implementation.md#acceptance)。**[R3-01](#r3-01)、[R3-02](#r3-02)、[R3-03](#r3-03) 的隔离验证通过。R3 尚未完成真机验收。** 没有使用真实账号、生产中控或已安装的扩展，没有打包、部署或发布。

<a id="r3-01"></a>
## 1. R3-01 统一文字队列及精确停止

手机同时向 A、B 主区提交，两个 CLI 各收到一次自己的输入。停止 B 后，A 仍在等电脑回答；电脑回答后，A 在原执行中完成。C 并行区的本地任务没有被打断，也没有收到手机输入。丢掉一次结果确认后，桌面只补报结果，没有重发任务。

### 工程与修订

- ZoneCode `0.1.62`，本地工作树（基准提交 `b40d76e`，不是该提交的原始源码）。桌面沿用原生队列和调度器，新增测试进程步骤、跨端用例及七种语言的版本说明。无需迁移数据。
- Web `0.1.10`：`src/` 下 `AndroidQueuePanel.tsx`、`AreaPanel.tsx`、`WorkbenchView.tsx`、`androidQueue.ts`、`api.ts`、`locales/errors.ts`、`locales/queueStatus.json`、`screens.tsx`、`useAndroidQueue.ts`。这组文件按相对路径排序、拼接原始字节后的 SHA-256 前 16 位为 `5ba330321b10205f`。
- 小程序 `0.1.1`：`locales/index.js`、`locales/queueStatus.js`、`pages/workbench/index.js`、`pages/workbench/queue.js`、`state/channelDesk.js`、`state/workspace.js`。同法为 `a626964014a32cd8`。两端分别更新才有对应行为，更新桌面不会替换手机端。
- Go 中控未改源码。联调前后 `socket.go`、`live_status.go`、`remote_queue.go`、`http.go` 的 SHA-256 前 16 位依次为 `bd58cd598632bd7c`、`aca94c62a0f9e4c7`、`4da9c624ecc5f010`、`24ef6c1445f5e211`。测试使用临时 Go overlay、回环地址和隔离仓储，不把相邻工程放入桌面运行时。

### 实际调用链

1. **确认目标。** Web `Workspaces.selectArea` 和小程序 `beginSelection` 对 ZoneCode 使用 `chat.selectExisting`，只确认电脑已登记的区域。以 `owner.product` 识别只走队列的目录；连接与宿主都支持 `remoteQueueV1`，且当前区域在线、已确认，才可操作。缺能力、断线或被拒时也不改发 `task.submit`、`task.stop` 或 `task.restart`。旧扩展的兼容入口保留。
2. **先读再写。** Web `AndroidQueueWire` 和小程序 `queueRequest/queueFrame` 核对原连接、请求号、操作、电脑、目录、区域、会话、目标版本与连接代次。成功回复里的 `viewRevision` 只用于原查看连接的原目标；切换连接、代次或目标不能借用它。读取拿到公共队列 ID、版本和逐项动作，不据此授予审批权。读取遇到 `BUSY` 从 3 秒开始退避，最长 30 秒；不自动重试写入。
3. **提交与恢复。** `useAndroidQueue.submit` 和 `submitQueue` 把本次提交号、草稿版本、文字和附件放在同一个 `submit` 中。中控 `requestQueue → queueReply → finishQueue` 关联查看端、请求号、转发号、挂载和时限。确认不明时，查看端保留原提交身份，在原队列上 `lookup`；明确被拒时保留草稿，等待用户决定。换队列不能算原任务未保存。
4. **入队和进度。** [Registration](../../src-tauri/src/remote/registration/operations.rs) 将请求交给 [shared_snapshot / shared_send / shared_read](../../src-tauri/src/runtime/shared.rs)。[enqueue](../../src-tauri/src/runtime/submission.rs) 使用原区域的写入与回执索引，[dispatch / resume_registered](../../src-tauri/src/runtime/queue.rs) 仍负责 FIFO 和许可复核。`publish_controls` 只对可共享的原执行投影 `runId`，手机结合状态变化和队列读取更新进度。
5. **停止。** ZoneCode 的实时执行要求快照明确给出 `canStop: true`，且 `runId` 与实时状态一致。`stop` 发送队列 ID、版本和该执行 ID；小程序在异步生成请求号后还会复核原快照。只有无实时执行、确认空闲且队首明确允许时才可 `stopItem`，不把两种请求互作重试。[StopGrant](../../src-tauri/src/runtime/shared.rs) 在写入前复核，只有原执行的取消已持久化才算成功。目标改变或回执不明显示「停止未确认」。

### D03、D15：按实际 CLI 输入验收

设置 `ZONECODE_CONTROL_DIR` 指向本地中控的 `server` 模块，在 ZoneCode 工程运行 `npm run test:queue-task`。[TestZoneCodeTaskFlow](../../tests/remote-owner/task_test.go) 启动[真实桌面测试进程](../../src-tauri/src/remote/hub/tests/controller.rs)、真实 Go 中控、Web 与小程序两条独立认证的模拟连接。另一个只读连接检查前台通知。六个受控 CLI 各自读取标准输入，只在临时测试目录记录执行 ID 和各内容块的摘要。逐区对照原生写入次数、历史和终态；不是按 UI 消息或 WebSocket 帧数推测。

| 检查 | 预期 | 实测 |
| --- | --- | --- |
| A 主区 | 一次图文，电脑回答后原执行完成 | CLI 1 次，图片和文字摘要逐块匹配，原 `runId` 成功，历史 1 条用户输入 |
| B 主区 | 一次文字，手机只停止此执行 | CLI 1 次，只有原文字，原 `runId` 取消，历史 1 条用户输入 |
| C 并行区 | 本地任务继续，新增输入 0 | 提交前后均为 1 次本地输入，执行 ID 和历史不变，无终态 |
| A、B 并行区及 C 主区 | 不收到输入 | 三个区域的输入、用户历史、终态均为 0 |
| 同号请求与附件 | 不串回执、问题、附件 | 不同连接复用请求号，查看端 ID、转发号、提问 ID 各自独立；B 引用 A 的图片被拒，无部分回执；A 查不到 B 的提交 |
| 手机断开与重复提交 | 恢复不重跑 | B 未读取首次回执就断开，重连查回原条目；同号同内容得到原条目，改内容返回 `SUBMISSION_CONFLICT`；结束后再次重连仍可查回原条目 |
| 过期或错误停止 | 不误停，不能改走旧帧 | 用 A 的执行号停止 B、旧队列版本、运行中 `stopItem`、已结束执行的迟到停止均被拒。旧直发与旧停止共拒绝 2 次，中控直发命令 0 条 |
| 丢失结果确认 | 只重发结果 | 丢掉 B 的首个 `queue.saved`，实测原结果补报 1 次，路由、条目、执行、状态、时间不变。中控账本 2 条，前台通知 2 次，原生每任务 1 个终态，待报清零 |

### 其他验证

- `test:remote-hub -- --case=routes`：4 路输入各 1 次、同号冲突 2 组、忙 4 次、错投 0 次；`--case=remount`：迟到拒绝 4 次、旧视图拒绝 2 次、输入 0 次。`test:connection` 4 个场景通过；`test:reconnect` 换线后主区输入 1 次、并行区 0 次。
- `test:cross`：104 次队列回复、14 次主区输入、并行区 0 次，覆盖旧停止迟到时新执行不受影响。`test:queue-photos`：8 次预览核对，暂存到期后 2 次输入。`test:queue-reports`：9 帧、8 个不同结果、8 次前台通知、7 次隔离推送。首次复测出现 `write tcp …: i/o timeout`，测试适配器继承了挂载帧的写截止时间；改用 `zcSend` 逐帧设定写期限后，补报连续两次通过。未延长产品时限。
- ZoneCode：`version:check`、类型检查、Rust 格式检查通过；Node 48 项通过（含协议与联调执行器 14 项），Rust `remote::registration::tests::waits` 126 项通过。`releases.spec.ts` 的「关于」用例在 Chromium 和 WebKit 共 4 项通过。
- Web：类型检查、生产构建、38 个测试文件共 210 项通过；`scripts/verify-android-queue.cjs` 全程通过。隔离副本首次缺已有的 Node 类型及 Android 手势脚本，补齐本地测试输入后复跑，构建输出只写临时目录。小程序：262 项通过；本机微信编译器处理 15 个注册模板和 20 份样式，`scripts/verify-queue-layout.cjs` 的 10 组宽度、主题和语言组合通过。

### 样式对照

- Web 参照[原有手动暂停行](remote-office-r3/web-reference.png)，从目录进入工作台，展开队列、悬停发送、提交、切换挂载后再次提交和停止。320、390、760、1200 像素下检查明暗主题和 Android 内嵌模式；七种语言在窄屏检查提示。新提示沿用原队列字号、颜色和边距；长文件名截断，提示换行，无横向溢出。只能由电脑处理时不显示「继续」。[暂停](remote-office-r3/web-paused.png) · [保留草稿](remote-office-r3/web-reopened.png) · [停止未确认](remote-office-r3/web-stop.png) · [内嵌模式](remote-office-r3/app-composer.png)
- 小程序以[同端断线提示](remote-office-r3/mini-reference.png)为参照，加载编译后的 WXML，切换折叠、展开、暂停、缺附件与停止拒绝状态。检查 320、390、450、760 像素和七种语言；字号、行高、颜色、对齐及左右留白与参照行一致，长文本未挤出容器。只能在电脑上处理时没有「继续」；允许修复附件时仍有编辑和移除。[暂停](remote-office-r3/mini-paused.png) · [停止未确认](remote-office-r3/mini-stop.png) · [德语缺附件](remote-office-r3/mini-attachment-de.png)
- 桌面「设置 → 关于」参照「通用」与原版本说明，悬停、键盘展开后检查同段文字，德语 320 像素下版本标签与正文正常换行。[窄屏版本说明](remote-office-r3/about-de.png)

### 与方案不同的地方

| 方案原写法 | 实际做法 | 原因 |
| --- | --- | --- |
| 协商为统一队列后禁用直发 | 主控已明确是 ZoneCode 就禁止直发；能力未就绪时只等队列 | 重连窗口内也不能给同一意图第二条执行路径 |
| 串联中控转发、入队和停止 | 复用已有中控和 Rust 生产代码；新增跨进程探针，未改 FIFO | 中控已拒绝挂载宿主直发；正确执行号的旧停止由桌面明确拒绝，不做旧帧适配 |
| 重连后查到对应结果 | 本项核对提交回执、执行终态、账本及通知；不把元数据当正文 | `lookup` 返回提交回执，`queue.ended` 不携带最终文字；正文属于 R3-02 |
| 进度与等待中的停止 | 本项验证普通提问时可停止或在电脑答复，未新增审批能力 | 区分等待权限和等待回答、隐藏未协商的交互以及 D23 属于 R3-03 |

### 未测范围

手机协议连接与两端页面分层验证，并非真机连接实测。没有用真实模型、真实工具授权、生产中控、真实推送或外部数据库。C 的测试证据是并行区正在执行的本地任务，不是桌面窗口焦点截图。A 并行区真机提交及读到最终文字、D23 权限确认与待批动作未执行仍需后续验收。未运行全量桌面回归或打包。

<a id="r3-02"></a>
## 2. R3-02 共享任务最终回复读取

2026-12-26 · ZoneCode `0.1.63` · [对应清单](../phase2-remote-office-methods.md#r3-02)。**隔离中控上，小程序协议端向并行区提交一次，Web 和重新连接的小程序协议端都读到了该执行的最终文字。主区输入 0 次，并行区 1 次。** 这不是把「成功」通知当作回复。

### 工程与实际调用链

- Web `0.1.10`：`src/QueueResults.tsx`、`src/androidQueue.ts`、`src/useAndroidQueue.ts`，按上节同法计算的源码摘要为 `35f35f749c8611c9`。小程序 `0.1.1`：`pages/workbench/results.js`，摘要 `b8043312109483ef`。复用了原任务结果弹窗、Markdown 阅读与复制组件。Go 中控未改，四个文件摘要与 R3-01 一致。
- [握手](../../src-tauri/src/remote/protocol.rs)核对中控 `remoteResultsV1`。在已确认的共享队列上，`read` 返回 `resultCount` 和 `resultSet`。明确为 0 时显示「暂无可查看的结果」，不再误报需要升级。未协商时不宣告结果能力；没有宣告 `recentResultsAvailable`。
- `queue.request` 经 Go `parseQueueIntent → requestQueue → queueReply → finishQueue` 送回原查看连接。[注册入口](../../src-tauri/src/remote/registration/operations.rs)按查看端和区域保存最近读取的结果集摘要，不缓存回复。重挂载、换代或查看端离开后不得沿用。仅接收 `results`（可带上一页末条的 `itemId`）和 `resultDetail`（必带 `itemId`）；两者均需当前公共 `queueId`。路径、执行号、历史 ID、额外版本字段和无效游标不能代替原条目。
- [结果索引与读取](../../src-tauri/src/runtime/shared/results.rs)只看当前会话，按原提交、执行、结果、`sharedScope` 和原始来源核对账号、电脑、目录、区域、会话、目标及队列。只取最近 20 条已结共享任务，新到旧每页 10 条。不会把私有任务计入编号；标题用任务编号前八位，对应完成通知，不用提示词和本地文件名。
- [受限历史读取](../../src-tauri/src/storage/task_history.rs)离开登录锁和队列锁后，在后台按页严格扫描一次固定范围的转录。只复用原生结算时已保存的证据，不补写证明。核对任务、执行、消息别名、请求归属、最终段及完整性后，[仅提取最终文字](../../src-tauri/src/storage/task_history/detail.rs)，过滤凭据、路径和控制字符，按 UTF-16 最多 32,000 单位截断。不返回输入、附件清单、过程消息、工具内容或子请求记录。不因过程记录过长就误报最终回复被截断。
- 在登录等待结束后重新核对挂载、当前队列、结果集和有效期。旧版本拒绝，客户端重新读取索引，不按行号重定向详情。读取不提交、不唤醒、不更新结果回执；`queue.ended` 仍只有元数据。

### 验收证据

使用本地 `ZONECODE_CONTROL_DIR` 和 `npm run test:queue-replies`。[联调用例](../../tests/remote-owner/replies_test.go)使用临时 Go 中控、桌面测试进程、两条独立认证连接和受控 CLI。模型服务的请求回执是合成的，CLI 经真实进程管道先输出过程文字，再输出带标题和 Unicode 字符的最终回答，原生结算写入历史并生成证据。测试逐字比较返回内容，不直接向结果文件填答案。

| 场景 | 预期与实测 |
| --- | --- |
| 并行区真实输入与重连 | 主区 0、并行区 1、中控直发 0、终态账本 1。Web 和重连后的小程序各读到 1 次原回复，共 2 次；详情只有原条目、文字、截断标志，未混入过程消息或原输入 |
| 过期和跨区 | Web 的旧结果集被拒 1 次；新连接未先读、跨区队列、跨区条目、附带路径共拒绝 4 次。中控确认到达后仍能读取原结果，读取未增加 CLI 输入 |
| 边界和异常 | [原生测试](../../src-tauri/src/remote/registration/tests/waits/receipts/results.rs)覆盖 23 条取最后 20 条、10+10 翻页、错误游标、未协商、挂载替换、过期许可、重复回执或执行、账号或共享范围变化、结束补报、私有改写、缺失或被篡改的记录。失败、取消和缺正文的成功项不可打开；无法证明共享归属的条目不出现 |
| 回归 | Rust 相关用例 137 项通过，格式和严格 Clippy 通过。桌面类型检查、Node 49 项、Chromium/WebKit「关于」4 项和 `version:check` 通过。八组隔离探针通过：回复、文字任务、补报、跨端队列、图片、重连、四路并发、重挂载 |
| 两端 | Web 类型检查、构建、38 文件 210 项、完整队列浏览器脚本通过。小程序 263 项通过，本机编译器处理 15 个注册模板和 20 份样式，编译后布局 10 组通过。独立副本最初漏复制依赖的构建目录，补齐本地依赖后复测；并行修改中的无关模块补齐后已用当前完整源码复测 |

### 样式对照

- Web：[同端原有结果详情](remote-office-r3/reply-web-reference.png)对照[共享详情](remote-office-r3/reply-web.png)。实际悬停、打开、重试旧回复、返回或切换结果集；320 像素深色、390 像素 Android 内嵌模式与 1200 像素浅色。标题、状态、行距和底部操作沿用原弹窗，长行换行，旧正文不残留，无横向溢出。[空状态](remote-office-r3/reply-web-empty.png) · [列表及不可读项](remote-office-r3/reply-web-list.png) · [内嵌详情](remote-office-r3/reply-app.png)
- 小程序：[同端原详情](remote-office-r3/reply-mini-reference.png)与[共享详情](remote-office-r3/reply-mini.png)对照。编译后在本地 Chromium 触发顶部入口、[列表](remote-office-r3/reply-mini-list.png)、详情、复制和关闭；七种语言、320/390/450/760 像素组合。长代码和表格保留原滚动区域；复制原回复，不带任务输入。失败和取消行没有可点击箭头。[德语空状态](remote-office-r3/reply-mini-empty.png)
- 桌面参照设置「通用」与原「关于」版本说明，键盘展开，中文与德语检查通过。[德语 320 像素](remote-office-r3/reply-about.png)

### 与方案不同的地方及未测范围

| 方案原写法 | 实际做法 | 原因 |
| --- | --- | --- |
| 按结果集修订或原条目定位 | 桌面在查看连接上记录原 `read` 的修订，响应带 `resultSet`；客户端也核对，不在请求里添加字段 | 中控既有白名单不接受额外修订字段。变化后重读，绝不按旧位置找新任务 |
| 列表与详情，必要时适配近期历史 | 两端均通过现有分页入口显示，最多 20 项，未实现也未宣告 `recentResults/recentDetail` | 两端已经支持该入口；避免扩大到桌面全部历史 |
| 原共享回复可读 | 无可信来源的旧记录不追认；无可验证最终文字时显示缺失 | 完成通知、输入、阶段进度、工具输出均不能证明最终回复 |

隔离测试分别验证了原生与中控链路、真实页面和编译后的小程序模板。未用真机、真实模型服务、已安装客户端或生产中控；未验证真实授权等待及待批动作未执行。D23 和 R3 真机联合验收仍待后续执行。未进行发布、安装、打包或全量桌面回归。

<a id="r3-03"></a>
## 3. R3-03 电脑等待提示与首版闭环（D23）

**2026-12-27 · 隔离验证通过，真机未测。** 一条桌面连接登记两个项目、四个区域。A 并行区重连、查回和重复提交后仍只有一次 CLI 输入，电脑回答后能按原任务读到最终文字。B 主区等待授权时从查看端停止，原任务已取消，待批写入没有发生。两种提示都不是手机答题或审批入口。

### 工程、修订及能力组合

- ZoneCode `0.1.64`，基于 `b40d76e` 的工作树，macOS / arm64。桌面与中控在握手时协商可选的 `desktopWaitV1`。共享执行仍需 `hostBindingV1`、`mountV1`、`remoteQueueV1` 和 `unifiedQueueV1`；读取回复另需 `remoteResultsV1`。未开放远程答题或 `remoteApprovalV1`，无需迁移数据。
- 本次改动 Go 中控。`socket.go`、`live_status.go`、`remote_queue.go`、`http.go` 的 SHA-256 前 16 位依次为 `4ec0eab8cff5283e`、`2b7f4646b8494296`、`4da9c624ecc5f010`、`deef1d13db67379e`。按 R3-01 的方法合并本次九个源文件（`host_connections.go`、`host_protocol.go`、`http.go`、`live_status.go`、`model.go`、`questions.go`、`queue_receipts.go`、`socket.go`、`workspace_cache.go`），摘要为 `807e813d5b7cdce1`。
- Web `0.1.10`（`src/` 下 `AreaPanel.tsx`、`api.ts`、`locales/queueStatus.json`、`screens.tsx`、`toolProgress.ts`）摘要 `7a3a6586467607d3`。小程序 `0.1.1`（`locales/queueStatus.js`、`pages/workbench/index.js` 和 `index.wxml`、`state/channelDesk.js`、`state/foregroundNotices.js`）摘要 `dff60ada243358ff`。Android 外壳沿用内嵌工作台。

### 实际调用链和兼容边界

1. [Stream::wait_kind](../../src-tauri/src/runtime/stream.rs) 区分工具权限与普通提问。[Registration::look](../../src-tauri/src/remote/registration.rs) 调用 `describe` 和 [publish_controls](../../src-tauri/src/remote/registration/operations.rs)，先核对原队列版本、共享范围和已写入的执行，再发布 `runId`、`isGenerating` 及 `waitReason`。私有任务只报必要的忙碌状态，不发可操作的执行号、等待原因、问题、选项或工具参数。
2. 中控 `Peer.status → desktopStatus → Store.updateWorkspaceStatus → liveWorkspaceStatus` 同时校验挂载、目标、序号、队列版本、执行号、运行标记和等待类型。目录读取与 `workspace.changed` 使用同一等待原因。该字段不写入持久化 JSON；终态仅清除同一执行的提示，换代、卸载、撤权和空闲也清除。迟到的旧结果不能清除后继执行的提示。
3. 新中控收到旧 ZoneCode 的有效运行状态时，只把 `waitingApproval` 或问题列表转换为只读原因，丢弃选项。新桌面连接不支持新字段的中控时不发 `waitReason`，也不退回答题表单；完整提示需要升级中控和查看端。扩展原有问答独立保留。R3 正常握手即使收到单方面的答题声明也不授予答题权；旧答题写入测试使用独立的测试授权。
4. Web `AreaPanel` 与小程序 `displayArea` 分别显示「等待在电脑上确认」「等待在电脑上回答」。较慢的目录结果不覆盖同一目标较新的状态。终态通知先到时只撤下同一目标、同一执行的提示，不推断空闲。`useAndroidQueue.stop`、`queue.js::mutateQueue` 仍核对本次快照、实时 `runId` 与明确的 `canStop`，不尝试 `task.stop`。`shared_stop → stop_checked` 在原写入端复核许可，持久化的同一执行结果为 `cancelled` 才确认停止。

### 自动化证据：D23 与首版端到端检查

设置 `ZONECODE_CONTROL_DIR` 为本地隔离中控的 `server` 模块，运行 `npm run test:queue-waits`。[TestZoneCodeDesktopWait](../../tests/remote-owner/waits_test.go) 驱动真实 Go 中控、[桌面测试进程](../../src-tauri/src/remote/hub/tests/controller.rs)、两个认证的协议查看端与独立监听端。受控 CLI 是本地子进程，经过真实输入输出管道触发原生控制请求；模型回执为合成数据。页面交互另测，不能把协议连接当成真机。

| 场景 | 实测与判定 |
| --- | --- |
| 选择、重连和重复请求 | 桌面连接 1 条，两个初次选择和一次重连均以 `chat.selectExisting` 核对原目标。Web 协议端重连后重读 A 并行区，`lookup` 查回 1 次；另注入 1 次同号同内容提交，仍是原条目、原执行。两任务共 2 次 CLI 输入，直发命令 0 条。 |
| 待授权时停止 | B 的受控 CLI 请求在临时目录写入无害标记。监听端收到 `desktopApproval`，授权等待为真，原执行保留停止许可。小程序协议端发送一次停止，收到对应 `queue.saved` 取消确认；授权响应 0 次，标记文件不存在，待答项和停止许可清除。A 不受影响。 |
| 电脑回答 | A 收到 `desktopQuestion`，授权等待为假。电脑答复 1 次，原执行成功，`results` 和 `resultDetail` 读回与合成最终文字逐字一致的回复。没有第二次输入或额外任务。取消的 B 没有可读回复。 |
| 禁止提前决定 | 两种等待各尝试 1 次未获授权的 `question.answer`，均收到 `QUESTION_EXPIRED`。转给桌面的远程答复 0 次；两项各有 1 个匹配的结果确认，账本共 2 条。 |
| 电脑先批准的正向对照 | [独立原生测试](../../src-tauri/src/remote/registration/tests/waits/stop.rs) 确认同一夹具在收到本机允许后确实写入文件。批准推进队列版本，旧停止收到 `QUEUE_CONFLICT`，未发中断；按新快照显式停止后任务取消，已写文件仍在。停止不撤销已执行的动作。 |

### 回归与样式对照

- `go test -race ./internal/control` 通过。`TestDesktopWaitState`、`TestMountViews` 加测终态早于空闲、补报不影响后继、非法原因、无运行身份、旧序号、旧客户端提问和卸载。`test:remote-owner -- --require-persistent`、`test:office`、`test:connection`、`test:reconnect` 通过。`test:remote-hub` 路由、重挂和积压通过，旧设备分组仍是 `unsupported`，不计为通过。
- `test:queue-task`、`test:queue-replies` 通过，丢确认补报不重跑，两个查看端均读到原回复。`test:cross` 104 次队列回复、主区输入 14 次、并行区 0 次、远程答题 0 次。`test:queue-photos` 核对 8 次预览，`test:queue-reports` 9 帧对应 8 个结果。R3-01 的提问 ID 记录属于当时版本；现改为核对区域、执行号及只读等待，不再下发提问 ID。
- 桌面 `version:check`、`typecheck`、`typecheck:chat` 通过。`npm test` 50 项通过，含运行器与契约 16 项。Rust 库定向测试：协议 8、连接 3、登记 140、FIFO 42、连接管理 50、控制请求 4 项通过。FIFO 与连接管理的 6 个专用入口由上述隔离联调运行；依赖已安装 CLI 的两项未运行。`releases.spec.ts`、`office.spec.ts` 在 Chromium 和 WebKit 共 44 项通过。参照设置「通用」、原「关于」和目录授权信息，实际展开版本说明、完成授权并检查长文本换行。[关于](remote-office-r3/wait-about.png) · [授权后的目录](remote-office-r3/wait-office.png)
- Web 类型检查、生产构建和 38 个测试文件共 211 项通过，`verify-android-queue.cjs` 全程通过。参照[同一工作台未等待时](remote-office-r3/wait-web-reference.png)和原有状态标签。七种语言 320 px 深色、390 px 内嵌浅色、1200 px 浅色共 9 组，展开队列、悬停、聚焦并点击停止，提示没有遮挡按钮或引入横向滚动，没有答题弹窗。[等待确认](remote-office-r3/wait-web-approval.png) · [内嵌等待回答](remote-office-r3/wait-app-question.png) · [德语窄屏](remote-office-r3/wait-web-de.png)
- 小程序 `npm test` 266 项通过。`scripts/check.cjs` 本地编译 15 个注册模板、20 份样式；`verify-queue-layout.cjs` 在 Chromium 检查 10 组语言、主题与宽度。复用[任务状态栏](remote-office-r3/wait-mini-reference.png)的字号、底色及留白，切换区域后只显示本区域提示，重新读取快照后才恢复停止。长文本不越界。[等待确认](remote-office-r3/wait-mini-approval.png) · [等待回答](remote-office-r3/wait-mini-question.png) · [法语窄屏](remote-office-r3/wait-mini-fr.png)
- `cargo test --locked --offline --bin zonecode` 16 项通过，`cargo clippy --locked --offline --all-targets -- -D warnings` 复测通过。本次涉及的 Rust 和 Go 文件格式检查通过。全工程 `cargo fmt --check` 退出 1，差异仅在并行修改的 `storage/credentials/disk.rs`、`workspace.rs`、`workspace/credentials.rs`、`workspace/credentials/tests.rs` 和 `workspace/credentials/tests/unlocked.rs`，未代改。未运行全量桌面库测试。
- Android `NavigationPolicyTest` 在 JDK 17 下通过，包含通知目标、路由及返回行为；没有安装 APK。

### 真机证据与未测范围

**真机未测，不能据此标记 R3 真机验收通过。** 本机未发现可用的 Android `adb`，`xctrace` 未列出实体 iPhone 或 iPad。未验证真实移动网络、微信原生运行时、Android WebView 前后台切换、真实推送或真实模型工具审批，也未使用生产中控、独立 MySQL 测试库或真实绑定。待有设备后在同一台电脑的 A 并行区核验提交、断线恢复和最终文字；另发无害的授权任务，核对手机停止、取消回执及文件未写入，再用普通问题核对电脑答复只继续原任务。
