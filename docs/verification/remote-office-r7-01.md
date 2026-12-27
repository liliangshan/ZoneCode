# R7-01 · 评审回归与故障矩阵

2026-12-27 · [开发清单 §11](../phase2-remote-office-methods.md#r7) · [D01–D23 验收条件](../phase2-remote-office-implementation.md#acceptance) · [首轮评审](../phase2-remote-office-implementation.md#review) · [二次评审](../phase2-remote-office-implementation.md#review2)

**隔离回放结论：13 组探针，28 项通过、0 项最终失败、1 项旧协议不支持。** 这是按「套件 + 测试名」计数的 29 条证据，不是 29 个用户场景，也不是 23 项真机通过。两轮评审共 18 条，下表逐项指向实际断言。D07、D08、D16 缺真实数据库证据，D23 缺真机证据。首次跨端 FIFO 等待超时尚未查明根因，不能由后续通过推断它已消失。

## 环境与范围

- macOS arm64，Node 25.8.1、Rust 1.99.1、Go 1.26.1、JDK 17。ZoneCode 基线 `b40d76e`，本批测试和记录为 [0.1.78](../../CHANGELOG.md)，不改应用行为、数据格式或可见界面。运行中工作区另有 0.1.77 和 0.1.79 批次；测试以独立副本为准，不覆盖其他会话的版本或界面。主目录 0.1.79 与测试副本 0.1.78 分别通过版本检查。
- Z 为桌面，G 为 Go 中控，E 为 VS Code 扩展，W 为 Web，M 为微信小程序，A 为 Android。Z 内路径可直接点击；其余工程只列相对文件名，不加入桌面构建。测试用临时目录、合成账号和目录、受控子进程、回环 HTTP/WS、隔离存储及本地浏览器。没有读取真实绑定或账号，未改已安装扩展，未下载、部署、发布或调用真实推送。
- 「通过」只指该行写明的层级。「未测」表示没有对应运行环境。「不支持」是实际握手缺能力，不算通过，也不同于新协议失败。旧端模拟和旧版实际产物分别记录，浏览器的 Android 模式和 WXML 投影均不是真机。

## 各工程实际结果

| 工程 | 通过证据 | 失败、忽略与未支持 |
| --- | --- | --- |
| Z 桌面 | `npm test` 55 项，含运行器和契约 21 项；主程序和聊天类型检查通过。Rust 定向 326 项。Chromium、WebKit 的办公与会话用例 32 项，七语任务历史 14 项。 | Rust 定向 0 失败、7 忽略、987 未选中。7 项中 5 项需外部测试驱动，已在回环组分别调用；另 2 项真实 CLI 会话交接未测。浏览器和 TypeScript 复测见下。 |
| G 中控 | `go vet ./internal/control` 和 `go test -race -count=1 -timeout=300s -json ./internal/control`。开齐本地夹具后按叶子计 **412 通过、0 失败、137 跳过**；按顶层计 288 通过、30 跳过，两套数字不相加。目录页 320/760 px 均为首次合并读取 1 次、103 张卡片、0 写入。 | 137 个叶子均为 SQL 相关测试或仅适用数据库的变体。未设置 `WORKSPACE_TEST_MYSQL_DSN`，实际 MySQL 未测。`--require-persistent` 测重开仓储后的归属，不代表执行了 SQL。 |
| E 扩展 | 本地源码 3.2.168 在独立副本编译，`remoteWorkspace` 235 项通过，0 失败、0 跳过。旧版 3.2.166 和现版 3.2.168 在隔离驱动下实际配对、升级、双向转移；`TestQueueBrowserHost` 和 `TestTranscriptHost` 的 legacy、upload、split、files、files-split 全部通过。 | 旧版不提供产品配对证明；收到升级提示是正确行为。没有在 VS Code 中安装或替换扩展。旧包解压和文件模式夹具初次失败见下。 |
| W Web 0.1.10 | 类型检查、构建、40 文件 220 项单测，0 失败。实际点击 320 px 德语深色、390 px Android 模式中文浅色、1200 px 浏览器中文浅色的桌面等待、普通问题和审批，共 9 组；另验通知和五窗隔离。 | 旧控制端未协商能力时不开放回答或审批；未连接线上站点。 |
| M 小程序 0.1.1 | 281 项通过，0 失败、0 跳过。离线编译 16 个页面模板、21 份 WXSS。提问、审批、通知的编译模板各在 320/390 px 点击，6 组通过。 | 微信真机、生产公众号和真实账号未测。 |
| A Android 0.1.11（12） | 离线 `navigationPolicyTest`、`languagePolicyTest`、`compileDebugJavaWithJavac` 通过。浏览器模拟暂停清屏、恢复重验、失效片段、错误别名与切换账号；设备绑定写入 0。 | 通知栏点击、系统进程被终止再恢复、真机软键盘和真实推送未测。 |

## 评审断言

| 项 | 实际测试与观察 | 结论 |
| --- | --- | --- |
| V01 | `TestMountReopen`、[挂载回放](../../tests/remote-owner/hub_test.go)：同连接重开第一条状态序号 104；旧序号 9000 不覆盖现挂载，B 编辑与续期不变。 | 通过 |
| V02 | G `remote_review_test.go::TestMountedFrameRequiredFields` 新增 14 类普通宿主帧的逐必填字段删除与错类型替换，错误帧只可保留拒绝所需的类型和请求号。`TestBatchContract` 补批量及心跳；`TestHostContract`、[原生严格解码](../../src-tauri/src/remote/protocol/tests.rs)和旧挂载副作用检查一起运行。 | 通过 |
| V03 | [原生积压](../../src-tauri/src/remote/hub/tests/backlog.rs)、[回环积压](../../tests/remote-owner/backlog_test.go)及 [D08 回报](../../tests/remote-owner/reports_test.go)。新增等待两个查看端都收齐，再按执行逐一比对中控原账本中的设备、目录、区域、会话、目标版本、队列、条目、状态及时间；不是仅比较总数。 | 通过 |
| V04 | G `host_http_test.go::TestLinkSplitDevices`、E `localState.test.ts` / `hostPairing.test.ts`、Z `exact_directory_evidence`。同机、异机、更正、重复确认、换号；关联不恢复机器身份。 | 新端通过；无能力旧协议不支持 |
| V05 | G `ownership_mysql_test.go::TestTransferAfterRevoke`、`TestForceTransferAfterRestart`：冻结前后与成功后重开，未接受原清单不能提交；丢弃成功响应再确认两次，版本只前进一次，未结执行仍归原路由，邻目录未变。另跑 `TestCompetingTransfers`。 | 内存后端通过，MySQL 未测 |
| V06 | [本地处置](../../src-tauri/src/storage/tests/report_retirement.rs)、[待报原因](../../src-tauri/src/remote/delivery_issues/tests.rs)、[跨端恢复](../../tests/remote-owner/undelivered_test.go)及[历史只读](../../tests/browser/task-history.spec.ts)。错项目/队列/执行不清理，写入失败保留原项，确认后只结束补报。 | 通过 |
| V07 | G `TestUniqueZoneCodeInstance` 新增同宿主异进程、合法延续、迟到关闭、再读双区的组合；Z [配置目录锁](../../src-tauri/src/storage/tests/profile.rs)与[真实进程](../../tests/remote-owner/connection_test.go)一起验。 | 通过 |
| V08 | G `TestBlockedDirectoryDoesNotBlockSibling`：A 持久写未释放时，B 停止已确认、C 已续期并读回；提交、回滚、超时、撤权分别验证，未把失败写成成功。 | 接口通过；SQL 未测 |
| V09 | G `TestMountedQuestionClock` / `TestApprovalClock`、Z 等待时限、W `questions.test.ts` / `ApprovalDialog.test.tsx`、M `workbench.test.js` / `approval.test.js`。卡片期限独立于 90 秒状态期限；89.999 秒仍可决定，90 秒及以后不可写。 | 通过 |
| V10 | G `TestMountedApproval`、Z [写入前复核](../../src-tauri/src/remote/registration/tests/waits/approvals.rs)、[双查看者](../../tests/remote-owner/waits_test.go)、W/M 交互。换号、换代、执行结束、错误摘要、过期、未知结果和迟到 ACK 都不重新授权。 | 隔离通过；真机未测 |
| V11 | G `TestBatchSingleParity` / `TestBatchMountD10` / `TestBatchRenewalD10`，Z [批量探针](../../tests/remote-owner/batch_test.go)和禁用批量的逐项路径。失败成员不改变邻项，重复分块不复活已关闭项。 | 通过 |
| W01 | G `TestHandoffContract` / `TestProcessResumeBeforePongTimeout` / `TestDuplicateProcessProbe` / `TestSwapOnce`，Z [连接延续](../../src-tauri/src/remote/link/tests.rs)和真实回环。旧 Pong 和关闭无效，冲突进程不能抢连接。 | 通过 |
| W02 | [同组目录样例](../../tests/remote-owner/directory-key-v1.json)在 Z/G/E 三端按字节一致，46 个根、21 组关系。规范化用于判定，不改原路由；并发首次登记只留单主控。 | 通过；Windows 文件系统未实测 |
| W03 | G `TestLegacyPairingAndRecovery`、`TestExtensionPairing`、`TestExtensionSwitch`；E `hostPairing`，Z [设备与接管](../../tests/browser/office.spec.ts)。最低配对版本 3.2.167；例外恢复有独立核对、取消与结果查询。 | 回环通过；真实卸载未测 |
| W04 | G `TestHelloRestoresRollingBudget`、`TestFrameBudgetQuery`，Z [计数窗口](../../src-tauri/src/remote/scheduler/tests.rs)、`d22_nothing_is_said_without_a_usable_count`。首次释放只恢复一帧；异常预算不突发。 | 通过 |
| W05 | G 两名查看者耗尽 28 次共享读取，下一次 `BUSY` 后原授权卡仍能一次决策。Z [新增停止错误回执测试](../../src-tauri/src/remote/hub/tests/projects.rs)：同时占满读写各 30 个名额，错误停止仍收到原请求的 `QUEUE_CONFLICT`，队列版本、原生输入和控制写入不变。 | 通过 |
| W06 | [等待与审批](../../tests/remote-owner/waits_test.go)对照未协商的 R3 与独立开放的普通提问和审批；`desktopWaitState`、`ordinaryQuestion`、`toolApproval` 及小程序编译模板回放。 | 隔离通过；真机未测 |
| W07 | G `queue_media_test.go::measurePhotoSiblings` 和 `status_commit_test.go` 分开执行，分别卡实际上传请求体和仓储提交。 | 见 D16；真实慢库未测 |

## 故障回放 D01–D23

| 场景 | 实际结果与边界 |
| --- | --- |
| D01 | **通过。** 新增 `TestZoneCodeLocalOnly`：空白账号创建 1 项目，主区受控进程输入 1、回答 1；新会话没有旧历史，原会话移到并行区后仍是同一执行和 1 个结果。并行输入 0、待报 0、回环中控 HTTP/WS 请求 0。 |
| D02 | **通过。** [十项目探针](../../tests/remote-owner/projects_test.go)只登记 3 个目录、6 个区域，读取 12 次，7 个未授权项目标记出现 0 次。正常阶段 1 条执行连接，刻意断开恢复后累计 2 条。四入口另由桌面浏览器实点。 |
| D03 | **隔离通过。** [双项目任务](../../tests/remote-owner/task_test.go)中 A、B 主区各输入 1，C 并行区原有 1 条私有输入、增量 0；两条共享账本、两次通知、直接命令 0。受控会话不是对真实桌面窗口焦点的测量。 |
| D04 | **通过。** 单连接 3 次挂载、1 次卸载、旧挂载 4 帧及旧视图 2 次拒绝；B 续期和编辑各成功 1 次，无错投。 |
| D05 | **通过。** A 两区撤权后旧读取被拒；B 主区保持暂停、并行区执行号不变。C 原问题只转发 1 次；B、C 共保存 2 条。 |
| D06 | **通过。** 扩展先持有时竞争者先回、重开仓储后仍为 0 个接收区，原主控恢复 2 区；显式转移后旧主控 0。新增 G `TestZoneCodeOwnerOffline` 反向验证：ZoneCode 离线，扩展先连接不能接管；原绑定和版本不变，重连后两区可读。 |
| D07 | **内存仓储通过，独立 MySQL 未测。** 并发、撤权后改绑、强制转移和丢成功响应重查均验证。`TestZoneCodeOwnership` 15 步、3 实例、3 主控记录、2 有效目录、2 笔接受记录、4 活动区域、直接命令 0。 |
| D08 | **回环重启通过，独立 MySQL 未测。** 中控重开 1 次，9 帧、8 个唯一执行、8 次前台提示、7 次回环推送；差异为 1 条停推及重复上报。4 次矛盾重报拒绝。旧协议两种顺序共 2 条完成通知、1 条元数据补全，后继和暂停状态不被确认改写。 |
| D09 | **模拟换网和休眠通过。** 三次唤醒只产生一次有效延续；旧关闭无影响。丢握手后先探活再恢复；另验证超时后重连与睡眠后立即续期。没有真实切换 Wi-Fi 或让设备休眠。 |
| D10 | **通过。** 漏掉中间成员 1 个，仅重挂该项 1 次，其余 2 项保留，迟到原回复 1 次不覆盖新挂载，6 区续期，私有标记和任务输入均为 0。中控另测整块乱序、缺块和成员冲突。 |
| D11 | **通过。** 切换主区、原会话移并行、连续重置、扣留确认；按原变更 ID 恢复 1 次、旧槽位 6 次拒绝。新会话必须重新读取。 |
| D12 | **进程与界面通过，系统托盘未测。** 手动断开 1 次，反复唤醒与重启后保持暂停；手动恢复 1 次。另验取消退出和结束进程时的路由，不把窗口模拟当成原生托盘操作。 |
| D13 | **隔离通过。** 换号后不开放上一账号目录。4 条旧结果仅显示数量，回原账号后才发送；E 两线路及跨主机、M 旧附件与延迟操作、W/A 旧通知及错别名检查通过。线上线路未访问。 |
| D14 | **样例及本机回环通过。** 三端目录样例一致，含盘符、空格、中文、符号、Unicode 与大小写歧义、不同远程主机；旧端 24 接受、9 拒绝、原路由重写 0。旧握手无分组能力，详见下文。 |
| D15 | **通过。** 同一提交重发不新增输入，丢确认重报 1 次仍为 2 个唯一共享执行。单独的并行区回复测试输入 1、保存 1、详情读 2、过期 1、拒绝 4。桌面/Web/小程序协议的 3×3 编辑矩阵 106 次回复、14 次主区输入、并行输入 0、普通回答 1、工具开始与清除各 1。首轮超时另记。 |
| D16 | **实际回环上传与接口屏障通过，MySQL 未测。** A 上传 786419 字节、进度 24 次；解除请求体屏障前 B 停止确认 1 ms、C 续期 4 ms，随后仅完成 1 次上传。另见下方四类慢写实测。 |
| D17 | **通过。** A、C 各积压 150 条，另有 B 的 2 项停止。丢 23 个 ACK，325 次上报、302 条唯一账本、604 次通知。两名读取者各 302 条逐执行核对，没有重复或错投。第三人持续编辑及停止。 |
| D18 | **通过。** [处置回放](../../tests/remote-owner/undelivered_test.go)：断网 8 条恢复，换号 4 条隐藏且保留，目录归属恢复后 2 条续报。原账号入账 16、另一合成账号 2，用户结束 6，直接任务 0。结束原因保留，不把本地结束算入送达。 |
| D19 | **通过。** 真实测试进程 5 次成功启动，另 1 次同配置写锁拒绝；2 个竞争者不能顶替在线实例。强制终止测试进程后，在探活窗口之后只有 1 个后继。另验伪造延续证明、迟到回调与并发交接；不是线上恢复时延。 |
| D20 | **隔离通过。** 问题 89 秒可答，90/299 秒只读，300 秒起不显示；审批另测 89.999 秒及更短截止期。2 个查看端只转发 1 决定，原生控制写入 1，合成文件操作 1，另一决定被拒；与桌面抢答及失效后不得写入另有原生断言。 |
| D21 | **真实版本隔离通过。** 3.2.166 只能走旧绑定，3.2.168 复用合成存储升级，保持两目录、登记并配对，重复启动不重复登记。旧扩展未卸载实际软件；不可升级和已移除场景走恢复夹具，取消或撤回不误转移。 |
| D22 | **通过。** 正常、部分、零、缺失、矛盾、越界预算分别验证；重查遇 503、空值、零额度均等待，收到可用值后再登记。已用 43 帧时可用总数按 220 上限保留 177，最早释放只增加 1 个名额。 |
| D23 | **协议及界面通过，真机未测。** R3 两项输入、两结果、停止 1、电脑回答 1、非法决定拒绝 2、远端答题 0、待批操作执行 0。另跑协商后的答题及审批正例，不能用正例代替旧端拒绝。 |

### D16 与 D17 的时间口径

D16 使用仓储屏障而非固定睡眠。下列时间是最后一次 Go 竞态运行中 A 被阻塞期间的实测毫秒，控制队列峰值均为 1。不是数据库连接池测量。

| A 的提交结果 | B 停止确认 | C 续期并读回 |
| --- | ---: | ---: |
| 提交 | 0.774 | 4.341 |
| 回滚 | 0.735 | 4.067 |
| 超时 | 0.741 | 4.151 |
| 撤权 | 0.758 | 4.413 |

D17 为 [10 倍计数时钟](../../tests/remote-owner/backlog_test.go)换算值，不与 D16 的实际经过时间直接比较。最终逐条核验轮累计 3 条连接，读取请求 1008，变更 257；两读取者合计 `BUSY` 762 次，写端限量拒绝 652 次，只有明确 `BUSY` 的变更才按原用例重试。滚动峰值 125，停止、变更、读取、状态、结果峰值分别 1、30、30、22、46；单目录及总在途峰值均为 2。最长续期间隔 31830 ms，停止最大 310 ms。无直接命令。样本不代表真机或生产 P95。

## 失败记录与复测

1. 首轮 `test:cross` 在 `cross.rs:308` 等待 9 个落盘结果超时；保留原 8 秒限制和业务判据。[夹具](../../tests/remote-owner/fixture_test.go)只补充行数、结果数和是否暂停的受限诊断。独占复跑 3 次，再跑整组 1 次均通过；未能复现不等于已定位原因。
2. 新增 D01 首先错误地把输出订阅标识仍在当成任务未结束，实测输入/回答/结果/历史各 1。改为同时检查真实空闲状态、落盘执行 ID、历史与输入次数，移动后再核对同一执行。新增 D17 比对的首次编译遇测试内 `make` 同名函数，改为映射字面量，重跑批量和完整 hub 均通过。
3. 复制进行中曾缺 `run.mjs`，并行升版期间副本清单一度不一致，单跑目录外默认 Rust 版本过旧。快照与工具链对齐后重测；桌面严格类型检查发现历史夹具的元组被推断成可能缺项的数组，改为只读元组后两套类型检查和七语历史回放通过。
4. 旧包初次仅提取编译文件，缺少同包 `media` 模块；重新核对 3.2.166 清单并在另一空目录完整提取。记录模式 `files`、`files-split` 初次退出 12，副本缺少驱动约定的小程序相对目录。恢复本地测试目录关系后五种模式均通过，没有放宽断言或修改产品协议。
5. **不支持：** `TestZoneCodeDeviceGrouping` 故意使用无 `hostBindingV1` 的旧协议。相同与不同机器无法靠该握手区分。实测保留 2 个未结历史项、新命令 0；没有把 Go 测试退出成功计成支持。现代身份路径另测通过。

## 复现入口与未测范围

- Z：`npm run version:check`、`npm run typecheck`、`npm run typecheck:chat`、`npm test`、`npm run test:remote-runner`。`cargo test --locked --offline --manifest-path src-tauri/Cargo.toml --lib -- remote:: runtime::tests::remote_approvals runtime::tests::conversations storage::tests::profile storage::tests::report_retirement runtime::tests::fifo::reports --test-threads=2`。仅修改测试，未改应用界面。桌面浏览器沿用 Playwright 配置，在副本用独立本机端口，运行 `office.spec.ts`、`office-projects.spec.ts`、`conversations.spec.ts` 的入口、切换、恢复、处置场景及 `task-history.spec.ts` 的 `ended reporting`，未启用共用缓存或默认开发端口。
- Z + G：`ZONECODE_CONTROL_DIR` 指向隔离中控 Go 模块。先 `npm run test:remote-owner -- --require-persistent`，再按顺序 `npm run test:<套件>`：`office`、`connection`、`reconnect`、`cross`、`queue-photos`、`queue-reports`、`queue-task`、`queue-replies`、`queue-waits`、`mount-batch`、`remote-r0`、`remote-hub`。按[运行器](../../tests/remote-owner/run.mjs)验证生命周期、结果类型及计数；`cross` 与 `queue-photos` 的同名测试分套件计。重验时取最新 `connection`、`mount-batch`、`remote-hub` 证据，不累计多轮。
- G + E：`WORKSPACE_BROWSER_DIST` 指向隔离构建，`WORKSPACE_TEST_EXTENSION`、`WORKSPACE_QUEUE_TEST_EXTENSION`、`WORKSPACE_TRANSCRIPT_TEST_EXTENSION` 指向独立编译的现版，`WORKSPACE_TEST_EXTENSION_OLD` 指向独立解出的旧版。运行中控命令见工程表。E 去除 `LLS_EDITOR_PRIVATE_RELAY` 后执行 `npm run compile`、`node --test out/remoteWorkspace/__tests__/*.test.js`。没有运行安装脚本、打包或替换已安装版本。
- W：`npm run typecheck`、`npm test`、`npm run build`；`scripts/verify-android-queue.cjs` 导出的三个交互场景、`verify-run-notice.cjs`、`verify-workspace-windows.cjs` 均使用本地构建和拦截接收端。M：`npm test`、`npm run build`，用本次 WXML 编译输出分别运行 `scripts/verify-{approval,question,notice}-layout.cjs`。A：`./gradlew --offline --no-daemon :app:navigationPolicyTest :app:languagePolicyTest :app:compileDebugJavaWithJavac`。
- **未测并停止在本地范围：** 没有独立 MySQL，未执行真实行锁、冷库、提交应答丢失和迁移；未连接 Windows、真实微信/Android 设备、真实账号、外部通知、短信或支付沙箱。未用真实模型、实际安装扩展或操作系统托盘做联合验收。本轮不是 R7-02 的四档性能测试或 R7-03 的最终发布判断。
