# 远程办公 R1c：目录状态提交

<a id="r1c-01"></a>
## R1c-01 · 2026-12-27

**存储接口通过，实际数据库未测。** 本次只改 Go 中控、联合测试和记录，未改应用、扩展或协议成功帧。桌面测试端使用独立副本的 `0.1.67`，不改并行批次的版本与发布记录。没有生产迁移、部署、安装或外部通知。

### 提交和锁顺序

- 同一连接的普通状态仍按目录排队。`status_commit.go` 的活动目录表还串行化不同连接对同一电脑、同一路径的首报，等待者不占全局锁。它不授予路由，不阻拦撤挂、撤权或其他项目。
- `Peer.status → updateWorkspaceStatus → prepareStatus`：按 `statusAdmission → Store.mu → Server.mu` 取短锁，核对登录、设备、挂载、同目录接收端、原始路径、区域、会话标识、主控、目标和序号。冷行查询在锁外做，返回后重查设备、缓存及目录变更；查询不会覆盖新热行。未变化的心跳不写库，批量续期只刷新匹配且未过期的租期。
- `commitStatusIfCurrent → SaveDirectoryStatus`：释放上述锁后只提交一个区域的变更，绝不提交旧 `State`。MySQL 按 `(computer_id,path_key)` 锁定已有行，检查原始路由、归属及修订、目标及版本、`row_version`，条件更新必须恰好一行。会话替换需要删除快照时同事务执行。登录、账号、已登记的产品实例及电脑凭据代次在库内复核；共享电脑行在事务尾部锁定，只合并更大的 `LastSeen`，不回写旧名称或凭据。
- `publishCommittedStatus`：重新持短锁，核对当前行、归属、序号、连接和挂载，合并最新时钟，登记接收端后才向非阻塞队列放入确认和变化通知。明确拒绝不宣布成功。提交回复丢失或提交时挂载已结束，只隔离对应的旧行版本，撤下其临时接收权，重读该行与快照；读取失败不返回旧缓存。重读不能自行恢复在线，也不会重跑任务。

### 旧入口与冲突

| 入口 | 保护和验证 |
| --- | --- |
| `Update/updateLocked`、`updateDirectory`、`updateRoute`、`ensure`、`unbind`、`handoffOwner` | 从原行计算版本，不采信回调重建的版本。交接在目录事务内复核连接，解绑重查目标与主控。旧 `Save` 按键排序，已有行先 `FOR UPDATE NOWAIT`；未取得锁则忙碌，不让旧全局锁跟着等待。首次归属仍经账号锁与归属记录复核，双区、别名、回执一起提交。 |
| 任务预留、结果、显式解除、授权、撤权、设备关系与恢复 | 命令、目录与归属走同一次条件事务。更名与恢复合并库内时间，状态不能覆写电脑行。复测提交前登出、恢复，及提交已落盘但回复前登出、换代和更名。 |
| `commitTranscript`、会话替换、快照删除、缓存回收 | 快照修改和所属区域共用版本。新快照先提交时，迟到的会话切换不能删掉它。只读冷行只从缓存副本移除；回收不生成 SQL 删除。 |
| `recordRun`、`answeredQuestion`、`enqueueNotifications` | 回执重新核对接收者、挂载和登录；只清对应运行的等待。答复按执行端真实回执处理，本地移除失败不广播目录变化。通知按事务内目标和别名去重，仅同代临时问题可参与；有通知意图的事务才竞争发送限额，未取得则回滚。 |

### 实测证据

1. `TestDirectoryStatusFences` 11 个分支：HTTP 解绑、旧登记换目标、预留、快照、设备凭据恢复、登录失效、主控更新、冻结、结束回执及重放、关闭问题、写入失败。`TestDirectoryStatusReplyRace` 4 个分支：已提交后暂扣回复，反向旧写被拒绝，再验证正常、丢回复且首次重读失败、登出、换代。正常仅一条登记确认和一次变化，重复序号不再发布；失败或失效均无成功确认。两组及 `TestMountRace`、`TestSlowSaveBaseline` 在 `-race` 下连续 5 轮通过；最终全量复测也通过。
2. [旧协议回环屏障](../../tests/remote-owner/r0_test.go) 与 [R0 原始缺口](remote-office-r0.md#d16-slow-write) 分开记录。A 阻塞在新仓储方法，B 实际收到转发，原查看端收到匹配请求、运行和路由的 `task.stopResult`；C 收到匹配的 `queue.registered` 且新序号可查；此时 A 仍是原序号。满足断言且观察窗口满 200 ms 才释放，不用超时自动放行。最终样本 A 保存 201 ms；B 收件、B 回执、C 确认均小于 1 ms（整毫秒计数为 0）。`earlyStop=earlyRenew=1`，`storeLocked=statusLocked=0`，`saved=stops=stopAck=renewed=1`。这是协议确认，不代表实际 CLI 已停止。
3. Go 1.26.1：独立副本 `go vet ./...`、`go build ./...`、`go test -race -count=1 ./...` 五个包通过；变更 Go 文件格式通过。桌面 `version:check`、`test:remote-runner` 17/17，`run.mjs` 的 `--r0`、`--connection`、`--batch`、`--task`、`--waits`、`--reports`、`--office`、`--reconnect`、`--require-persistent` 共 18 条 `passed`，无 `gap` 或 `unsupported`。补报 9 帧、8 个唯一执行、8 次通知、7 次模拟推送；重连抢先方和旧主控成功数均为 0。
4. 未配置独立 `WORKSPACE_TEST_MYSQL_DSN`，本机 Docker 守护进程不可用。`TestDirectoryStatusMySQL` 及其他真实库用例跳过。不能把内存仓储重开当作 MySQL 重启，也不能沿用 R1a 的数据库结论。R1c-02 另验挂载协议三目录屏障、新期限、控制队列、真实行锁与连接池。上线前须另行授权、备份并显式执行 `admin migrate`，旧行 `row_version` 初值 0，不混跑旧写端；回退不删列、不撤回主控约束或已提交记录。

复核方式：隔离副本与中控 `internal/control`、桌面 `tests/remote-owner` 按内容比对无差异。SHA-256 前 16 位：`status_commit.go` `428449db1452702b`、`status_repository.go` `e50255716a98544e`、`repository.go` `dd2312a848506870`、`schema.sql` `a7a08b5d629ae06a`、`status_commit_test.go` `3638dde292e758fd`、`r0_test.go` `d40bc0e795bcdd03`、`run.mjs` `7bca91bc522b0d8c`。

<a id="r1c-02"></a>
## R1c-02 · 2026-12-27

**存储接口通过，实际数据库未测。** `status_commit_test.go::TestBlockedDirectoryDoesNotBlockSibling` 在独立 Go 副本中运行。A、B、C 由同一台模拟电脑在同一条真实回环 WebSocket 上挂载，另有请求查看端和旁观查看端。双方协商 `batchSyncV1` 和 `desktopWaitV1`。与 R0 旧协议样本不同，本次直接验证单区续期及查看端读回，不用新的完整状态代替续期。

### 屏障如何判定

1. `status_siblings_test.go` 中的测试仓储读取 A 已提交的主区行，核对旧版本、原序号和待写入的状态后暂停。只有事务已进入且尚未完成，才开始 B、C 的操作。遇到超时不放行，等待仓储自己的 2 秒期限到达；其余分支均由测试显式释放。
2. B 走 `task.stop → task.stopAck → task.stopResult`，核对请求号、运行号、电脑、目录、区域、会话、目标版本、连接和挂载。执行端重复确认一次；通过同一出站队列的测试标记检查原查看端只收到一次结果，旁观者没有收到，宿主没有重复停止或任务派发。这是协议停止确认，不是外部 CLI 取消计时。
3. 把 C 的有效心跳时钟调到 60 秒前，发送 `workspace.heartbeat`，逐字段比对 `workspace.renewed`。再查内存行和查看端 `/workspaces`，要求公开的 `expiresAt` 等于新 `LastStatus + 300000`，队列可用、`desktopQuestion` 等待仍在，除心跳时间外其余字段及持久行不变。未向手机开放桌面问答权限。
4. **释放前**再提交 B 的进度变化，确认仓储已有 B 的新序号而 A 仍是原值。释放后复核 B、C 未被覆盖，共享电脑的 `LastSeen` 未倒退。执行端控制通道在入队处、同一把调度锁内记录峰值，包含正在处理的帧，不用轮询估计。

### 实测结果

Go 1.26.1，`-race -count=5`，四个分支各 5 次，共 **20/20**。单位毫秒，表内为中位数 / 最大值。B 从查看端发出请求到读到精确成功回执；C 从发出续期到 HTTP 列表读回；两者均在 A 仍阻塞时完成。数值是本地回环观察，不是上线时延承诺。

| A 结局 | B 停止回执 | C 续期读回 | 执行端控制峰值 | A 的结果 |
| --- | ---: | ---: | ---: | --- |
| 提交 | 0.995 / 2.145 | 5.886 / 13.546 | 1 | 同目录后续写入等待在原通道；依次确认 10、12，行版本递增两次 |
| 回滚 | 1.127 / 1.343 | 5.599 / 15.149 | 1 | `STORAGE_FAILED`，未发布，保留原行和原接收权 |
| 超时 | 1.324 / 1.539 | 5.990 / 11.495 | 1 | `STATUS_OUTCOME_UNKNOWN`，只重读该区一次，不自动恢复在线 |
| 在途撤权 | 0.788 / 1.853 | 5.763 / 12.875 | 1 | 两区均撤销，修订号 1 → 2；旧提交 `STALE_TARGET`，高序号旧挂载 `STALE_MOUNT` |

- 20 次均检查 C 撤挂、缓存逐出、回读冷行、重开中控后无旧接收端、只重新登记一个区域。`TestDirectoryStatusColdReadAfterUnbind` 额外 5/5：先暂扣冷读结果，再从旧入口解绑并逐出撤权行，迟到查询必须重读并返回 `NOT_FOUND`。
- 成功分支还在 A 未落盘时让未协商挂载的旧扩展登记并提交结果。首次两个查看端各收到一次结果；重开中控、登出、重登、恢复该设备凭据后旧凭据被拒绝，新凭据重报同一结果仍有确认，但无第二次通知，账本仅一项。重开的是控制器和测试仓储，**不是数据库进程**。
- 最终隔离副本 `go vet ./...`、`go build ./...`、`go test -race -count=1 ./...` 五个包通过，变更文件 `gofmt -l` 无输出。`internal/control` 与工作区按内容复核无差异。本项未改桌面应用，版本与变更日志首项保持 `0.1.67`。
- 补测 D05、D07、D08 相关路径：双区撤权与重授、竞争转移、强制接管、旧端恢复、挂载缓存、待报去重和连接延续等 17 个非 SQL 顶层用例通过。不将其等同于所有终端或真实通知验收。D16 慢上传分支仍按 R5、R7 分别执行。

### 单列未测

本机没有配置 `WORKSPACE_TEST_MYSQL_DSN`，未找到本地 MySQL 服务端，Docker 守护进程不可用。`mysql` 子用例、四项专用 SQL 回归及其他真实库分支跳过；**数据库连接池等待次数、时长、真实行锁及数据库重启均未测，不记 0**。`status_mysql_test.go::verifySiblingMySQL` 仅面向明确指定的可丢弃 MySQL 8 测试库。它锁住 A 的完整主键，要求从 `performance_schema.data_lock_waits`、`threads` 和 `data_locks` 查到本事务对应的真实行锁等待，在 B、C 完成后再核对一次，记录 `DB.Stats()` 等待增量并释放。没有等待证据时不能判通过。未连接生产中控或外部推送服务。

R1c-02 文件 SHA-256 前 16 位（R1c-01 历史摘要不追改）：`status_commit_test.go` `e3100353842b8cc9`、`status_siblings_test.go` `6317c71dc89632e2`、`status_mysql_test.go` `600e63557dbcd972`、`peer_dispatch.go` `74c1f47bb8598856`。
