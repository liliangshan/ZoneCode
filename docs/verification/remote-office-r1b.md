# 远程办公 R1b · 批量挂载与续期

2026-12-27 · [开发清单 R1b-01](../phase2-remote-office-methods.md#r1b) · [D10 / V11](../phase2-remote-office-implementation.md#acceptance) · macOS arm64。**本地隔离验证通过。** 逐项与批量在 13 个检查点的业务状态和派发许可一致。丢一项确认只恢复该目录，另外两个目录保持原代次。没有以此替代 [R3 真机验收](remote-office-r3.md#r3-03)。

## 工程与修订

按下列源码相对路径排序，拼接文件原始字节，记录 SHA-256 前 16 位。基线提交不是交付源码。

- ZoneCode `0.1.66`，本地工作树基于 `b40d76e`。`src-tauri/src/remote/` 下 `hub.rs`、`hub/projects.rs`、`link.rs`、`mod.rs`、`protocol.rs`、`registration.rs`、`registration/operations.rs`、`renewal.rs`、`scheduler.rs`、`sync.rs`：`dbdeb30017722273`。
- 中控 `server/internal/control/` 下 `host_connections.go`、`host_protocol.go`、`live_status.go`、`mount_batch.go`、`peer_dispatch.go`、`socket.go`：`f4c34e8126bf645c`。复用原 `mounts.go` 的挂载与关闭规则，未加数据库表或更改查看端写入格式。
- [共享样例](../../tests/remote-owner/mount-batch-v1.json)与中控 `internal/control/testdata/mount-batch-v1.json` 逐字节相同，摘要 `6f4a3b21cfe1ab5d`。`test:mount-batch` 先检查两份样例，使用临时 Go overlay，不覆盖中控测试或安装扩展。

## 协商、请求和确认

1. **兼容。** `hostBindingV1`、`mountV1` 仍是必需项。仅当桌面提出且中控在 `hello` 确认 `batchSyncV1` 时，才在本连接启用批量路径。否则继续 `workspace.attach` 和逐区 `workspace.status`。未协商的批量消息按未知消息拒绝。普通帧大小和字段白名单不变。
2. **挂载。** [openable → registration → batch_attach](../../src-tauri/src/remote/hub/projects.rs) 只选本机打开且有明确授权记录的目录。每个 `workspace.sync` 项有独立的请求号、绑定、主控修订、挂载代次、电脑、路径和双区目标。中控逐目录调用 `attachDirectory`；一项目双区一起通过或一起拒绝。`workspace.synced` 只确认挂载。两个区域各自收到完整状态的 `queue.registered` 后才有对应队列许可。
3. **分块。** [SyncPlan](../../src-tauri/src/remote/sync.rs) 按 15 ms 窗口收集候选项，按绑定排序，同批同项目的双区不跨块。每方向最多 50 区域、128 KiB，最多 128 块、4 块在途。挂载单项沿用 24 KiB 限制；编码预算还为回复码和额外转义留空间，超限不截断身份。`epoch`、`syncId`、分块请求号、`part`、`parts` 和每项完整回显都要一致，缺失、重复或被改写的项不能据此就绪。
4. **限流和重放。** 批次走原单写循环和登录级滚动预算，实际发出一块计一帧，多余预留归还。中控有独立的批次串行通道，不占停止与卸载通道；单登录每分钟最多处理 60 个新块。每个连接只保留五分钟的批次标识、载荷摘要和逐项结果码。相同块只重放原回执，不重挂、不更新时间；同号改内容或同一批次分块改请求号拒绝。断开后不继承旧确认，重新核对原授权和新连接代次。
5. **续期。** [区域续期](../../src-tauri/src/remote/renewal.rs) 由每区原有到期计时器发起，不再另设全局扫描。仅对仍可读、完整状态与上次确认相同的区域发送 `workspace.heartbeat`，引用已确认 `seq`、队列版本和会话。中控 `requireRoute → refreshLiveArea` 在锁内比对当前连接、挂载、原授权、精确目标、会话、序号和未满 90 秒的许可，只改该行 `LastStatus`。`workspace.renewed` 不产生新状态序号。桌面按实际写入时间计时，确认后再次核对运行状态和原许可，不能恢复已断开的信号或继续暂停的队列。内容变化、漏答或过期走该区完整登记。
6. **撤权和退出。** 清单缺项不等于卸载。关闭目录先终止本地权限，再发送原代次的显式 `workspace.detach`。确认前关闭或撤权的项不能生效；其他项继续。新挂载不接受旧状态、旧确认和旧卸载。

## 自动化证据

| 检查 | 实际结果 |
| --- | --- |
| `npm run test:mount-batch` | [真实桌面进程与 Go 中控](../../tests/remote-owner/batch_test.go)，4 个打开项目，3 个已授权。重连时故意删去中间目录的确认并倒序返回其余项。重试 1 个，保留 2 个；补送旧 ACK 1 次，仍为 3 个挂载、6 个已确认区域；6 区均以原序号续期，未重新发送完整状态。未授权项目标识命中 0，CLI 输入 0。 |
| [桌面分块与回显](../../src-tauri/src/remote/sync/tests.rs) | 50 个双区短路径生成 2 块，含多字节字符和转义字符的长路径按字节提前分块。251 个合成续期项分 6 块；最多 4 块在途，丢第 2 块、其余逆序回执，单独撤销第 1 项。仅失联块的 50 项及撤销项不获确认。 |
| [项目生命周期](../../src-tauri/src/remote/hub/tests/projects/batch.rs)及[许可边界](../../src-tauri/src/remote/registration/tests/renewal.rs) | 确认前关闭、重开、先收到撤权及后到旧成功均不复活原成员；另一目录仍可登记。漏一项续期只为该区重发完整状态。已发新状态、换会话、改队列及时间边界均有拒绝断言。 |
| `TestBatchMountD10`、`TestBatchContract` | 先到第 3 块再到第 1 块，漏第 2 块不卸载；错目标与合法邻项分别拒绝、成功。相同请求号改挂载内容、错总块数、重复字段、超限、无协商均被拒。重复块不重开；重挂后旧卸载无效。 |
| `TestBatchRenewalD10` | 89 秒仍可续期；90、299、300 秒拒绝，只能重新完整登记。重复续期不延长时间。原状态除有效时间外逐字段一致。 |
| `TestBatchSingleParity` | 逐项与批量独立回放相同双区记录，比较首挂、重放、就绪、续期、旧序号、错修订、并行区主控冲突、过期、重新登记、关闭、旧挂载拒绝、重挂与恢复。13 个检查点一致；归一化连接代次、时间及两种协议本就不同的序号，明确比较真实接收者和队列可用性。 |

### 百区实测

`go test -race -count=1 -v -run '^TestBatch' ./internal/control` 中 `TestBatchHundredAreas`，50 个模拟目录、100 个区域。暂停写循环，测量中控解码、处理、回包入队时间及 `outbox.depth()`；计数仓储包裹内存实现，记录实际 `Save` 调用。以下为一次本地运行，非网络时延或生产容量承诺。

| 阶段 | 处理时间 | 仓储写入 | 待发回包峰值 |
| --- | ---: | ---: | ---: |
| 双区批量挂载 | 20.32 ms | 0 | 2 |
| 未变化区域批量续期 | 31.91 ms | 0 | 2 |
| 相同区域逐区完整续期 | 36.49 ms | 0 | 100 |

初次完整状态另测 100 次 `Save`，每次完整登记后单独取走确认，不计入挂载或短续期。两个批量阶段各 2 个回包，低于方案 32 项阈值；当前中控可靠发件队列本身上限为 128，未为测试放大。没有用 100 个真实 CLI 或 MySQL 做此测量。

## 回归与界面

- `go test -race -count=1 ./internal/control` 通过；补充等价和百区逐项对照后单跑 `^TestBatch` 5 项通过。未指定隔离测试库，MySQL 子项跳过；不把仓储调用当成实际 SQL 写入。
- 桌面 `version:check`、`typecheck`、`typecheck:chat`、`cargo fmt --check`、全目标离线 Clippy `-D warnings` 通过，Node 51 项、应用 Rust 16 项通过。`cargo test --lib remote::` 278 项通过、4 个需中控的入口由单独联调执行。增加确认前撤销用例后，7 个批量专项测试全部通过。
- 设置 `ZONECODE_CONTROL_DIR` 为隔离中控的 `server` 模块。`test:remote-owner -- --require-persistent`、`test:office`、`test:connection`、`test:reconnect`、`test:cross`、`test:queue-photos`、`test:queue-reports`、`test:queue-task`、`test:queue-replies`、`test:queue-waits` 通过。`test:connection` 的三目录回放显式模拟未协商批量的旧中控，保留单项重挂验证；R3 三项走新协商。`test:remote-hub` 路由、重挂与积压通过，设备分组仍为 `unsupported`，不计为通过。
- `office-projects.spec.ts`、`releases.spec.ts` 在 Chromium 与 WebKit 共 28 项通过。项目详情参照[同端等待同步及未就绪](remote-office-r1b/reference.png)和相邻本地任务状态行，悬停、打开、切换状态并返回清单。七种语言分别检查 1140、460、320 px，沿用原状态点、字号和留白，长文本在窄窗换行，无横向溢出。[中文超限](remote-office-r1b/large.png) · [法语深色](remote-office-r1b/long-fr.png) · [关于页德语窄窗](remote-office-r1b/about.png)

未使用生产中控或真实账号，未部署、打包、安装、提交或发布。慢数据库写入隔离由 R1c 验证，真机联合验收仍单列。
