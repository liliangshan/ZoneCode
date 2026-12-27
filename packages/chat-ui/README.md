# 共享聊天组件

聊天组件用原生 HTML、CSS 和 JavaScript 渲染。外壳只提供一个有明确尺寸的空容器、已打包的聊天文档和适配器。每个容器只保留一份活动文档，不把项目预览页面、任意网址或用户输入传给 `page`。

## 来源和许可

- 自有扩展 `claude-code-config-helper-new`，版本 **3.2.123**，固定提交 `af8de5e2d8ea544f3eaf50577029f5832d89bea2`，`media/chat` 树 `1aa1d4ecd22f6d5de73041d81e37b1e24c806865`。版本以该提交的 `package.json` 为准，不跟踪扩展工作区的未提交改动。
- 原始许可为 [MIT](legacy/LICENSE)，Copyright (c) 2026 liliangshan。使用或分发组件时一并保留许可。原图标随模板和脚本提供，使用系统字体；参考截图不是打包素材。测试宿主使用 `@tauri-apps/api` 2.13.0，打包时另附其 `LICENSE-MIT`。
- `legacy/` 是从该提交提取后**继续维护的唯一渲染源码**，不是第二套测试副本。来源为 `index.html`、`main.js`、`cacheSolution.js`、`clipboard.js`、`imageGeneration.js`、`thinking.js`、`remoteOffice.js`、`markdownLinks.js`、`permissionPicker.js`、`taskQueue.js` 和五份原始 CSS。提取前逐文件比对，原 `main.js` 四处字面 NUL 转为等价的 `\x00`。没有引入扩展宿主、调度器、真实二维码或登录数据。
- M1.1 改动：模板移除扩展顶栏、会话抽屉和推广位；`main.js` 接收注入的端口并返回消息接收器，`clipboard.js` 共用同一条订阅；`remoteOffice.js` 改为可选的本地图片解析器。`theme.css` 是由测试主题迁入的桌面默认值。其余原生脚本与原五份 CSS 继续复用。

## 接口

从 [index.js](index.js) 引入 `mountChat(container, { adapter, page, view, theme, language })`。`view` 是宿主确定的视图键，不能拿可变的当前焦点当作任务目标。返回值提供：

| 接口 | 行为 |
| --- | --- |
| `ready` | 本次渲染器安装完成、已发起 `webview/ready` 后返回 `true`；加载中被替换返回 `false`。不是队列就绪或任务已提交的证明。 |
| `updateTheme('dark' 或 'light')` | 只切换当前文档的主题，保留输入框。 |
| `updateLanguage(code)` | 走原有 `i18n/update`，保留当前草稿和选区。 |
| `switchView(view)` | 相同键复用当前视图；不同键先撤销旧消息通路，再挂载新区，返回新视图的 `ready`。由宿主提供历史与队列，不重放提交。 |
| `captureDraft()` / `restoreDraft(draft)` | 保存或恢复本区的文本、选区、阅读位置、显式附件和附件栏折叠状态。没有提交、重放或切区副作用。 |
| `findHistory(query, index)` | 在当前渲染的消息中查找并定位，索引从 0 起，返回当前命中序号和总数。传空字符串取消高亮。 |
| `unmount()` | 关闭双向回调、移除文档、释放订阅；可重复调用。 |

`queueEnabled` 默认开启，控制输入框采用现有队列协议，不再由扩展侧栏类名判断。`title` 可设置内嵌文档的无障碍名称。两个图片回调都可省略，不能互作后备：

| [挂载选项](index.d.ts) | 输入与结果 | 何时使用 |
| --- | --- | --- |
| `resolveImage(file)` | `string` 文件名 → 同步返回本地资源 URI 字符串或 `undefined` | 仅[内嵌扫码弹窗](legacy/remoteOffice.js)在用户选择入口后查询随包素材。没有回调、未命中或加载失败时显示不可用提示，不联网。正式桌面用 `onRemote` 打开外层界面。 |
| `resolveChatImage(token)` | `string` 不透明令牌 → `Promise<{ url: string; open(): void } \| undefined>` | 仅本次挂载授权的 Read 或生成图预览。使用可解码的本地位图数据，不按路径或正文取图。缺省、未命中、异常或不可解码时不显示缩略图；生成文件仍保留原有显式操作。Read 预览只有用户激活后才调用 `open()`。 |

切区或卸载先使旧文档的收发、图片查询、迟到的结果和已取得的 `open` 失效，再销毁文档和端口。[桌面宿主](../../src/shell/ChatPane.tsx)还会清理[本次令牌表](../../src/bridge/chatImages.ts)。这不代表取消了已发出的宿主操作。

## 宿主接入

1. [资源清单](assets.js)列出 10 个脚本（含桌面只读任务历史 `taskHistory.js`）、6 份样式和许可。把它们与通过 `renderChatPage` 生成的 `chat.html` 放在同一打包目录。只使用随包资源。`page` 可传受信的同源 `chat.html` 路径，或扩展适配器生成的 `{ html }`。嵌入文档用于隔离样式和事件，不是执行不可信网页的沙箱。
2. [扩展适配器](adapters/vscode.js)：在扩展宿主用 `extensionPage(template, webview, localResource, nonce)` 生成文档，`localResource` 将清单文件名映射为本地 URI。外层 Webview 每次创建只调用一次 `vscodeAdapter()`，在重挂载之间复用。适配器收取 `from-extension` 包装或旧格式裸消息，向外发送原消息体。扩展仍自行决定当前会话；旧消息体本身没有订阅编号，不凭此推断跨会话归属。
3. `adapter.open(view, receive)` 同步返回带 `postMessage`、`dispose` 和可选 `getState` / `setState` 的端口。`open` 期间同步到达的消息先缓冲。扩展端口 `dispose()` 后，即便直接调用旧端口或保存的读取函数，`getState()` 也只返回 `undefined`，不再访问宿主；消息和写入同样失效。新端口仍能读取同一外层 Webview 的状态。界面状态不是执行凭证。送达与注销分三条路径：

| 宿主 | 送达与回执 | 销毁 |
| --- | --- | --- |
| 正式桌面 [layoutHost.history](../../src/bridge/layoutHost.ts) | `webview/ready` 后投影区域历史；仅有执行策略的开放区域连接 [executionBridge](../../src/bridge/execution.ts)。普通提交等 `saved`，直接命令等原执行 `written`；`claimed` 不能清稿。明确拒绝保留草稿，结果不明由桥按原身份只读核对。已核对或移除时仅在原挂载以 `execution/releaseDraft` 解除等待，不伪造成功。 | 保存允许保留的显示草稿；撤销任务历史、运行时绑定、观察与刷新回调，不停止原生任务。窗口内的未决身份供重挂查证，旧回执不能清新稿。 |
| 离线示例 `layoutHost.open` | 仅窗口内的独立区域模拟队列和历史，经 [共享协议](../chat-protocol/README.md) 送达。示例 `saved` 不是原生落盘或 CLI 写入。 | `dispose` 断开本次输出，区域示例数据由窗口持有，不重投。 |
| [chat-probe](../../tests/chat-probe/browser.js) 的 [tauriAdapter](../../src/bridge/tauri.ts) | 浏览器用模拟 IPC，原生探针另需专用编译特性；不是正式桌面入口。`chat_subscribe` 分配独立通道，`chat_post` 走带项目、区域、订阅的帧；明确提交冲突只拒绝原提交并重读一次，不重发。 | 立即忽略旧回调，串行 `chat_unsubscribe`；`idle()` 可等待已排队的 IPC。扩展方式的探针则释放外层消息监听。 |

均按当前归属及 `queueId + submissionId + draftRevision` 核对，只有匹配的成功回执且原稿内容、修订及附件对象和顺序均未变才能清稿。切区不授予重试权。

## 正文链接与工具路径

- [行内解析](legacy/main.js#L3346-L3430)对实时回复、历史及展开的成功工具输出使用同一规则。[扫描器](legacy/markdownLinks.js#L9-L47)按原文偏移标出已闭合的行内代码，示例中的引号、括号和链接不参与同行链接解析。仅 HTTP(S) 网页（含补全为 HTTPS 的 `www.`）有浏览器目标。裸网址在全角冒号、顿号和中日文引号处结束，强调标记和多余闭合标点不并入网址；显式标注的目标可保留标点，标题仅作提示。未完成的目标、拒绝的链接、Markdown 图片和工具错误保持原文，不请求图片。
- 工具输入中的文件字段由[当前端口](index.d.ts#L25-L26)显式声明 `toolFileLinks: true` 才可请求 `file/open`。[扩展适配器](adapters/vscode.js#L47-L51)声明支持；正式桌面和 Tauri 探针没有该操作，保留普通文字或原 JSON。这个开关不改变正文 Markdown、结构化附件和已授权图片的接口。
- [工具字段](legacy/main.js#L5176-L5208)只接受明确的项目相对路径（可带 `./`）或有扩展名的文件名。不用 basename、工作目录或前缀裁剪猜测归属；绝对路径、盘符、主目录、反斜杠、父目录、含空路径段和非字符串值不转链接。请求没有浏览器 `href`，需在当前文档无文本选区时明确点击或按 Enter。宿主仍须按当前项目解析、核对和授权；收到请求并不表示已打开或获准读取。

## 局部检查与复用边界

`npm run typecheck` 保持全局严格 TS；`npm run typecheck:chat` 由 [verify](../../tests/verify.mjs) 第 2 组单独运行。[局部配置](../../tsconfig.chat.json)显式列出六份 JS 实现，由文件级 `@ts-check` 检查挂载、[阅读锚点](layout.js)、[任务证据](taskEvidence.js)、扩展适配器、资源模板和[探针提交回执](../../tests/chat-probe/fixture.js)，并纳入共享协议、桌面适配器、[原提交核对](../../src/bridge/submissionEvidence.ts)和[类型正反例](../../tests/types/chat-ui.ts)。[检查自测](../../tests/verify.test.mjs#L70-L105)逐份确认实现属于编译根文件，并在编译器内存中注入类型错误，防止同名 `.d.ts` 遮蔽实现。另有[直接端口测试](../../tests/verify.test.mjs#L107-L155)和[双引擎用例](../../tests/browser/chat-adapter.spec.mjs)覆盖消息、状态读写、图片、缺省与销毁。未扩大到全部旧脚本。

[图片桥](../../src/bridge/images.ts)通过 `imageGeneration.js` 注册的 `window.imageGenerationLabel` 复用七语言查询；iframe 还使用同脚本的 `createImageGenerationUi`。[权限选择器](../../src/settings/AccessChoice.tsx)与 iframe 共用 `permissionPicker.js` 及 CSS。`labels` 可无状态查询，但 `bind`、`close`、活动弹窗、焦点及监听都属于各自文档。两处查表已共用同一份文案；保留脚本顺序、样式和许可，不把有状态组件或监听搬入共享纯函数。

## 容器与事件边界

- 宿主给聊天容器确定的宽高及可收缩的 `min-width: 0; min-height: 0`。收放预览只改变相邻区域尺寸；设置使用外层弹窗。不要在这些操作中调用 `switchView` 或换掉挂载节点。外壳不备份可执行队列。
- 每次挂载只查找一次 `[data-chat-view]`。内部查询从该根开始；`.chat-root` 接收拖放，聊天输入框接收图片粘贴，`[data-chat-layers]` 承载本视图的弹窗和右键菜单。文档选区变化与窗口失焦仅绑定当前内嵌文档，卸载时随 `AbortController` 释放。
- `@container chat`、`cqw` 和 `cqh` 依据聊天实际尺寸排版。系统减少动画和强制配色仍由媒体查询处理。`legacy/theme.css` 为原有变量提供两套配色。[阅读定位](layout.js)只保留显示中的行或文本位置，重排时重新计算偏移；原本贴底时继续贴底。

- `desktop: true` 启用桌面工具栏和语音入口，隐藏扩展推广。桌面外壳处理 `mcp/open`、预览与远程办公；离线窗口可通过端口的 `addFiles(files)` 直接接收粘贴或拖入的文件，只把区域内的资源编号和显示名交给渲染器。没有活动编辑器占位，也不根据文件名读取磁盘。
- 端口可选提供 `takePath(id)`：松手时用拖放数据 `application/x-zonecode-path` 里的一次性编号换取项目内的相对路径。`composer/addPath` 直接加入一条路径，`composer/dragEnd` 清除拖放提示。路径不占附件额度，最多 20 条，发送时以反引号包住写在正文后面，不读取文件。未提供 `takePath` 的宿主行为不变。
- 端口可选提供 `dropPaths(files)`：返回从系统拖入的文件的路径，加入方式同上。返回 `undefined` 或未提供时，仍交给 `addFiles` 作为附件。
- 队列只渲染宿主快照。运行中回车仍走 `queue/submit`，停止按钮单独绑定快照的运行项。底部有真实用量时显示原有用量条，否则提供上下文入口，不臆造用量。

验收记录：[M1.1 双宿主](../../docs/verification/m1-1.md) · [M1.2 容器隔离](../../docs/verification/m1-2.md) · [M1.5 聊天](../../docs/verification/m1-5.md)。
