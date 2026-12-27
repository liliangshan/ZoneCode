# R6-01 · 单次结果入库与补报去重

2026-12-27 · 对应[开发清单 §10](../phase2-remote-office-methods.md#r6)和[实施方案 R6](../phase2-remote-office-implementation.md#r6)。本批更新记录在 0.1.74，合并并行修改后以 0.1.75 验证。macOS arm64，独立副本、临时目录、受控子进程、真实回环 WebSocket 与本地 HTTP 接收器。**存储接口通过，独立 MySQL 未测。**

## 从结算到确认

1. [本地结算](../../src-tauri/src/storage/closing.rs)与[结果存储](../../src-tauri/src/storage/reports.rs)沿用一个队列快照。共享结果和待报事件按原执行、条目、归属及发生时间对应；私有任务不产生共享待报。`queue.ended` 仅有路由、挂载证明、公开队列号、条目、执行、状态和原发生时间。正文、回复、文件、原生队列 UUID 和登录信息不进入挂载上报。
2. [选择候选](../../src-tauri/src/runtime/shared.rs)读取已确认的快照，释放区域锁后按原范围和 [R2 调度预算](remote-office-r2.md#r2-03)检查到期时间。只对本次首个到期项做完整提交、结果和待报唯一性校验，不再每次唤醒都逐项扫描全队列。`only_one_due_result_uses_the_original_grant` 放入两条异账号、四条本账号记录；仅查询本账号两个执行的时限，跳过第一条退避项，返回第二条，不删除任何待报。
3. [登记与确认](../../src-tauri/src/remote/registration/reports.rs)在写端复核原授权和当前挂载。`queue.saved` 必须对应本次连接实际发过的结果；旧 `run.saved` 不能替代。核对原项目、区域、代次、队列、条目、执行、状态和有效期后，[本机写盘](../../src-tauri/src/storage/sessions.rs)成功才释放对应在途记录。再次核对该通道仍持有相同证据，避免清掉接替者的记录。写入失败、错回执、提前和迟到确认不推进队列、不恢复暂停。
4. 中控 `Peer.recordRun` 复核真实路由、原归属、当前登录、设备、宿主、连接、挂载和 90 秒有效期。`run_guard.go` 在 SQL 事务中锁定原区域的版本行并核对账号、机器、会话和宿主；提交前再验连接及时限。`persistRun`、`runCommit.settleSQL` 及 `enqueueNotifications` 在同一事务内保存执行结果、更新原未结清单并登记通知。回滚不发确认；成功后才发布前台消息。相同回执不再次结算同一条目后续的新执行。
5. 业务键不含连接代次、状态或通知偏好。`unknown` 与正常终态共用同一执行键，兼容旧 `queue.review` 键；同一执行更换状态、队列、条目或队列事件时间均为 `QUEUE_CONFLICT`。相同目标存在唯一且同属的旧无区域别名时，使用显式区域的事件键，确认仍发回原路由。旧协议先到，只用 `queue.metadata` 补充已有完成信息，不另发 `run.completed`；旧设备换证后重放相同 `run.ended` 只确认，不重新投递。

## 闭环证据

| 场景 | 验证路径和实际结果 |
| --- | --- |
| D08 冷重启 | [原生场景](../../src-tauri/src/runtime/tests/fifo/reports.rs)与[中控适配器](../../tests/remote-owner/reports_test.go)在主区后继任务运行、前项已入库但 ACK 未交给桌面、并行区手动暂停且有等待项时关闭旧中控。用原测试仓储重建 `Store`、`Server` 和两端连接，不复用在线状态。原主控、原执行和账本保留；后继离线结束，两个结果依序补报。并行区版本、暂停和条目不变。每轮 9 个正常上报包含 1 次重发，8 个唯一执行、8 条前台完成、7 次回环推送（并行区关闭推送），4 个矛盾上报被拒。主区输入 8 次含私有输入，不能等同于 8 个共享主区结果；并行区输入 1 次，暂停项未运行。 |
| 严格 ACK | 15 个字段分别替换和删除，含旧协议、错误挂载及执行。另测新连接尚未发送时伪造同路由确认、旧连接读到新确认、后项先确认、重复确认。在接收真实 ACK 时注入本地原子替换失败，两个待报均保留，重交同一 ACK 成功。另有[目录同步未确认、同版本重写和新终态竞争](../../src-tauri/src/runtime/tests/fifo/reports/ack.rs)。 |
| 旧协议交错 | `TestZoneCodeLegacyReceipts` 在非挂载连接分别以 `run.ended` 和 `queue.ended` 先到，交替重发，共 8 次确认、2 条记录、2 次完成提醒、1 次元数据补充、2 次冲突。查看端以末尾标记核对没有多余提醒。`TestRunAliasOrders` 另测旧无区域与显式主区。挂载端仍拒收旧协议帧。 |
| D18 归属 | [test:connection](../../tests/remote-owner/undelivered_test.go)：临时断网 8 项恢复；换号时 4 项仅显示计数，回原账号后再送；项目转移后其中 2 项经用户确认结束，另 2 项原归属恢复后补报；设备身份被恢复后另 4 项本地结束。两账号共保存 18 项，结束补报 6 项，直接命令 0。结束补报只留本地处理记录，不改变历史结果，不伪造送达。 |
| 项目交错 | `test:queue-task` 在 A 丢确认时 B 仍可完成，A、B 各输入 1 次，私有 C 输入 1 次，共 2 条共享账本、2 次通知、0 条直接命令。`test:reconnect` 三次挂载后主区输入 1 次；同连接重挂载拒绝 4 个迟到帧及 2 次旧查看操作，B 仍能续期。 |

### D17 · 300 条积压

[三目录压力探针](../../tests/remote-owner/backlog_test.go)使用 10 倍计数时钟，表中时间已按探针换算，不能当作生产网络耗时。A、C 各积压 150 项，两个查看者持续读，第三个在 B 提交、编辑、保存、移除并停止两次；中途断开重连。以下为按需选取候选后串行运行的两轮。

| 指标 | 第 1 轮 | 第 2 轮 |
| --- | ---: | ---: |
| 连接数 / 丢失确认 / 实际上报 | 3 / 23 / 325 | 3 / 23 / 325 |
| 唯一执行 / 账本 / 两端前台通知 | 302 / 302 / 604 | 302 / 302 / 604 |
| 读取请求 / 读取忙 / 成功变更 / 变更忙 | 1008 / 762 / 257 / 678 | 832 / 614 / 213 / 554 |
| 单目录 / 全机在途峰值 | 2 / 3 | 2 / 2 |
| 滚动窗口读 / 写 / 停止 / 状态 / 结果峰值 | 30 / 30 / 1 / 22 / 43 | 30 / 30 / 1 / 21 / 50 |
| 滚动总帧峰值 / 最长登记间隔 / 最慢停止 | 123 / 33.83 秒 / 310 毫秒 | 126 / 33.02 秒 / 200 毫秒 |

两轮均没有限流断线或直接命令，每个查看者对每个执行只收到一次完成。两次停止也各产生一个结果，所以执行数是 302，不是 300。补齐无区域旧消息别名兼容后再独立回放一次，丢 23 次确认、325 个上报、302 条账本和 604 次前台通知，最慢停止 310 毫秒、最长登记间隔 32.77 秒。

早期并发跑回归时，D17 两次出现 `the task was not stopped QUEUE_OUTCOME_UNKNOWN`，随后独占复跑两轮通过。补充只记录转发、回复和结果计数的失败诊断，并减少逐轮候选校验开销。没有放宽时限，也没有把未知停止自动重试或算作成功。高负载下的两次失败未能在独占复跑中重现，不能据此断言根因已消除。

## 通知和投递边界

- `TestRunSettlementAtomic` 注入存储失败，验证不确认、账本为零且原未结项保留；重报后一次入库并结清，再给同一条目创建后续执行，重放前次完成不能结清后者。`TestTerminalTracksOnlyOriginalGrant` 覆盖旧主控修订、另一目标和已接受历史。`TestReviewReceiptCompatibility` 验证新旧未知结果键均拒绝被成功事件覆盖。
- `TestExternalReceiptFences` 仅用回环接收器。相同路径下换主控、目标或设备版本、撤权后，邮件、公众号及 App 旧意图均不能转投。关闭邮件或 App 偏好不等同于解除独立公众号绑定。App 区分未投递、已接受和结果不明；进程恢复后 `sending` 转 `unknown`，不回到待发。仅在发送前读取授权失败可重新排队。
- 邮件只允许持有原租约的活动工作线程更新检查点。超时且可能已提交的邮件保留 `delivery_unknown`，旧检查点不能覆盖终态。公众号在移除待发记录的事务中先写入不确定证据，拿到服务确认后更新为已接受；不确定时不盲目补发。原有表结构不变。升级时配套更新中控，旧版缺少受管目录归属证明的外部意图不转发。
- 本机无独立 `WORKSPACE_TEST_MYSQL_DSN`，Docker 守护进程未运行。`TestRunSettlementAtomic/mysql`、`TestQueueReceiptSQL`、`TestNotificationSQLAtomicity`、`TestNotificationSQLLegacyDedup`、`TestNotificationSQLRecovery`、`TestOfficialLinkResolutionSQL` 等实际数据库分支未运行。未连接真实邮件、公众号或 App 推送服务，未测真机、真实 MySQL 行锁、数据库进程重启或外部送达率。没有安装、部署或发布。

## 回归与显示

- 原生应用 17 项通过。Rust 库定向覆盖 `remote::`、FIFO、待报处置、恢复及关闭：最终 353 项通过、9 项需专用探针而忽略。早期四线程测试 `z61_outer_timeout_local_only` 计数 `0 != 1`，未改原时限，单项、同组 6 项和三线程整组复跑通过。修改的 Rust、Go 文件格式通过；全库 `cargo fmt --all -- --check` 仍有 `runtime/tests/fifo.rs`、`storage/files/tests/copies.rs` 两个非本批文件的格式差异。
- 中控 `go vet ./...`、`go build ./...` 和 `go test -race -count=1 ./...` 五包通过。别名、旧未知键、回滚、重复确认、外部归属和回环推送等专项测试带竞态检查另跑三轮。首轮回归发现 v1 允许省略 `sessionId`，且旧宿主换证重放已入库结果仍需 `run.saved`。修正后 `TestDesktopWaitState`、`TestHostContract`、`TestBlockedDirectoryDoesNotBlockSibling` 三轮通过。挂载和区域有效性仍按真实登记与当前授权核对，不将旧任务强行绑定到后来启动的 CLI 会话。
- 桌面 `version:check`、`typecheck:chat`、`npm run build`（含主类型检查）、54 项 Node 测试通过。`releases.spec.ts` 在 Chromium 和 WebKit 共 6 项通过。对照[同端设置面板](remote-office-r6-01/settings-reference.png)及原有版本说明，实际悬停、键盘展开、切换语言、模拟更新失败再重试。[320 px 德语实测](remote-office-r6-01/about-320-de.png)中新增说明随原段落自然换行，版本标签完整，无内容横向溢出。没有新增远程操作入口；点击通知导航属下一项 R6-02。
