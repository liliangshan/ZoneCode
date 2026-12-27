# 供应商模型列表、编辑与显式缓存

## V01 状态更新 · 2026-12-27

0.1.86 的 Responses 和 0.1.87 的 OpenAI Chat Completions 均在普通聊天与工具回传中发送 `x-session-id` 和 `x-zcode-app-version`，无需开启显式缓存。Chat 不增加正文 `user` 或 `metadata`。完全关闭提示缓存且不启用显式缓存时，两项请求头也不发送。详见[会话路由离线验收](responses-cache-comparison.md)。

**0.1.87 用户实测确认可用。** 见 [V01 对照结果](responses-cache-comparison.md)。扩展未发显式缓存键时，历史上游回包仍有缓存读取。0.1.75、0.1.84 的本地工具回传均保留了前轮输入。下方 0.1.83 记录仅证明当时的会话字段与前缀行为，未做线上单变量归因。

## Responses 普通聊天的会话标识 · 0.1.83（2026-12-27）

**比对。** 用户指定的两组本机请求中，近期相同路由别名的普通 Responses 请求都使用短 `instructions` 和首条 `developer`，均有未启用显式缓存的样本。扩展转换器把包含会话 ID 的 `metadata.user_id` 同时放在 `user`；部分入口还有 `metadata.session_id`。旧桌面端缺少这些字段。请求副本不能证明别名背后的实际模型，也不能证明网关使用哪个字段分配缓存。未复制、上传或重放实际请求。

**改动。** [原生转换](../../src-tauri/src/providers/cli.rs)使用已绑定的 CLI 会话生成 `metadata.session_id`，`user` 与 `metadata.user_id` 是只含该 ID 的相同 JSON 字符串。普通 Responses 主请求与本轮工具回传共用标识，不使用执行 ID、设备 ID、账号或传入的任意元数据。不改 `store: false`、采样、输出上限、工具定义或计量。关闭缓存且未启用显式缓存、缺少有效会话、内部请求和其他协议不增加这些字段；显式缓存仍单独控制 `prompt_cache_key` 与 `prompt_cache_options`。

**离线验收。** macOS arm64，Rust 1.99.1、Node 25.8.1，独立副本、临时配置及本机回环。新增断言在旧逻辑得到 `user = Null`，修复后通过。

- `cargo test --offline --locked --lib -- --test-threads=1 providers::tests::model_tests z49_ z66_ streaming::request_trace providers::tests::isolated_provider_matrix`：29/29。[别名与会话隔离](../../src-tauri/src/providers/response_layout_tests.rs)覆盖主区、并行区、自动、透传、关闭、显式优先和无效会话；[实际 HTTP 请求](../../src-tauri/src/runtime/tests/streaming/relay_write/ownership/slots.rs)先核对会话归属再对比不同测试目录的内容。
- `cargo test --offline --locked --lib -- --ignored --test-threads=1 installed_responses_cache installed_write_markdown installed_stream_and_interrupt installed_relay_failures`：4/4。真实 CLI 2.1.352 在[自动模式工具往返](../../src-tauri/src/runtime/tests/streaming/relay_write.rs)保持原有全部输入前缀、工具定义和会话字段，没有强开显式缓存；[显式模式两轮](../../src-tauri/src/runtime/tests/streaming.rs)的会话字段与缓存键一致。模拟的缓存用量只验证计量，不代表线上命中。
- `cargo test --offline --locked --lib -- --test-threads=1 providers::cli:: runtime::relay::` 对应 14/14；追加 `providers::tests::tail_tests:: providers::tests::missing_cache_write_with_reported_read_counts_as_zero storage::files::tests::copies::` 40/40。补测初次从工作区父目录启动误选 Rust 1.94，回到项目目录使用固定版本后通过。
- `npm test` 55/55，`npm run typecheck`、`npm run typecheck:chat`、`npm run version:check`、本批 Rust 文件格式和 `git diff --check` 通过。`playwright test tests/browser/{releases,providers}.spec.ts --workers=2`：Chromium、WebKit 合计 36/36。参照原模型编辑器和「关于」说明，深色下展开缓存选项，原有模式不变；320 px 德语大字号浅色下键盘展开说明，新增段落正常换行。

**待真实网关复测。** 保持同一供应商、模型、会话和工具集，使用自动模式、关闭显式缓存，连续发起足够长的普通对话和工具回传。从第二次起比较上游报告的缓存读取量及请求前缀；若仍为零，应确认网关路由、模型支持及可缓存长度。未测试外部服务，未打包或替换应用。

## 全局默认上下文长度 · 0.1.77（2026-12-27）

入口：引导第 3 步「配置模型」或「设置 → 模型供应商」顶部的「全局默认上下文长度」。初始值 **512000 tokens**，最大输出为 0 时自动压缩阈值为 393600。即使还没有供应商，也能先设置默认值。

- **仅用于以后新增的模型**（默认选中）：新增供应商、编辑供应商时增加的模型、详情页拉取的新 ID、手动新增模型都使用该值。导入文件显式指定的长度优先，缺失或 0 才补默认值。旧版省略整块设置的存量模型仍按 1000000 读取，不会随升级或刷新列表改变。
- **同时同步全部已有模型**：显示数量，覆盖所有供应商的在册模型，包括已停用项及自定义长度，不恢复已删除项。最大输出超过新窗口时提前显示影响数量和调低后的上限。默认值与模型一次保存，版本不匹配先重读，不会部分同步。即使默认值未改也能执行一次全量同步，之后仍允许逐个模型覆盖。
- 设置按本机全局模型目录保存，不改每个项目的模型选择。已派发的请求保持原窗口；两区的普通、任务流和压缩请求下次绑定时读取新参数。不会提高服务商实际支持的窗口。

**验收**：独立 macOS arm64 副本，原生定向 91/91（库 88、应用 3），覆盖升级、重启、存量与增量、跨供应商停用项、重叠保存、注入写入失败回滚、导入及请求绑定。前端单元 54/54、聊天类型检查、版本及变更文件格式检查通过。Chromium / WebKit 模拟桌面 IPC，`onboarding`、`providers`、`settings`、`releases`、`credentials` 共 154/154 通过。实看 1040 px 引导及 1150 px 设置，对照供应商列表与单模型编辑器，卡片间距、按钮、数值输入和焦点样式一致。320 px 七语大字下长文案及按钮可换行，无横向溢出；实测悬停、键盘打开、Esc 取消、非法数字、重载、保存中防重复及两种同步范围。未用真实账号或安装包验证。

**整合检查**：应用与本次测试的严格 TypeScript 定向检查 103 个文件无错误。全仓 `npm run typecheck` 报并行测试 `tests/browser/task-history.spec.ts:16,17,25` 的 `TS2345`；`cargo fmt --check` 仍报 `runtime/tests/fifo.rs`、`storage/files/tests/copies.rs`，严格 Clippy 仍报 `remote/protocol.rs`、`runtime/stream/controls.rs` 三处 `large_enum_variant`，未修改这些并行代码。以下保留旧版实测值。

---

2026-12-16 · ZoneCode 0.1.0 · macOS arm64 本地测试构建

## 页面与操作

入口：设置 → 模型供应商 → 选择供应商 → 模型行右侧「编辑」。首次配置的第三步复用同一页面。对照用户提供的两张截图，在本机浏览器用隔离样例打开 `claude-code-config-helper-new/media/configView.js` 和 `configView.css` 的配置页，实际展开列表、悬停、打开编辑器、勾选显式缓存。扩展仅作只读参考。独立版沿用原供应商详情、通用设置开关和自定义下拉，不改其他设置页布局。

- [模型列表](model-settings/models.png)：供应商名称旁为开关，右侧为编辑、查看／隐藏、拉取、删除。表格按模型 ID 自然排序，另列启用开关和编辑、删除操作。停用项仍可编辑，已停用的模型不出现在聊天、工作区和图片模型选择器中。供应商与模型删除均需确认。全局默认模型随工作区模型配置保存。供应商详情不再提供默认模型卡片和按钮；手动添加与连接测试保留，测试模型选择仅在当前详情页有效。
- [编辑模型](model-settings/editor.png)：模型 ID 在新增时填写，编辑时只读。显示名称只改变展示，不替换请求用的 ID。实测双栏、初始焦点、数值校验、保存和重新打开。没有「显示在顶部模型下拉」「视觉」「工具调用」。
- [缓存下拉](model-settings/cache.png)：悬停、切换、键盘和 Esc 收起可用。显式缓存开启时普通缓存模式暂时禁用，取消勾选后恢复之前的模式。Anthropic 使用原生协议，不发送 OpenAI 显式缓存字段。
- [320 px 列表](model-settings/models-narrow.png) · [320 px 编辑器](model-settings/editor-narrow.png)：长网址与模型 ID 换行，操作按钮可达。编辑表单改单列，输入框内长字可滚动，菜单在下方空间不足时向上展开。Esc 先收起下拉，再关闭编辑器，不退出供应商详情。修复了通用弹窗宽度覆盖和停用供应商后焦点丢失的问题。

## 默认模型入口与连接测试（2026-12-16）

- 以用户截图、改动前的供应商详情和同端工作区模型选择器为参照。移除独立的模型数量／默认模型卡片、“设为默认模型”按钮及 `select_default` 桌面命令。工作区保存普通模型后更新新项目继承的默认值，不覆盖其他已有区域。
- [桌面连接测试](model-settings/connection-test.png)：多个启用模型时，临时选择框与「测试连接」按钮在同一卡片内。选择不会发请求或写入工作区；实际测试只发送所选模型 ID，切换清除旧结果，返回列表再进入不保留临时选择。[只有一个启用模型](model-settings/connection-test-single.png)时不显示下拉框。
- [320 px 长名称](model-settings/connection-test-narrow.png)与[展开菜单](model-settings/connection-test-menu.png)：沿用原卡片和下拉组件，关闭时截断并保留完整标题，展开后长选项换行，按钮可达，无横向溢出。实测悬停、切换、取消测试、折叠再展开、Esc 返回。修正 WebKit 展开后按 Esc 意外关闭整个设置的问题，Chromium／WebKit 相关 72 项复测通过。浏览器使用模拟 IPC，未调用付费服务。

## 设置如何生效

| 设置 | 独立版默认值与实际行为 |
| --- | --- |
| 上下文长度 | 1,000,000 tokens。已有明确配置保留；导入时缺失或 0 使用独立版默认值。私有 CLI 启动时读取普通模型窗口，区域调度器在派发时按目标模型重新计算自动压缩阈值。不会扩大上游实际支持的窗口。 |
| 自动压缩 | 沿用原有区域开关。参考扩展的输出预留和 90%／80% 规则，默认窗口与输出配置下阈值为 784,000；小窗口不能容纳固定预留时使用比例阈值。只在本区启用且达到阈值后触发。 |
| 最大输出 Tokens | 0 保留原请求上限，正数进一步限制该上限。Chat 和 Messages 使用 `max_tokens`，Responses 使用 `max_output_tokens`。 |
| Temperature、Top P | 默认均为 1，默认只发送 Temperature。支持同时发送、仅 Temperature、仅 Top P、两者都不发送；保留 0 值。 |
| 提示缓存模式 | 兼容协议默认自动，转换时去掉原生断点；透传保留系统、文本和工具定义上的 `cache_control`；关闭不发送缓存参数。Anthropic 自动模式保留原生断点。关闭参数不代表能关闭服务商自己的自动缓存。 |
| 显式缓存 | 默认关闭。对支持的 Chat 和 Responses 网关，以当前区域的 CLI 会话 ID 作 `prompt_cache_key`，发送 `prompt_cache_options`（`explicit`、`30m`）。Chat 在 system 消息设置显式断点；Responses 使用 `instructions`，不重复放入 `input`。没有有效会话或非空系统前缀时不发送半套字段。 |
| 思考模式 | Chat 和 Responses 默认透传。保留区域显式指定的思考强度；自动强度下可将 CLI 思考预算换算为档位。透传读取 Chat 的 `reasoning_content` 或 Responses 的公开思考摘要，去除重复终态。关闭时不转换这些内容，不影响正文。Anthropic 使用原生事件。 |

[存储](../../src-tauri/src/storage/model_settings.rs)按供应商和模型分别保存参数。停用保留设置；从列表移除保留历史引用，不能自动改投另一模型。详情页拉取只补缺失 ID；供应商表单拉取仍由用户勾选后保存。扩展导入保留支持的参数，不导入凭据和无关字段。原有备份可读取，新备份保留模型参数。运行中不更换已绑定的请求配置。

## 验收结果与边界

- [浏览器回归](../../tests/browser/providers.spec.ts)：`npm run typecheck`、18 项前端单测、244 项浏览器测试（Chromium 与 WebKit 各 122）通过。用模拟桌面 IPC 检查界面、模型启停、别名刷新、拉取合并、取消和删除。没有向截图中的服务发请求。
- [原生模型测试](../../src-tauri/src/providers/model_tests.rs)：临时目录验证导入、保存、重启、备份恢复、旧修订拒绝、无效数值、停用与删除。三种协议均验证四种采样方式和输出上限。Chat、Responses 经本机 HTTP 回环检查相同会话保持缓存键、不同会话不混用、显式缓存优先、思考开关和用量拆分。
- [真实 CLI 回环](../../src-tauri/src/runtime/tests/streaming.rs)：CLI 2.1.141 连续两次通过 `/v1/responses`，缓存键、`instructions` 和工具定义一致。第二轮本地服务模拟输入总数 100、缓存读 70、缓存写 10，原生聊天事件收到未缓存输入 20、读 70、写 10；思考摘要和正文各出现一次。另测原生 Messages 前缀及中断、[任务流自动压缩](../../src-tauri/src/runtime/tests/shortcuts.rs)，共 3 项通过。**这是请求形状和回执传递验证，不是公网缓存命中率。**
- Rust 默认离线测试：142 项库测试和 5 项应用测试通过，19 项默认忽略。格式、默认与 lifecycle-probe 严格 Clippy 通过。初次打包的凭据检查匹配以 npm 缓存配置变量名开头的连续字节；隔离探测统一采用 npm 支持的大写环境变量名，未更改检查规则。8 项离线组件测试通过。
- macOS arm64 本地测试 ZIP：`test-packages/macos-arm64/0f81fda430f3d5aedd242321d16ce55a1bc1dc76042c200cda7caced4d005637/ZoneCode-0.1.0-macos-arm64-TEST-UNSIGNED.zip`，7,006,543 字节。源码指纹、ZIP SHA-256、应用完整性和包审计通过。仅 ad hoc 签名，未公证，Gatekeeper 拒绝（退出码 3）。未替换已安装应用或扩展，未发布。未验证 Windows、Linux 原生应用或付费网关。

真实网关复测：确认目标网关支持上述显式参数，在对应模型的编辑器中勾选「显式缓存」并保存。同一工作区和模型下连续发两轮，先核对请求是否复用相同前缀与缓存键，再看第二轮网关的缓存读取量。若网关不接受扩展参数，取消勾选，按服务支持情况选择自动或透传；应用不会自动改协议重发。
