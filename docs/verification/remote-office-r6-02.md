# R6-02 · 跨端通知与安全跳转

2026-12-27 · [开发清单 §10](../phase2-remote-office-methods.md#r6) · [实施方案 R6](../phase2-remote-office-implementation.md#r6) · [前置回执与补报](remote-office-r6-01.md)

**结论：隔离环境通过，真机与独立 MySQL 未测。** 同一条目先失败、后成功，重开第一次通知仍显示第一次失败。任务失败不妨碍中控接收结果，推送服务受理也不等于设备收到。过期、换号或目标变更时不展示旧结果、不猜测工作区、不重试任务或批准下一项请求。

验证环境：macOS arm64、Node 25.8.1、Go 1.26.1、JDK 17。ZoneCode 基线 `b40d76e`，本批 [0.1.76](../../CHANGELOG.md)；Web 0.1.10、小程序 0.1.1、Android 0.1.11（12）为本地源码版本，不是已发布客户端。只用了独立工作副本、本地生成的合成账号、临时存储、回环 HTTP/WS 和浏览器拦截器。未读入真实推送配置、未向外部服务发消息、未改真实账号或绑定、未安装和发布。下列其他工程路径均相对各自源码根目录，运行时不依赖相邻检出。

## 点开通知读取什么

1. **中控。** `server/internal/control/notifications.go::runEnded` 在提交后向账号广播 `noticeId`，它是原回执键，不是凭据。队列推送 URL 只在固定工作区路径的片段中带该键，不带账号、路径、原文、审批 ID、决定或授权。`POST /notifications/result` 只接收 `{id}`，按原有 Web 或小程序会话、来源和 CSRF 验证。`run_notice.go::runNotice` 从原账本读取，复核账号、设备和凭据代次、目录、区域、会话、目标及版本、主控授权和执行，撤权、冻结、替换或证据不足时拒绝。七天从入库开始算，离线十天后才上报的原执行也能在刚入库时查到。只有状态、显示名、区域、时间及核对用的标识，没有任务正文、回复、审批或可执行指令。
2. **三类状态。** 回执页分列执行结果、中控已接收和外部通知（明确标为 App 推送）。结果未知只显示待核对，不宣称执行成功。App 状态区分未启用、已跳过、处理中、服务已受理但设备接收未知、发送结果未知。展示的是这个通道的证据，不推断邮件或微信送达。失效后清空结果并提示刷新、到原电脑「远程办公」查原因；不以 `itemId` 单独读取后一次执行的回复。
3. **Web / Android。** `web/src/queueNotices.ts` 以原目标和执行去重，`queue.metadata` 只更新原提示，不单独弹新提示。账号更换清除提示和待显示项。`screens.tsx` 的点击只打开 `RunNotice.tsx`；`bootstrap.tsx` 的通知入口不挂载工作台，避免恢复上次目录。Android `WorkspacePushReceiver`、`PushAlias`、`WorkspaceRoute`、`MainActivity` 在接收和消费时复核设备同意与已确认别名，只接受固定路由和限定的路径格式；回执不跨线路迁移。同一片段重复打开也重新核对。暂停清空，恢复重读。`useAndroidPush.ts` 不确认其他账号或尚未匹配的 SDK 别名。
4. **小程序。** `state/foregroundNotices.js` 只允许当前横幅序号交出内存中的回执，关闭按钮只关闭。`pages/notice/index` 按会话代次接收、失效或隐藏时清空。公众号仍使用原有 48 位入口，`wechat_official_links.go` 校验原绑定、设备授权和目标。队列结果进入只读回执；旧记录只按已核实的执行定位。提问检查事件、问题 ID、会话、连接代次和截止时间，不能用下一道题或审批替代。旧目标缺少定位证据时只提示，不主动创建会话。
5. **本机核对。** 原电脑「远程办公 → 项目 → 未送达手机的结果」核对原因和处理范围；确认结束后，在聊天「任务历史」查看原结果和原因。[历史投影](../../src-tauri/src/storage/task_history.rs)仅对白名单内的本地共享记录输出 `endedReason`，[桌面历史](../../packages/chat-ui/legacy/taskHistory.js)在原区域和时间下面单独显示。没有标记不代表收到 ACK，未知原因不转发存储中的任意文本。该标记不进入手机结果正文，不新增补偿任务。

## 实际验证

| 场景 | 输入与断言 | 结果 |
| --- | --- | --- |
| 旧执行与权限 | `TestRunNoticeReadOnly`：两台同名目录、同条目两个执行、另有在跑的后继。Web、小程序、Web 依次读取原失败回执；更改目标版本、主控、撤权、替代、会话、账号、角色、期限、CSRF，或夹带决定。另验公众号原授权和原执行。 | 两条账本，后继运行号未变，新增命令 0；错配无结果。 |
| 回环 App 接收器 | `TestQueuePushWithoutViewer`：6 个执行各报两遍，第一项另有旧协议先到。仅向 `httptest` 回环服务投递。`TestRunAliasOrders` 验两种顺序，`TestExternalReceiptFences` 验主控、设备、偏好变化。 | 12 个队列确认，另 1 个旧确认，回环收到 6 条；每个链接均能读回原执行和结果。两种顺序各 1 次完成提示，旧协议先到时另 1 次补全。 |
| Web 和 Android 模式 | `scripts/verify-run-notice.cjs` 真实点击构建页面。Web 每组 4 次只读请求，包含刷新、错账号和后继执行；Android 模式 6 次读取，包含暂停、恢复、换片段和失效。另测携带操作参数、SDK 别名不符、换号。`verify-workspace-windows.cjs` 使用五个面板。 | 失效提示无旧执行；非法片段 0 次回执请求，独立入口 0 个工作台帧，错别名及换号 0 次设备绑定。其他面板不重复提示，未提交、停止、答题或审批。 |
| 微信入口与定位 | `tests/noticeLink.test.js`、`dualArea.test.js`、`splitRecords.test.js`：旧横幅点击、重复点击、切换账号、登录恢复、过期问题、同 ID 不同事件、连接更换、离线记录、同名工具。`scripts/verify-notice-layout.cjs` 使用本机微信编译输出。 | 有效点击只读原回执，打开原问题只发 1 次 `chat.selectExisting`，不代答。错账号不滚动；同一执行优先定位最终回答，否则定位对应工具。两种模板各 3 次只读请求，刷新后能从未知变为服务受理，再失效清空。 |
| 本机历史与补报 | [原生测试](../../src-tauri/src/storage/task_history/tests.rs) 使用同项目两条结果，在读过列表后实际调用 `retire_report`；[处置测试](../../src-tauri/src/storage/tests/report_retirement.rs)检查落盘失败、重复确认等。[浏览器历史](../../tests/browser/task-history.spec.ts)展开、折叠和返回。 | 仅一项新增结束原因，原成功状态、两条结果和队列版本不变；无待报、无新任务，重读文件字节不变。打开历史只发列表、详情和取消查询，草稿保留。 |

## 同端视觉对照

- Web：[原任务结果弹窗](remote-office-r6-02/wap-results-320-list.png)为样式参照。实际[悬停横幅](remote-office-r6-02/banner-320.png)、打开[深色德语长项目名](remote-office-r6-02/receipt-320.png)、[刷新到失效](remote-office-r6-02/expired-320.png)、关闭；[390 px Android 浏览器模拟](remote-office-r6-02/receipt-390.png)中失败、中控收到和推送服务受理可同时看见。沿用原弹窗标题、卡片和页脚，长文本可换行，无横向溢出。
- 微信：[原通知加载卡片](remote-office-r6-02/mini-320-reference.png)为参照。[320 px 德语深色](remote-office-r6-02/mini-320-receipt.png)、[390 px 中文浅色](remote-office-r6-02/mini-390-receipt.png)和[失效提示](remote-office-r6-02/mini-320-expired.png)沿用卡片与按钮样式。首次查看发现刷新按钮排在错误说明之前，已调整为先说明后操作并重测。这里是编译后 WXML 的 Chromium 投影，不是微信真机截图。
- 桌面：[改动前任务历史](remote-office-r6-02/history-before.png)与[本地处置入口](remote-office-r6-02/results.png)为参照。实际悬停、聚焦、回车展开、Esc 返回；[普通宽度](remote-office-r6-02/ended-1310-zh-cn.png)和[320 px 德语](remote-office-r6-02/ended-320-de.png)保留原状态角标，原因按原元数据字号换行。七种语言、1310/460/320 px 窗口、浅深主题均核对横向边界。[设置参照](remote-office-r6-02/reference.png)与[关于页展开实测](remote-office-r6-02/unsigned-narrow.png)保留原版式。

## 复测范围

- 桌面独立副本 `npm run version:check`、`npm run typecheck:chat`、`npm test`（54 通过）、`npm run build`（含主类型检查）通过。`cargo test --manifest-path src-tauri/Cargo.toml --lib --locked --offline -- storage::task_history:: storage::tests::report_retirement:: remote::delivery_issues:: protocol:: --test-threads=3` 共 34 通过；`cargo test --manifest-path src-tauri/Cargo.toml --bin zonecode --locked --offline -- --test-threads=2` 共 17 通过。修改前的库基线 1248 通过、67 忽略，不计入修改后结果。修改的 Rust 文件单独 `rustfmt --check` 通过。
- Playwright 沿用项目配置，在独立副本改用本机专用端口，执行 `playwright test --config=isolated.config.ts --workers=2 tests/browser/{task-history,releases,office-projects}.spec.ts -g 'task history|About:|cannot be delivered'`，Chromium / WebKit 合计 28 通过。首次并行构建时旧历史超时断言未找到对话框；停止交叉构建后两端均通过，没改超时。中文夹具改用桌面实际的 `zh-cn` 键，扩展至七语后全部通过。
- 中控 `go vet ./...`、`go build ./...`、`go test -race -count=1 ./...` 五包通过。`go test -race ./internal/control -run 'Test(RunNoticeReadOnly|QueuePushWithoutViewer|OfficialLinkSelection|RunEndedProtocol|RunAliasOrders|QueueReceipts|ExternalReceiptFences)$' -count=3` 三轮通过。首次副本遗漏下载夹具导致 503，补回原有静态测试输入，未安装 APK；另修正模拟运行帧缺生成标志、旧测试未校验新增元数据的问题。
- Web `npm test` 40 文件 219 通过，`npm run build` 含 `tsc --noEmit` 通过。`node scripts/verify-run-notice.cjs ../server/internal/webui/dist`、`node scripts/verify-workspace-windows.cjs ../server/internal/webui/dist` 通过。本地副本补齐遗漏的依赖执行文件；无 DOM 单测隔离语言选择器，真实浏览器仍加载原组件。
- 小程序 `npm test` 280 通过；`npm run build` 离线编译 16 个页面模板、21 份 WXSS，`node scripts/verify-notice-layout.cjs <本次编译的wxml.js>` 通过。旧分栏夹具漏掉原账号，补上先拒绝错账号、再匹配原账号的断言后复测。Android `./gradlew --offline --no-daemon :app:navigationPolicyTest :app:languagePolicyTest :app:compileDebugJavaWithJavac` 通过；有 SDK XML 版本兼容警告，未打包。
- 源码按内容与验证副本比对。本批桌面 18 个源码、测试和版本文件，以及 Web、Android、小程序和中控相关源码一致。其余会话在改的模型与设置文件未覆盖，不据此声称并行批次已验收。

**未测，止于上述环境：** 未提供独立 MySQL，真实 SQL 行锁、事务恢复、公众号链接及投递查询未实测。没有使用真机、真实测试账号、真实微信或 JPush 服务、真实邮件、短信和支付沙箱。未验证 Android 系统通知栏或微信原生进程的实际冷启动、生产送达率、设备是否收到、Windows 或 R7 大规模联合压力。未触及已安装扩展和生产中控。
