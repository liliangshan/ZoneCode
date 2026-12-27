# 远程办公 R0 · 跨工程基线

2026-12-24 · 对应[开发清单 R0-01～03](../phase2-remote-office-methods.md#r0)和[主方案验收矩阵](../phase2-remote-office-implementation.md#acceptance)。

**一条执行端连接能区分两个项目的四个区域，但断线后不能证明原主控。** 竞争者能先登记，同连接重开也没有挂载隔离。旧端不支持设备分组、进程交接和握手预算。以下结果用于 R1a、R2、R1c 回归，不是正式派发许可。严格归属检查当时退出 1，[R1a-03](remote-office-r1a.md#r1a-03) 完成后已通过；同连接重开、进程交接和握手预算由 [R1a-04](remote-office-r1a.md#r1a-04) 补齐，下文保留当时的结果。

## 1. 版本、能力与取证边界

环境：macOS arm64、Node 25.8.1、Rust 1.99.1、Go 1.26.1。设计基线为 ZoneCode `0.1.18` / `b40d76e`；R0 测试基础设施记在 `0.1.19`，本次复测工作树版本 `0.1.20`。按源文件和实际握手判断能力，不依据版本号推断。

| 端 | 版本依据 | 实际行为 | 尚不具备或未测 |
| --- | --- | --- | --- |
| 中控 | 同级工程 `lls-remote-workspace/docs/deployment.md` 第 59–64 行记载的旧构建 `20261222T070739Z-queue-recovery`；此次只运行本地 Go 源码，未核对线上二进制 | 回环 `hello` 有 `connectionId/epoch/identityVersion` 和 `remoteQueueV1/unifiedQueueV1/remoteResultsV1`；旧路由按电脑、原始 URI、区域、会话区分 | 未声明 `hostBindingV1/mountV1/batchSyncV1/remoteApprovalV1`，无 `frameBudget`。设备 ID 不能证明同机、产品或主控 |
| VS Code 扩展 | `claude-code-config-helper-new/package.json` 为 `3.2.164`，本地 HEAD `d3b4987`，有未提交修改 | `service.ts::workspaceURI` 取真实目录并保留远程 authority；`localState.ts` 按宿主保存电脑身份；`ConfirmedQueues` 用原目标、连接和探测确认；已有登录级 `FrameBudget` | 旧版登录配对不是宿主配对；没有目录主控交接 UI。新协议最低兼容扩展：**待发布** |
| ZoneCode | `0.1.20` 工作树 | [原生登记](../../src-tauri/src/remote/registration.rs#L306-L345)与[共享操作](../../src-tauri/src/runtime/shared.rs#L383-L442)在回环接通；非测试构建在核对后拒绝派发 | 不是常驻 WSS；无结果详情 Intent，不能把中控的结果能力当作手机已能查看正文 |
| Web、WAP、桌面多窗 | Web `0.1.10` | `androidQueue.ts::AndroidQueueWire` 按原 socket、请求、操作和路由核对；`screens.tsx` 仍有 `task.stop` 旧通道 | 本次只测消息层，不含浏览器页面；不会回传 `viewRevision` |
| Android | `versionName 0.1.11` / `versionCode 12` | `MainActivity` 为 WebView 外壳，队列由加载的工作台处理 | 不把 Web 模块测试当 APK、通知跳转或真机验收；实际页面版本另查 |
| 微信小程序 | 本地 `package.json` 为 `0.1.1`；上述部署记录另记开发版 `0.1.33`，两者不是同一版本口径 | `pages/workbench/queue.js` 按原请求、socket 代次、操作与原文路由接收结果 | 不回传 `viewRevision`；未上传、未验证体验版或真机 |

本地源码 SHA-256 前 12 位：Go `socket.go` `03fa13d1f59e`、`live_status.go` `8c800d5d1ba3`、`remote_queue.go` `bff6beb6499b`、`http.go` `85fd70038710`、`model.go` `e43ad4676e94`、`task_stop.go` `b1b27173058a`；扩展 `service.ts` `264af34f2922`、`identity.ts` `6e9e24acc330`。记录的是本地输入，不是发布包校验值。

旧流程：`createComputer` 建电脑，`authenticateComputer` 复验身份版本，`ensure` 确认目录；`selectChat/selectedChat` 关联切换；`Peer.status` 认在线连接，`closeWithReason` 移除连接持有的路由。`queue.request` 的 `browserId + requestId` 冻结一个在途请求，`relayId` 区分转发。上述机制没有持久产品主控。新用户应在项目授权时确认设备关系，旧目录从项目详情发起迁移；登录、刷新、设备重连不产生转移。

## 2. 冻结的测试输入，不是新协议运行结果

[remote-office-v1.json](../../tests/remote-owner/remote-office-v1.json) 为样例包 `version: 1`，不是给所有线上帧追加 `version`。共 21 个完整消息对象、18 个派生测试、33 个 URI、10 对比较、12 组进程交接、12 组预算、5 组迁移。只含合成数据，时间相对于 `referenceTimeMs`；授权头与查看端 CSRF 不在样例中。延续字段仅留不可用占位符。五份文件经逐字节核对，SHA-256 均为 `10a9bca440762e5fe5c000fd344f8e37ea4b3d980c53d5dd6aca0a9b58ea2957`。

| 本地副本所在目录（同名文件） | 实测入口 |
| --- | --- |
| `ZoneCode/tests/remote-owner/` | [离线样例检查](../../tests/remote-owner/contract.test.mjs)、Rust 旧解码器（R1a-04 起由[严格解码器的反例](../../src-tauri/src/remote/protocol/tests.rs)代替） |
| `lls-remote-workspace/server/internal/control/testdata/` | [Go overlay](../../tests/remote-owner/r0_test.go#L160-L251) 调用旧 `ValidatePath/BindingKey/Scope`、队列转发和拒绝路径 |
| `claude-code-config-helper-new/fixtures/` | `src/remoteWorkspace/__tests__/remoteOfficeR0.test.ts` 实测 `bindingScope`，临时输出，不安装扩展 |
| `lls-remote-workspace/web/scripts/` | `src/remoteOfficeR0.test.ts` 通过工作台实际请求类和内存 socket 验证同目录异写法回包无效 |
| `claude-code-config-helper-weichat/tests/` | `remoteOfficeR0.test.js` 通过 `queueRequest/queueFrame` 对照错误和正确回包 |

各工程只使用本地副本；只有显式跨工程探针比较两份输入。变更先更新样例版本及期望，核对副本、摘要和解码回归；禁止在应用中运行时读取相邻仓库。`vectors` 以 `frames` 原对象为基准，依次覆盖 `set`、删除 `omit`、在最后一个右花括号前追加 `appendRaw`。重复键在**原始字节**阶段构造，不先反序列化丢掉重复项。`current` 是接收方已有证据，不是随请求提交的新授权。

### 2.1 帧、版本及失败动作

V0 指旧应用协议，仍含已有的队列 V1 能力位。V1 指拟新增的宿主/挂载协议，须双方协商 `hostBindingV1 + mountV1`，共享 FIFO 还要求 `remoteQueueV1 + unifiedQueueV1`。批量、审批分别单独协商。当前 Rust `Hello` 忽略无关能力，不代表实现新能力；旧 `Receipt` 和 `Saved` 严格拒绝新字段，`run.saved` 不消费队列待报。

- `M = bindingId + ownerRevision + epoch + mountId`。归属版本跨重连持久，连接代次由中控签发；挂载代次按本连接、本绑定递增，规范非零十进制字符串，按数值比较。`R = M + computerId + workspacePath + chatArea + conversationId + target + targetVersion`。绑定两区，一个挂载；切会话单独更新业务目标版本。
- `seq` 是本连接写端分配的状态序号；本样例 A 上次 87、B 上次 103、A 新状态 104。先核归属与挂载，再比序号。拒绝 `"010"`、数字代次、重复键、未知版本。不能混用请求号、任务提交 ID、执行 ID。
- 实时路由 `R` 不能代替持久结果归属。后者保留账号、线路、设备及版本、目录绑定与归属版本、项目、区域、原目标与队列，不含 `epoch/mountId`。普通重挂可换封装，不能改写执行或把旧任务转给新主控。

| 帧组 | 冻结的检查和预期 | R0 状态 |
| --- | --- | --- |
| `hello` | 旧端按原结构；新宿主握手还需延续证明与预算快照，不能从版本号推断成功 | V0 实测；V1 未支持 |
| `workspace.attach/attached`、`workspace.detach/detached` | `M + requestId`；挂载明确两个区域目标和原路径，确认回显同代。迟到的第 9 代不得影响第 10 代 | 旧中控返回 `UNKNOWN_MESSAGE` |
| `workspace.status/queue.registered` | `R + requestId + seq`，上报实际 `queueVersion` 和就绪状态。旧主控即使大序号也不能更新 | V0 确认不回显 `seq`；V1 未支持 |
| `queue.request/reply/result` | 查看端敏感操作带读取时的 `viewRevision`；中控冻结 `R + browserId + requestId + relayId` 和原操作、期限。相同浏览连接复用在途号返回 `BUSY`，错误 `relayId` 返回 `STALE_TARGET`，不消耗正确请求 | V0 关联实测；V1 查看证明未支持 |
| `queue.ended/saved` | 对齐 `R + queueId + itemId + runId + status`；上报另带 `occurredAt`。补报只更换实时身份，旧 ACK 保留待报 | V0 重连实测；V1 跨挂载未支持 |
| `approval.decide` | 需审批能力、`R`、原执行、审批号、工具调用、摘要、查看者、截止时间；换会话后旧决定失效，不降级为普通提问 | 仅负例，未支持 |

其他帧沿用[主方案逐帧表](../phase2-remote-office-implementation.md#protocol)的分组原则：`queue.detach/preview`、提问、停止、切会话、记录/文件和撤权都须携带或绑定对应身份；`workspace.sync/heartbeat` 的批次号不替代逐项校验。批量和审批完整收发留给 R1b、R4.2。旧查看证据不足时只读并提示升级，不允许向当前挂载重定向旧写请求。

**错误码分界：** V0 实测 `STALE_SEQUENCE`、`STALE_TARGET`、`BUSY`、`UNKNOWN_MESSAGE`、`BIND_CONFIRM_REQUIRED`、`INVALID_REQUEST`、`UNRESOLVED_TASK` 和在线 `RECEIVER_CONFLICT`。`QUEUE_UNAVAILABLE` 是本次旧协议读探针主动返回的受控错误。V1 样例预期 `HOST_PROOF_REQUIRED`、`STALE_OWNER`、`STALE_MOUNT`、`VIEW_UPGRADE_REQUIRED`、`DIRECTORY_REVIEW_REQUIRED`、`EXTENSION_UPGRADE_REQUIRED`、`INSTANCE_IN_USE`、`PROBE_INDETERMINATE`，并复用 `STALE_TARGET`、`INVALID_REQUEST`、`REVIEW_REQUIRED` 等；不是旧中控已返回的新错误。`keepPending`、`deduplicateAndAck` 等为接收动作，不是线上的错误码。

### 2.2 三端目录与旧路由复测（W02）

按[目录契约](../phase2-remote-office-methods.md#directory-contract)，`exact` 数组为 scheme、完整 authority、根、逐段原码点；外层另有版本和平台。持久编码按固定顺序、UTF-8 字节长度区分字段。先切原始路径再严格解码一次，不对中控返回的文件路径做本地探测。

| 输入 | V1 预期 |
| --- | --- |
| Windows `C:/work/` 与 `c%3A/work`、盘符根两种拼法、中文与括号及加号的两种拼法 | 三对分别同一精确目录，保留各自原始 `workspacePath` |
| `+`、`%20`、`%2520` | 分别为加号、空格、字面 `%20` |
| 大小写、组合与分解重音 | 精确键不同，候选相同。卷证据未知则核对，不自动合并或授权 |
| 远程 host-a、host-b、SSH authority、本地 file | 保留完整来源；非空 file 主机先核对 |
| 编码分隔符、反斜杠、空字符、控制符、点段、坏转义、非法 UTF-8、内部双斜杠、用户信息、查询、片段和错误来源 | 拒绝，不写主控或别名 |

**实测：** Go 旧 `ValidatePath` 接受 24、拒绝 9；接受项含 5 个应拒绝的原始输入（编码斜杠、零字符、非法 UTF-8、内部双斜杠、编码控制符）及 1 个需核对的 file 主机。只调用校验器，不访问这些路径。10 对在旧 `BindingKey/Scope` 全部不同，包括 3 对拟等价别名。另对盘符和中文两对实际建 4 条回环路由，收件/原路返回各 4，错误 relay 拒绝 4，改写和直发均 0。扩展旧 `bindingScope`、Rust 旧 `Receipt` 也区分全部 10 对；两种查看端拒收异写法回包。**通过项仅为保留 V0 原路由**。规范化只检查了合成期望，未验证三端生产规范器、Unicode 全量折叠、真实卷差异、冷数据迁移或并发别名事务；R1a 必须复测并发最多一条授权。

### 2.3 进程交接、迁移和握手预算（W01、W03、W04）

以下均为**未支持的输入和预期**，不是实测成功：

- 同进程匹配原连接和有效一次性凭据时原子换代；两次并发最多一个赢家。凭据只在内存里，不能打印或写入 URI。只有进程 ID、凭据过期或不同进程均探活；已写出 Ping 后 4999 ms 的不匹配 Pong 不完成探测，匹配回应则 `INSTANCE_IN_USE`。满 5000 ms 无回应再比较旧指针与代次，不能发送或中控阻塞则 `PROBE_INDETERMINATE`。迟到关闭和 Pong 不动新连接，丢失握手重新验证，登录无效不探活。换代不改主控、不自动重跑。
- 旧扩展无宿主配对界面时先提示「升级后重新检查」，最低版本待首个通过联调的构建确定；取消保留当前主控。不自动安装。不可升级或已卸载时由用户主动恢复，重新验证身份与实例、按操作 ID 冻结双区别名；有未结或未知任务先 `REVIEW_REQUIRED`，单独确认强制接管风险。确认丢失只查操作结果；未证实取消成功不解冻，不复制旧权限。
- 帧预算按登录而非 socket；不是模型费用。服务端滚动 60000 ms / 240，本地 60500 ms / 220，类别 `control/registration/mutationReply/readReply/sync` 为 `40/60/30/30/60`，在途每项目 2、整线 8。`queue.reply` 由原请求分类，包括拒绝；停止仍占控制类，重传仍占同步类。
- 样例 `remaining=197`，旧占用 43，首次最多 177；本地已用 60 时最多 160，不重复扣两次。850 ms 仅释放最早一笔，59200 ms 才是旧占用全部滑出。剩余 12、0 均无本地余量，合并只读重查。另含满额、较小服务端上限、缺字段、越界、时序颠倒、重查失败和 `RATE_LIMITED` 单次冷却。缺有效快照展示「正在恢复」，不按满额发送、不循环重拨。

## 3. 实测结果

[运行器](../../tests/remote-owner/run.mjs) 使用临时 HOME、缓存依赖、只读 Go 模块、`-overlay -race -count=1`、回环内存账号和受控 CLI。`passed` 仅指测量项成立，`gap` 是已复现的缺口，`unsupported` 是旧协议不支持。Go 进程正常退出只表示取得了完整计数。

| 场景 | 结果与核账 | 下一阶段 |
| --- | --- | --- |
| [单连接四区](../../src-tauri/src/runtime/tests/fifo/hub.rs#L168) | `passed`：执行端 1、查看端 2、路由 4。跨查看连接同号 2 组，同连接重号 `BUSY` 4 次；收件、保存、CLI 输入、终态各 4，每区输入 1，误投及直发 0 | R2 验正式客户端 |
| [重开 A](../../src-tauri/src/runtime/tests/fifo/hub.rs#L255) | `unsupported`：A 原生重新核对冲突 1 次，发送被拒。旧中控拒绝 3 条挂载相关消息；单独协议探针重置为 1 被拒，104 被接受，旧 106 和延迟读答复仍各生效 1 次。旧登记确认和未知确认各拒绝 1；B 原连接续期、读取各 1；输入 0 | R1a、R2；104 不是原生重开成功 |
| [同机与异机](../../tests/remote-owner/hub_test.go#L53-L202) | `unsupported`：两套相同账号、相同路径、不同设备 ID 的旧绑定各出现 2 个持有者。取消只读核查 2，未确认授权拒绝 2，关系提示拒绝 2，更正提示拒绝 1，错误代次拒绝 4。两个未结任务替换均被拒且保留，新指令 0 | R1a；不是成功配对或更正 |
| [断线后竞争者先连](m5-2.md) | 严格门槛退出 1。在线互斥和原宿主恢复 4 项通过；旧代次拒绝 2，竞争者登记 1，原宿主 0，夹具拦截 4，写入 0 | R1a；仍阻止正式派发 |

### 3.1 300 条待报叠加双查看端（D17）

> **后续：** [R2-03](remote-office-r2.md#r2-03) 已补上写端调度，这一项转为通过。下面是当时的结果，所用的两个旧用例已由[新的积压场景](../../tests/remote-owner/backlog_test.go)取代。

原生用例在 A 两区各预置 150 条经真实结算和原归属检查的历史结果，并非启动 300 个执行。扣住 12 条 ACK 时，两查看端交错读取，B 并行区暂停、提交、开始编辑、保存、移除后仍暂停；B 主区受控 CLI 仅收到一次输入并取消，C 续期一次。反序交付 2 条确认，断线丢 10 条，重连拒绝 10 条旧 ACK，补发 10 次；共发 310 份报告，唯一入账和确认各 300，余量 0，两查看端共 600 条通知，A 无新执行。

- 实际回环执行端发出 363 帧：控制 1、登记/续期 14、变更回执 5、读回执 33、报告 310。两个查看连接请求 16 + 23 = 39，共用另一登录。回环无超期或提前拒绝；测试夹具仅对该执行端限流记录两次模拟窗口滑出，实测窗口峰值 203。产品没有分类预留，不能把测试控速算作产品保证。
- 可控时钟把实际帧顺序压入同一虚拟窗口，直接调用旧 `Server.limited`：执行端准入 240、超额 123；查看端准入 39、超额 0，另测可用 201。填满后 59999 ms 仍受限，60000 ms 两个登录均可再次准入。单独 300 帧突发为 240 / 60。**超额是限流器调用计数**，真实旧连接首次超额即关闭，并非在同一条线上收到 123 次错误。
- **`gap`**：A 单项目已观察到 12 条不同执行在途，超过 2 / 8 目标。没有证明读写配额隔离、自动排空或重试公平；R1a 检查握手和查看端限频，R2 验单写端调度，再由 R6 验持久补报。

<a id="d16-slow-write"></a>
### 3.2 A 慢写时 B 停止与 C 续期（D16）

> 以下是 R0 原始测量，不作为现行预期。2026-12-27 [R1c-01 复测](remote-office-r1c.md#r1c-01) 已将旧协议屏障移到 `SaveDirectoryStatus`，要求 B 的查看端回执与 C 的新序号在释放 A 前均可见。新运行器视旧 `gap` 为失败，保留本节数值作对照。

[写入屏障](../../tests/remote-owner/r0_test.go#L23-L158) 只阻塞 A 的一次真实 `Store.updateWorkspaceStatus → Repository.Save` 调用。三个目录共用执行端 socket。确认 A 已进入仓储后，由查看端发旧 `task.stop`，同一执行端发 C 的新状态，200 ms 后释放 A。B 从查看端发请求计至执行端收件和查看端收到精确 `task.stopResult`；C 从发状态至收到匹配登记确认。检查 C 已提交序号、A 会话、B 原执行和无新指令。

| 轮次 | A 保存 ms | B 收件 ms | B 回执 ms | C 确认 ms | 释放前 B / C 完成 |
| --- | ---: | ---: | ---: | ---: | --- |
| 1 | 201 | 201 | 202 | 202 | 0 / 0 |
| 2 | 201 | 202 | 203 | 203 | 0 / 0 |
| 最终样例复测 | 201 | 201 | 202 | 202 | 0 / 0 |

**`gap`**：屏障期间 `statusAdmission` 与 `Store.mu` 均被持有；查看端鉴权读 `Store.View`，执行端读循环还在处理 A。释放后 B 收件与回执、C 续期各一次。此处是**内存仓储接口的受控慢写**和旧协议对端回执，不是 SQL 性能、原生取消耗时或隔离成功。没有配置可丢弃 MySQL 测试库；真实行锁、连接池等待、数据库重启、失败/撤权交错均未测。R1c 要求屏障仍未释放时 B 和 C 均完成。

## 4. 复现与未测范围

- 从 ZoneCode 根运行 `npm run test:remote-runner`（12/12，含输入完整性与假通过反例）、`npm test`（41/41，含前者）。`cargo test --manifest-path src-tauri/Cargo.toml --locked --offline --lib remote::registration::tests:: -- --test-threads=2` 检查旧登记与严格回执（114/114）。版本、桌面与聊天类型检查、Rust 格式、Go 格式和 Clippy 均通过。
- 显式设置 `ZONECODE_CONTROL_DIR` 指向本地中控 `server` 模块。运行 `npm run test:remote-r0`（旧路由 1 passed、慢写 1 gap）、`npm run test:remote-hub`（1 passed、1 gap、2 unsupported）、`npm run test:remote-owner -- --require-persistent`（预期退出 1，`M5.2 blocked`）。若变更了行为，更新对应阶段的正向用例与计数，不能删除失败证据或仅查退出码。
- 同环境复测 `test:office`、`test:reconnect`、`test:cross`、`test:queue-photos`、`test:queue-reports` 五个 npm 脚本各 1 项通过。依次观察双区撤权 2、重连输入 1、交叉输入 14、图片输入 2、报告 9 帧 / 8 个执行 / 8 个通知 / 7 次本地推送。扩展定向编译后 Node 测试 1/1，Web Vitest 1/1 及 `tsc --noEmit` 通过，小程序 Node 测试 1/1。
- 全仓 `node --test tests/verify.test.mjs` 本轮为 16/18；Z27、Z36 报历史行号越界。已定位到会话菜单 `HistoryActions.tsx`、已删除的 `reset-context.spec.ts` 及 `attachments.spec.ts` 的旧引用，不属于远程办公改动。未关闭链接检查，也未覆盖并行工作树。
- [现有 HTTP 客户端](../../src-tauri/src/remote/service.rs#L145-L177) 直连、禁重定向和自动重试、12 秒超时；直接依赖为 `reqwest 0.12.28` 的 rustls 及 `tokio 1.54.2`。锁文件尚无 WSS 客户端。R2 候选为本地缓存的 `tokio-tungstenite 0.29.0`（MIT）与 `tungstenite 0.29.0`（MIT 或 Apache-2.0），支持 rustls 根、限制帧/消息和 Ping/Pong/Close。R0 仅核对源码，未引依赖；R2 应锁版本、复核许可，验证证书和固定线路、直连代理策略、握手期限、取消回收、单写控制帧与限流退避。
- 未做真实用户登录、生产中控连接、线上换绑、真机、独立进程接管、批量和审批、真实推送、打包、安装或发布。本报告不将任何模拟输入记作上述验收通过。
