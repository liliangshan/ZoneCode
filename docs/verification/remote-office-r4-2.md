# R4.2 · 多端独立权限审批

2026-12-27 · ZoneCode 0.1.71 · macOS 27.3.1 arm64 · Rust 1.99.1、Go 1.26.1、Node 25.8.1。对应[开发清单 §8.2](../phase2-remote-office-methods.md#r4-2)与[验收矩阵 D20、D23](../phase2-remote-office-implementation.md#acceptance)。本次为本地隔离验证，未部署。

## 开放范围

只有当前共享任务的原生待批请求能生成卡片。首版只开放项目根目录 `README.md`、`CHANGELOG.md`、`NOTES.md` 的单文件 `Read`、`Write`，不接受附加选项。文件须为普通文件且不超过 1 MiB；写入正文最多 64 KiB，可创建新文件。Unix 拒绝硬链接和符号链接；非 Unix 不远程覆盖已有文件。工具卡展示文档名称、读写影响以及写入字节数，不展示原始参数、正文、完整文件路径或本机调用 ID。其他路径、命令、图片、任务工具、凭据、外部 MCP 以及无法核实的请求仍在电脑确认。

## 决定链路

1. 执行端独立协商 `remoteApprovalV1`。仅在共享队列、挂载和桌面等待能力齐全时启用；查看端也必须在支持该能力的连接上通过 `queue.request` 的 `read` 明确请求 `watchApprovals`。只给同一账号、已经读过当前挂载与目标的查看者发送卡片，各连接的 `viewRevision` 不同。旧版仍显示 `desktopApproval`，不下发审批表单，原任务停止入口保留。
2. [原生投影](../../src-tauri/src/runtime/shared/approvals.rs)与[登记](../../src-tauri/src/remote/registration/approvals.rs)核对当前主模型调用、执行、队首和本地待答记录。`approval.request` 绑定一次性审批 ID、会话、执行、调用的脱敏 ID、操作摘要、目标与挂载。没有完整注册确认就没有可操作卡片。原问题产生后 60 秒过期，心跳和重连不延长。
3. 中控 `approvals.go` 在原查看连接和实时目标上只接受 `approval.decide` 的 `allow` 或 `deny`。严格字段集拒绝参数替换。当前状态必须未满 90 秒；决定窗口最多 15 秒，受审批剩余时间、原登记和登录期限共同限制。审批表及防重记录均有上限，只存在内存中。未收到原生写入确认不报成功。
4. [单次写入](../../src-tauri/src/runtime/stream/controls.rs)把本地决定、远程普通答复、远程审批分开，竞争同一条 `Pending.flight`。原有 `reserve_checked_answer` 仍只允许远端 `Respond`。原生从冻结参数生成响应，在原有 stdin 写入点复核账号、授权、挂载、执行、队首、修订、待批记录、调用、参数、当前权限模式、文件范围和期限；拒绝与允许同样检查。只有原写入者 flush 并完成检查点后才返回 `approval.ack`。它证明决定已送达，不代表工具执行成功。
5. `approval.closed` 只撤回所指卡片。断线、切区、撤权、超时、执行结束不生成允许；未写入的本地询问仍可在电脑处理。写入不确定时不自动重试。新连接需重新读取，不能沿用旧审批或查看证明。Android 不加审批桥或第二条连接；通知只做导航，回前台通过受信工作台重读。小程序只把展示字段传给组件，隐藏页面时清空临时卡片。

## 实测

| 验收点 | 结果 |
| --- | --- |
| 两个查看端竞争 | [回环联测](../../tests/remote-owner/waits_test.go)使用真实 Go 服务、桌面原生进程、受控 CLI、分别认证的 Web 与小程序协议连接。读同一审批后 Web 允许、小程序拒绝。连续三轮均为 2 个查看端、1 次转发、1 次写入、1 次受控执行、1 次拒绝、0 次普通答复。补强中控账号复核后再跑一轮，计数相同。 |
| 桌面与手机竞争 | [原生用例](../../src-tauri/src/remote/registration/tests/waits/approvals.rs)分别让本地拒绝与手机允许先占用，两个顺序都只写入一次。另测远端拒绝、重复和伪造摘要、普通答题冒充授权、过期、调用结束、已由桌面处理、重连换 ID。写入前断线、切换账号、权限模式改变、撤回：远端写入均为 0，原本地拒绝仍能写入。 |
| D20 与撤销 | 中控 `TestApprovalClock` 在 89、90、299、300 秒及短期限边界复核。`TestMountedApproval` 拒绝借用查看证明、参数替换、错误摘要，验证取消后迟到 ACK、已转发后超时为未知、查看端断线撤回。Web 和小程序拒绝迟到回执改写新卡，异步点击不能跟随目标、账号或连接变化。 |
| D23 降级 | `TestZoneCodeDesktopWait` 单独模拟未协商审批的连接：两项任务、两次无效决定被拒、远程答题 0 次、受审批动作执行 0 次、结果保存 2 次。`--cross` 保留 1 次普通答复，未借用审批接口。 |
| 可展示范围 | [原生文件边界用例](../../src-tauri/src/runtime/tests/remote_approvals.rs)核对根目录、错误路径、链接和摘要变化。未验证的 CLI 请求不投影。 |

## 可见内容验收

下表左列为同端普通提问组件的样式参照，右列为审批实际截图，均为合成数据，不是设计稿。Web 复用 Ant Design 弹窗与提示条，小程序复用原问题面板的标题、项目卡、字号和底部操作区，未共用答题行为。

| 环境 | 样式参照 | 实测 |
| --- | --- | --- |
| 320 px 德语深色 Web | [提问](remote-office-r4-2/question-320-reference.png) | [审批](remote-office-r4-2/approval-320-pending.png)，按钮分行，未横向溢出 |
| 390 px 中文 Android 壳模式 | [提问](remote-office-r4-2/question-390-reference.png) | [待批](remote-office-r4-2/approval-390-pending.png)、[决定已送达](remote-office-r4-2/approval-390-written.png)，终态不再提供决定按钮 |
| 小程序 320 px 德语深色 | [提问](remote-office-r4-2/question-mini-320-reference.png) | [待批](remote-office-r4-2/approval-mini-320-pending.png)、[送达](remote-office-r4-2/approval-mini-320-written.png)，长目录名折行，底部操作可见 |
| 小程序 390 px 中文浅色 | [提问](remote-office-r4-2/question-mini-390-reference.png) | [审批](remote-office-r4-2/approval-mini-390-pending.png)，影响提示与文档名称分开显示 |

另验收[桌面 1200 px](remote-office-r4-2/approval-1200-pending.png)和[独立双窗口](remote-office-r4-2/approval-panes.png)。两窗口先交叉发错卡片，均未显示；再各自发正确卡片，左侧拒绝、右侧允许，目标与连接没有串用。实际悬停、稍后处理、重开、允许、拒绝、处理中、过期、其他端处理、后台失效、回前台重读。设置 → 关于展开中文和 320 px 德语版本说明，参照原说明段落，无横向溢出。

## 复测入口与未测项

- 桌面 `npm run version:check`、`npm test`（51 通过）、`npm run typecheck`、`npm run typecheck:chat`。`tests/browser/releases.spec.ts` Chromium 3 通过。隔离副本初次漏复制依赖内的 `dist`，补齐后通过；默认端口已由其他会话使用，改用独立端口，不复用既有服务。
- 原生 `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --lib -- remote::registration:: remote::hub::tests::projects:: remote::protocol:: remote::link:: runtime::tests::controls:: runtime::tests::remote_approvals:: runtime::tests::fifo:: --test-threads=5`：240 通过、7 个专用入口忽略，未跑全量库。`--bin zonecode` 17 通过。`ZONECODE_CONTROL_DIR` 指向隔离服务模块，`node tests/remote-owner/run.mjs` 分别运行 `--waits`、`--connection`、`--task`、`--cross`、`--replies`、`--r0`；所有联测均为回环。移除 `LLS_EDITOR_PRIVATE_RELAY`，不依赖安装版扩展。
- Go `go vet ./...`、`go test -race ./...`（5 包）、`go build ./...` 通过；独立审批、时钟、普通问题与兼容等待用例另带竞态检测重复三轮。Web `npm test`（39 文件、214 通过）、`npm run build`、`verify-workspace-windows.cjs` 与 `verify-android-queue.cjs` 全程通过。
- 小程序 `npm test` 270 通过、`npm run build` 本机编译 16 个模板与 21 份样式。增加组件后同步更新原生模块数断言。`verify-approval-layout.cjs` 和 `verify-question-layout.cjs` 各 2 组，`verify-queue-layout.cjs` 10 组。Android 指定本机 SDK 36 后执行 `./gradlew --offline --no-daemon :app:navigationPolicyTest :app:languagePolicyTest :app:compileDebugJavaWithJavac` 通过，无安装或发布。
- **未测**：真实 Android 设备/WebView、微信真机、四台实体设备同时打开同一审批、真实推送投递、真实模型和安装版 CLI、MySQL 及线上服务。浏览器壳模式和编译模板投影不能替代真机验收。
