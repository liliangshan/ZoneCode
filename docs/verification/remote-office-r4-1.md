# R4.1 · 队列、会话交接与普通提问

2026-12-27 · ZoneCode 0.1.69 · macOS 27.3.1 arm64 · Rust 1.99.1、Go 1.26.1、Node 25.8.1。对应[开发清单](../phase2-remote-office-methods.md#r4-1)和[验收矩阵](../phase2-remote-office-implementation.md#acceptance)。下列结论限本地隔离副本、合成账号与受控子进程，未连接线上中控或模型服务。

## 实现与边界

- 复用原生 FIFO 的 `shared_change`、`shared_logical`、`controls` 和单写者。编辑核对查看者、挂载、区域、队列和行修订；已离开的查看者不能借迟到读结果恢复权限。`reviewStop`、`reviewResume` 消耗该查看者读到的一次性证据，核对原目标、队列版本、任务修订和未知执行。ZoneCode 不声明或接受 `forceNext`、`continueItem`，不修改旧扩展的独立能力。
- [会话命令](../../src-tauri/src/workspace/execution.rs)只冻结当前区域，撤销该区域旧许可。本地选择仍由原生运行时裁决；运行中、有未结项或待报结果不能强行换区或重置。拒绝切换后重新登记原目标，不解除暂停。主区与并行区的远端地址不随本地会话移动。[选择指针和时钟](../../src-tauri/src/storage/conversations.rs)在同一次原子替换中持久化，重置计入上下文代次。`changeId` 根据已落盘选择和版本生成，可在重启后重建，不发送本地会话文件、未提交草稿或原生队列标识。
- [区域交接](../../src-tauri/src/remote/registration/handoff.rs)通过协商的 `areaChangeV1` 向中控 `POST /computers/{computer}/host/area` 先查询再按需提交。核对账号、主控记录、挂载、连接代次和旧目标版本，在同一事务更新区域和归属目标。已提交的同一变更只查询确认；连续切换遇到中间版本时，先读取已提交版本，再以它为比较条件提交最终选择。未确认前不发布新目标、不重跑队列。`chat.selectExisting` 只确认现有槽位；`chat.select` 不是指定任意本机会话的接口。
- 普通问题需 `desktopWaitV1`、共享队列与 `remoteQuestionsV1` 联合协商。只投影当前共享执行的普通选项。查看端必须携带本连接、本目标读到的 `viewRevision`；中控再次核对挂载、执行、会话、问题内容和截止期，原生只能提交 `Respond`。审批仍在电脑处理，不接受把答复当成审批。旧连接保留桌面等待提示。客户端倒计时只作提示。

## 回归结果

| 场景 | 实测结果 |
| --- | --- |
| 跨端编辑与核对 | [真实 FIFO 矩阵](../../src-tauri/src/runtime/tests/fifo/cross.rs)覆盖桌面、Web、小程序协议端的 3×3 提交与编辑。不同查看者不能保存他人的编辑，旧修订不能重复保存。暂停期间核对原未知执行，分别验证停止并保留暂停、明确继续；错误查看者和旧执行均被拒绝。105 次队列回复、1 次小程序普通答复、主区 14 次输入、并行区 0 次，无直接命令。 |
| D05 | [多项目联测](../../tests/remote-owner/projects_test.go)中 A 撤权时，B 主区保持暂停、并行区正在执行，C 在等回答。A 两区退出，旧请求无效。B 保持同一执行并在桌面答复后结束，C 收到 1 次远程答复，两个结果均已保存。重连后 B 主区输入仍为 0，显式继续后变为 1。 |
| D11 | 选择另一槽位占用的会话被拒，选择和版本不变。切换 A 主区、将原会话移至并行区、连续重置主区。丢弃提交成功的确认后，按原 `changeId` 查询恢复。第二次故意扣住确认，先完成 A 并行区和 B 读取，再次重置，未发布中间目标。6 次旧目标或旧查看证明全部拒绝；重读成功。切换未重挂目录、未更换连接；之后主动断网才建立第 2 条连接。 |
| D20 普通提问 | Go `TestMountedQuestionClock`、Web `questions.test.ts`、小程序 `workbench.test.js`：状态年龄 89 秒可回答，90、299 秒只读，300 秒不再展示。Go 还检查 89,999 和 299,999 毫秒。`TestMountedQuestionProof` 拒绝空证明、其他查看端的证明和选项已变的迟到确认；85 秒时转发截止于原状态第 90 秒。原生[时钟与竞争测试](../../src-tauri/src/remote/registration/tests/waits.rs)验证更早截止优先，桌面、手机分别先答，重复 3 轮，每个问题只有一次写入。 |
| 降级与旁路 | `--waits`：旧连接 2 次无效决定被拒，远程答题 0 次、受审批动作执行 0 次，桌面仍可回答或停止。`--photos` 8 次预览，`--reports` 9 帧对应 8 个唯一结果；`--replies` 旧结果读取被拒。 |

## 样式验收

参照同端原有可答问题弹窗和任务状态提示，使用同一组长问题、长选项与已选状态。下表左列截图是可答状态参照，右列是本次只读状态实际截图，不是设计稿。

| 端与尺寸 | 可答参照 | 只读实测 |
| --- | --- | --- |
| Web 320 px，深色德语 | [原弹窗](remote-office-r4-1/question-320-reference.png) | [只读](remote-office-r4-1/question-320-readonly.png) |
| Android 壳模式 390 px，浅色中文 | [原弹窗](remote-office-r4-1/question-390-reference.png) | [只读](remote-office-r4-1/question-390-readonly.png) |
| 小程序模板 320 px，深色德语 | [原面板](remote-office-r4-1/question-mini-320-reference.png) | [只读](remote-office-r4-1/question-mini-320-readonly.png) |
| 小程序模板 390 px，浅色中文 | [原面板](remote-office-r4-1/question-mini-390-reference.png) | [只读](remote-office-r4-1/question-mini-390-readonly.png) |

Chromium 实际触发悬停、选择、只读、稍后回答和重新打开。Web 与 1200 px 桌面另测过期隐藏、错版本确认不关闭、正确确认关闭。只读保留选择，禁止改答与提交，仍可稍后查看；长文本折行，内容区域可滚动，底部操作可见，无横向溢出。小程序以本机编译 WXML、组件方法和 WXSS 投影检查，不等同于微信真机。设置 → 关于沿用原版本说明段落，展开中文及 320 px 德语视图，无新增横向溢出。

## 运行记录与限制

- ZoneCode：`npm run version:check`、`npm run typecheck`、`npm run typecheck:chat`、`npm test`（51 通过）、`playwright test tests/browser/releases.spec.ts --project=chromium`（3 通过）。`cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=6` 阶段全量 1,215 通过、64 忽略；补充重置和登记修正后以 `--lib -- remote::registration:: runtime::tests::fifo:: runtime::tests::closing::ownership::shutdown::budgets::desktop::reset:: --test-threads=5` 复跑 197 通过、5 忽略，`--bin zonecode` 17 通过。最后新增的 `exactly_one_of_desktop_and_phone_can_answer` 独立通过 3 次，不重复累加。未将阶段全量当作最终全量。
- 联测：`ZONECODE_CONTROL_DIR` 指向隔离的 Go 模块，依次执行 `node tests/remote-owner/run.mjs` 的 `--connection`、`--cross`、`--task`、`--waits`、`--replies`、`--photos`、`--reports`、`--reconnect`。8 组通过；最后复跑连接、跨端与等待 3 组通过。运行时移除 `LLS_EDITOR_PRIVATE_RELAY`。没有安装、替换扩展或提交发布。
- 中控：`go vet ./...`、`go test -race ./...`（5 个包）、`go build ./...` 通过。挂载答题、时钟、会话选择、旧协议答题、撤权清理 5 项另执行两轮通过。撤权回归发现旧会话选择无完整路由时未清理，已改为保留目录、区域回退并复测。
- Web：`npm test` 38 文件 212 通过，`npm run build` 含类型检查，保留既有大分块提示；`node scripts/verify-android-queue.cjs <隔离构建目录>` 全程通过。小程序：`npm test` 267 通过，`npm run build` 验证 15 个注册模板和 20 份样式；`verify-queue-layout.cjs` 10 组、`verify-question-layout.cjs` 2 组通过。浏览器只使用本地构建与合成夹具。
- 并行开发期间仅校验本批改动与副本内容一致，不覆盖无关变更。未测真实 MySQL、进程断电、实际 Android/WebView 或微信真机、线上部署与通知渠道。工具审批及其更短的专用时限属于 R4.2，未在本批开放。
