# ZoneCode 远程办公开发清单：文件、方法与验收

> 2026-12-24 · 对照 ZoneCode `0.1.18`（`b40d76e`）、本地中控、VS Code 扩展、Web、Android 和小程序源码编写。**[R0 基线与跨工程样例](verification/remote-office-r0.md)和 [R1a](verification/remote-office-r1a.md)（目录身份与主控存储、设备关联与产品身份、授权与切换、挂载与进程交接）、[R2](verification/remote-office-r2.md)（常驻连接、按目录登记、发送额度与补报、设备与项目界面）已完成；[R3-01](verification/remote-office-r3.md#r3-01)、[R3-02](verification/remote-office-r3.md#r3-02) 和 [R3-03](verification/remote-office-r3.md#r3-03) 已通过隔离验证，R3 尚未真机验收。[R1b-01](verification/remote-office-r1b.md) 批量挂载与续期已通过隔离验证。[R1c-01](verification/remote-office-r1c.md#r1c-01) 已改为按目录条件提交，[R1c-02](verification/remote-office-r1c.md#r1c-02) 三目录屏障已通过 20 次，存储接口通过，实际数据库未测。[R4.1](verification/remote-office-r4-1.md) 已通过跨端队列、会话交接及普通提问隔离回归，未测真机。[R4.2](verification/remote-office-r4-2.md) 独立权限审批与双端竞争已通过隔离验证，未测真机。[R5-01](verification/remote-office-r5-01.md) 图片传输、预览隔离和 D16 真实慢上传、[R5-02](verification/remote-office-r5-02.md) 语音去重、模型隔离和工具进度已通过本地验证，未测真机。[R6-01](verification/remote-office-r6-01.md) 已验证重启补报、单次入库和旧协议通知去重；[R6-02](verification/remote-office-r6-02.md) 已验证跨端通知与本机历史；[R7-01](verification/remote-office-r7-01.md) 已逐项回放隔离场景；[R7-02](verification/remote-office-r7-02.md) 分列跨工程检查、浏览器对照、四档合成负载与双 CLI 实测；[R7-03 最终验收报告](verification/remote-office-r7-03.md) 汇总分阶段证据、首败、修复和剩余限制。R7 未复测独立 MySQL、真机与生产投递，以下清单不能当作上线证明。** 配套[产品与协议方案](phase2-remote-office-implementation.md)、[首轮评审 V01–V11](phase2-remote-office-implementation.md#review)和[二次评审 W01–W07](phase2-remote-office-implementation.md#review2)。

## 1. 怎么按本文实施

**首个可用版本只验证一件事：** 一台电脑用一条连接登记 A、B 两个项目。手机向 A 的并行区发一条文字，电脑只执行一次，手机能停止或查看最终回复。A 下线、重开或换主控，B 仍然可用。不能用「设备已在线」或「收到了任务完成通知」代替这条验收。

<a id="task-order"></a>
### 任务顺序与依赖

共 **11 批、26 个任务单元**。按表中顺序串行，R4.1、R4.2 各自作为一个任务，其他批次按行内编号拆分。前 4 批共 14 项，到 R3-03 验收手机文字闭环。每个编号对应下方同名小节，按 **文件与方法 → 失败分支 → 验收证据** 执行。不要按 `R1a/b/c` 字母排序，R1b、R1c 在 R3 之后。D 编号对应[主方案的验收矩阵](phase2-remote-office-implementation.md#acceptance)。

| 顺序 | 批次与任务编号 | 主要工程 | 完成条件 / 下一批的前提 |
| --- | --- | --- | --- |
| 1 | [R0](#r0) · R0-01 → R0-02 → R0-03 | Z、G、E | 复现原问题，形成双端帧契约、三端目录样例和旧端兼容表；不得用预期结果代替实测 |
| 2 | [R1a](#r1a) · R1a-01 → R1a-02 → R1a-03 → R1a-04 | G、E、Z | D06、D07、D14、D21，R1a 侧 D04、D09、D19、D22；持久主控与单连接准入正确，慢库只记基线 |
| 3 | [R2](#r2) · R2-01 → R2-02 → R2-03 → R2-04 | Z、G | 接通常驻、进程交接、单写端、五类额度和待报处置，完成 D02、D04、D09、D12、D13、D17–D19、D22 |
| 4 | [R3](#r3) · R3-01 → R3-02 → R3-03 | Z、G、W、M、A | D03、D15、D23，真机验证一次投递、一次输入、可读回复和等待中的停止。**首版交付界线** |
| 5 | [R1b](#r1b) · R1b-01 | G、Z | D10，逐项与批量判定一致，丢分块不撤权 |
| 6 | [R1c](#r1c) · R1c-01 → R1c-02 | G | D16 慢库分支通过，补测 D05、D07、D08。不能将全量保存直接移到锁外 |
| 7 | [R4.1](#r4-1) · 队列、普通提问和会话 | Z、G、W、M、A | D05、D11、D20 提问部分；旧目标失效、暂停不被自动解除 |
| 8 | [R4.2](#r4-2) · 独立工具审批 | Z、G、W、M、A | D20 审批部分、D23 兼容回归；多端竞争最多一个决定写入 |
| 9 | [R5](#r5) · R5-01 → R5-02 | 全端 | D16 真实上传分支，资源隔离、模型及语音去重 |
| 10 | [R6](#r6) · R6-01 → R6-02 | 全端 | D08、D17、D18，原执行补报和通知去重；不能到此阶段才落盘结果 |
| 11 | [R7](#r7) · R7-01 → R7-02 → R7-03 | 全端 | D01–D23 整体验收，报告兼容、压力、恢复与未测环境 |

每一批先运行对应隔离用例。R0 可记录基线失败；R1a 起，归属不能证明、错误路由、新旧主控同时可写、任务重跑或隐私泄露都不能算通过。缺真机、测试库或外部通知条件时单列未测，不能把编译通过标记为联合验收完成。此清单不授权发布、安装、生产迁移或真实账号换绑。

### 1.1 文件定位约定

表格中的前缀代表以下工程根目录。跨工程文件写相对路径，不把相邻仓库纳入桌面构建。实施时只在所属工程变更，不能编辑 `dist`、`build`、发布快照或已安装扩展。

| 前缀 | 路径 | 负责范围 |
| --- | --- | --- |
| Z | `ZoneCode/`；Rust 表中 `Z:remote/` 等简写从 `src-tauri/src/` 开始 | 桌面端、原生队列与隔离联调 |
| G | `lls-remote-workspace/server/internal/control/` | Go 中控，账号、主控、路由和持久化 |
| E | `claude-code-config-helper-new/src/remoteWorkspace/` | 现有扩展的设备身份、握手和队列授权 |
| W | `lls-remote-workspace/web/src/` | Web、WAP、电脑多窗口及 Android 内嵌工作台 |
| M | `claude-code-config-helper-weichat/` | 微信小程序 |
| A | `lls-remote-workspace/android/app/src/main/java/dev/zhineng/workspace/` | Android WebView 外壳和通知跳转 |

**标注规则：**「改」「复用」指基线已有文件或函数；「新增」「拟」指计划引入的文件、接口、测试或类型。新增文件行中所有符号均为建议命名。同一文件混合变更时，明确标出新增方法。下方编号是实施批次，不是已写入外部任务系统的任务 ID。

### 1.2 开工前先分清哪些功能还没有

- 常驻连接已由 [R2-01](#r2-01) 接入，已授权并打开的目录由 [R2-02](#r2-02) 登记。`test:connection`、`test:remote-hub` 的积压场景和 `test:queue-task`、`test:queue-replies`、`test:queue-waits` 都走桌面进程自己的连接。手机侧使用隔离协议连接，真机未测。
- [共享 Intent](../src-tauri/src/runtime/shared.rs) 已接入提交、查询、编辑、停止和[共享回复](verification/remote-office-r3.md#r3-02)。当前只读本会话经核实的结果，不等于同步全部聊天历史。
- [执行端帧入口](../src-tauri/src/remote/registration/operations.rs) 对 ZoneCode 只开放队列操作和[只读等待提示](verification/remote-office-r3.md#r3-03)，不开放手机答题或工具审批。旧扩展仍可使用自己的 `task.stop`，不是 ZoneCode 的备用路径。
- [现有授权写入](../src-tauri/src/runtime/stream/controls.rs#L755-L793) 对共享请求只允许 `Respond`。权限审批需要单独的原生授权类型与最后写入校验，不能简单移除条件。

<a id="r0"></a>
## 2. R0：先固定可重复验证的基线

### R0-01 · 让运行器能区分复现、验收和不支持

| 文件 | 具体改动 |
| --- | --- |
| 改 Z `tests/remote-owner/run.mjs` | 保留现有 `--require-persistent` 严格失败语义。将当前分支选择提取为拟新增 `selectProbe(argv)`；用 `prepareOverlay(probe)` 将需要的共用夹具和本次 Go 测试映射进临时目录。`assertEvidence(report, expected)` 同时核对测试名、实际执行场景、正反向计数和退出码，不能只搜索是否出现 `GAP` |
| 改 Z `tests/remote-owner/ownership_test.go` | 保留 `TestZoneCodeDirectoryOwnership`、`zcVerifyDelivery`、`zcDisconnect` 原始观察；增加 `zcRouteFor(dir, area, conversation, version)`，不再所有样例共用固定目录。在线互斥、原宿主重连、竞争者先连分别记录 |
| 新增 Z `tests/remote-owner/hub_test.go` | `TestZoneCodeHubRoutes`、`TestZoneCodeSameSocketRemount`、`TestZoneCodeReportBacklog`、`TestZoneCodeDeviceGrouping`。执行端一个、查看端两个，明确计数连接角色；基线不支持的消息记录 `unsupported`，不可伪造通过 |
| 改 Z `tests/remote-owner/cross_test.go`、`reconnect_test.go`、`reports_test.go` | 复用 `TestZoneCodeCross`、`TestZoneCodeReconnect`、`TestZoneCodeReports` 的原生夹具与收包断言。提取共用模拟时钟、故障点和执行输入计数；避免拷贝真实任务、原始日志 |
| 改 Z `package.json`、`tests/verify-inventory.mjs` | 拟增 `test:remote-hub`，由同一运行器选择小场景；新 Rust 忽略测试逐个登记到 `controller` 组，不纳入普通离线单测。适配器不能改写中控工作树或拉取依赖 |

测试运行器继续使用临时 HOME、离线依赖、只读 Go 模块、回环模拟账号和受控 CLI。只有专门的持久化验收使用可丢弃测试库；没有测试库则明确标「未验证」，不能用内存重建冒充数据库重启。

### R0-02 · 四组必测输入与断言

| 用例 | 输入 | 通过标准及应记录的量 |
| --- | --- | --- |
| 单连接四区 | A、B 各有主区和并行区，主区地址都叫 `main`；两查看端碰巧使用相同 `requestId` | 仅一条执行端连接；四个目标分别确认；收件、保存、CLI 输入和终态逐项对账。同一查看连接并发复用同一请求号时，按中控现有行为返回 `BUSY` 而非覆盖另一条 |
| 同连接重开 A | A 已发到 87，B 发到 103；卸载 A，立即重开，插入旧状态、旧答复、旧挂载确认和旧卸载 | 首个新状态序号至少 104 且成功；旧消息生效 0 次，即使带更大序号也无效；B 不换 `epoch` |
| 300 条积压 | 预置同一项目两个区域共 300 条合法待报，延迟和丢弃部分确认，模拟重连；B 发停止、C 发续期 | 原始执行不增加；峰值低于服务端窗口；在途条数有界；停止与续期按期处理，恢复确认后积压清零。用合成时钟，不靠真实等待数分钟 |
| 同机与异机 | 相同账号及规范目录，分别模拟同机两应用不同 ID、两台电脑不同 ID、用户取消、已有两条旧绑定、更正分组 | 同组一位主控，异组互不干扰；取消不产生授权；纠错不能复制旧权限或遗漏未结任务 |

### R0-03 · 冻结跨工程契约和第二轮复现输入

1. 固定第 3 节的原始帧、能力位、错误码与查看端版本表。补充同进程延续、不同进程探活、过期延续凭据、两次并发换代、握手额度足够/不足/异常，以及旧扩展没有配对 UI 的输入。未实现的目标先标未支持，不能用模拟成功作为生产证据。
2. 按[目录契约](#directory-contract)准备三端同内容样例，保留原 URI 与预期规范结果；Windows 盘符和远程 authority 必须覆盖。用现有 `BindingKey` 先演示原路径键为何不同。再固定旧路由不能改写、候选不能自动授权的预期。无需扫描个人项目。
3. 使用可控时钟复现 300 条积压叠加多端读取、编辑和停止。区分执行端入站限额与查看端限频。测一次 A 慢数据库写入时 B 的停止延迟，记录基线；隔离慢库的成功断言归 R1c。
4. 记录旧版扩展与中控构建号、每端实际能力、升级提示与例外恢复预期。最低兼容扩展版本由首个通过新协议实测的构建确定，未验证时标「待发布」，不填写猜测值。

R0 产出建议落在 `docs/verification/remote-office-r0.md`：版本与源码基线、协议矩阵、实测/未测、观察失败与拟修阶段。当前 [M5.2 复测](phase2-remote-office-implementation.md#m52-baseline) 中原宿主断线后竞争者能登记，严格检查退出 1；必须保留该基线。R0 不部署生产中控，不切换真实设备的主控。

<a id="protocol"></a>
## 3. 先冻结协议，再分工程实现

### 3.1 新旧字段如何相处

完整逐帧要求见[主方案](phase2-remote-office-implementation.md) §5.2.1。建议新增 G `host_protocol.go` 和 Z `remote/protocol.rs`，两边使用相同的合成样例。定义下列五个层级，不能用一个 `version` 同时代表五件事。

| 名称 | 生成方与作用域 | 消费点和失效条件 |
| --- | --- | --- |
| `ownerRevision` | 中控持久分配。按设备组和目录单调递增，授权、转移、撤权、纠错都更新 | 阻止旧宿主取得新任务。普通重连不变。撤权后保留最后版本，不能删除记录再从 1 开始 |
| `epoch` | 服务端握手产生，一次连接一次 | 新连接不接受旧 socket 的任何确认。桌面另持有本地连接 UUID，以免迟到的连接关闭回调改变当前连接 |
| `mountId` | 桌面管理器按同一 `epoch + bindingId` 递增，编码为规范非零十进制字符串，断线换代后才可重置 | 同连接关闭、重开也能识别迟到业务帧；两区共用挂载。中控保留已卸载最高代次，按数值比较而非字符串排序 |
| `targetVersion` | 已成功确认的远端区域目标版本，当前初始值 1。拟由中控在区域切会话时递增并回传 | 不用物理连接变化代替切会话。版本持久保存，客户端不能固定写 1。普通重新挂载同一业务目标不改变其持久结果归属 |
| `seq` | 执行端统一写循环分配本次连接状态序号。记录消息、任务回执与队列版本另计 | 中控逐区域比较 `seq`。先检查版本与挂载，再比较序号，不能让高序号的旧消息污染新挂载 |

**三类关联必须分开：**

- 实时路由 `LiveRoute`：设备身份、`bindingId + ownerRevision + epoch + mountId`、工作区、区域、会话、目标与版本。短期权限、浏览编辑、停止、审批和文件预览均使用它。
- 持久业务归属 `ReportScope`：原账号与线路、设备 ID 及身份版本、目录绑定与归属版本、项目和区域、原业务目标与版本、原队列。保留 [Pin::scope](../src-tauri/src/remote/registration/operations.rs#L123-L144) 的必要输入，**不含** socket、`epoch`、`mountId`、前台标签。升级时区分原格式与新格式，不能把无法识别的旧项当作当前项目结果。
- 业务去重 `SubmissionKey` 和 `RunKey`：前者使用稳定范围、队列与 `submissionId`，后者使用稳定范围、条目与实际 `runId`。`browserId + requestId` 只标识在途通信，不承担任务幂等。相同提交号、不同内容返回冲突。

### 3.2 建议接口与严格解码

| 文件 | 方法及改动 |
| --- | --- |
| 改 G `http.go` 的 `Server.routes`、`decode`、`authenticateComputer` | 保留旧接口和未知字段拒绝。拟增独立的 `registerHostRoutes`，用版本化请求结构；同时校验原账号、设备和新增宿主身份，不接收客户端自报的账号归属 |
| 改 G `socket.go` 的 `Server.upgrade`、`Peer.read`、`Peer.handle` | 双方声明支持再启用新消息；在升级阶段确认宿主，服务端 `hello` 回传实际能力和实例标识。只有服务端声明能力，不代表此客户端已协商成功 |
| 新增 G `host_protocol.go` | `decodeHostFrame` 先读有界类型，再按协商版本严格解码；`validateMount`、`validateRoute`、`replyRoute` 校验和回显原路由。不要给所有旧 `Frame` 增加可省略字段后用零值表示通过 |
| 新增 Z [protocol.rs](../src-tauri/src/remote/protocol.rs) | **已实现。** `Negotiated::from_hello`、`HostFrame::decode`、`RouteProof::matches`、`RouteProof::matches_ack`、`FrameBudgetSnapshot::read`。解码前分别限制控制帧与批量帧大小，对缺字段、重复键、错误类型、未来版本和非当前挂载给出稳定错误码 |
| 改 Z [registration.rs](../src-tauri/src/remote/registration.rs)、[operations.rs](../src-tauri/src/remote/registration/operations.rs)、[reports.rs](../src-tauri/src/remote/registration/reports.rs) | **已实现，只保留新格式。** 没有发布过使用旧帧的 ZoneCode，中控也不再接受，所以没有按版本分支。旧帧一律报 `HOST_PROOF_REQUIRED`，不降级重试 |

**查看端兼容具体选型：** 新查看端从中控取得与其连接及本轮读取绑定的 `viewRevision`，敏感写操作原样回传。中控按原查看证据找到 `LiveRoute`，不从当前目录反推旧请求。旧查看端若不能回传，只有在其既有目标字段足以排除旧挂载时才允许写入；否则只读并提示升级。不要为了兼容旧查看端而在每次重挂时递增持久业务 `targetVersion`，这会让正常重连后的待报永久失配。R3 优先升级实际联调的查看端，其他端按协商能力开放。

建议固定兼容性样例：合法逐区状态、同连接旧挂载、旧主控大序号、缺归属的旧帧、错误 `relayId`、旧版 `run.saved`、同目标新连接补报、新会话旧审批。样例只含合成 ID；Go、Rust 及查看端各自保留同版本测试输入和期望结果，不使用跨仓库运行时文件依赖。

<a id="r1a"></a>
## 4. R1a：中控身份、归属与逐项目挂载

### R1a-01 · 存储结构和事务边界

**已实现（2026-12-24），旧入口已在 R1a-02、R1a-03 接入。** 下表按实际代码更新，与原方案的差异和测试结果见[验收记录](verification/remote-office-r1a.md)。持久主控与实时持有者必须分开；不要因为清理离线工作区缓存、会话过期或删除最后一个在线区域而删掉主控事实。

| 新增记录 | 唯一键或索引 | 最少保存内容 |
| --- | --- | --- |
| `device_memberships` | 账号范围内 `computerId` 唯一，按 `deviceGroupId` 可查 | 设备组、机器身份版本、关系修订、已确认为不同电脑的记录。一个中控数据库就是一条线路，不另存线路字段；没有记录的电脑自成一组 |
| `host_instances` | `hostId` 唯一，按账号与设备关联 | 产品、电脑 ID、实例凭据验证材料、实例版本、撤销时间。不得存可直接使用的宿主明文密钥 |
| `directory_owners` | 账号、设备组、规范目录键唯一；`bindingId` 唯一 | 规范路径、主控 `hostId`、`ownerRevision`、授权状态、双区目标版本。键命中后再核对完整目录归属 |
| `ownership_operations` | 账号与 `operationId` 唯一 | 请求摘要（覆盖变更类型、期望版本和用户的选择）、提交后的版本及最小结果；不存一次性秘密。不允许同 ID 改参数再执行 |
| `ownership_unresolved` | 原目录、原主控版本、区域、原执行或投递 ID | 在途、未知、已核对、用户接受风险的处置状态与修订。不能只看旧 `Workspace.Active` 或某一张在线表 |

| 文件 | 方法与实施要求 |
| --- | --- |
| 改 G `schema.sql`、`repository.go` | 通过 `MySQLRepository.Migrate` 对应的显式迁移创建表与唯一索引，`verifyOwnershipSchema` 检查结构。`Load` 不加载归属；`Save` 只在带 `OwnerCommit` 时写入，未加载的目录不会被当成空并删除。保留 `AcquireController` 单中控进程约束，不能假定它提供产品主控互斥 |
| 新增 G `ownership_repository.go` | `loadOwnership` 按目录候选或整个账号读取，`persistOwnership` 先锁账号行，再加锁重读并与判断时的内容比较。归属、别名、操作回执和两区路由在同一事务提交，提交后才发通知；提交回执丢失时由 `ownershipSaved` 按操作 ID 核对。内存测试后端使用相同判断 |
| 改 G `model.go`、`workspace_cache.go` | `State.OwnerCommit` 随路由行一起保存，`overlayLocked` 合并冷热数据。检查 `Store.updateLocked`、`directoryStateLocked`、`updateDirectory`、`noteWorkspaceChangesLocked`、`ownerGone` 与 `evictOffline`。SQL 工作区有冷数据，不能只枚举 `state.Workspaces` 判断所有同级目录；热缓存失效不等于撤权 |
| 新增 G `ownership_service.go`、`ownership_relation.go` | `ResolveDeviceGroup`、`PlanRelationChange`、`ApplyRelationChange`、`PlanOwnerChange`、`CommitOwnerChange`、`OwnershipOperation`、`CheckDirectoryAccess`。封装账号、设备组、规范目录和宿主检查。每次变更返回带版本的结果，错误不写部分状态 |

**事务验收：** 操作提交成功但 HTTP 回包丢失，按相同操作 ID 查询原结果；双请求并发只有一个能基于原修订成功；第二个区域更新失败不能留下第一项新归属；中控重启后读取同一归属，实时连接为空。设备合并涉及多个目录时按稳定顺序锁定，先解决冲突再整体提交；不能让部分目录复制两份授权。

<a id="directory-contract"></a>
#### 目录身份契约与迁移（W02）

先定[目录规则](phase2-remote-office-implementation.md#directory-key)，再建唯一索引。`workspacePath` 继续逐字匹配原客户端的 `BindingKey/Scope`、`target` 和回执；`directoryKey` 不能替代消息路由。只有用户明确提交的目录可参与候选查找，不能先上传本机所有项目路径。

| 文件 | 现有入口与拟新增方法 |
| --- | --- |
| Z `storage/projects.rs`、新增 `remote/directory_key.rs` | 保留 `Store::office_directory` 接口。`describe_root`、`directory_identity_v1` 对已验证的真实根输出原 URI、平台、大小写和 Unicode 比较方式；不确定报告 `unknown`。`remote/routing.rs::classify` 用 `may_match` 查冲突，绝不打开中控给出的文件路径。`describe_root` 随登记了实例的授权请求发送 |
| E `service.ts`、`localState.ts`、新增 `directoryKey.ts` | 保留 `workspaceURI`、`remoteHostScope` 的远程主机信息；`describeWorkspaceRoot` 随授权和归属查询发送。使用原生工作区宿主的真实目录；不能用本机 UI 所在电脑代替 SSH、容器或其他远程宿主 |
| G `model.go`、新增 `directory_identity.go` | 保留 `ValidatePath`、`BindingKey`、`Scope` 旧语义。`parseDirectoryURI`、`normalizeSegmentsV1`、`candidateKeyV1` 从原始 URI 在路径清理前检查编码；中控独立计算，不接受直接上报的键作为授权凭证。`legacyDirectory` 让旧规则接受、v1 拒绝的写法仍能进入候选核对 |
| G `schema.sql`、`repository.go`、新增 `directory_aliases.go` | `directory_owners` 唯一键用账号、设备组、最终 `directoryKey`。`directory_aliases` 只存已确认的原路由、精确键、候选键、归属和当时的卷信息。旧记录不建第二份索引：`indexRoutes` 每次直接读 `workspaces`，含冷记录和已解绑记录，不改原键或主动授权。同一账号的归属写入由账号行锁串行化 |

**规范数据而不是重写 URL。** 比较对象采用版本、scheme、完整 authority、根类型和有序路径段组成的结构，固定字段顺序与 UTF-8 字节长度编码。`file` 的本地根区分 Windows 盘符与 POSIX 根；`vscode-remote` 保留原 authority，不能去掉主机再比较。拒绝用户信息、查询、片段和无法无歧义解析的输入。读取原始转义路径，按字面 `/` 切段后解码一次，不能对 `url.Parse` 已解码的 `Path` 再解码。Windows 盘符大写，非根尾斜杠去除，其他段保留原大小写和 Unicode。

精确键保留码点；中控另以 NFC 和固定版本 Unicode 大小写折叠生成候选索引。候选相等只代表需要核对：已证明是同一目录才登记别名；仅大小写或组合形式不同且不确定时返回 `DIRECTORY_REVIEW_REQUIRED`，不发第二份授权。确认是两个敏感卷上的不同目录后应记录区分证据。旧端不能上报比较方式时也执行候选查询。迁移重跑必须幂等，旧目录冲突不自动选赢家。

| R0 合成输入（两边同一设备组，除非另注） | 三端共同预期 |
| --- | --- |
| Windows `file:///C:/work/` 与 `file:///c%3A/work` | 同一精确目录，旧路由原文各自保留 |
| `file:///demo/中文%20(a)@+` 与 `file:///demo/%E4%B8%AD%E6%96%87%20%28a%29%40%2B` | 同一目录。`+` 与 `%20` 不相等 |
| `file:///demo/%2520` 与 `file:///demo/%20` | 不同路径段，不能重复解码 |
| `/Demo` 和 `/demo`，以及 `é` 与 `e` 加组合重音 | 候选命中，按真实文件系统证据判定，歧义需用户确认 |
| `vscode-remote://host-a/work`、`vscode-remote://host-b/work`、`file:///work` | 三个不同来源，不能按路径合并 |
| `%2F`、`%5C`、`%00`、`%2e%2e`、不完整百分号、无效 UTF-8、内部连续斜杠 | 拒绝，不产生新主控或别名 |

G `directory_identity_test.go`、Z `remote/directory_key.rs` 测试模块、E `__tests__/directoryKey.test.ts` 分别运行同版本样例 [directory-key-v1.json](../tests/remote-owner/directory-key-v1.json)。断言比较结果、候选状态、原路由未改及并发授权最终条数；不能只比较三端输出的字符串看起来相似。

### R1a-02 · 设备关联与产品身份

已完成，实测见[验收记录](verification/remote-office-r1a.md#r1a-02)。下表为实际文件与方法，接口和错误码见中控工程 `docs/directory-ownership.md`。

| 文件 | 方法与改动 |
| --- | --- |
| 新增 G `host_http.go` | `issueHostEnrollment` 发一次性挑战，`confirmHostEnrollment` 签发实例凭据；同一产品的第二个实例须由 `verifyAccount` 复验账号密码。`authenticateHost` 验账号、机器、实例、版本和撤权，失败不触碰在线表。`linkDevices`、`correctDevices` 管理同机与异机关联，`previewDevices` 先列出全部受影响目录 |
| 改 G `ownership_service.go`、`ownership_relation.go`，新增 `ownership_recovery.go` | `EnrollHost` 取代原 `SaveHostInstance`。`PreviewDirectory` 说明一个目录由谁占用、下一步是什么。`BeginRecovery`、`ConfirmRecovery`、`CancelRecovery`、`RecoveryStatus` 处理旧产品无法升级的例外 |
| 改 G `http.go`、`socket.go`、`workspace_cache.go`、`live_status.go`、`remote_queue.go` | `ensure` 经 `updateRoute`、`guardRoute` 在同一把锁内判断归属并写入；握手回传 `hostId`；归属和暂停状态在心跳、派发、解绑时都会核对。`computers`、`workspaces` 增加只供展示的归属摘要。`legacyRefusal` 让旧扩展只搁置一个目录，不断开整个窗口 |
| 改 E `localState.ts`、`client.ts`，新增 `hostPairing.ts` | `loadHostInstance`、`saveHostInstance` 在扩展安全存储单独保存实例凭据；`remoteRequest`、`remoteSocket` 以请求头传递，不进 URL 或日志。`enrollHost`、`relateComputer`、`reviewDevices` 完成登记和提问 |
| 改 E `service.ts` | 登录时可「关联本机已有记录」，不借 `/recover` 分享机器凭据。`setup` 遇到同路径的另一台电脑先问清关系，再授权当前目录。已升级窗口下次连接时自动登记，403 只换新一次 |
| 改 Z [remote/mod.rs](../src-tauri/src/remote/mod.rs)、[remote/service.rs](../src-tauri/src/remote/service.rs)、[remote/routing.rs](../src-tauri/src/remote/routing.rs) | `Office::enroll_device` 只在用户确认后创建电脑，`Office::enroll_host` 登记本应用；两份凭据分开存入系统凭据库。电脑记录被其他应用恢复后，`Office::refresh` 停用旧凭据，由下一次确认重新登记。`classify` 不再把「凭电脑凭据就能认领」当作归属，已确认的其他电脑不算冲突 |
| 新增 Z [remote/ownership.rs](../src-tauri/src/remote/ownership.rs)、[OfficeOwnership.tsx](../src/settings/OfficeOwnership.tsx) | `inspect`、`plan_answer`、`relate`、`take_over`（原 `recover`，R1a-03 起也处理切换和强制接管）逐步执行，每步保存操作号，回包丢失只查询。界面显示占用电脑、最低版本、受影响目录和待核对任务 |
| 改 W `locales/errors.ts` | 目录暂停期间，网页用七种语言说明暂时不能发送的原因。其余查看端适配见 R3、R4 |

**异常分支：** 存在不同 ID 的同路径时，明确选择前不提交目录授权。同机合并保留原电脑记录与各自凭据；异机持久保持两组；两种回答都能更正，更正须再次输入密码。主机名、IP、文件路径和自报产品都不是同机证明，「确认同一台」要求双方都已登记实例。「这台机器离线」不会签发新主控。

#### 已有扩展如何迁移（W03）

- **判定。** `directory` 接口返回 `authorize`、`owned`、`pair`、`transfer`、`upgradeRequired` 或 `needsReview`，并给出最低兼容版本。首个通过真实配对联调的扩展是 **3.2.167**，只作提示；实际只看有没有有效实例。
- **优先升级。** 界面显示占用电脑、目录、最低版本及「升级后重新检查」。扩展升级后自动登记，旧绑定不变。两款产品确认同机后，目录仍归原应用，用户可按 [R1a-03](#r1a-03) 切换。不自动安装或替换扩展。
- **例外恢复。** 仅在已卸载或无法升级时由用户主动进入。复验账号密码后，按操作号暂停该目录全部写法的双区新派发 10 分钟，并列出未结任务；旧应用的本地队列无法核实，一律列出。用户须单独接受这份清单，清单一变就要重新确认。不生成冒充旧实例的凭据，也不转移旧任务。
- **收尾。** 取消或超时后旧应用照常继续。已提交则保持新归属，旧 `ensure`、心跳换路径写法也被拒绝。其他目录、项目和机器不受影响。发布顺序为中控、扩展、ZoneCode、查看端。

**留给后面的任务：** `hostBindingV1` 与逐目录挂载（R1a-04）。正常切换和解除后重新授权已由 [R1a-03](#r1a-03) 完成。

<a id="r1a-03"></a>
### R1a-03 · 授权、接管、撤销和解除后重新授权

**已完成（2026-12-25），实测见[验收记录](verification/remote-office-r1a.md#r1a-03)。** 严格归属检查首次通过。以下为实际文件与方法，接口、错误码和未完成任务的判定见中控工程 `docs/directory-ownership.md`。所有改变主控的请求都要有已验证的产品实例，普通任务、浏览端消息和自动重连调用不到。

| G `ownership_http.go` 方法 | 接口 | 约束 |
| --- | --- | --- |
| `previewOwnership`、`previewBinding` | `POST directory` | 返回归属、版本、未完成任务、可用动作和 5 分钟有效的确认标识。对方在线时先索取它的完整队列。不返回其他产品的凭据或任务正文 |
| `authorizeDirectory` | `POST authorize` | 一次建立归属和双区路由。解除过的目录沿用原记录，先核对留下的任务，版本不清零 |
| `transferDirectory` | `POST transfer` | 暂停 → 询问原产品 → 重新核对 → 提交，都在一个请求内。有任何未完成或无法核实的任务就恢复原产品，返回 `REVIEW_REQUIRED` |
| `forceTransferDirectory`、`confirmRecovery` | `POST transfer/force`、`recovery/confirm` | 先验证密码并暂停，再单独接受精确清单。清单变化须重新确认；普通切换不能接受风险 |
| `cancelRecovery` | `POST recovery/cancel` | 恢复原产品；已提交的只返回已提交 |
| `revokeDirectory`、`ownershipOperation` | `POST revoke`、`GET operations/{操作号}` | 解除只限当前主控或网页上的账号本人，保留历史和未完成记录。查询不执行写入 |

**旧入口怎么接入：**

| 位置 | 做法 |
| --- | --- |
| G `http.go` `ensure`、`unbind`；`workspace_cache.go` `updateRoute`、`retarget`、`guardRoute` | 登记和归属判断在同一把锁内完成。先撤权再用旧 `confirmed=true` 登记，同样要核对未完成任务。同一产品换会话只更新区域目标，归属版本不变 |
| G `http.go` `withdraw`、`releaseReceiver`、`endWaiting` | 提交后移除旧接收端，立即答复等待中的队列操作、停止、提问、预览和文件请求，释放编辑锁。刚登记的新主控不会被误删 |
| G `socket.go` `Peer.handle`、`Peer.status` | 旧产品的迟到帧返回 `DIRECTORY_OWNED` 或 `STALE_TARGET`；共用同一条电脑记录时按实例区分 |
| G `directory_handoff.go` `handoffOwner` | 会话交接要求连接属于同一产品实例 |
| G `remote_queue.go`、`notifications.go` | 投递前写入 `reserveDelivery`，回执和结束消息走 `observeReceipt`；迟到结果只补记原任务 |
| E `service.ts` `setup`、`directoryOwner.ts` `settleDirectory` | 绑定被拒时逐个提问，再授权或切换。收到主控变化只停这一个目录 |

**两类未结任务一起核对（G `unresolved.go`）。** `reviewOutstanding` 在两次投递之间向在线宿主要完整清单，`unfinishedEntries` 拒绝被截断的清单，`settleListed` 只清除清单能证明已结束的投递。直接任务读 `st.Commands`。宿主离线或没有答复时保留原有证据，不把空缓存当成空队列。原方案的 `freezeOwner` 由 R1a-02 的暂停机制承担。强制接管后原任务留档，状态仍是「未知」。

Z 侧改动在 `src-tauri/src/remote/ownership.rs`（`authorize`、`withdraw`、`submit`、`take_over`）、`mod.rs`（`change`、`observe`）和 `src/settings/RemoteOffice.tsx`、`OfficeOwnership.tsx`。回包丢失由 `submit` 按原操作号查询一次。

**留给后面的任务：** 逐目录挂载、`mountId` 与 `hostBindingV1` 已由 [R1a-04](#r1a-04) 完成；慢数据库下的暂停时长留给 R1c。

<a id="r1a-04"></a>
### R1a-04 · 挂载、序号与中控侧隔离

**已完成（2026-12-25），实测见[验收记录](verification/remote-office-r1a.md#r1a-04)。** 帧格式、握手头和错误码见中控工程 `docs/protocol.md` 的「Mounted hosts」一节。以下为实际文件与方法。

| 文件 | 方法 | 约束 |
| --- | --- | --- |
| G `host_protocol.go` | `decodeHostFrame`、`strictFields`、`refusal` | 每种消息列出必填、可选字段和大小上限。名称逐字比较，任意层级重复都拒绝。拒绝时回显原身份，旧挂载的错误不会被当成新挂载的 |
| G `mounts.go` | `attachDirectory`、`detachDirectory`、`requireRoute`、`retireMountLocked`、`endMounts` | 两区一起打开或都不打开。先比连接和归属，再比挂载，最后才看序号。每条连接最多记 512 个目录的最高编号 |
| G `mounts.go` | `viewRevision`、`provesView` | 查看端写操作要证明自己读过当前挂载。不带证明的旧查看端只能写该目录在本连接上的第一次挂载 |
| G `host_connections.go` | `readHostClaim`、`admitPeer`、`probeOldPeer`、`swapPeerIfCurrent`、`retirePeerLocked` | 只约束 ZoneCode。候选安装前没有任何权限；替换在一步内收回旧连接的全部实时权限 |
| G `frame_budget.go` | `snapshotFrameBudget`、`getFrameBudget` | 与 `Server.limited` 共用计数，只读，不消耗帧数 |
| G `peer_dispatch.go`、`peer_outbox.go` | `enqueueFrame`、`laneOf`、`reserveControlSlot`、`runLanes`、`drain`；`add`、`update`、`take` | 同目录按顺序，最多 4 个目录同时进行。停止和关闭另走一条，保留 32 个位置。发送时控制优先，同一聊天的进度只留最新 |
| G `socket.go`、`live_status.go`、`workspace_cache.go` | `receive`、`handleFrame`、`claim`、`ownerGone` | 读循环不再查库。落库后再核对一次挂载才生效；缓存清理同时比较连接和挂载 |
| Z [protocol.rs](../src-tauri/src/remote/protocol.rs) | 见 [3.2 节](#protocol) | 与中控共用冻结样例 |
| Z [link.rs](../src-tauri/src/remote/link.rs) | `Office::dial`、`Office::greeted`；`Link::next_status`、`next_mount`、`renew` | 一条连接的编号随连接存亡，重建项目对象也不会重用。握手头由 `dial` 一次给全，换登录、换电脑版本或换实例时不带旧凭据 |
| Z [registration.rs](../src-tauri/src/remote/registration.rs) | `begin`、`attach`、`attached`、`detach` | 每次打开都是新的本地代次。先收回本地权限再通知中控 |

#### 同一宿主交接（W01）

| 情况 | 结果 |
| --- | --- |
| 同一进程、登录、电脑和实例，并持有这条连接的有效凭据 | 立即替换。凭据只能用一次，在线时每 5 分钟换新 |
| 没有凭据、凭据失效或换了进程 | 向旧连接发带随机标识的 Ping，写出后最多等 5 秒。只有匹配的 Pong 算回应 |
| 旧连接有回应 | 409 `INSTANCE_IN_USE` |
| 旧连接已断开或整段时间沉默 | 再次确认它仍是当前连接后替换 |
| 发不出 Ping，或中控自己来不及读取 | 503 `PROBE_INDETERMINATE`，什么都不改 |

替换不改变目录归属，也不重跑任务。同一实例同时只允许一个待判定的候选。

#### 并发边界（W07）

读循环只检查大小、格式和频率，登录核对和落库都移到目录通道，Pong 不会再被慢库耽误。**落库仍是全局串行：** A 慢写时，B 的停止和 C 的续期仍要等 A 结束，数值与 R0 相同，只作基线。隔离在 [R1c](#r1c) 完成。

**R1a 至此完成。** 严格双产品归属、冷缓存、旧入口、持久化重启、同连接重挂、独立卸载、进程交接和预算握手都有通过的用例。

**留给后面的任务：**

- R2-01 用 `Office::dial` 的头建立正式连接，把 `INSTANCE_IN_USE`、`PROBE_INDETERMINATE` 和预算缺失显示为对应提示。握手成功后的拒绝会先到一帧 `error` 再关闭。
- R3 查看端回传 `viewRevision`；停止统一走队列操作。网页的停止按钮仍发 `task.stop`，ZoneCode 会立即答复 `TARGET_UNAVAILABLE`。

<a id="r2"></a>
## 5. R2：ZoneCode 常驻单连接

<a id="r2-01"></a>
### R2-01 · 原生进程持有连接，界面只观察

**已完成（2026-12-25），实测见[验收记录](verification/remote-office-r2.md#r2-01)。** 以下为实际文件与方法，其后保留原方案。

| 文件 | 方法 | 约束 |
| --- | --- | --- |
| Z [hub.rs](../src-tauri/src/remote/hub.rs) | `Office::run_hub`、`wish`、`keep_connected`、`attempt`、`open`、`serve` | 只有一个循环，一次只有一条连接、一个计时器。每一步都重新算「现在该做什么」，不攒事件。连接归当前这次尝试所有，旧连接没有可迟到的回调 |
| 同上 | `judge`、`Pace::wait` | 每种拒绝只有一种后续。临时故障按 1、2、4、8、16、30 秒重试，上下浮动四分之一；限流等一分钟以上；被另一进程占用时不再自动重试 |
| 同上 | `hold`、`wake`、`stirred`、`close_hub` | 断开的选择先存盘再执行。网络恢复和休眠唤醒只是信号：在线时提一个带编号的问题，等待时提前重试，但两次尝试至少相隔 5 秒。退出最多等 2 秒 |
| 同上 | `prove`、`forget_host`、`end_login` | 首次连接自动登记本应用，不带密码。凭据被拒后不再出示；登录被拒后清除，不再重试 |
| Z [transport.rs](../src-tauri/src/remote/transport.rs) | `connect_once`、`read_loop`、`write_loop`、`Socket::ask`、`Socket::close` | 地址由固定线路推出，只信任内置的公共根证书，不走代理，不跟随跳转。单条消息上限 256 KiB；75 秒没有任何消息视为断线 |
| Z [mod.rs](../src-tauri/src/remote/mod.rs) | `Session::fence`、`revise`、`set_grant`、`align`；`Epoch::capture`、`lasting`、`project` | 登录、电脑或实例变化才使全部许可失效；一个目录的决定只影响它自己；界面换了视图不影响任何许可 |
| Z [service.rs](../src-tauri/src/remote/service.rs) | `endpoint`；`presence` 不再读在线位 | 中控列表里的「在线」不代表本进程已连接 |
| Z [system.rs](../src-tauri/src/storage/system.rs) | `office_paused`、`pause_office` | 按账号、线路、电脑存成摘要，最多 64 条。读不出时按已断开处理，只有用户的选择能重写它 |
| Z [workspace.rs](../src-tauri/src/workspace.rs)、[background.rs](../src-tauri/src/workspace/background.rs) | `setup`、`watch_office`；`request_quit` | 恢复工作区之后才启动。页面只订阅带顺序号的快照，不触发连接。隐藏窗口不断开，确认退出才告别 |
| Z [office.ts](../src/bridge/office.ts)、[RemoteOffice.tsx](../src/settings/RemoteOffice.tsx) | `useOfficeState` 的 `accept`、`wake` | 回复和通知谁先到都以较新的为准。`online` 事件只发信号 |

**留给后面的任务：**

- [R2-03](#r2-03)（已完成）使用握手里的 `frameBudget`。
- [R2-04](#r2-04)（已完成）项目打开、关闭时通知循环，设备总览与各项目状态分开显示。

**原方案：**

| 文件 | 方法与改动 |
| --- | --- |
| 改 Z [workspace.rs](../src-tauri/src/workspace.rs) | `setup` 在 `Store::open_profile` 成功、恢复工作区完成且具备有效登录后启动管理器；没有登录不联网。已有 [WriterLease::acquire](../src-tauri/src/storage/mod.rs#L215-L234) 返回 `InUse` 时不创建连接。`list_projects` 只返回快照，不触发连接 |
| 改 Z `remote/mod.rs` | `Office::new/load` 负责恢复身份，拟增 `Office::start_hub` 只启动一次。`Office::act/apply` 区分 `connect`、主动 `disconnect`、退出和目录操作。`Session::fence` 只用于账号、线路、设备级失效；新增 `invalidate_project(id)` 单独废弃项目许可。`Epoch::check` 不应因无关项目变更而失败 |
| 改 Z `remote/service.rs` | `Service::directories/presence` 是只读证据，不把设备在线直接映射为本进程连接。复用 `list` 分页，同轮所有项目共用一次目录读取。拟增 `ownership_snapshot`、`preview_change`、`apply_change` 和 `query_operation`，丢确认先查，不重写 |
| 新增 Z `remote/hub.rs` | `RemoteHub::run` 串行消费用户动作与网络事件；`reconcile_account` 核对线路、账号、设备、实例和主动断开偏好；`sync_projects` 取授权与本地打开项目交集；`route_frame` 找到唯一项目与区域；`retire_connection` 仅使本代实时许可失效 |
| 新增 Z `remote/transport.rs` | `connect_once` 建立受验证 WSS；`accept_hello` 校验服务能力、身份版本及本地代次；`read_loop` 有界投递；`write_loop` 独占写端；`schedule_retry` 处理网络、重连、限流和认证错误；`shutdown` 取消并回收任务。每项目不得创建单独 socket 或运行时 |
| 改 Z `src-tauri/Cargo.toml`、`Cargo.lock` | R0 确认客户端库后补足 TLS、超时、控制帧、异步取消支持，锁定依赖并更新声明。保持 [当前 HTTP 服务](../src-tauri/src/remote/service.rs) 的线路与身份校验；不能把 HTTP 客户端已存在等同于 WebSocket 已实现 |

管理器建议从两类事件驱动：`HubCommand` 处理用户开关、目录变更及退出；`HubEvent` 接收握手、入站帧、连接终止、报告唤醒、重试计时。每个网络事件带本地 `connectionGeneration`。旧代事件只能释放自己的资源。WebView 的 `online` 和从休眠恢复只给管理器一个唤醒信号，不直接调用 `connect_once`。

**主动断开偏好**按账号、线路、设备存本机，正常退出或断网不能写成手动断开。登录过期停止重试并提示重新登录。应用没有远程项目但有明确连接意愿时只保留设备级连接。

**进程延续（W01）。** 进程编号由 `Office` 启动时生成一次，前端重载、设备离线和目录变更都不换。`Office::dial` 按原线路、登录和实例取内存中的上次连接 ID 及延续凭据，两者已在 [R1a-04](#r1a-04) 完成；本批由管理器保管上一条 `Link` 并传给它。只有当前本地拨号代次的 `accept_hello` 能覆盖它。显式断开、退出登录、换设备和进程退出时清除。`schedule_retry` 对 `PROBE_INDETERMINATE` 显示「正在恢复」并合并退避；收到有效占用 `INSTANCE_IN_USE` 时提示「另一 ZoneCode 进程仍在线」，取消抢占循环；不得因状态暂时未知就显示已由其他产品接管。

验收 D09、D19：原 socket 未关闭时同进程恢复无须等 90 秒；进程崩溃后新进程在有效探测期限结束后能取得唯一连接；原进程仍响应时第二进程不接收业务。同 ID 不同证明、并发候选、迟到关闭、登录过期和新握手响应丢失均需覆盖。

<a id="r2-02"></a>
### R2-02 · 把 `Registration` 中的连接状态拆出来

**已完成（2026-12-25），实测见[验收记录](verification/remote-office-r2.md#r2-02)。** 以下为实际文件与方法，其后保留原方案。

| 文件 | 方法 | 约束 |
| --- | --- | --- |
| Z [projects.rs](../src-tauri/src/remote/hub/projects.rs) | `keep_open`、`Office::survey`、`openable`、`doubt` | 每条连接读一次清单，所有目录共用。打开「已授权且在本机打开」的目录。打不开的隔 1、2、4…30 秒再试；中控不认的授权先查清单 |
| 同上 | `Project::run`、`listen`、`answer`、`register`、`report`、`click` | 每个目录一个任务，慢磁盘和卡住的请求只影响自己。同一目录最多同时处理 16 个请求，停止和离开不受此限。每区最多一条未确认的状态 |
| 同上 | `Board::deliver`、`Line::space` | 按授权记录编号分发，不按区域。自己发起的帧共用节拍，合计每分钟不超过 150 条。`Line::space` 和这个节拍已由 [R2-03](#r2-03) 的分类额度取代 |
| Z [transport.rs](../src-tauri/src/remote/transport.rs) | `Exit::say`、`write_loop` | 唯一的写端。排队的是「轮到时再决定」，不是写好的帧。编号按写出顺序分配，过期内容不写，也不留空号 |
| Z [registration.rs](../src-tauri/src/remote/registration.rs) | `prepare_status` → `commit_probe` → `accept_registered` | 准备时不占编号，也不清上次确认。写出时复核并开始计时。只认最后一条状态的回执 |
| 同上 | `begin`、`attach`、`detach`、`disconnect`；`Opening::withdraw` | 一次打开整体结束，一个区域可以单独撤下。提前结束后仍能向中控告别、释放手机占用的消息 |
| 同上 | `resume_probe`、`continue_desktop` | 一次点击对应一条状态和它的回执，只用一次。4.5 秒内没有确认就提示重试，不自动补点 |
| Z [operations.rs](../src-tauri/src/remote/registration/operations.rs) | `receive`、`lease`、`recheck`、`release_viewers`；`Clients` | 每个目录有自己的 `Clients`。先核对挂载再核对区域，每次等待后重新核对。释放按队列和编辑者匹配，不受 CLI 重启影响；手机离开后，它迟到的编辑请求不再占用消息 |
| Z [shared.rs](../src-tauri/src/runtime/shared.rs)、[queue.rs](../src-tauri/src/runtime/queue.rs) | `Until`、`Lease::live`；`may_advance`、`waits_for_phone` | 许可由目录授权、本次连接、本区确认、登录期限四项共同决定，缺一即止。期限同时看单调时钟和日历，休眠后不会复活。附件准备完再核对一次。只有轮到手机任务启动时才需要许可，正在跑的任务后面仍可暂停和继续 |
| Z [process.rs](../src-tauri/src/runtime/process.rs)、[conversations.rs](../src-tauri/src/runtime/conversations.rs) | `outline`、`matches_outline`；`change_conversation` | 只看内存就知道区域有没有变化。手机在线时也能换会话，除非还有结果没上报 |
| Z [routing.rs](../src-tauri/src/remote/routing.rs) | `classify`、`Binding::matches` | 有主控记录的目录只看记录是否属于本应用；没有记录的旧授权，在线就算别人占用 |
| Z [workspace.rs](../src-tauri/src/workspace.rs)、[execution.rs](../src-tauri/src/workspace/execution.rs) | `Desktop`；`change_queue` | 通过 `remote::App` 把队列和存储交给连接循环。继续手机任务时经连接确认 |

**留给后面的任务：**

- [R2-03](#r2-03)（已完成）按类别分额度、限制在途数量和退避，取代这里固定 5 秒的重发。
- [R2-04](#r2-04)（已完成）本机关闭目录后立即通知中控，不再等最多 5 秒；目录的实际登记状态显示在页面上。

**原方案：**

| 现有文件和方法 | 迁移方法 |
| --- | --- |
| Z [registration.rs](../src-tauri/src/remote/registration.rs) `Office::registration`、`Pin::read/binding`、`Registration::original` | `Pin` 继续绑定一个项目、目录和两区，新增已确认的设备组、主控和项目修订。`Pin::read` 只读，不在重连时创建并行会话。登录令牌不复制到每个项目 |
| `Registration::begin/attach/detach/invalidate` | [R1a-04](#r1a-04) 已把 `hello` 移到 `Office::greeted`，序号和挂载号移到 `Link`。本批由管理器持有唯一的 `Link` 并分发给各项目；项目对象只保留自己这一次打开的证据 |
| `Registration::catalog/reconcile`、`Office::refresh`、Z `remote/routing.rs` `classify`、`Binding::matches` | 从管理器拿本轮只读清单，先按已确认设备组筛选，再核对目录身份与本机 `hello.epoch`。授权、归属、在线、本轮可写分别计算。不得用 HTTP 读回的陌生代次当本机证明。保留拒绝旧协议失配的路径，替换单纯的 `Issue::Disabled` 仅在 R1a 严格验收后进行 |
| `Registration::status/frame/registered/confirmed` | 拟拆 `prepare_status → commit_probe → accept_registered`。生成状态时不占序号、不清上次有效确认；写循环真正发送前复验项目与队列、分配 `seq`、记录发送时间与请求 ID。错代或超时确认不生效，同区旧确认不替换新版。原状态变化导致权限失效时立即撤权，不等心跳 |
| `Registration::resume_probe/continue_desktop` | 继续按钮保留单次意图和截止时间。刷新登记不能自动调用 `resume_registered`。本轮排队导致意图超时则明确提示重试，不延长或自动补点 |
| Z [operations.rs](../src-tauri/src/remote/registration/operations.rs) `Registration::handle/lease/release_viewers`、`Clients::acknowledge` | 保留每项目独立 `Clients`，所有入站消息先过设备和挂载校验，再过原区域核对。释放旧编辑锁必须匹配具体会话、挂载和浏览端，不影响新挂载或项目 B |
| Z `runtime/shared.rs` `Lease::permits`、`Access::check_submit`、`Runtimes::install_lease` | 在已有账号、连接许可基础上加入项目授权与挂载失效证据。`Pin::scope` 生成持久归属，不把临时挂载代次写进提交指纹。最后落盘、送 CLI 或审批前再次检查权限与期限 |

`Registration::handle` 现有 96 KiB 业务帧限制保持。新增批量消息在设备层单独解码，不能借提高批量上限放大普通操作上限。`Clients::seen` 保留查看端请求去重；不得把不同项目同一 `chatArea` 的编辑锁、预览、审批或 `Deliveries` 共用一张仅按区域索引的表。

<a id="scheduler"></a>
<a id="r2-03"></a>
### R2-03 · 写端调度、预算与补报

**已完成（2026-12-26），实测见[验收记录](verification/remote-office-r2.md#r2-03)。** 以下为实际文件与方法，其后保留原方案。

| 文件 | 方法 | 约束 |
| --- | --- | --- |
| Z [scheduler.rs](../src-tauri/src/remote/scheduler.rs) | `Scheduler::turn`、`now`、`run`；`Turn` | 一个名额写一帧，写出时才算用掉，没用掉自动退回。五类各有额度，互不借用，不按目录另分。先后固定：停止、快到期的登记、更改、读取，最后是进度和结果 |
| 同上 | `FrameBudget::restore`；`Scheduler::resume`、`correct`、`doubtful` | 计数按登录保存，换连接接着算，换登录才清零。中控的计数和本机记录对照，同一帧只算一次。没有可用的计数时一帧都不发 |
| 同上 | `State::needs`；`Scheduler::leave` | 打开目录前，先给已打开的每个区域留够续期的位置。放不下就等 |
| 同上 | `ReportWindow`；`Scheduler::due`、`settled`、`forget` | 每个目录在途最多 2 条，合计 8 条。约隔 5、10、20、40 秒重发，之后约每分钟一次。一个目录有 16 条没确认时，先重发旧的 |
| Z [hub.rs](../src-tauri/src/remote/hub.rs) | `serve`、`consult`、`frame_budget` | 不知道计数，或有人因本机不知道的占用而等待时才查。两次至少隔 6 秒，失败后越隔越久。没有计数时显示「正在恢复」，不重新拨号 |
| Z [projects.rs](../src-tauri/src/remote/hub/projects.rs) | `Project::answer`、`listen`、`refuse` | 更改和读取先领到回执的名额再执行，等不到就不执行。同一目录同时最多处理 8 个读取，给更改留出位置 |
| 同上 | `Project::attach`、`register`、`renewal`、`news`、`report` | 首次登记和续期用登记的名额，进度用进度的名额。结果逐条领名额，写出时再核对一次 |
| Z [operations.rs](../src-tauri/src/remote/registration/operations.rs) | `HostFrame::ask`、`Operation::ask` | 只按原请求分类，成功和拒绝都一样。读取按查看端轮流 |
| Z [reports.rs](../src-tauri/src/remote/registration/reports.rs) | `due_report`、`commit_report` | 先订阅再扫描。取到的结果若在等名额时已确认或换了目标，就不再发 |
| Z [transport.rs](../src-tauri/src/remote/transport.rs) | `Exit::say`、`Lines::next` | 每类一条队列，慢网络下重要的先写 |
| G `remote_queue.go` | `Peer.requestQueue` | 转发前限量：一台桌面每分钟 28 次读取、28 次更改，同一查看连接对同一会话最多读 20 次。超出的由中控回答 `BUSY`。停止不限，旧协议的桌面不受影响 |

**留给后面的任务：**

- [R2-04](#r2-04)（已完成）页面显示各目录的实际状态，包括因放不下而在等待的目录。
- R3 网页读取收到 `BUSY` 后要自己稍后再试。现在要等下一次变化或手动刷新。

**原方案：**

**为什么 R2 就要做：** 现有 [reports.rs](../src-tauri/src/remote/registration/reports.rs#L99-L151) 有固定 5 秒重发和在途映射，没有单项目在途数量上限。20 个未确认结果按 5 秒间隔重发就可能耗尽中控 240 帧/分钟的限额。重连不会重置中控的登录会话计数。扩展已有 `E:frameBudget.ts::FrameBudget.forSession/wait/take` 可参考，不直接照搬单工作区流量分配。

| 新增 Z `remote/scheduler.rs` 方法 | 输入 → 输出 | 约束 |
| --- | --- | --- |
| `FrameBudget::for_session` | 线路与登录会话的本地不透明标识 → 共享窗口 | 只记录单调时间和分类，不记录令牌。重连不清零。进程重启时若无法恢复计数，先按冷启动策略保守发送 |
| `FrameBudget::admit` | 消息类别、当前时间、最近续期截止时间 → 允许或下次可发时刻 | 真正写入前统一扣额；失败也视为可能已发送。不能在生成快照时先扣额，不能因重试绕开预算 |
| `Outbox::enqueue`、`coalesce_status` | 带路由与版本的待发动作 → 排队、替换或明确拒绝 | 只合并同区域同挂载的可替代进度；撤权、终态、队列确认、审批和停止不得合并成普通状态 |
| `Outbox::next_ready` | 期限、项目轮转游标、发送窗口 → 下一帧 | 同区有序，跨项目轮转。控制优先，续期按最早截止先发。排队超过请求期限则不再执行；不能无限申请内存 |
| `StatusSequencer::next` | 当前连接代次 → 单调递增的安全整数 | 单写端分配；重开项目不归零，换物理连接且握手取得新代次才重置 |
| `ReportWindow::claim/ack/defer` | 项目、队列、原执行和已确认挂载 → 发送资格或等待原因 | 单项目最多 2 个不同执行、全机最多 8 个。重试复用原逻辑位置，不生成第二条结果 |

#### 握手恢复预算（W04）

`hostBindingV1` 的 `hello` 必带 `frameBudget`。中控使用 `Server.limited` 同一登录会话窗口，在旧业务连接失效后取一次只读快照；不把握手本身记为业务帧，也不放宽已有连接频率限制。示意：

```json
{
  "frameBudget": {
    "windowMs": 60000,
    "limit": 240,
    "remaining": 197,
    "nextAvailableInMs": 850,
    "fullyReleasedInMs": 59200
  }
}
```

- `remaining` 是快照时刻服务端可用数；`nextAvailableInMs` 表示下一笔旧占用滑出还需多久，`fullyReleasedInMs` 表示当前最后一笔旧占用滑出还需多久，没有占用时两者为 0。两个时间都相对服务端快照，不使用两台机器的绝对时间差。不能在 850 毫秒后把 197 恢复成 240。
- Z [protocol.rs](../src-tauri/src/remote/protocol.rs) 的 `FrameBudgetSnapshot` 已能校验正窗口、上限、剩余量与时间顺序（[R1a-04](#r1a-04)）。拟增 Z `remote/scheduler.rs::FrameBudget::restore`，以单调时钟记录旧占用，取本地总额和服务端限额中较小者，扣除已用量；与已有本地窗口取**较严限制**，不重复扣除同一批帧。示例旧占用 43，客户端总额 220，刚启动时最多新增 177 帧，再受各类别限额约束。预算是上限而不是预授权，后续实际写入继续扣额。
- 剩余量允许时先登记、再同步，不能无条件等一分钟。额度不足时在下一笔释放后合并一次 `Service::get_frame_budget` 只读重查；最新快照替换服务端估算，不叠加旧快照。窗口未完全滑出前不推测恢复全部配额。重查独立限频，不重新登录或反复建立 WebSocket。
- 协商成功却缺字段、数据越界时不接受无效预算，显示「正在恢复」。原身份有效时仅允许专用查询纠正；仍不可用才保守等待旧窗口滑出并重新取得有效证据。不能跳过准入检查，也不能将协议错误当成零占用。收到 `RATE_LIMITED` 进入一次冷却，不连续拨号。D22 覆盖足额、部分、零额、握手丢字段与重查失败。

#### 逐操作分配回执额度（W05）

建议首轮 60.5 秒滚动总额 220，先按下表独立限额实现，不跨类借用。联调后调参须同时更新主方案。Ping/Pong 不计业务额度。每条出站业务帧按受信的原始意图只计一次，发送失败也保守计数。

| 类别 | 帧数 | `FrameBudget::classify` 的依据 |
| --- | ---: | --- |
| `control` | 40 | 停止、停止确认（包括原操作为 `stop/stopItem` 的 `queue.reply`）、问题答复、审批、紧急撤权或卸载 |
| `registration` | 60 | 首挂、同步、区域续期和必要的登记探测。仅进度变化的 `workspace.status` 不冒用该类 |
| `mutationReply` | 30 | `submit/begin/save/cancel/remove/pause/resume/setModel/reviewStop/reviewResume/forceNext/continueItem` 的回执，包括拒绝结果 |
| `readReply` | 30 | `read/lookup/results/resultDetail/recentResults/recentDetail/models` 的回执，包括读取错误 |
| `sync` | 60 | 普通进度、历史、结果首次上报及重传。关键状态不能被普通进度覆盖；持久待报等下一窗口，不挤占控制额度 |

1. G `remote_queue.go::Peer.requestQueue` 在转发前按查看连接、账号和区域限制读取频率，合并客户端重复刷新；无余量时由中控直接回复 `BUSY`，不让所有读取都抵达桌面。`queueRequest.op` 与 `relayId` 冻结于原请求，不能由查看端指定优先级。已有 `queue.reply` 本身不一定含 `op`，不得靠结果文本猜分类。
2. Z `remote/registration/operations.rs::Registration::handle` 在 `Clients::parse` 确认操作后、实际修改前，拟调 `Outbox::reserve_reply` 按当前 `LiveRoute + browserId + requestId + relayId` 预留唯一发送机会；`Frame::reply` 经 `complete_reply` 消费，`release_reservation` 只释放未提交或确认未执行的占位。停止与审批不能被普通读写用完额度。取消或超时后不自动重发写操作，提交结果仍可按 `submissionId` 查询。
3. 对预算不足的写请求，优先在中控根据执行端最近公布的可接收数量拒绝；桌面最终核对无可用回执位置时不开始写入。若连拒绝帧都无额度，保留原协议的结果未知与查询流程，不能偷用控制额度或宣称已保存。多端同时读时按查看者轮转，写回执先于普通读；同一请求错误和成功不重复计额。
4. D17 同时跑多项延迟确认、连续读取、低频提交编辑、停止、续期和 300 条补报。统计每类实际发送、预留、超时、重试和中控提前拒绝数；断线前已耗额度不能因换 `epoch` 清零。

- **容量不足**：优先保障已登记区域在 90 秒内续期，再接纳新挂载。预估逐区发送无法按期续租时提示具体项目「等待同步」，不假报在线，不再开连接。R1b 支持批量后按实际帧数与服务端区域额度计算。
- **在途与公平**：重试建议 5、10、20、40、60 秒封顶并加抖动。重试到期释放传输中的等待位，进入延后队列，轮转让其他项目获得机会。每个项目另保留有界的执行关联信息核对晚到 ACK；新连接要重新验证并发送后才能接收对应 ACK。缺确认不删除磁盘待报。
- **同步与业务隔离**：`Registration::next_report` 不能在设备读循环中逐个项目串行等待。建议由 [Store::report_changes](../src-tauri/src/storage/reports.rs#L154-L160) 唤醒单个调度器，拟增 `next_due_report` 只返回候选与下一截止时间，`mark_sent` 只在实际发送后登记。先订阅再扫描，不能把通知本身当作可靠数据源。

<a id="r2-04"></a>
### R2-04 · 生命周期、配置界面与永久失配

**已完成（2026-12-26），实测见[验收记录](verification/remote-office-r2.md#r2-04)。** 以下为实际文件与方法，其后保留原方案。

| 文件 | 方法 | 约束 |
| --- | --- | --- |
| Z [delivery_issues.rs](../src-tauri/src/remote/delivery_issues.rs) | `classify_report`；`Cause::standing`、`may_end` | 只凭证据分为 `sendable`、`temporarilyUnavailable`、`needsReview`、`undeliverable`。缺证据只会等待或待核对。范围摘要完全相同就不再需要别的证明，旧版记录也一样 |
| 同上 | `Outbox::read`、`show`；`Office::end_deliveries` | 读取待报不需要登录和连接。不是当前账号发起的只给数量。一次最多 20 条，逐条重新核对；情况变了或写盘失败就停下，其余保留 |
| Z [reports.rs](../src-tauri/src/storage/reports.rs) | `Provenance`；`Queue::record_shared`、`Report::checked` | 来源写在结果的 `sharedProvenance` 里，和待报同一次写盘。与摘要对不上的来源不采用。待报记录本身不加字段，退回旧版才能继续补发 |
| Z [sessions.rs](../src-tauri/src/storage/sessions.rs) | `Session::retire_report`、`take_report`、`publish_queue` | 只结束完全相同的那一条，在结果的 `undelivered` 里留下原因和时间。确认送达不改动结果。其他写入不能删除待报，也不能改写原因 |
| Z [recovery.rs](../src-tauri/src/storage/recovery.rs)、[shared.rs](../src-tauri/src/runtime/shared.rs) | `outbox_queue`、`waits_for_delivery`；`Runtimes::review_undeliverable` | 在区域锁内核对后才结束。目录已不在、CLI 没启动也可以；项目正在关闭时拒绝 |
| Z [hub.rs](../src-tauri/src/remote/hub.rs) | `Office::follow`、`recheck`；`RemoteHub::news` | 页面唯一的订阅。先订阅再取初值，连接、结果或账号任一变化就推送整份快照。它不拨号，也不查询中控 |
| Z [projects.rs](../src-tauri/src/remote/hub/projects.rs) | `Board::note`、`presence`；`Reach` | 每个区域分为在线、等待、未就绪，只以中控确认过的登记为准，授权不算在线 |
| Z [routing.rs](../src-tauri/src/remote/routing.rs) | `held`、`moved` | 只有中控记录了双方，才说目录由哪个应用、哪台电脑管理。证明不了就不说 |
| Z [workspace.rs](../src-tauri/src/workspace.rs)、[background.rs](../src-tauri/src/workspace/background.rs) | `Recheck`、`watch_office`；`settle`、`request_quit` | 打开、关闭或换目录后，无论成败都让连接重新核对。退出先停止接收新任务，处理完本机任务才断开；取消后恢复 |
| Z [execution.rs](../src-tauri/src/workspace/execution.rs)、[ConversationControls.tsx](../src/shell/ConversationControls.tsx) | `change_conversation`；「查看原因」 | 只剩待报挡住切换会话时才这样说明，并带用户到项目页 |
| Z [office.ts](../src/bridge/office.ts) | `useOfficeState` 的 `act`、`accept` | 分成账号与授权、连接、补报三类，每类同时只做一件，都不自动重发 |
| Z [RemoteOffice.tsx](../src/settings/RemoteOffice.tsx)、[OfficeDevice.tsx](../src/settings/OfficeDevice.tsx)、[OfficeDeliveries.tsx](../src/settings/OfficeDeliveries.tsx) | `Totals`、`RemoteProjectList`、`PhoneAreas`；`DeliveryIssues`、`EndedResults` | 左下角和设置打开设备总览，顶栏和聊天打开当前项目。「断开」「退出登录」只在设备总览 |

**后续核验：** [R6-02](verification/remote-office-r6-02.md) 已将本机的结束原因投影到任务历史。原结果不变；没有标记也不能当作送达证明。

**原方案：**

| 文件 | 方法与改动 |
| --- | --- |
| 改 Z `workspace.rs` 的 `project_action`、`choose_workspace`、`resolve_close` | 打开、恢复、归档、移除和关闭结果成功后，通知 `RemoteHub` 重新核对对应项目。准备关闭时先停止新远程写入，取消关闭时重新核对，不因弹出确认就永久撤权 |
| 改 Z `runtime/closing.rs` 的 `Runtimes::begin_close/cancel_close/finish_close`、`workspace/background.rs` 的 `request_quit/handle_event` | 复用生命周期锁与退出流程。隐藏到托盘不关闭连接；退出确认取消不能遗留永久下线。真正退出时先停新操作、保留待报、限时停止传输，再交给 `runtime/shutdown.rs::Runtimes::shutdown`，不等待所有远端 ACK 才能退出 |
| 改 Z `workspace.rs` 的 `office_action`、`list_projects` 与 `main.rs` | 只读订阅 `watch_office` 已由 [R2-01](#r2-01) 建立，仅限主窗口，连接状态变化时推送带顺序号的整份快照；本批补上项目状态变化。订阅注册与读取初值之间不能丢掉状态变化。不得向预览 WebView 或聊天子页面暴露账号凭据 |
| 改 Z `src/bridge/office.ts` 的 `OfficeSnapshot`、`OfficeAction`、`useOfficeState` | 拆分设备忙碌与按项目忙碌。消费递增视图修订，丢弃旧 RPC 结果。网络恢复只发唤醒；安装多个订阅不创建多个连接。手动断开后浏览器 `online` 事件不触发拨号 |
| 改 Z `src/shell/Workspace.tsx`、`ProjectList.tsx`、`PanelDialog.tsx`、`ChatPane.tsx`、`src/settings/SettingsDialog.tsx` | `Workspace` 统一持有 `OfficeContext`，给 `ProjectList`、`ChatPane`、`ConnectionInfo` 传入口意图。左下角与设置打开设备总览，顶栏和聊天快捷入口定位原项目，切换区域不改变正在确认动作的对象 |
| 改 Z `src/settings/RemoteOffice.tsx`、`office.css`、`src/i18n/office.ts` | `RemoteOffice` 内的 `submit` 拆为设备和项目两类，只有项目动作要求 `project`。拟增 `DeviceSummary`、`RemoteProjectList`、`OwnershipDialog`、`DeliveryIssues`。显示本机连接、各项目实际状态、旧实例冲突、未结任务、主动断开和结果待核对。补齐七种语言 |

#### 待报不能送达时的本地出口（V06）

现有 [queued_reports](../src-tauri/src/runtime/shared.rs#L772-L800) 只取当前范围匹配的项，而 [choose_conversation](../src-tauri/src/storage/conversations.rs#L309-L314) 要求 `pending_reports` 为空。**解决办法是处理那一条待报，不是放宽整个会话切换条件。**

1. 改 Z `storage/recovery.rs::Store::pending_reports` 的调用方，在新文件 `remote/delivery_issues.rs` 加 `classify_report(report, evidence)`。分为 `sendable`、`temporarilyUnavailable`、`needsReview`、`undeliverable`。新登录、网络错误、读取失败、缺少可信升级来源只导致等待或待核对，不能直接判永久失配。
2. 改 Z `storage/reports.rs::Queue::record_shared`，拟为未来新增待报记录保留可本地核对的版本化原归属证据，历史只有范围摘要的记录不反推账号或改写。可信身份恢复、原绑定已转移或原目标被永久替换时才判不可送达。原账号不可恢复的特殊情况由本机单独核对，不能向新账号展示旧内容。
3. 拟增 `Runtimes::review_undeliverable` 和 `storage/sessions.rs::Session::retire_report`。用户确认「结束这条补报」后，在原区域写锁内核对队列、执行号、原记录和修订，原子保存处理原因及最小历史标志、移出对应待报。复用 `report_snapshot`、`confirm_report` 的一致性检查，但**不调用成功确认接口冒充已送达**。同步调整 `publish_queue` 对待报变更的限制，拒绝其他路径直接删除记录。
4. 处理成功后仅解除这条待报造成的会话切换限制，不改变结果、队列暂停、其他未结项和执行状态。写盘失败保留原记录；同一确认第二次执行不再删除其他项。`OfficeAction` 新增用户明确处置动作，原生重新核对已展示的记录版本，不能按模糊时间范围批量清除。

**R2 验收：** D02、D04、D05、D09、D12、D13、D16 传输模拟、D17–D19、D22。原始身份仍有效的断网积压必须完整恢复；确实失配的结果用户可核对并结束补报。记录唯一连接数、重连任务数、窗口峰值、分类预留、单项目/全机在途量与最大续期间隔，不只截图「已连接」。

<a id="r3"></a>
## 6. R3：手机文字任务的最短闭环

<a id="r3-01"></a>
### R3-01 · 统一走队列，拒绝两条执行路径

**2026-12-26 · 已通过[隔离验证](verification/remote-office-r3.md#r3-01)。** Web 和小程序按目录主控识别 ZoneCode；没有队列能力时也不直发。`test:queue-task` 验证 D03、D15 的执行输入、终态与重连回执，回复正文和等待提示分别由 R3-02、R3-03 验收。

| 调用顺序 | 现有入口 | 改动与断言 |
| --- | --- | --- |
| 1. 读取 | W `screens.tsx::Workspaces` 内 `connect/queueRequest`，`androidQueue.ts::AndroidQueueWire.request/receive/disconnect`；M `pages/workbench/queue.js::readQueue/queueRequest/queueFrame` | 读取当前 `viewRevision`、目标、公共队列 ID、版本、可用动作；保存目标快照。只读成功不等于具有审批权 |
| 2. 提交 | W `useAndroidQueue.ts::useAndroidQueue` 内 `submit`；M `pages/workbench/queue.js::submitQueue/settleQueueSubmit` | 生成稳定提交 ID，发送 `queue.request` 的 `submit`，确认丢失用 `lookup`。检查 W `screens.tsx` 的 `send` 和 M `pages/workbench/index.js::submitComposer`：标为统一队列的宿主不得在失败后回落到 `task.submit` |
| 3. 中控转发 | G `remote_queue.go::parseQueueIntent/queueRouteOf`、`Peer.requestQueue`、`Peer.queueReply`、`Server.finishQueue` | 绑定原浏览连接、请求号、`relayId`、原始路由、时限。复用请求号的不同浏览端互不影响；同一端有未完成同号请求时返回忙。投递后失去回复显示未知，不由中控补发用户输入 |
| 4. 桌面入队 | Z `Registration::handle` → `Clients::parse/queue` → `Runtimes::shared_snapshot/shared_send/shared_read` → `runtime/submission.rs` 的 `enqueue` | 使用本地原项目和区域的队列锁，保持原输入、原提交指纹及归属。只有队列条目和回执均提交成功才回答已保存；旧模型、确认过期、关闭中、附件不全均不能直发 |
| 5. 执行 | Z `runtime/queue.rs` 的 `dispatch`、`resume_registered` 和 `runtime/process.rs` 的 `registration_state` | 不重写调度器。共享许可依旧绑定当前执行范围；派发前复核租期，遇已有 `manual/unknown` 不自动继续。验证实际 CLI 输入次数而非界面消息条数 |
| 6. 进度 | Z `Registration::publish_controls`、`Runtimes::shared_status_owner`、G `Peer.liveWorkspaceStatus` | 按 R3-03 显示「等待在电脑上确认」或「等待在电脑上回答」，保留有权停止的原执行。私有执行只展示必要忙碌状态，没有可控制的 `runId`，不伪装为空闲 |
| 7. 停止 | W `useAndroidQueue.ts` 的 `stop`、M `queue.js::mutateQueue`、Z `Registration::stop_session`、`Runtimes::shared_stop`、`StopGrant::permits` | 运行中走队列 `stop`，绑定本次队列和执行 ID；`stopItem` 只核对失去执行证据的队首。禁止把未结条目或新执行当作原执行停止 |

**两条旧路径的处理：** W `screens.tsx` 另有 `stop()` 发送 `task.stop`，M `index.js` 有 `stopTurn`；G `task_stop.go` 使用 `requestStop → acknowledgeStop → finishStop`。首版将协商为统一队列的 ZoneCode 目标明确导向队列停止。未实现旧帧适配时不显示旧操作或提示升级，不能同时尝试两种路径。G `Peer.submit` 也要检查当前宿主允许的投递方式。

<a id="r3-02"></a>
### R3-02 · 真正让手机看到回复

**2026-12-26 · 已通过[隔离验证](verification/remote-office-r3.md#r3-02)。** `test:queue-replies` 用受控 CLI 在并行区执行一次，Web 与小程序协议连接在终态确认后分别读到同一条最终回复。只接通 `results` 和 `resultDetail`；当前会话最多 20 项，按原条目 ID 翻页和读取，旧结果集先刷新。以下保留原方案。

`queue.ended` 是结果元数据，不含回复正文。现有 W `QueueResults.tsx` 与 M `results.js` 会请求 `results`、`resultDetail` 等操作；Z 的 `Intent` 当前没有这几项。需要补齐以下路径：

1. 改 Z `runtime/shared.rs::Intent` 与 `Clients::parse/queue`，先增加 `results`、`resultDetail`。对照 G `remote_queue.go::parseQueueIntent` 逐字段核对其要求，不接受浏览端指定本机文件路径、任意队列或模型历史 ID。
2. 新增 Z `runtime/shared/results.rs::project_result_index`、`read_shared_result`。使用当前 `Access`、公开队列 ID、结果集修订或原条目 ID 定位同一 `sharedScope`，只投影该用户实际有权查看的任务。结果集改动时要求重新读取，不能拿旧行号读另一个结果。
3. 改 Z `storage/task_history.rs`：参考 `seal`、`Store::reference/read_task_detail` 和 `task_history/detail.rs::Detail::filter`，拟增专用 `read_shared_reply`，返回受限的最终回复及截断标志。不能把完整本地历史、思考、命令输入、完整工具结果或本地附件清单透传。无法确认归属显示不可读；无可用正文显示缺失，不合成假回复。
4. `runtime/shared.rs::snapshot` 按实际支持返回 `resultCount`、`resultSet`。W `useAndroidQueue.readResults`、`QueueResults` 及 M `pages/workbench/results.js::fetchResults/openResultDetail` 按既有契约消费。`recentResults/recentDetail` 尚未接通时不宣告对应能力；若当前端依赖它们才能展示，须补适配并通过真实端用例，不能只隐藏结果入口。
5. R3 先实现完整终态和用户主动读取最终回复。实时逐字聊天或完整历史同步如另需 `records.snapshot`，按 G `split_records.go::commitTranscript/readTranscriptView` 的会话与资源约束独立验证，不拿整份私有 CLI 转录代替共享结果。

<a id="r3-03"></a>
### R3-03 · 手机只显示等待，保留停止能力（W06）

**2026-12-27 · D23 与首版闭环已通过[隔离验证](verification/remote-office-r3.md#r3-03)，真机未测。** `test:queue-waits` 通过一条桌面连接登记两个项目。并行区的查看端重新连接、查回并重复同一提交，CLI 仍只输入一次；电脑回答后读到原执行最终文字。另一项目在等待授权时由查看端停止，原执行确认取消且未写入测试文件。两种提示均只读，停止仍要求原快照与实时许可。以下保留原方案。

| 文件与方法 | 具体改动 |
| --- | --- |
| Z `runtime/stream.rs::Stream::wait_kind`、`remote/registration.rs::Registration::frame`、`registration/operations.rs::publish_controls` | 原生已有 `WaitKind::Permission/Question`，核对共享执行后投影为拟增 `waitReason=desktopApproval/desktopQuestion`。保留原 `runId` 和停止许可；该字段描述等待原因而非授权。私有任务不发布问题详情或可操作身份 |
| G `socket.go::Peer.status/liveWorkspaceStatus`、`live_status.go::Store.updateWorkspaceStatus` | 新能力下校验等待原因与执行一致，向查看端发状态变更；无对应答复能力时不发布可提交的问题或审批表单。不能把等待标记当成未运行；终态、卸载或目标切换清理旧等待标记 |
| W `api.ts::Workspace`、`AreaPanel.tsx::AreaPanel`、`useAndroidQueue.ts` 的 `stop`；M `pages/workbench/index.js::frame/stopTurn`、`queue.js::mutateQueue` 和 `index.wxml` | 等待权限显示「等待在电脑上确认」，提问显示「等待在电脑上回答」。停止按钮只检查共享目标、快照和 `canStop` 等原条件，不因等待一律禁用。禁止自动批准、自动跳过、连发或使用旧直发停止兜底 |
| Z `runtime/shared.rs::Runtimes::shared_stop`、`runtime/stream.rs::stop_checked` | 保留原执行、队列和最终写入检查。停止成功必须看到该执行持久化为取消；审批已抢先写入或结果不明时显示真实状态，不能保证已经发生的副作用被撤销。停止成功后关闭原待答项 |

R4.1 验收后仅在已协商普通答复时开放手机答题，R4.2 验收后仅在具备独立审批能力时开放权限决定。缺相应能力的查看端继续保留此处的等待提示。

**R3 完成条件：** 真机选择 A 的并行区、提交、读到原执行最终文字；重复请求与恢复不增加 CLI 输入次数。按 D23 另发一个会真实触发权限确认的无害测试任务，核对手机显示、停止回执、待批动作未执行；再测普通问题在电脑答复后仅继续原执行。没有可用真实设备时只记录隔离结果，不标真机通过。

<a id="r1b"></a>
## 7. R1b：只批量传输，不改变权限判断

<a id="r1b-01"></a>
### R1b-01 · 分块、续期和逐项确认

**2026-12-27 · 已通过 [D10 隔离验证](verification/remote-office-r1b.md)。** 仅在双方协商 `batchSyncV1` 时合并挂载和未变化区域的续期，首次可用仍逐区确认。逐项和批量在 13 个检查点一致，丢确认只恢复受影响目录。100 个模拟区域批量挂载、续期的待发确认峰值均为 2；未验证真实 MySQL 写入。以下保留原方案。

**实施时机：R3 文字闭环通过之后、R1c 之前。** 保留逐区发送作为协商后的兼容路径，不将批量同步作为首版手机发任务的前置条件。

| 文件 | 方法和动作 |
| --- | --- |
| 新增 Z `remote/sync.rs` | `SyncPlan::from_authorized` 只收已确认且已打开的项目；`pack_parts` 按编码后字节和区域数双重分块，同项目双区不跨块；`track_part` 保存原目录修订和请求号；`apply_part_ack` 按项核对，丢失项仅重新核对本项 |
| 新增 Z `remote/renewal.rs` | `due_areas` 选择临近续期、状态未变且仍有效的区域；`prepare_renewal` 引用已确认的状态序号；`apply_renewal` 比对原版本和实际发送时间，不能覆盖期间上报的新状态。过期走完整登记，不能复活原许可 |
| 新增 G `mount_batch.go` | `decodeSyncPart`、`syncMountedDirectories`、`renewAreas`、`writeBatchAck`。逐项复用 `attachDirectory`、`requireRoute` 和状态检查。按当前登录、请求 ID、同步批次、分块、载荷摘要去重。服务端响应也限制大小及条数，不拆成逐项突发写队列 |
| 改 G `socket.go`、`live_status.go` | `Peer.handle` 只在协商 `batchSyncV1` 后处理新类型。给 `Store` 拟增 `refreshLiveArea`，仅更新未过期且版本一致的续期时间。不能改变任务、会话、授权、队列版本或文件权限 |

建议首轮每个方向最多 50 区域且不超过 128 KiB，分块总数和在途分块均设上限；单项超限显示原因，不能截断身份字段。批量解码与普通消息分路。分块中 A 冲突、B 合法时允许 B 成功；同一 A 的两区主控不一致时 A 整项拒绝。确认返回前 A 已撤权，晚到确认不得被采纳。

验收逐条与批量两套输入：首挂、重挂、续期、临界过期、漏块、重复块、同编号不同内容、批次中途关项目。对比每一项的最终权限和状态，统计服务端处理耗时、单次数据库写入与峰值回包数量。不能只记录 WebSocket 帧数下降。

<a id="r1c"></a>
## 7A. R1c：中控慢写入隔离（V08、W07）

**前置：** R3 文字链路与 R1b 批量等价测试均已通过，已保存 R0/R1a 慢写基线。本批只优化提交与调度边界，不改变目录授权条件、已确认消息格式和用户审批规则。R1a 中持久主控的原子交接不能推迟到这里。

<a id="r1c-01"></a>
### R1c-01 · 把状态提交改成按目录检查版本

**2026-12-27 · [目录提交与旧入口回归](verification/remote-office-r1c.md#r1c-01) 已通过隔离存储接口测试。** 状态写入与冷读不持有两把全局锁；旧事务、快照与新路径使用同一行版本。旧协议复测 A 暂停 201 ms，释放前已收到 B 停止确认且查到 C 新序号。挂载协议三目录屏障、真实数据库与连接池指标留在 R1c-02。以下保留原方案。

| 文件 | 方法与改动 |
| --- | --- |
| G `model.go`、`workspace_cache.go` | 盘点 `Store.Update/updateLocked`、`updateDirectory`、`directoryStateLocked`、`lookupWorkspace`、`noteWorkspaceChangesLocked` 对同一行或快照的读写。先列出会同时修改工作区与账号、设备、命令的事务，确定固定锁顺序。旧入口若能覆盖同一状态，必须一起使用版本检查或走有序通道 |
| G `socket.go`、`live_status.go`、新增 `status_commit.go` | 拆分 `Peer.status → Store.updateWorkspaceStatus`。拟增 `prepareStatus` 在短临界区提取不可变路由、状态差量、授权与记录版本；同目录有序。对冷行在锁外读取并复验，普通续期只更新当前有效租期。全局 `statusAdmission` 和 `Store.mu` 不跨越慢状态 I/O |
| G `repository.go`、`schema.sql` | 拟增 `SaveDirectoryStatus`，按目录、区域、旧行版本、主控版本与目标版本限制事务。跨及共享电脑行的 `LastSeen` 改为合并更新，不能让每个目录状态都长时间锁同一台电脑行。必要的新版本列通过显式迁移添加；新写路径和旧 `Save/syncRows` 不得互相覆盖 |
| G `status_commit.go` | `commitStatusIfCurrent` 在锁外提交受限的行级事务，不能把整份旧 `State` 写回。`publishCommittedStatus` 回到短临界区，再核对最新归属、挂载、状态序号和行版本，只发布成功且未过时的差量。失败不发成功确认；不可确定时标记本目录需重读，不能整体回滚其他目录 |
| G `directory_handoff.go`、`http.go`、`queue_receipts.go`、`notification_repository.go` | 核对 `handoffOwner`、`ensure/unbind/recoverComputer`、`recordRun`、`enqueueNotifications` 与新写路径交错。撤权或换代后，异步完成的旧状态不能恢复在线；只发布一次已提交结果，失败不能提前通知。复验旧扩展与登录、恢复、撤权链路 |

**完成条件：** 不允许直接删除全局锁，也不允许先发布状态后补写。每个能修改目录行的入口都有并发策略与失败用例。数据库整体不可用时允许明确忙碌或结果未知，不假报成功。

<a id="r1c-02"></a>
### R1c-02 · 以测试屏障证明跨项目可用

**2026-12-27 · [D16 挂载协议隔离复测](verification/remote-office-r1c.md#r1c-02)：存储接口通过，实际数据库未测。** 提交、回滚、超时、在途撤权各 5 轮。每轮在 A 仍阻塞时，B 的停止结果已回到原查看端，C 新期限可查且保留原等待；同机 B 的变更也已持久化。独立 MySQL 未配置，真实行锁、连接池等待和数据库重启不计通过。以下保留验收要求。

1. 在 G 新增 `status_commit_test.go::TestBlockedDirectoryDoesNotBlockSibling`。使用可控仓储让 A 在目录状态事务已开始、尚未提交时等待屏障。此时通过同一执行端连接分别发起 B 的停止与 C 的续期。**在释放 A 之前**断言中控已将 B 的有效确认交回正确查看端，C 的新期限已经可查，而不是只收到入队信号。
2. 分别让 A 提交成功、失败、超时或在等待期间发生撤权。检查不同目录提交互不覆盖，旧 A 不恢复主控；同目录提交顺序正确，无死锁、无第二次投递。退回内存缓存、刷新冷行以及数据库重启均要核对一次。
3. 在独立 MySQL 测试库用单目录行阻塞重跑 D16，补测同机两个目录共享设备行、旧扩展状态、结果通知、重登和设备凭据恢复。只有模拟仓储通过时记录「存储接口通过，实际数据库未测」。记录 B 停止和 C 续期的耗时、控制队列峰值与数据库连接等待。
4. D16 的慢上传与高频状态测试保留在 R2/R3 模拟、R5 实际上传中；R7 同时复跑两条分支。回退性能优化不得撤回 R1a 的归属约束、目录键和已提交记录。

<a id="r4"></a>
## 8. R4：共享操作与独立审批

<a id="r4-1"></a>
### R4.1 · 队列、会话切换、普通提问

**2026-12-27 · [R4.1 隔离验收](verification/remote-office-r4-1.md)**：9 种跨端提交与编辑组合、D05、D11、D20 普通提问分支通过。`remoteQuestionsV1` 与 `areaChangeV1` 分开协商；未开启工具审批。

| 文件 | 方法与改动 |
| --- | --- |
| Z `runtime/shared.rs`、`runtime/shared/controls.rs` | 复用 `shared_change`、`shared_edit`、`shared_logical`、`apply_shared` 和 `action_row/row_actions/controls`。编辑按修订、查看者及本次挂载核对；`reviewStop`、`reviewResume` 只能核对原未知执行。若支持 `forceNext`、`continueItem`，需新增对应 `Intent` 和一次性目标校验，未支持时不要宣告能力 |
| Z `remote/registration/operations.rs` | `Clients::queue`、`viewer_evidence`、`has_review`、`Registration::release_viewers` 绑定旧目标和区域。单个浏览端关闭只回收它持有的锁，不卸载设备或项目。跨端争用先读取新快照再决定，不自动覆盖 |
| Z `workspace/execution.rs`、`runtime/conversations.rs`、`storage/conversations.rs` | `change_conversation` 和 `reset_context` 涉及远程可见范围时，统一交给拟增 `RemoteHub::begin_area_change/finish_area_change` 协调。仍由 `Runtimes::change_area/reserve_conversation`、`Store::choose_conversation` 决定本地可否切换。失败保留原会话，不重开物理连接 |
| G `chat_selection.go`、`directory_handoff.go` | `Peer.selectChat/selectExistingChat/selectedChat` 走原操作者、版本和超时检查；`handoffOwner` 除现有连接外再查持久主控和挂载。先暂停旧区域写入，再完成本地选择和目标版本确认。若本地已切换而中控确认丢失，只让该区域待同步，查询操作结果，不能回退重跑队列 |
| G `questions.go`、Z `runtime/shared.rs` | `visibleQuestions` 可保留 300 秒展示窗口；`answerQuestion`、`answeredQuestion` 对新宿主检查期限、挂载、实际问题。`Registration::publish_controls` → `Clients::answer` → `Runtimes::shared_answer` 保留普通问题分支，不能让答复内容表达工具授权 |
| W `screens.tsx`、`questions.ts`，M `pages/workbench/index.js` | 对照 `answerQuestion/finishAnswer`、`safeQuestions` 和 `question/answer/frame`，展示时区分只读与可操作。第 90 秒起过期，不能发送新决定；第 300 秒起不再展示过期问题。客户端计时只作提示，原生和中控复核才是最终决定 |

**切会话两端一致性：** 不把系统做成跨机器持锁事务。原目标冻结时生成 `changeId` 和预期版本，确认本地真正切换后发布新状态。中途宕机则按照本地选择、持久目标版本和 `changeId` 查询恢复，状态不一致期间拒绝该区域的旧写请求。另一项目和同项目未切换的区域不应等待。密钥、CLI 会话文件和未提交草稿不进入协议。

<a id="r4-2"></a>
### R4.2 · 权限审批独立交付

**2026-12-27 · [R4.2 隔离验收与样式对照](verification/remote-office-r4-2.md)**：两查看端竞争时只写入一次，原生与远端竞争两种顺序均通过。D20 审批和 D23 兼容等待已回归；未以壳模式或模板投影代替真机。

#### 8.2.1 消息和状态

| 新消息 | 方向 | 必要数据与状态变化 |
| --- | --- | --- |
| `approval.request` | ZoneCode → 中控 → 已授权查看端 | 当前 `LiveRoute`、`approvalId`、`runId`、工具调用 ID、操作摘要标识、过期时间、可展示的工具与影响提示。原始参数留在本地。不能安全表达操作范围时只提示「请在电脑确认」 |
| `approval.decide` | 查看端 → 中控 → 原执行端 | 原查看令牌、审批 ID、执行与摘要标识、唯一请求号、`allow` 或 `deny`。不接收 `updatedInput`、命令、路径或任意参数替换 |
| `approval.ack` | 原执行端 → 中控 → 原决定端 | 只有原生写入确认可报决定已送达。竞争失败、超时、目标变化、写入不确定分别处理。批准不是工具执行成功 |
| `approval.closed` | 原执行端或中控 → 各查看端 | 原审批 ID、目标和原因：已处理、已撤销、执行结束、超时、目标失效。只关闭原卡片，不替用户回答下一条 |

状态为 `pending → reserved → written`，另有 `expired / withdrawn / unknown`。接收决定时在原执行锁内抢占一次，手机与电脑共用同一份待答记录；真正写 stdin 前再验执行、参数、审批、账号、挂载与短截止期。写入结果不明不能重试；断网、超时、拒绝、切区均不能自动变成允许。临时网络断开时撤销远程决定资格，保留原生尚未处理的本地询问。新连接须重新获取当前问题，不能沿用旧审批决策。

#### 8.2.2 各端具体改动

| 文件 | 方法与实现 |
| --- | --- |
| 改 Z [runtime/stream/controls.rs](../src-tauri/src/runtime/stream/controls.rs) | `Instance::receive_control/checkpoint_control` 建立原始待答记录后，再派生可安全展示的信息。保留 `Runtimes::reserve_checked_answer` 现有 `Respond` 限制；拟增独立 `reserve_remote_decision` 与内部共用的 `reserve_control`，使用明确标记的 `Local / RemoteQuestion / RemoteApproval` 权限上下文。项目、队首、工具 ID、参数与原调用必须一致 |
| 同文件最后写入点 | `Instance::prepare_control_write/may_write_control/control_written/close_control` 逐步复核、写入、确认和销毁一次性许可。`Pending::response` 只从本机冻结的真实请求创建答复；远程端不能提供新的参数。桌面 `answer_confirmed` 参与同一竞争，不新增第二个控制管道 |
| 新增 Z `runtime/shared/approvals.rs`、`remote/registration/approvals.rs` | `project_approval` 过滤私有任务和不合格操作；`issue_approval` 按完整路由发一次性 ID；`decide_approval` 调原生占用；`close_approval` 在撤权、切换、超时、其他端已处理时回收。与图片、任务工具和已自动获准的 MCP 分支分开 |
| 新增 G `approvals.go`，改 `socket.go` | `registerApproval`、`decideApproval`、`ackApproval`、`closeApproval`、`expireApprovals`；接入 `Peer.handle`、`closeWithReason`。仅在当前账号和已授权查看范围内转发，做幂等关联、上限与超时。不把已转发等同于审批成功，不将普通回答路由为审批 |
| 改 W `api.ts`、`screens.tsx`、`AreaPanel.tsx`、`WorkbenchView.tsx` | `Workspace` 加可审批摘要和有效期，`Workspaces` 现有 `connect` 接收审批消息，拟增 `decideApproval/settleApproval`。`AreaPanel` 与多窗口 `BoundPanel` 按目标展示。新增 `ApprovalDialog.tsx`，使用同端 `QuestionDialog.tsx` 作为样式参照，明确允许/拒绝、处理中、过期及已由他端处理 |
| 改 M `services/socket.js`、`pages/workbench/index.js`、`index.json`、`index.wxml` | `WorkspaceSocket.connect/send` 识别能力并单独允许审批帧。页面 `frame/onShow/onHide` 刷新与撤销陈旧目标；新增 `decideApproval/closeApproval` 和 `components/approval-dialog/` 组件，不能重用 `answer()` 传凭据或授权 |
| 改 A `MainActivity.java`、`WorkspacePushReceiver.java`、`WorkspaceRoute.java` | Android 当前是 URL WebView 外壳，审批 UI 复用 W 工作台移动布局。`configureWebView` 保留受信页面边界；`onNewIntent/onResume` 和 `onNotifyMessageOpened/notificationTarget` 只负责导航和回前台后重读。通知本身没有批准权，不额外建原生远程连接 |

**验收：** 同一审批在桌面、Web、小程序和 Android 同时打开，任意两个端分别允许/拒绝，只能写入一次。覆盖先断网再点击、权限改变、工具调用已结束、旧通知重新打开、审批已被其他端完成、先取消后迟到 ACK。每个端都要验证真实交互；不具备条件就标未测。

<a id="r5"></a>
## 9. R5：附件、语音、模型与工具进度

### R5-01 · 附件经 HTTP，控制经 WebSocket

**2026-12-27 · [R5-01 本地验证与样式对照](verification/remote-office-r5-01.md)**：查看凭证、原请求与位置共同限制暂存读取。两项图片任务清理暂存后分别按 `[B,C]` 和 `[B,A]` 执行一次。D16 在真实上传仍阻塞时完成另一目录的停止确认和第三目录的续期。未测真机，未宣告 Markdown 或生成文件。

| 工程与现有方法 | 具体动作 |
| --- | --- |
| W `androidQueue.ts::stageQueuePhotos/queuePhoto`、M `pages/workbench/queue.js::stageQueueImages/previewQueuePhoto` | 上传绑定原区域和请求，依序提交短期引用。离开编辑页回收浏览资源，不能删除桌面已成功保存的附件。超限、取消和过期分别提示 |
| G `queue_images.go::Server.downloadQueueImage`、`queue_preview.go::liveQueuePreview/requestQueuePreview/receiveQueuePreview` | 读取、预览和回传前检查 `relayId`、查看者、原始路由、时限和当前权限。卸载或换会话后即使知道旧引用也不能读取内容 |
| Z [service.rs](../src-tauri/src/remote/service.rs) `Service::queue_image`、[photos.rs](../src-tauri/src/remote/registration/operations/photos.rs) `Registration::photo_authorized/with_photos`、`Preview::current`、`send_preview` | 受控并发下载，处理完再次核对原始授权与队列修订。全部附件合法后一次提交；部分成功不能当作无图任务提交。任何 await 期间都不能锁住整个 Hub |
| G `shared_files.go::uploadSharedFile/readSharedFile`、`file_results.go::activeFilesLocked`、`split_records.go::transcriptOwnerLocked` | 图片、Markdown 与生成文件分开核对媒体能力和实际归属。原有上传处理器不能直接视为 ZoneCode 已支持该类文件。未完成宿主适配的能力不宣告；不能把本地绝对路径当远程预览地址 |

### R5-02 · 语音、模型与工具

**2026-12-27 · [R5-02 本地验证与样式对照](verification/remote-office-r5-02.md)**：录音票据绑定原查看者和转写会话，重复确认复用提交号。旧查看者、已消费、过期、队列变更和重新挂载的模型选项不能写入。工具开始和清除各一次，未发送参数或结果。未测真机、真实转写和独立 MySQL。

- **语音**：W `NativeVoiceControl.tsx::NativeVoiceControl`、`useAndroidVoiceHandoff.ts::requestVoiceHandoff/useAndroidVoiceHandoff`，M `pages/workbench/voice.js::startQueueVoice/applyQueueVoice/sendVoice/voiceReceipt`。G `voice.go::issueVoiceTicket/checkVoiceTarget/rememberQueueVoiceTicket/checkQueueVoiceTicket` 核对原查看者和当前授权。票据与转写会话绑定，最终提交仍使用同一 `submissionId`；重复转写回调不能二次入队。额度与任务执行回执分账，不因重新登记再发起计费请求。
- **模型**：W `useAndroidQueue.ts` 内 `modelRequest` 和 M `models.js::openModels/applyModel` 只发本次查看拿到的 `modelKey`。Z `Clients::queue`、`Runtimes::shared_models/shared_model_save` 检查空闲、队列版本和一次性选项；所选模型仅写原授权区域。换项目、换浏览端或重新挂载后旧选项作废。
- **工具进度**：Z `Registration::publish_controls` 只投影可共享执行的真实工具名与阶段。G `Peer.liveWorkspaceStatus` 及 W `toolProgress.ts::safeToolNames/applyToolProgress/applyQueueStatus/mergeToolProgress` 核对目标和序号。不能将第三方 MCP 配置、完整参数、凭据值、命令环境或未共享结果发送给手机。若需要详细结果，必须另行设计允许共享的字段和授权范围。

**完成条件：** 远端拍两张图并编辑顺序，临时中转过期后电脑仍按最终版本执行一次；大文件传输中能停止另一项目；语音重连、重复回调与模型切换不串项目，未声明的能力不显示成功。

<a id="r6"></a>
## 10. R6：逐条结果、离线补报与通知

### R6-01 · 原执行只产生一份结果

**2026-12-27 · [R6-01 单次入库、确认与补报验证](verification/remote-office-r6-01.md)**：D08 在一项执行、一条待报和另一队列暂停时重建回环中控。D17 两轮各丢 23 次确认，均为 302 个执行、302 条记录，两名查看者各收到 302 次通知。D18 原归属恢复和本地结束补报分别验证。旧协议两种到达顺序均通过。存储接口通过，独立 MySQL 与生产投递未测。

| 顺序 | 文件和方法 | 修改要求 |
| --- | --- | --- |
| 1. 结算 | Z `runtime/submission.rs::record_text`、`storage/reports.rs::Queue::record_shared` 与 `Report::checked` | 每个共享执行保存一次。结果、原业务归属和最小待报事件同一次落盘。私有任务不产生共享待报。不把任务正文、模型回复或文件内容混进 `queue.ended` |
| 2. 选择 | Z `runtime/shared.rs::Runtimes::first_due_report`、`Registration::find_report/due_report/commit_report` | 按 R2 的预算挑选一个已到期候选。只筛选当前有效归属，旧身份项转 [R2-04](#r2-04) 处置流程。连接替换重建实时关联，不改原执行 ID、结果或时间 |
| 3. 入库 | G `notifications.go::Peer.runEnded`、`queue_receipts.go::Peer.recordRun`、`compareReceipt/persistRun` | 事务内再验归属、真实区域与有效期。按原执行身份去重，同执行同结果重发只回确认；矛盾结果返回冲突。与旧 `run.ended` 交错时不发第二份完成通知 |
| 4. 确认 | Z `remote/registration/reports.rs::expected/ended`、`Registration::accept_saved`、`Runtimes::save_report_ack`、`Session::confirm_report` | 核对 `LiveRoute`、原上报在途证据、队列、条目、执行和状态。先确认对应本地写盘，再删在途项。不得解除暂停、推进队首、覆盖已开始的后继任务 |
| 5. 去重与投递 | G `notification_repository.go::MySQLRepository.enqueueNotifications`、`SQLNotifications.Recover/Claim/Checkpoint`、`queue_receipts.go::pushReceipt/RunQueuePush`、`wechat_official_queue.go::queueOfficialEvent/deliverOfficial` | 用同一业务事件键。投递前复核偏好和当前归属，保留外部发送结果不确定的证据。回环验证与生产通知分开；不能靠重复推送来补未知结果 |

提示：中控提交结果后连接断开，桌面可能没有收到 ACK。正确做法是重报同一事件；即使中控已在另一窗口显示成功，也不能依据显示内容直接删本地待报。反过来，原始权限已经永久改变时不能改用新目标发送。

### R6-02 · 点击通知只导航，不直接执行

**2026-12-27 · [R6-02 跨端通知、只读回执和历史核对](verification/remote-office-r6-02.md)**：中控 `run_notice.go::resolveRunNotice/runNotice` 复核原归属，Web `RunNotice.tsx` 和小程序 `pages/notice/index.js` 只读同一回执。Android 固定线路、别名和刷新在隔离环境验证。Z `storage/task_history.rs::ended_reason` 只投影本地原因枚举，未取代原结果。真机、独立 MySQL、真实账号及外部投递未测。

- W `queueNotices.ts::queueNotice/QueueNoticeFeed.add`、`screens.tsx::Workspaces` 处理 `run.completed` 和 `queue.metadata`；只展示一次完成，后来的元数据只更新原项。切换账号时调用 `QueueNoticeFeed.reset`。不能凭通知里的目录名自动切换到另一个同名目标。
- M `state/noticeLink.js::destination/resultAnchor/splitResult` 与 `pages/workbench/index.js::scrollToNoticeResult/question` 核对原账号与执行，失效时给出已结束或需刷新。审批使用独立 ID，不能打开下一个恰好在等待的问题。
- A `WorkspacePushReceiver.belongsToAccount/onNotifyMessageOpened`、`WorkspaceRoute.notificationTarget`、`MainActivity.onNewIntent` 和 W `useAndroidPush.ts::useAndroidPush` 处理路由、账号和前后台状态。禁止通知链接携带密钥、用户原话或可直接批准的参数。
- 结果页明确区分「已执行」「已送达中控」「外部通知状态」。历史结果无法送达时给出原因及本地核对入口；用户结束补报后保留历史状态，不生成补偿任务。

<a id="r7"></a>
## 11. R7：按工程验收与故障回放

### R7-01 · 测试文件和预期断言

**2026-12-27 · [R7-01 评审与故障回放记录](verification/remote-office-r7-01.md)**：按 V01–V11、W01–W07 对照 D01–D23。下表为测试落点，实际执行、首轮失败、复测、旧端不支持及环境未测分别见记录。D01 由 `tests/remote-owner/connection_test.go::TestZoneCodeLocalOnly` 在未登录进程内验证。独立 MySQL、真实手机和已安装扩展未作联合验收。

| 评审项 | 对应测试落点 | 关键断言 |
| --- | --- | --- |
| V01 | 已有：G `mounts_test.go::TestMountReopen`；Z `remote/registration/tests.rs::reopening_one_project_keeps_the_connection_and_ends_the_old_mount`、`tests/remote-owner` 的 `--hub --case=remount` 和 `--connection`（真实循环） | 同 `epoch` 重开后首帧通过，重开前的高序号帧仍失败 |
| V02 | G `host_protocol_test.go::TestHostContract/TestHostFrames`、`remote_review_test.go::TestMountedFrameRequiredFields`、`mount_batch_test.go::TestBatchContract`；Z `remote/protocol/tests.rs` | 对每类帧删除或替换一个关键字段逐个拒绝。错版本没有写入、回调、解除或误确认；旧帧不降级 |
| V03 | 已有：Z `remote/hub/tests/backlog.rs::a_backlog_leaves_room_for_everything_else`、`remote/scheduler/tests.rs`（合成时钟）；`tests/remote-owner/backlog_test.go::TestZoneCodeBacklog`，即 `--hub --case=backlog`（真实循环）；`reports_test.go::TestZoneCodeReports` | 300 条积压、部分不确认、同会话连续重连，窗口、在途峰值和控制期限满足要求；放开确认后全部消化 |
| V04 | G `host_http_test.go::TestLinkSplitDevices`；E `__tests__/localState.test.ts`、`hostPairing.test.ts`；Z `remote/tests.rs::exact_directory_evidence` | 同机、异机、拒绝、纠错、重复确认和账号隔离。关联不得触发恢复机器身份 |
| V05 | G `ownership_mysql_test.go::TestTransferAfterRevoke/TestForceTransferAfterRestart`（内存与可选 SQL 后端分别记录）、`remote_review_test.go::TestZoneCodeOwnerOffline`；Z `tests/remote-owner/ownership_test.go` | 真实存储重启后仍认原主控；先撤后绑不能跳过核对；确认丢失后同 ID 不二次提交；旧宿主接收新任务数 0 |
| V06 | 已有：Z `storage/tests/report_retirement.rs::retire_only_reviewed_report`、`an_ended_delivery_does_not_hold_the_chat`，`remote/delivery_issues/tests.rs`；`tests/remote-owner/undelivered_test.go::TestZoneCodeUndelivered`，即 `--connection`（D18，真实中控） | 项目、队列、执行号任一错误均不能清。故障写入保留原待报，结束补报不改变结果，用户核对后可切会话 |
| V07 | Z `storage/tests/profile.rs`、`workspace.rs::setup`；G `remote_review_test.go::TestUniqueZoneCodeInstance` | 同配置第二进程被拒，不同配置持相同宿主身份时不抢连接；旧关闭回调不删新登记 |
| V08 | G `workspace_cache_test.go`、`task_stop_test.go`、`status_commit_test.go::TestBlockedDirectoryDoesNotBlockSibling` | 用测试屏障而非固定睡眠阻塞 A 的持久写。B 停止回执和 C 续期都必须在释放 A 前完成。A 失败不发布成功 |
| V09 | G `questions_test.go`、`remote_queue_test.go`；Z `remote/registration/tests/waits.rs` | 可控时钟验证 89、90、299、300 秒及更短的审批时限。迟到回答即使在页面上仍可见也不可写 |
| V10 | G `approvals_test.go`；Z `runtime/tests/remote_approvals.rs`、`remote/registration/tests/waits/approvals.rs`；W `ApprovalDialog.test.tsx`；M `tests/approval.test.js` | 两端竞争、写入前失效、执行已结束、旧账号、摘要不一致、未知结果；只有一次 CLI 控制写入。Android 验证回前台和通知导航 |
| V11 | Z `tests/remote-owner/batch_test.go`、`projects_test.go` 与 G `mount_batch_test.go`、`mount_parity_test.go`、`mount_renewal_test.go` | R3 在没有批量能力时仍可用。R1b 批量与逐项最终判定一致；同批某项目失败不使其他项目下线 |
| W01 | 已有：G `host_connections_test.go::TestHandoffContract`、`TestProcessResumeBeforePongTimeout`、`TestDuplicateProcessProbe`、`TestSwapOnce`；Z `remote/link/tests.rs`、`test:reconnect`、`remote/transport/tests.rs`、`remote/hub/tests.rs`、`test:connection`（真实进程自己拨号） | D09、D19：同进程凭有效延续证明立即恢复，崩溃后新进程可经探活恢复，原进程在线时不被抢占。迟到 Pong 和关闭回调无效 |
| W02 | G `directory_identity_test.go`、Z `remote/directory_key.rs`、E `__tests__/directoryKey.test.ts` | D14：同一组 URI 样例、别名冲突、大小写与 Unicode 歧义、双端并发首次登记；旧路由不改，不能双主控 |
| W03 | G `legacy_recovery_test.go::TestLegacyPairingAndRecovery`、E `__tests__/localState.test.ts` 与 `hostPairing.test.ts`、Z `tests/browser/office.spec.ts` | D21：提示最低版本、升级后配对、已卸载例外恢复、未结风险确认、取消和操作结果查询，其他旧目录不受影响 |
| W04 | 已有：G `frame_budget_test.go::TestHelloRestoresRollingBudget`；Z `remote/protocol/tests.rs`、`remote/scheduler/tests.rs`、`remote/hub/tests/projects.rs::d22_nothing_is_said_without_a_usable_count`、`test:reconnect` | D22：有额度立即恢复，零额度按实际释放时间重查，首次释放一帧不能重置全部，异常时不突发、不重拨 |
| W05 | G `queue_limits_test.go::TestMountedQueueLimits/TestLegacyQueueIsNotLimited`、`approvals_test.go::TestMountedApproval`；Z `remote/registration/tests/waits/mounts.rs::the_request_decides_what_its_answer_counts_as`、`remote/hub/tests/projects.rs::rejected_stop_uses_control_even_when_both_reply_classes_are_full` 及 D17 积压场景 | 多查看端连续读时没有挤占写入、续期或审批；`stop` 的 `queue.reply` 即使返回错误也仍属控制类 |
| W06 | Z `tests/remote-owner/waits_test.go`、`cross_test.go`，W `scripts/verify-android-queue.cjs::desktopWaitState/ordinaryQuestion/toolApproval`，M `tests/question.test.js`、`tests/approval.test.js` 及真机 | D23：R3 明示等待、禁止提前授权、可停止；R4.1/4.2 按能力分别开放，旧查看端继续正确提示 |
| W07 | G `status_commit_test.go`、`workspace_cache_test.go`、`task_stop_test.go` 与隔离 MySQL 验收 | D16：R1a 记录基线，R1c 屏障未释放前 B 停止和 C 续期均完成；R7 复测真实上传和慢库两个分支 |

### R7-02 · 每批交付前执行什么

**2026-12-27 · [各端结果、截图和负载明细](verification/remote-office-r7-02.md)**：新增 [双区合成用例](../src-tauri/src/remote/transport/tests/scale.rs)，分别记录纯空闲、正常控制请求与连续超额，不把本机控制帧时延当成 CLI 取消耗时。D17 初跑未确认和全局格式差异均保留在记录中。

1. **Z 桌面**：现有 `version:check`、`typecheck`、`typecheck:chat`、`npm test`、Rust 格式、离线库与应用测试。远程专测先跑 `test:remote-owner -- --require-persistent`，再分别跑 `test:office`、`test:connection`、`test:reconnect`、`test:cross`、`test:queue-photos`、`test:queue-reports`、`test:queue-task`、`test:queue-replies`、`test:queue-waits`、`test:mount-batch` 和 `test:remote-hub`。需要本地 Go 中控模块的用例由隔离运行器执行，缺依赖时明确说明。
2. **G 中控**：对 `internal/control` 的归属、目录缓存、队列、停止、问题、通知、撤权和新协议用例做竞态检测。独立测试库验证升级、回滚保护、冷数据加载、进程重启、确认丢失和数据库提交失败；不使用生产数据库或真实绑定。
3. **E 扩展**：回归 `localState`、握手、确认、`FrameBudget`、认证恢复、多窗口和旧版未迁移目录；旧版与新版都要做转移前后测试。只编译和在隔离宿主验证，不覆盖已安装扩展。
4. **W、M、A**：Web 的 `typecheck`、Vitest、构建；小程序的 Node 测试与 `scripts/check.cjs`；Android 核对 `tests/NavigationPolicyTest.java`、通知导航和 WebView 前后台恢复。浏览器用例通过不能代替微信真机或 Android 真机。
5. **视觉对照**：先开原四个远程入口、桌面 MCP 列表、Web `QuestionDialog`、小程序 `question-dialog` 作为同端参照。分别实际触发登录、设备关联、项目筛选、部分在线、冲突、强制接管取消、旧结果处置、提问、审批竞争与重连。Chromium/WebKit、七种桌面语言、浅深主题、320/460 px 及普通宽度；手机端另核对键盘、返回和通知。不得展示真实凭据、私人对话或设备路径。
6. **性能**：1、10、50、100 项目双区模拟；每组记录空闲、突发变化、慢上传、断线重连与 300 项积压的连接数、60 秒最大业务帧数、发送队列峰值、确认超时、最长续期间隔、停止 P95/最大时延、重复执行和丢报数。测试设备能承受的真实 CLI 规模单列。模拟 100 个项目不是实际启动 200 个 CLI。

### R7-03 · 失败时如何收敛与最终报告

**2026-12-27 · [最终验收、故障证据与未测项](verification/remote-office-r7-03.md)**：0.1.84 已在隔离环境复核下表六类问题。串行回环通过，额外并发压力下 D17 续期间隔仍有超限，未判为全绿。D17 除了核对账本与两端通知，还要逐连接匹配双区登记、逐执行核对受控进程实际输入和停止结果。无回执名额不得先执行，丢回执不能推断失败或重新派发。受限平台与发布判断另列，不把任务流结束当成真机验收。

| 现象 | 先查什么 | 明确禁止 |
| --- | --- | --- |
| 设备在线但手机看不到区域 | 核对本次握手、实际宿主、挂载确认、`queue.registered` 与状态年龄 | 不重复创建电脑，不用 HTTP 在线位强行打开派发 |
| 某一项目重开后一直离线 | 对比原挂载、最高已卸载代次、连接序号、目标及目录版本 | 不让所有项目陪同重连，不去掉 `STALE_SEQUENCE` 检查 |
| 断线后任务显示未知 | 查原提交回执、原执行证据、待报范围和确认是否匹配 | 不生成新提交 ID 补发同一任务，不以通知文字推断成功 |
| 其他项目停不下来 | 检查读循环耗时、数据库锁持有、控制预算、项目排队年龄 | 不取消限流，不靠增大所有队列掩盖阻塞 |
| 结果未送达且不能切会话 | 确认是临时离线、权限待确认还是永久目标改变，走对应本地处理 | 不直接删整个 `pending_reports`，不改写旧归属，不跳过会话保护 |
| 新旧版本兼容异常 | 保留持久主控记录，暂停不兼容的项目新派发，其他项目继续 | 不回退为先连接者抢占，不在未确认前把旧任务转给另一应用 |

每批验收报告建议记为 `docs/verification/remote-office-<阶段>.md`。固定记录：工程与修订、能力组合、实际调用链、输入次数、确认次数、预期与实际、跳过项和残留问题。仅在隔离与真机证据分别成立后标记对应阶段完成；协议样例、方法名和代码编译通过都不等于远程已经打通。
