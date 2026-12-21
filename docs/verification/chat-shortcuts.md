# 桌面聊天快捷区验收

2026-12-16 · ZoneCode 0.1.0 · macOS arm64 测试构建

## 使用与对照

在本地 Chromium 载入 `claude-code-config-helper-new/media/chat/index.html` 和原脚本、样式，以隔离的宿主消息模拟 VS Code。实际悬停、点击 CC任务流，切换子智能体，打开用量和悬停压缩按钮，核对 `taskFlow/open`、`subagents/select`。对照 `src/llsTask/menu.ts`、`tools.ts`、`src/editorChat/runtime.ts`、`src/relay/taskRequestInjection.ts` 以及 ZoneCode 同一行的自动压缩开关。未更改扩展。

- **CC任务流**：点击将 `@llsccai-task` 加到现有文字前；空输入时选中可替换提示。输入需求或项目内 Markdown 方案路径再发送，例如 `@llsccai-task 按 docs/plan.md 实施`。不读取 VS Code 当前标签。提示原样、只有触发词或带附件不提交。普通多行消息不拆分。
- [步骤与核对](chat-shortcuts/flow.png)：使用同一队列位置，展开显示任务和进度。已暂停的队首可点「继续」，核对包含真实任务 ID 的草稿，再发送恢复原项，不新增一项。继续草稿与本次选择和队列版本绑定，编辑或切区后需重新选择。执行中不可直接清除，未知结果先核对。「清除并新建」只移除选中的等待任务流，随后填入新草稿，不直接发送。[320 px 恢复弹窗](chat-shortcuts/resume.png)实测长标题省略、正文换行，三项操作可见，无横向溢出。没有倒计时自动执行。
- **上下文用量**：[1040 × 715 深色](chat-shortcuts/usage.png)展示 `752.8k/1m · 75.3%`，点击展开配置容量、占比、预留和自动压缩触发值。最近一次模型消息输入、输出、缓存读写合计，不把多轮账单当成本次占用。复用 70% 和 90% 提醒样式。窗口使用模型配置而非固定 200K。[无数据](chat-shortcuts/empty.png)显示未知而非 0，不能压缩。切区不继承用量。
- [460 px 浅色](chat-shortcuts/compact.png)：输入框与原工具栏未重排，浮层在聊天容器内，底栏换行，按钮可达。WebKit 点击后显式聚焦，Esc 可收起。空闲时手动发出 `/compact`，不提交或清空正在编辑的草稿。自动压缩关闭仍可手动操作。失败保留草稿；只有原生压缩边界能确认压缩成功。
- **子智能体**：沿用自动压缩旁的开关，默认关闭，按项目和区域单独保存。切换后仅影响下一轮，不改变在途请求，不打开独立付费提问窗口。关闭时过滤 `Agent`、`SendMessage` 和 `ListAgents`；开启只传递 CLI 实际声明的工具。本次私有 CLI 仅声明 `Agent`，未验证其余两项。子请求使用父轮绑定的模型和供应商，可能额外计费；不授予分离后台运行或递归委派。未给子请求提供任务回写和图片工具。
- **预览**：移除聊天代码预览开关和双向消息。后续[顶栏调整](conversations.md)将网页预览保留在「项目工具」中，右栏收起时可从聊天菜单重新打开。

## 原生与回归

[任务工具](../../src-tauri/src/runtime/task_mcp.rs)使用内部 SDK 控制管道，建流阶段提供 `create_llsccai_task_workflow`，执行阶段提供 `update_llsccai_task_workflow`。一次规划 1–128 步，要求唯一 ID、初始 pending。每轮只允许当前步骤回写。工具调用需与流中已验证的名称及参数相符，且队首、版本、执行归属仍有效。只有回写 completed 并收到 CLI 成功结果才能推进。没有回写则暂停，不因模型文字自动结算或重复付费。旧的逐行计划仍按原游标恢复。

- [浏览器测试](../../tests/browser/shortcuts.spec.ts)：使用真实页面与模拟 IPC，Chromium、WebKit 共 248 项通过。类型检查、18 项前端单测通过。
- 默认 Rust 离线测试：149 项库测试和 5 项应用测试通过，21 项默认忽略。格式和默认、`lifecycle-probe` 严格 Clippy 通过。覆盖重复状态、非法和越序 ID、未回写、旧版本清除与区域隔离。
- [真实 CLI 联调](../../src-tauri/src/runtime/tests/toolbar.rs)：CLI 2.1.141、独立临时配置和本地模拟模型。建流、`A-1`、`B-2` 三轮，进度 0/2 → 1/2 → 2/2，仅一项队列结果。子智能体关闭 → 开启 → 关闭，PID 不变。实际收到子请求，父轮收到子结果。连同图片、常规权限、压缩、流式中断和 Responses 缓存，另跑 6 项通过。没有请求外部计费模型。
- macOS 测试包审计通过，ZIP 7,240,211 字节，SHA-256 `cb11dd75a792882a831bf15094c71209d5c4e1e739c151770d6a7e75b94381b7`。仅 ad hoc 签名，未公证，Gatekeeper 拒绝。系统锁屏，未做可见原生窗口交互；未做 Windows、Linux 实机验证。未安装、覆盖或发布。
