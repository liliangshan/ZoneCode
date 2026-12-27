# ZoneCode 当前实现索引

本地工作树版本及变更见[版本记录](../CHANGELOG.md)。最近一轮：[一期收口复查](phase1-final-recheck.md) · [实施方案](phase1-final-recheck-implementation.md#tasks) · [分项实测](verification/phase1-final-recheck-implementation.md) · [联合验收与限制](verification/phase1-final-recheck-implementation.md#z77)。上轮：[复查报告](extension-fixes-recheck.md) · [实施方案](extension-fixes-recheck-implementation.md#tasks) · [分项实测](verification/extension-fixes-recheck-implementation.md) · [联合验收与限制](verification/extension-fixes-recheck-implementation.md#z69)。此前的[扩展差异修补方案](extension-fixes-gap-implementation.md#tasks)、[分项实测](verification/extension-fixes-gap-implementation.md)、[联合验收](verification/extension-fixes-gap-implementation.md#z53)、[项目评审任务表](project-evaluation-implementation.md#tasks)和[验收记录](verification/project-evaluation-implementation.md)保留原结论。当前版本不是发行包，生产远程登记和派发保持关闭。

[发送卡住时](#recovery) · [双区与锁序](#areas) · [数据和权限](#trust) · [专题入口](#topics) · [验证](#verify) · [候选清单](#inventory) · [发行限制](#release)

<a id="recovery"></a>
## 发送卡住时

先分清是回执不明、落盘未确认，还是需要人工决定。不要再次提交来探测状态。原页能处理，不必切区或重启。

| 当前事实 | 允许的下一步 | 不能据此推断 |
| --- | --- | --- |
| 提交超时、最终读取失败或收到矛盾回执 | [执行桥](../src/bridge/execution.ts#L423-L519)按原提交号只读查询。换代后普通查无和暂停队首等待版本追平；缺少可靠版本或查询失败时使用“重新读取” | 不能当成拒绝，不能换号再发；空队列也不能证明已移除 |
| 重置结果不明或新实例未就绪 | [重置阶段](../src-tauri/src/runtime/context.rs#L10-L84)已确认但启动失败只重试启动；目录待确认或回包不明先重新读取本区状态 | 不能自动再次重置，不能从启动结果推定保存成功或失败 |
| 停止结果不明或队列读取失败 | 保留原订阅与草稿。用“重新读取”核对原执行和队首；原执行仍在运行时可再次明确停止，`unknown` 只开放核对 | 不能用旧读回、其他执行或空队列解锁；重读不会重发停止或答案 |
| 挂载与运行时会话不符 | 旧挂载永久只读，重新挂载后按新视图核验；同会话换代也须重新读取 | 旧页面、旧回包或相同版本号都不能授予管理权 |
| `queuePending` 或 `recoveryPending` | 核对上次确认基线。发生准备故障时显式重试运行时；只由原生写入方验证见证 | 看得见物理文件不等于目录已同步；未确认的认领不能展示成执行中 |
| 换代后原提交查无记录 | 同区、同会话、同版新快照且原生已排除同号队列项，无待确认写入和原回执证据时仅解除等待，保留草稿和附件 | 超时、读取失败和同代查无均不代表未落盘 |
| 等待行手动暂停、失败或重开 | 身份、版本与修订一致时显式移除、清除任务流或继续；未决提交的损坏附件只开放原队首移除 | 运行时就绪、只读查证、心跳或报告确认都不等于继续 |
| 同窗口换代后任务流首行 `stopped` 或 `noProgress` | 原提交仍在等待、无在途执行，新代同上下文查到同版首行并核实步骤后，在原恢复菜单清除或继续 | 查证不清稿、不增帧；中途停止保留次数，仅明确重启已耗尽步骤时重置预算 |
| 未受理或中断的执行变为 `unknown` | 先核对原执行及实际结果，再作明确决定。发现版本、身份或指纹冲突时保留原件和阻断，退回只读 | 核对不证明命令写入，旧执行的处置不能解除新执行的等待 |

[挂载宿主](../src/bridge/layoutHost.ts)在本窗口区分项目、区域、会话队列与挂载。[静态输入框](../packages/chat-ui/legacy/index.html#L37-L40)在渲染器能[收取草稿](../packages/chat-ui/legacy/main.js#L7722-L7774)前只读；挂载完成后按原宿主和执行权限开放。共享组件保有输入、选区和文件对象；待核对表只保留身份与进度。桌面 [IPC](../src-tauri/src/workspace/execution.rs) 分开 `submit_execution`、`lookup_submission`、`watch_execution` 和 `change_queue`；[运行时命令](../src-tauri/src/workspace.rs)另管 `load_area` 和 `retry_runtime`。浏览器模拟 IPC 次数不是受控管道帧数。

[工作区标题](../src/shell/ConversationTitle.tsx)通过 `list_conversations(selectedOnly: true)` 只读两区当前会话，按项目与会话 ID 显示；抽屉仍取全部会话。`rename_conversation` 核对项目、区域、队列和运行代后，在[会话目录](../src-tauri/src/storage/conversations.rs)原子保存可选的 `title.json`。标题不进入消息、执行上下文或队列。留空或标题文件损坏时显示原摘要；不覆盖损坏或版本不兼容的文件。

原提交号与草稿修订属于原提交代，后续认领另绑定条目、执行号和执行代。[回执判定](../src/bridge/submissionEvidence.ts)要求普通消息有确认的 `saved`，直接命令有原执行的 `written`，且原稿未被修改，才允许清稿。处置证明只结束相应等待，保留稿件和其他阻断。[核对决定](../src/bridge/reviewEvidence.ts)和[提交索引](../src-tauri/src/runtime/submission.rs)不可由正文相同、版本增长或 PID 替代。

[原生回执](../src-tauri/src/runtime/submission.rs)只把首行认作可能的执行项。队首指针、条目、提交、执行、认领修订和阶段必须一致；等待项可在队尾或无执行的首行，不能占用指针。仍在队列的条目不能同时有终态结果。共享 `unknown` 可有一条同范围、同执行、尚未核对的通知记录；确认送达不等于核对。重复或矛盾记录不能确认发送，也不授权再写一帧。

[队列发布](../src-tauri/src/storage/sessions.rs)在写锁内对实际落盘版本保留确认基线和后像见证。对[未受理认领](../src-tauri/src/runtime/queue/unadmitted.rs)，`C` 是原认领版本：未确认先补同步，已确认仍需原身份与指纹才能结算。结算已替换到 `C+1` 时只确认对应后像，不再结算。已受理的执行由[原管道](../src-tauri/src/runtime/process.rs)负责，不能转交给未受理恢复。冷启动没有进程内见证，走[保守恢复](../src-tauri/src/storage/recovery.rs)。故障时保留原队列、索引、核对决定、确认基线、见证、草稿、待报和历史，不以覆盖文件、回滚数据或重发来恢复。

[图片直投](../src-tauri/src/runtime/image_delivery.rs)在原区域空闲且会话、上下文与图片任务身份核对通过后，按追加前的完整指纹把条目、索引和认领一次发布。历史写在管道受理前；未受理的显式恢复只确认和结算原认领，不补写气泡、不重新生图。只有尚未尝试的事件可等待；失败由[通知线程](../src-tauri/src/workspace/notifications.rs)消费一次。见[两阶段故障对照](verification/extension-fixes-gap-implementation.md#z38)。

[后继调度](../src-tauri/src/runtime/queue.rs)把继续、核对和前驱结算与随后的认领分开。每次认领都核对完整前像，管道受理前复核实际保存的后像。[恢复](../src-tauri/src/runtime/flow_delay.rs)只接受原阶段的证据：未认领的等待项可转手动暂停，已发布的认领只能转待核对，已发布的暂停只补目录确认。空队列或同版暂停本身不是处置证据。合法队尾编辑和同版报告确认由写入方更新延迟票据的快照，不改变到期时间，也不增加派发许可。

[取消关闭](verification/extension-fixes-gap-implementation.md#z42)只允许仍就绪的原槽推进确认期间已暂存的普通后继。若 CLI 已退出或正在排空，保留原等待指纹，不再使用该次派发许可；显式重试核对上下文代和队列后只写手动暂停。只有再次明确继续才会认领新的执行。没有暂存目标时不从等待行推断许可。

<a id="areas"></a>
## 双区生命周期与锁序

- 项目主区和并行区各有实例、代和队列，同一会话不同时占用两区。打开、显式重试、切换与重置见[运行时注册表](../src-tauri/src/runtime/mod.rs)和[会话存储](../src-tauri/src/storage/conversations.rs)。启动登记预留，经过恢复、准备和启动检查，回查代次及关闭状态后才发布。重叠重试观察同一预留，不创建第二个有效实例。切代在原进程交接后，以[准备时的本区偏好和目录](../src-tauri/src/storage/recovery.rs#L710-L754)为准；项目、会话、上下文、恢复身份及目录确认不随偏好更新而放宽。
- 对已发布实例，按注册表、区域槽顺序取锁。`ensure` 遇忙槽先放开注册表，等待后从头核验。`with_queue` 复制槽后释放注册表，在区域内核对归属，按需进入项目、会话索引和区域写锁。恢复不带存储锁回注册表；尚未发布的私有槽可在启动和发布前回查预留。不得持已发布区域锁等待自己的管道回调。
- Windows [启动器](../src-tauri/src/runtime/launch/job.rs)只在已映射的系统模块中查找固定恢复入口，找不到就不创建子进程。新进程挂起创建，加入本次私有 Job 才能恢复。[绑定或恢复失败](../src-tauri/src/runtime/launch/suspended.rs)时仅按原子进程句柄终止，关闭本次 Job 并限时等待，不允许无 Job 重试。平台验证边界见 [R-H1](verification/project-evaluation-recheck.md#rh1)。
- [启动守卫](../src-tauri/src/runtime/reservation.rs)先登记可能持有句柄的阶段，再创建中继和进程。切代时原进程、刚创建的子进程和未发布的私有槽都在[退出盘点](../src-tauri/src/runtime/shutdown.rs)范围内。退出先限时等在途交接，不提前停止已发布的任务。等待超时不批准退出；确认后回收未完则保留原句柄与原决定，下次明确退出只补未完成的清理。见 [R-M6](verification/project-evaluation-recheck.md#rm6)。
- [关闭与退出](../src-tauri/src/runtime/closing.rs)先盘点主区再盘点并行区。取消关闭不恢复已作废的启动。停止一轮与回收实例分开。[启动归属](../src-tauri/src/runtime/launch.rs)限定受管组或句柄，不按名称清理。macOS 上[组外后代仍持有管道](verification/project-evaluation-recheck.md#rl5)时，回收可能超时。释放管道不会自动完成关闭；在原弹窗点“重试”沿用原令牌，已确认的应用退出则须再次明确退出。图片退出只结束[本地等待](../src-tauri/src/providers/images/mod.rs)，不代表供应商已撤销或未计费。
- [组长先退](verification/extension-fixes-gap-implementation.md#z39)由[原代观察线程](../src-tauri/src/runtime/process.rs)确认，立即撤销新工作权限，最多留 350 ms 接收原执行的缓冲终态；不对存活的任务计总时限。无有效终态则待核对，已结算的结果不复写，原后继只暂停。故障槽保留断开的句柄，重试先经 `Retire` 回收，再核对存储；未收完不启动新代。
- [关停预算](verification/extension-fixes-gap-implementation.md#z40)：正常空闲切代最多等待 1200 ms 刷新历史，组长早退则提前结束。退出盘点或封闭注册表会断开对应预留的等待信号，不跳过回收。每次盘点或关停按自身 1000 ms 绝对截止复查持柄预留；毒锁唤醒保留隔离与毒标，通知本身不证明已交接。
- [隔离与关停](verification/project-evaluation-recheck.md#rl3)撤销注册表中的确认，隐藏已发布槽位和启动预留，不代替写入磁盘的关闭决定。单个区域中毒只隐藏该槽并阻止所属项目继续确认；健康项目仍可操作。状态列表为空不代表句柄已回收，异常退出后的持久化关闭标记须由新运行时显式复核。
- [隔离退出](verification/extension-fixes-gap-implementation.md#z41)只由注册表毒标触发明确的本机清理确认。取消不关停，未收完不批准，正常退出重试仍沿用原决定。封闭后不再覆盖活动或倒计时，不新增订阅或修改视图租约；待交付的原生快照与流在交付前复查，不撤回已经交付的数据。

<a id="trust"></a>
## 数据和权限边界

[桌面身份说明](../src-tauri/src/runtime/relay/chat_identity.rs)由 [Rust 中转](../src-tauri/src/runtime/relay.rs)在请求归属核验完成后、协议转换前追加到 `system`。普通聊天与任务流使用[本次绑定](../src-tauri/src/providers/routing.rs)的模型 ID，不从 CLI 默认模型名、历史回复或当前侧栏推断。同一段说明还要求把敏感数据保存在 `.LLSOAI/`，仓库没有屏蔽它时由模型直接加入 `.gitignore`，不再询问。不改用户正文和原始缓存断点，不向压缩、标题生成、结构化输出、原生搜索或子请求追加。这里的 ID 是发给供应商的配置值，不证明网关背后的实际模型或窗口容量。

[保险箱](../src-tauri/src/storage/vault/mod.rs)按配置根共享解锁决定，阻塞工作有并发上限。拒绝后需显式重试；旧等待不能借用新决定。不迁移 [v1 格式](../src-tauri/src/storage/vault/format.rs)。[本机代理](../src-tauri/src/runtime/relay.rs)拒绝歧义身份；用户配置的模型与 MCP、只读导入、云存储、服务返回的同源和跨源图片分别执行[目标与凭据规则](verification/project-evaluation-implementation.md#z32)。[旧导入库](../src-tauri/src/storage/import.rs)仍有兼容测试，[桌面入口已撤下](verification/provider-entry.md)。写锁不可信时停止写入，清理仍尽力回收受管资源。

[授权变更](../src-tauri/src/remote/mod.rs)使用变更预留与可作废的刷新。网络等待不持会话锁；[原操作](../src-tauri/src/remote/registration/operations.rs)按登录、授权代、连接、区域、修订、租约和期限复核，不重放已送出的写操作。[共享停止](verification/project-evaluation-recheck.md#rm4)以原请求、注册和账号中的最早时限为界。入队、管道写入前和进程超时处置前均核对原授权、执行代、持久化队首和关闭状态；持槽时只尝试获取会话锁和注册表锁，遇忙拒绝。授权到期只结束远端等待，不触发进程超时；已送出的中断不重发，迟到终态仍由原执行结算。[报告确认](../src-tauri/src/storage/reports.rs)只删除已验证的原报告，不推进用户操作版本。未确认时报告读者仍见基线；补同步与认领见证不可互用。断开不代表授权转移，模拟服务通过不代表生产可用。

**远程长连接只有一条，由原生进程里的[一个循环](../src-tauri/src/remote/hub.rs)持有。** 每一步都按登录、电脑、实例和用户的断开选择重新算该做什么；网络恢复和休眠唤醒只是信号，不能直接拨号。连接归当前这次尝试所有，旧连接没有可迟到的回调。[传输层](../src-tauri/src/remote/transport.rs)只管 TCP、TLS、WebSocket 的收发和时限，只信任内置的公共根证书。页面经 `watch_office` 只读订阅，快照带原生顺序号，迟到的回复不能盖掉较新的状态。登录、电脑或实例变化才作废全部许可，一个目录的决定只影响它自己。用户主动断开存在 `remote-office.json`，重启后仍有效。

**已授权并打开的目录共用这条连接，每个目录有[自己的任务](../src-tauri/src/remote/hub/projects.rs)。** 目录清单每条连接只读一次，只用来判断归属，不证明在线。[登记对象](../src-tauri/src/remote/registration.rs)只保存一个目录这一次打开的挂载、两区确认和查看者许可，不持有连接。写端轮到时才核对内容、分配编号，所以编号按写出顺序连续，过期内容不会写出。[许可](../src-tauri/src/runtime/shared.rs)由目录授权、本次连接、本区确认和登录期限四项共同决定，少一项就不能再派发；附件准备完、送进 CLI 之前会再核对一次。手机任务暂停后，本机点「继续」也要先取得连接的确认。

**结果没送到手机时，只有用户能结束补报。** 结果写盘时，在本机那一行里记下它属于哪个账号、电脑、目录和会话。[原因](../src-tauri/src/remote/delivery_issues.rs)只按这份来源和中控的记录判断，证明不了的不下结论，继续等或交给用户核对；别的账号发起的只给数量。结束时在[原区域的写锁](../src-tauri/src/runtime/shared.rs)里逐条核对，记录和确认时不一致就不动；只移出待发记录并留下原因和时间，结果、队列和历史都不变。打开、关闭目录和取消退出会立即通知连接，确认退出时先处理完本机任务，再断开。[页面](../src/settings/RemoteOffice.tsx)分设备总览和项目页，共用同一份原生快照。

<a id="topics"></a>
## 按专题定位

| 专题 | 当前实现或验证入口 | 最近本地证据 |
| --- | --- | --- |
| Z24 受理、回执 | [enqueue 与 final_receipt](../src-tauri/src/runtime/submission.rs) · [admit](../src-tauri/src/runtime/process.rs) | [原提交查证与帧数](verification/project-evaluation-implementation.md#z24) |
| Z25 首次认领与结算 | [调度](../src-tauri/src/runtime/queue.rs) · [阶段记录](../src-tauri/src/runtime/queue/unadmitted.rs) · [结算](../src-tauri/src/storage/closing.rs) | [C 与 C+1 冲突](verification/project-evaluation-implementation.md#z25) |
| Z26 同页恢复 | [执行桥](../src/bridge/execution.ts) · [输入与草稿](../packages/chat-ui/legacy/main.js) · [共享协议](../packages/chat-protocol/README.md) | [同挂载、重挂与跨代](verification/project-evaluation-implementation.md#z26) |
| Z27 非打包验证 | [执行器](../tests/verify.mjs) · [清单与身份检查](../tests/verify-inventory.mjs) | [错误退出反例](verification/project-evaluation-implementation.md#z27) |
| Z28 消息内容 | [固定节点渲染](../packages/chat-ui/legacy/main.js) · [图片令牌](../src/bridge/chatImages.ts) | [链接、预览和窄栏](verification/project-evaluation-implementation.md#z28) |
| Z29 进程生命周期 | [启动](../src-tauri/src/runtime/launch.rs) · [关闭](../src-tauri/src/runtime/closing.rs) · [Windows 条件代码](../src-tauri/src/runtime/launch/job.rs) | [受管后代及对照](verification/project-evaluation-implementation.md#z29) |
| Z30 双区与异步等待 | [预留](../src-tauri/src/runtime/mod.rs) · [云对象](../src-tauri/src/storage/cloud/relay.rs) · [图片退出](../src-tauri/src/providers/images/mod.rs) | [锁序和退出测量](verification/project-evaluation-implementation.md#z30) |
| Z31 本地授权与 ACK | [登记复核](../src-tauri/src/remote/registration.rs) · [控制写入](../src-tauri/src/runtime/stream/controls.rs) · [待报见证](../src-tauri/src/storage/sessions.rs) | [迟到结果及并发确认](verification/project-evaluation-implementation.md#z31) |
| Z32 目标与异常 | [地址分类](../src-tauri/src/public_https.rs) · [导入](../src-tauri/src/storage/import.rs) · [锁异常](../src-tauri/src/runtime/tests/poison.rs) | [策略表与离线反例](verification/project-evaluation-implementation.md#z32) |
| Z33 组件与类型 | [宿主职责](../packages/chat-ui/README.md) · [挂载实现](../packages/chat-ui/index.js) · [局部检查](../tsconfig.chat.json) | [正反类型与销毁](verification/project-evaluation-implementation.md#z33) |
| Z34 七语言与焦点 | [词条表](../tests/i18n.test.mjs) · [模型编辑](../src/settings/ProviderDetails.tsx) · [历史搜索](../src/shell/HistoryActions.tsx) | [键盘、切语与截图](verification/project-evaluation-implementation.md#z34) |
| Z35 阅读位置 | [锚点](../packages/chat-ui/layout.js) · [独立测量](../tests/performance/long-conversation.ts) · [功能用例](../tests/browser/long-conversation.spec.ts) | [同种子三批对照](verification/project-evaluation-implementation.md#z35) |
| Z36 清单与文档 | [候选文件与链接检查](../tests/verify-inventory.mjs) | [源码和图片分类](verification/project-evaluation-implementation.md#z36) |
| Z37 联合验收 | [非打包检查顺序](verification-ci.md#顺序) · [外部前置](project-evaluation-implementation.md#conditional) | [交叉故障、回退与回归](verification/project-evaluation-implementation.md#z37) |
| Z38 图片直投 | [投递](../src-tauri/src/runtime/image_delivery.rs) · [受理前恢复](../src-tauri/src/runtime/queue/unadmitted.rs) · [一次性通知](../src-tauri/src/workspace/notifications.rs) | [在线恢复、原页核对与帧数](verification/extension-fixes-gap-implementation.md#z38) |
| Z39 组长先退 | [排空与回收](../src-tauri/src/runtime/process.rs) · [故障槽](../src-tauri/src/runtime/mod.rs) · [独立夹具](../tests/fixtures/leader-exit.mjs) | [组外存活、原代终态与清理时间线](verification/extension-fixes-gap-implementation.md#z39) |
| Z40 双所有者与切代 | [等待与隔离](../src-tauri/src/runtime/shutdown.rs) · [预留](../src-tauri/src/runtime/reservation.rs) · [切代](../src-tauri/src/runtime/mod.rs) | [毒锁唤醒、优雅等待、超时与重试](verification/extension-fixes-gap-implementation.md#z40) |
| Z41 隔离退出与观察 | [桌面审批](../src-tauri/src/workspace/background.rs) · [退出判定](../src-tauri/src/runtime/exit.rs) · [订阅](../src-tauri/src/runtime/stream.rs) | [取消、回收、交付与界面对照](verification/extension-fixes-gap-implementation.md#z41) |
| Z42 取消关闭后的普通后继 | [解除关闭](../src-tauri/src/runtime/closing.rs#L260-L282) · [暂存目标与暂停](../src-tauri/src/runtime/flow_delay.rs#L634-L672) · [显式重试](../src-tauri/src/runtime/mod.rs#L265-L283) | [正常推进、异常暂停与同版冲突](verification/extension-fixes-gap-implementation.md#z42) |
| Z43 跨代任务流暂停 | [确认首行](../src/bridge/submissionEvidence.ts#L25-L69) · [恢复菜单](../src/bridge/execution.ts#L1317-L1362) · [步骤与预算](../src-tauri/src/runtime/queue.rs#L364-L404) | [原页清除、显式继续与只读查证](verification/extension-fixes-gap-implementation.md#z43) |
| Z44 输入法与回车 | [独立输入守卫](../packages/chat-ui/legacy/main.js#L2492-L2536) · [重发编辑框](../packages/chat-ui/legacy/main.js#L5565-L5601) · [双引擎用例](../tests/browser/ime-enter.spec.ts) | [移动选区、候选确认和销毁](verification/extension-fixes-gap-implementation.md#z44) |
| Z45 行内代码与中日文链接 | [原文偏移和代码段](../packages/chat-ui/legacy/markdownLinks.js#L9-L145) · [链接和标点](../packages/chat-ui/legacy/main.js#L3362-L3447) · [正文与工具用例](../tests/browser/chat-content.spec.ts#L499-L616) | [标签、目标和页面对照](verification/extension-fixes-gap-implementation.md#z45) |
| Z46 缓存说明 | [打开时局部刷新](../packages/chat-ui/legacy/main.js#L2130-L2155) · [切语重绘](../packages/chat-ui/legacy/main.js#L868-L925) · [设置与焦点](../packages/chat-ui/legacy/main.js#L7473-L7491) | [压缩提示、非队列停止和七语言对照](verification/extension-fixes-gap-implementation.md#z46) |
| Z47 SSE 流首 BOM | [逐流识别与解码](../src-tauri/src/providers/decode.rs#L511-L591) · [原生转发](../src-tauri/src/providers/cli.rs#L499-L570) · [离线用例](../src-tauri/src/providers/sse_tests.rs) | [分片、原始字节与终态](verification/extension-fixes-gap-implementation.md#z47) |
| Z48 专用压缩 | [按角色缓冲](../src-tauri/src/providers/cli.rs#L463-L484) · [双向校验](../src-tauri/src/providers/decode/summary.rs) · [失败分类](../src-tauri/src/runtime/relay.rs#L447-L495) · [CLI 边界](../src-tauri/src/runtime/process.rs#L752-L802) | [首字节、重复请求与步骤预算](verification/extension-fixes-gap-implementation.md#z48) |
| Z49 Responses 布局 | [按会话归属选择布局](../src-tauri/src/runtime/relay.rs) · [普通主请求使用固定短指令和首条 developer，历史提醒原位保留](../src-tauri/src/providers/cli.rs) | [前缀、断点和会话键](../src-tauri/src/providers/response_layout_tests.rs) · [主子请求回环](../src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs) · [早期候选对照](verification/extension-fixes-gap-implementation.md#z49) |
| Z50 登记失效范围 | [首次等待和去重](../src-tauri/src/remote/registration/operations.rs#L391-L440) · [原授权与账号期限](../src-tauri/src/remote/registration.rs#L549-L559) · [操作后复核](../src-tauri/src/remote/registration/operations.rs#L622-L653) | [三处时限、双区原许可与独立登记](verification/extension-fixes-gap-implementation.md#z50) |
| Z51 共享回执 | [同锁确认](../src-tauri/src/storage/sessions.rs#L694-L713) · [原生处置](../src-tauri/src/runtime/submission.rs#L303-L353) · [共享绑定](../src-tauri/src/runtime/shared.rs#L201-L343) · [照片预检](../src-tauri/src/runtime/shared/images.rs#L322-L385) · [下载后复核](../src-tauri/src/remote/registration/operations/photos.rs#L143-L189) | [目录见证、报告 ACK、原回执及四项增量](verification/extension-fixes-gap-implementation.md#z51) |
| Z52 共享停止 | [持槽授权](../src-tauri/src/runtime/shared.rs#L544-L643) · [等待和升级](../src-tauri/src/runtime/stream.rs#L1554-L1661) · [原登录](../src-tauri/src/remote/registration/operations.rs#L585-L620) · [取消后只读复核](../src-tauri/src/runtime/shared.rs#L1302-L1352) | [广播积压、分阶段竞争及 Windows 夹具边界](verification/extension-fixes-gap-implementation.md#z52) |
| Z53 联合验收 | [双区退出](../src-tauri/src/runtime/tests/closing/ownership/shutdown/budgets.rs#L28-L218) · [拆分流首、压缩与并行普通请求](../src-tauri/src/runtime/tests/streaming/compaction/crossed.rs) · [共享图片与过期停止](../src-tauri/src/remote/registration/tests/waits/receipts.rs#L265-L341) · [非打包入口](../tests/verify.mjs#L17-L41) | [六组交叉、11 项对照、双引擎及回退边界](verification/extension-fixes-gap-implementation.md#z53) |
| Z54～Z56 原执行与恢复 | [原回合输出](../src-tauri/src/runtime/process.rs#L552-L751) · [图片待投](../src-tauri/src/runtime/image_delivery.rs) · [逐槽恢复](../src-tauri/src/runtime/closing.rs#L185-L228) | [排空](verification/extension-fixes-recheck-implementation.md#z54) · [换槽](verification/extension-fixes-recheck-implementation.md#z55) · [再次关闭](verification/extension-fixes-recheck-implementation.md#z56) |
| Z57、Z61、Z62 共享 | [队首依据](../src-tauri/src/runtime/shared/controls.rs) · [停止拒绝出口](../src-tauri/src/remote/registration/operations.rs#L476-L524) · [原号与结果范围](../src-tauri/src/runtime/shared.rs#L201-L343) | [同版变更](verification/extension-fixes-recheck-implementation.md#z57) · [授权时限](verification/extension-fixes-recheck-implementation.md#z61) · [私有化与去重](verification/extension-fixes-recheck-implementation.md#z62) |
| Z58、Z59、Z68 聊天组件 | [扫描器](../packages/chat-ui/legacy/markdownLinks.js) · [行内消费](../packages/chat-ui/legacy/main.js#L3383-L3447) · [语言重放](../packages/chat-ui/legacy/main.js#L887-L925) | [未闭合目标](verification/extension-fixes-recheck-implementation.md#z58) · [动态提示](verification/extension-fixes-recheck-implementation.md#z59) · [反引号与右标点](verification/extension-fixes-recheck-implementation.md#z68) |
| Z60 桌面换槽 | [命令](../src-tauri/src/workspace/execution.rs#L140-L167) · [交接](../src-tauri/src/runtime/mod.rs#L628-L753) · [退出](../src-tauri/src/runtime/exit.rs) | [锁序、审批与回收](verification/extension-fixes-recheck-implementation.md#z60) |
| Z63～Z66 压缩与普通请求 | [读到消息体结束](../src-tauri/src/providers/cli.rs#L499-L570) · [专用校验](../src-tauri/src/providers/decode/summary.rs) · [正写入计数](../src-tauri/src/providers/cli/output.rs) · [系统占位](../src-tauri/src/runtime/relay.rs#L243-L284) | [尾帧](verification/extension-fixes-recheck-implementation.md#z63) · [字段兼容](verification/extension-fixes-recheck-implementation.md#z64) · [短写](verification/extension-fixes-recheck-implementation.md#z65) · [布局](verification/extension-fixes-recheck-implementation.md#z66) |
| Z67 跨代恢复 | [原号查证](../src/bridge/execution.ts#L423-L519) · [版本追平](../src/bridge/execution.ts#L1481-L1509) · [队列操作](../packages/chat-ui/legacy/taskQueue.js) | [按钮与即时权限](verification/extension-fixes-recheck-implementation.md#z67) |
| Z69 联合验收 | [输入法边界](../tests/browser/ime-enter.spec.ts#L357-L441) · [并行首片](../src-tauri/src/runtime/tests/streaming/compaction/delivery/isolation.rs#L210-L347) · [当前材料检查](../tests/verify-inventory.mjs#L168-L214) | [六组交叉、同端视觉与非打包回归](verification/extension-fixes-recheck-implementation.md#z69) |
| Z70 纯文本 | [配对与文件示例](../packages/chat-ui/legacy/markdownLinks.js) · [目标识别与右标点](../packages/chat-ui/legacy/main.js#L3368-L3460) | [两宿主与扫描边界](verification/phase1-final-recheck-implementation.md#z70) |
| Z71～Z72 切代与重置 | [启动取值](../src-tauri/src/storage/recovery.rs#L710-L754) · [预留交接](../src-tauri/src/runtime/mod.rs#L628-L786) · [重置结果](../src-tauri/src/runtime/context.rs#L10-L169) · [历史菜单](../src/shell/HistoryActions.tsx) | [同区偏好](verification/phase1-final-recheck-implementation.md#z71) · [提交阶段与反馈](verification/phase1-final-recheck-implementation.md#z72) |
| Z73、Z75 流式协议 | [行结束](../src-tauri/src/providers/decode.rs#L544-L665) · [原生写端](../src-tauri/src/providers/cli/output.rs#L100-L131) · [绑定、分项和最终核对](../src-tauri/src/providers/decode/summary.rs) | [Messages](verification/phase1-final-recheck-implementation.md#z73) · [Responses 严格兼容边界](verification/phase1-final-recheck-implementation.md#z75) |
| Z74 图片投递 | [槽位与会话复核](../src-tauri/src/runtime/image_delivery.rs#L15-L111) · [通知消费](../src-tauri/src/workspace/notifications.rs#L240-L286) | [失败、等待和原槽回滚](verification/phase1-final-recheck-implementation.md#z74) |
| Z76 查证与共享 | [跨代查证](../src/bridge/execution.ts#L423-L519) · [行操作与归属](../src-tauri/src/runtime/shared/controls.rs) · [写前确认](../src-tauri/src/runtime/stream/controls.rs#L65-L92) | [只读查询与实际写入](verification/phase1-final-recheck-implementation.md#z76) |
| Z77 一期收口 | [交叉场景与判定](phase1-final-recheck-implementation.md#z77) · [材料反例](../tests/verify.test.mjs#L191-L209) · [六组入口](../tests/verify.mjs#L17-L41) | [联合回执、限制与回退](verification/phase1-final-recheck-implementation.md#z77) |

历史材料：[早期实施计划](implementation-plan.md)、[评审时的缺陷](project-evaluation-report.md#submission-review)、[Z23 记录](verification/chat-execution-task-flow-prepack-consistency.md#review-1219b)解释当时行为。计划中的拟议方案与旧数字不能代替上表源码和本轮复验。

<a id="verify"></a>
## 本机非打包验证

按[两平台规程](verification-ci.md)准备现有离线缓存、工具链、本地测试浏览器和独占回环端口，使用临时项目及独立数据根。`npm run verify -- --plan` 只列计划；`npm run verify` 串行执行清单及专项、前端和协议、格式与两套严格检查、全量原生、双引擎重点和全量、许可及资源与文档检查。失败看首个非通过步骤，没运行不算通过。专项和全量有重叠，不相加。编辑器诊断、截图目检、独立性能采样另做。`npm run check` 会构建原生应用，不是此入口。

[默认忽略项](verification-ci.md#默认不运行的前置项)按真实编译清单分为本地 CLI、固定归档、需联网、外部中控、平台与 CLI 组合。另行核验或授权后才可逐项运行；不自动下载、不扫跑忽略集。浏览器不能替代原生 WebView、输入法、高对比、通知送达、文件选择或安装体验。

<a id="inventory"></a>
## 候选源码与图片

[分类路径清单](verification/project-evaluation-implementation/inventory.md#files)来自受限 Git 路径与文件类型，含本地未跟踪源码。核对 [npm 锁](../package-lock.json)、[Cargo 锁](../src-tauri/Cargo.lock)、[聊天组件许可](../packages/chat-ui/legacy/LICENSE)、[主许可](../LICENSE)、[第三方声明](../THIRD_PARTY_NOTICES.txt)、[Web 配置](../vite.config.ts)、[原生构建入口](../src-tauri/build.rs)及[资源规则](../scripts/package-policy.mjs)。不含本机签名选择、凭据、用户数据、测试输出、旧报告原件和截图。它不是上传清单，也不说明已提交。

[逐图复核](verification/project-evaluation-implementation/inventory.md#screens)区分布局参考、历史验收和本轮证据。自动标记只用于本地复核；未命中不等于可公开。保留原链接和文件，不上传、不批量删除。

<a id="release"></a>
## 发行与外部限制

[历史候选记录](verification/m6-6.md)不代表本轮构建。干净克隆、托管 CI、Windows 原生编译与实物、macOS 系统准入、两端首次任务与升级回退均需独立证据。按[发行判定](../DISTRIBUTION.md#release-decision)和[审批边界](project-evaluation-implementation.md#conditional)分别处理安装、签名、公证与发布。[M5.2](verification/m5-2.md#L35-L37) 指出的持久归属、断线竞争、重启和明确转移已在本地中控解决（[R1a-03](verification/remote-office-r1a.md#r1a-03)），尚未部署。逐目录挂载、正式连接、发送额度和管理界面已在本地完成（[R2](verification/remote-office-r2.md)），还没有用真手机测过。中控未部署前，已安装的应用只会显示「中控版本较旧」。
