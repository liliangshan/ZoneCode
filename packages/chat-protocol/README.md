# ZoneCode 聊天传输协议 v1

桌面端复用扩展的聊天消息体。`message` 仍是原对象，传输层另带 `route`，不向聊天组件传递原生通道、目录或执行权限。`session/init` 只加载历史，不创建会话入口。

## 接口与数据来源

- [contract.json](contract.json) 定义版本、初始化成员、请求与事件各自允许的操作及必填字段。`id` 为非空字符串，`uint` 是 JavaScript 可无损表示的非负整数。枚举按精确字符串匹配。新增操作时同步更新清单、两端必要的嵌套校验和[共享样例](samples.json)。
- [TypeScript](index.ts) 负责接收顺序、初始快照组装、请求与回执关联；[桌面桥](../../src/bridge/tauri.ts) 负责 `invoke` 和 `Channel`。`tauriAdapter(projectId, onError)` 绑定一个项目，`open(chatArea, receive)` 建立一次订阅。不同项目不能复用原项目的适配器。
- [Rust](../../src-tauri/src/protocol.rs) 的 `check_route` 检查路由格式与版本；`decode` 核对已登记的独立目标、消息方向及字段；`Targets::authorize` 使用宿主提供的当前区域状态校验业务目标。调用者须先核对窗口、项目授权与区域归属，校验和实际操作必须使用同一份有效状态。校验通过不等于已保存、已执行或已收到 CLI 回答。

## 一次订阅

1. `chat_subscribe({ route, events })` 先登记通道。`route` 包括 `version`、`projectId`、`chatArea`（`main` / `parallel`）、`subscription`。每次进入，即使返回原区域，也创建新编号。
2. `chat_post({ frame })` 提交 `{ route, message }`。`webview/ready` 触发初始化；宿主事件在外层增加单调递增的 `seq`。同一条有序 Channel 上重复或倒退的序号不再投递。来自其他项目、区域或订阅的帧不能推进当前序号。
3. 初始化的 `i18n/update`、`session/init`、`models/snapshot`、`queue/snapshot`、`chat/running` 必须带相同的外层 `initial`。齐套后按清单顺序交给渲染器，再按收到顺序处理期间插入的增量。`initial` 不是队列版本。缺队列时保留草稿，`queue/read` 只能重读，不自动提交。
4. `chat_unsubscribe({ route })` 只释放对应订阅。切区时先使旧回调失效，再按序注销和注册。取消视图订阅不停止任务；后台数据由区域服务保存，新视图用自己的快照恢复，不重投旧事件。

## 操作归属

| 操作 | 约束 |
| --- | --- |
| 提交与回执 | 路由匹配后再核对 `queueId + submissionId + draftRevision`。原渲染器仅在成功且草稿内容、版本和附件均未变时清稿。确定被拒绝可解除对应等待，未知结果不重发。 |
| 输出 | `message/append` 以消息 ID 建立记录；`message/patch` 按消息和片段 ID 更新。宿主先送最终正文，再送空闲事件。 |
| 排队 | 暂停、继续核对整队 `version`；编辑、移除、选取及预览核对 `itemId + revision`、状态及适用的编辑归属或资源标识。`QUEUE_CONFLICT` 只触发一次重读，不重放变更。 |
| 强制继续 | `queue/continueItem` 仅携带原队列、版本、进程代、队首条目及其修订和执行编号，不接受正文或附件。桌面桥使用点击时的界面语言，原生端按七种语言的固定文案生成消息（如英文 `Continue`）。校验普通待核对项后，在同一次保存中保留未知结果并把新消息放在等待项前。冲突或回执丢失只重读，不重复发送。 |
| 问答 | 使用 `requestId` 与原 `normal` / `taskFlow` 路由，Rust 还核对原问题文本。已关闭或不匹配的请求不再受理。这里的消息内 `route` 是原 CLI 路由，不是外层视图路由。 |
| 停止 | 运行中的 `chat/running` 在外层携带 `executionId`。点击停止时同步冻结该标识和原 `queueItemId`；Rust 再核对实际运行项和执行编号，不按收到请求时的焦点找目标。 |

未知操作或方向错误返回 `UNKNOWN_OPERATION`，字段不合法返回 `INVALID_MESSAGE`，旧订阅返回 `STALE_VIEW`，旧问题或执行分别返回 `STALE_QUESTION`、`STALE_EXECUTION`。版本不兼容返回 `UPDATE_REQUIRED`，桌面桥通过 `onError` 提示更新一次，停止该订阅的业务收发，保留注销路径。

## 桌面只读核对（非共享协议）

`lookup_submission` 以当前有效目标只读查询原提交号；返回原回执、`observedVersion` 与 `disposition`，不返回队列正文或指纹。`waiting`、`unknown`、`active`、`settled`、`removed`、`cleared`、`reviewed`、`unresolved` 分别描述等待、待核对、执行、终态、移除、清除、核对和证据不足。未确认或正在恢复时拒绝查询；页面不据此判拒绝。原提交代不随重试变化，执行代另验。

原生只在当前目标的已确认版本上查不到提交索引、也没有同提交号的队列行时返回 `null`。只有新代已接替原写入方、同区同会话的队列快照与运行时版本一致、没有先前的受理证据或待确认写入时，页面才据此解除原等待并保留草稿。查询超时、读取失败、同代查无或证据矛盾只允许重新读取。换代后查到原 `saved` 的未认领等待队首，按确认版本和行修订开放显式操作：手动暂停、失败或重开可继续或移除，附件损坏时只能移除该等待项，不可直接继续。查证本身不派发。

仅正式桌面 `history` 端口在原挂载内以 `execution/releaseDraft` 解除对应的 `queueId + submissionId + draftRevision` 等待，不发成功或拒绝回执；`execution/input.submissionPending` 只禁发送，不携带草稿。二者不是可经 `chat_post` 或远程提交的共享操作。窗口内重挂只重查，不用旧挂载的回执清稿。

在 ZoneCode 根目录使用 `npm run test:protocol` 回放双端样例。原生与浏览器验证范围见 [M1.3 验收记录](../../docs/verification/m1-3.md)。
