# 图片生成配置与内置 MCP 验收

2026-12-16 · ZoneCode 0.1.0 · macOS arm64 本地测试构建

## 使用入口与界面

打开项目后，点击聊天输入框工具栏的「图片」。首次可预填向导中的图片模型，但工具默认关闭。打开开关，选择已有提供商及支持图片接口的模型，或切换到独立配置，至少保留一种输出格式，点「保存配置」。**连接跨会话共用，任务按项目、区域、队列和上下文代次隔离。**「本地检查」不发网络请求，不表示网关能够出图。保存不会生成图片。

在本机浏览器用隔离数据打开 `claude-code-config-helper-new/media/chat/imageGeneration.js` 与 `imageGeneration.css` 的参考弹窗，对照用户截图。ZoneCode 的[桌面弹窗](../../src/shell/ImageDialog.tsx)复用聊天组件的样式、七种语言文案和本应用的自定义下拉。密码框在主窗口内，不通过聊天 iframe 传递。

- [已有提供商](image-tools/provider.png)：520 px 弹窗，顶部为启用开关与重新加载，分别展示已保存状态、本地检查结果及本会话最近任务。下方是连接方式、提供商、模型、地址、格式和存储提示。只列出有地址且已启用的提供商及其启用模型，不按聊天协议猜测是否支持生图。失效选择不自动改投其他模型。
- [独立配置](image-tools/custom.png)：切换到 Base URL、模型、API Key 或无需鉴权。实测替换、待移除、撤销移除、显式刷新丢弃未保存输入和取消。检查时不发送替换密钥；仅明确保存时传给原生端。独立密钥留空保留，更换地址不可沿用旧密钥。配置文件位于用户配置目录下的 `models/image-tools.json`，只保存元数据及系统凭据引用。
- [320 px 浅色长模型名](image-tools/narrow.png)：切换、悬停、展开、Esc 和滚动均已触发。长选项在菜单内换行，内容区独立滚动，底部本地检查、取消与保存按钮可达。无横向溢出。四种格式全关时阻止保存。PNG 默认开启，GIF 仅在明确指定动画时发送帧参数，SVG 只按源码文本展示。
- [切回原会话后的结果消息](image-tools/delivered.png)：图片生成或编辑完成后，任务列表先更新。等到原会话可发送时，聊天里才显示带预览的用户消息，随后是普通模型的回复。模型续答可能产生 token 费用。切换、查看和放大不会重新投递或重新生成。旧版只有任务记录、没有投递消息的图片仍在「当前会话的图片任务」中查看。

## 结果投递与显示（2026-12-16）

- 对照扩展 `chatViewHost.ts::appendImageResult` 与 `imageTools/results.ts`。移除 `ChatPane` 的临时助手通知。只有[工作线程产生的新结果](../../src-tauri/src/providers/images/completion.rs)进入[原生投递](../../src-tauri/src/runtime/image_delivery.rs)，不从项目任务目录、历史文本或前端事件触发。模型收到 `[image-generation-result]` 加 JSON，包括操作、任务、状态、模型、相对文件路径、类型、大小和可选错误码，不发送原提示、编辑源图、凭据或下载链接。
- 原项目、区域、队列、上下文代次必须匹配。原窗口忙、正在请示、压缩、队列暂停或切到另一会话时等待，不插队、不覆盖草稿。最多保留 256 个尚未认领的实时结果；重启不重扫。投递前在原队列记录任务编号，随后将 `image-result-<taskId>` 用户消息写入原会话，模型回复按正常流式消息入库。投递不确定时不重发。结果只保存摘要与图片引用，预览根据任务编号按需读取并校验，不执行 SVG。
- 使用本地 CLI 2.1.141、临时项目与回环模型及图片服务完成两次生成、一次编辑。模型请求中逐条核对三次独立结果用户消息及其回复，重复处理同一事件不增加模型调用或生成次数。另测切到新会话再切回、执行中等待、认领后中断、上下文重置及并行区隔离。未调用真实付费图片服务。
- 本地 Chromium 与 WebKit 实测：以原有用户气泡、相邻 Read 卡片和图片预览为参照。任务通知不新增聊天行，投递时只有一条用户消息，流式回复在其下，切换后消息编号不变。实际悬停、点击放大、Esc 关闭，检查[320 px 长模型名](image-tools/delivered-narrow.png)换行、长路径省略、缩略图等比缩放和草稿保留；没有横向溢出。多张、缺图、SVG 源码及下载失败各有独立断言。

- 最终回归：Chromium / WebKit 共 284 项、前端单测 19 项、Rust 默认测试 187 项通过（另 24 项默认忽略）；单独执行真实 CLI 的 `installed_read_image` 与 `installed_image_server` 均通过。Rust 一轮 `http_round_trip_and_disconnect` 回环读遇到 `WouldBlock`，独立复测与完整串行重跑均通过。类型、格式、默认及 `lifecycle-probe` 严格 Clippy 通过。macOS arm64 自签内测 ZIP `47eea3b16bd9d66b520d383a738dbaa69c8b99e6b8031645a0a2099f095596bb`，未公证、未覆盖安装。

## 聊天图片预览（2026-12-16）

- 本地浏览器参照原聊天工具卡、附件预览和[旧版完成通知](image-tools/result.png)。[Read 折叠状态](image-tools/inline-read.png)下直接显示成功返回的图片；展开后仍可看工具详情及混合返回的文字。后续文本和用量更新不重复插图。图片与生成结果共用[点击放大](image-tools/inline-read-large.png)和 Esc 关闭操作。
- [320 px Read](image-tools/inline-read-narrow.png)与[窄屏生成结果](image-tools/inline-generated-narrow.png)：按比例缩放、不裁切，长路径截断并保留完整标题，聊天区无横向溢出。实际操作了悬停、展开、折叠、切换区域、后台完成和返回原会话。
- [Read 预览](../../src/bridge/chatImages.ts)只用本次 CLI 成功回传的 PNG、JPEG、WebP、GIF 数据块，不根据文件名或模型文字重读路径，不把图片字节放进消息补丁、文本历史或草稿。该预览随聊天文档卸载释放，不为历史文本补读文件。生成图按原任务和图片编号调用本地 `image_open`，由原生端核对会话、长度、摘要和格式。预览失败保留原打开入口，SVG 保持源码查看。
- [真实 CLI 用例](../../src-tauri/src/runtime/tests/toolbar.rs)以临时 PNG 和回环模型验证 `Read` 返回 `image/png` 图片块；[生图与编辑用例](../../src-tauri/src/runtime/tests/image_mcp.rs)使用回环图片服务。界面验收使用模拟 IPC 和本地绘制的样例图片，不使用用户文件或真实付费服务。

- 本轮 Chromium / WebKit 全量 282 项、前端单测 19 项、Rust 默认串行 185 项通过，另有 24 项默认忽略。单独运行的真实 CLI 图片读取和图片工具两项通过。多图通知中有效图片按原顺序展示，丢失的文件保留打开入口，重复通知不新增消息。macOS arm64 内测 ZIP 摘要 `0fdd09676cc50722ba6c59dcf124f7f5d58826af4354977da771f3eb10ea346b`，仅本地自签名，未公证，未覆盖安装。

## 工具与数据边界

[进程内 MCP](../../src-tauri/src/runtime/image_mcp.rs) 使用私有 CLI 的 SDK 管道，不需要用户另装 MCP 包或开放图片服务端口。每轮派发时绑定配置，提供给模型的工具列表和允许格式随下一轮更新，无需重启 CLI。已受理的图片任务持有原连接和输出目录句柄。旧配置尚未提交的请求如遇版本冲突会被拒绝，不改用新连接。

| 工具 | 功能 |
| --- | --- |
| `openapi_generate_image` | 提交一次生成请求，返回任务编号。 |
| `openapi_edit_image` | 读取项目内 1–16 张本地参考图，用一次 JSON 请求编辑。 |
| `openapi_get_image_task` | 查询当前会话的指定任务。 |
| `openapi_list_images` | 分页列出任务与相对路径。 |
| `openapi_search_images` | 按提示词做不区分大小写的字面搜索。 |
| `openapi_image_generation_info` | 查询模型、格式与限制，不返回地址、密钥。 |

[生成与编辑](../../src-tauri/src/providers/images/mod.rs)可能计费。编辑会把原图发送给配置的服务商；如需在每次发送前检查图片路径，请使用受限访问。只允许项目内路径或本会话的已有输出，不接受任意外部文件、链接、输入网址或直接提交的图片字节。单文件上限 20 MiB，编辑源文件合计上限 100 MiB。支持内嵌图片、同源结果 URL 及不同域名的公网 HTTPS 图片直链；下载不转发模型鉴权头或 Cookie，不跟随重定向。PNG/JPG/GIF 校验后保存；SVG 只支持静态子集。GIF 尺寸须为 16 的倍数，默认 9 帧、每帧 200 ms。

生成文件和包含提示词的任务记录保存在当前项目 `.LLSOAI/openapi-image-generation/` 下的 `images/` 和 `tasks/`。请勿将私密提示词或图片提交到版本库。打开结果前重新核对归属、文件类型、长度及摘要。丢失终态的任务列为已中断，不自动重发。

## 上游已返回、桌面端没有图片（2026-12-16）

旧版的 `IMAGE_FORMAT_UNSUPPORTED` 同时用于响应解析、下载地址限制、体积、解码和格式校验。即使生成接口返回 2xx，`data[].url` 指向独立图片域名时，也会在发起 GET 前被拒绝。旧任务没有保存响应正文或签名 URL，不能通过旧错误码确定某一单的具体失败分支，也不能靠升级恢复原图。先在上游核对原任务，避免多次计费。

- [结果处理](../../src-tauri/src/providers/images/media.rs)：优先使用非空 `b64_json`，否则读取 `url`。保留同源结果支持，外部地址仅接受公网 HTTPS 域名、默认端口，检查并固定所有解析地址。下载使用独立客户端，保留链接自身的查询参数，不转发模型鉴权头、Cookie 或 Referer，不跟随重定向，不重发生成请求。任务文件不保存回包、签名 URL 或模型密钥。响应 JSON 单独预留 Base64 编码开销，结果合计不超过 20 MiB。
- [本地模拟接口](../../src-tauri/src/providers/images/tests/delivery.rs)：两组 1024 × 1536 PNG（指定与省略输出格式）都只产生一次 POST 和一次 GET，保存后按原会话读取并校验字节。覆盖空 Base64 字段、混合公网与私网解析、异常链接、重定向、403、非图片、回包缺项和格式不符。外部域名仅在测试构建中映射到回环服务，未访问真实 CDN 或调用付费生成接口。
- [聊天结果](image-tools/delivery-failed.png)与 [320 px 浅色任务列表](image-tools/delivery-history.png)：参照原有成功通知和图片任务卡片，沿用原字号和留白。实际悬停、展开、关闭并刷新，失败只显示一条结果，长提示换行，无错误的打开图片按钮，刷新不会重新生成。Chromium / WebKit 图片定向 6 项、前端单测 19 项、Rust 串行 173 项通过（另 24 项默认忽略）；类型、格式和全目标 Clippy 检查通过。

## 完全访问与钥匙串（2026-12-16）

- 主区和副区各自按已保存的权限启动 CLI。完全访问使用 `--dangerously-skip-permissions`；受限访问使用 `--permission-mode acceptEdits`，另允许后续切换。更改权限不打断正在执行的任务。下一轮发送前，若权限变化，先发 `set_permission_mode`，核对本次请求 ID、成功状态和返回的权限；拒绝、超时或不一致时不按旧权限发出消息。`AskUserQuestion` 仍等待用户作答。
- 启用内置图片工具后，完全访问对上表六项均跳过逐次确认，包括收费生成和编辑。受限访问保留授权。原生端在交付工具调用前绑定当前主执行的工具名、编号与完整参数；收费调用仅可消费一次，旧 SDK 缺少编号且参数匹配多项时拒绝。没有为子智能体、未启用的图片工具或其他 MCP 服务增加权限。文件编辑自动放行时仍在交付前捕获快照，成功回执到达后才记入本次修改。
- [真实 CLI 回环验证](../../src-tauri/src/runtime/tests/image_mcp.rs)：CLI 2.1.141 在同一 PID 内完成七轮、十三次模型请求。关闭工具时不暴露图片工具；开启后完全访问查询和生成不弹窗；切回受限访问时查询要求确认，生成拒绝不发请求、允许只提交一次；再切到完全访问，编辑本地 PNG 不弹窗。回环图片端共收到两次 `/v1/images/generations` 和一次 `/v1/images/edits`，三项成功，其他区域没有记录。全程未调用真实付费接口。
- 完全访问不会改变 macOS 钥匙串的访问控制。本地图片配置检查和保留旧凭据的配置校验只检查引用与目标，真正发送时才读取密钥。同一服务及账户同时进行的模型或云存储密钥读取合并为一次，成功和拒绝均不跨批缓存。固定[开发签名](local-signing.md)保持应用身份，不代替系统授权。旧临时签名存入的凭据或不同账户仍可能分别询问。本次没有访问真实用户密钥或更改钥匙串访问列表，未验证系统弹窗次数。
- 界面参照扩展 `media/chat/permissionPicker.js` 和同端原权限菜单、相邻模型选择控件。七种语言仅更新完全访问的说明，标明可能计费和编辑上传原图。实际在本地浏览器展开、悬停、切换、切换区域并重载，主副区选择独立。[深色聊天](image-tools/access.png)、[320 px 浅色聊天](image-tools/access-narrow.png)和[德语窄屏引导](image-tools/access-de.png)保留原勾选、边框、字号及间距，长文本正常换行，无横向溢出。Chromium 和 WebKit 全量 266 项、前端单测 19 项、类型检查通过。

## 本次回归与测试包（2026-12-16）

- 默认 Rust 回归首次在 `resume_workflow` 重开临时数据目录时出现 `InUse`。单独复测和随后完整串行复测通过：171 项库测试、6 项应用测试，另 24 项默认忽略。格式、默认和 `lifecycle-probe` 严格 Clippy、组件声明检查通过。另选 7 项真实 CLI 隔离测试全部通过，覆盖受限启动后切至完全访问、用户提问、修改和还原、续聊、图片工具、缓存、中断及任务流。
- `npm run package:test` 通过。macOS arm64 自签名 ZIP 为 7,609,705 字节，SHA-256 `4ad2a6fa164fc3d7c54394fdab31db81b5f263a096247b2210aec1498bdff0ca`。源码指纹、包摘要、解压后严格签名校验通过，指定签名要求与已安装应用一致。已安装应用可执行文件摘要未变。未公证，Gatekeeper 拒绝（退出码 3），未安装或发布。未用原生窗口或真实钥匙串条目验收系统弹窗。

## 早期版本验收记录（权限行为及测试包以上文为准）

- [浏览器测试](../../tests/browser/shortcuts.spec.ts)：类型检查和前端单测 18 项通过；Chromium、WebKit 各 123 项通过，共 246 项。页面测试使用模拟 IPC，不代表真实图片接口已连接。
- [原生服务测试](../../src-tauri/src/providers/images/tests.rs)：验证草稿检查不落盘、不出网、旧版本拒绝、格式限制、编辑路径校验、真实本机 `/gateway/v1/images/edits` POST、任务完成事件、分页与搜索、拒绝重复提交、跨区隔离、重启后打开和篡改检测。Rust 默认离线测试 146 项库测试、5 项应用测试通过，20 项默认忽略。格式、默认与 lifecycle-probe 严格 Clippy、组件声明和相关 VS Code 诊断通过。
- [真实 CLI 联调](../../src-tauri/src/runtime/tests/image_mcp.rs)：CLI 2.1.141 及本地模拟模型，关闭时 0 个图片工具，启用后 6 个，授权前无任务。实际调用 `/v1/images/generations`，确认只发布 PNG 参数，关闭后下一轮恢复 0 个工具，PID 不变，已受理任务仍写入原会话。另验常规工具授权、任务流压缩、Messages 和 Responses 两轮缓存，5 项通过。未请求真实付费图片服务。
- 隔离 macOS 应用已编译。桌面锁屏，`swift tests/lifecycle/verify.swift --image-tools` 未进入窗口交互；待解锁后以私有测试夹具复验。未做 Windows、Linux 实机验证。
- `CARGO_NET_OFFLINE=true npm run package:test` 通过包审计。另行复核源码指纹、已编译应用、`codesign --verify --deep --strict` 和 ZIP 摘要。测试 ZIP 共 7,249,612 字节，SHA-256 `d293c58c4e31cf1156f50a2438fbab8d4fa7df3088c12d37fa763f3d44cc9b04`。仅 ad hoc 签名，未公证，Gatekeeper 拒绝（退出码 3）。未安装、替换现有应用或扩展，未发布。
