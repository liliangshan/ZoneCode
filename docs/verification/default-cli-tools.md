# 桌面聊天使用 CLI 默认工具集

2026-12-16 · macOS arm64 · ZoneCode 0.1.0 内测构建

## 改动范围

对照扩展 `src/chat/cli/cliProcess.ts` 的 `buildStreamJsonArgs()`、`src/nativeCompactionPolicy.ts` 的 `buildCliChildEnv()` 和 `src/relay/taskRequestInjection.ts` 的子智能体过滤。ZoneCode 的[聊天启动器](../../src-tauri/src/runtime/launch.rs)不再传固定的 `--tools`，新会话与恢复会话均由实际启动的私有 CLI 声明内置工具。独立的版本探测不执行用户任务，仍不启用工具。本文取代旧验收记录中「聊天不提供 Bash」的描述。

- **工具可见不等于自动授权。** 受限访问使用 `acceptEdits`，常规操作可由 CLI 直接允许，需要确认的调用通过原有 stdio 通道提问。完全访问跳过逐次授权，但不替用户回答 `AskUserQuestion`。切换只影响下一轮。可执行命令具有当前系统用户的权限，不是项目沙箱；命令可能修改项目外文件，不能保证通过「本次修改」撤销。只在信任的项目中使用完全访问。
- **开发工具环境。** 只给子进程提供过滤、去重后的绝对目录，补充常用开发工具目录；不把空项、相对路径、当前项目、私有会话目录及指向这些目录的链接当成命令搜索目录。保留独立的 `HOME`、`USERPROFILE` 和 `CLAUDE_CONFIG_DIR`，不整份复制父进程环境，不修改系统 PATH。Rustup 工具链目录可用时传入 `RUSTUP_HOME`，不透传 Cargo 凭据目录。私有 CLI 仍按校验过的路径启动，不通过 PATH 搜索。
- **桌面端保留的约束。** [运行时](../../src-tauri/src/runtime/mod.rs)保留严格 MCP 配置和直接加载工具定义，避免延迟加载使[中转](../../src-tauri/src/runtime/relay.rs)无法按轮筛选工具。`--allowedTools` 只预授权两个任务流 SDK 工具，不限制内置工具集。图片工具按已启用连接提供，任务流按阶段提供建流或更新工具，不自动加载外部 MCP。`Write` 的项目内文本快照校验不变。（0.1.36 起快照只用于「本次修改」，不再限制写入，见[说明](../chat-session-and-full-access-plan.md#s3-无法记录改动的写入不再中断任务)。）未声明的工具调用仍拒绝，不通过名字猜测或改写成其他命令。
- **子智能体生命周期。** 子智能体关闭时过滤 `Agent`、`SendMessage` 和 `ListAgents`。2.1.345 在未指定后台执行时也曾直接返回异步启动结果，父任务可能先于子请求结算。聊天进程设置 `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`，不让子任务脱离原执行。桌面模式没有照搬扩展的全部环境变量或后台执行方式。

## 隔离验收

使用临时项目、独立会话和本机回环模拟模型。实际工具在真实 CLI 中执行，未连接付费模型。统计为普通请求关闭子智能体、关闭图片工具且没有 CC 任务流时，回环模型收到的声明数，不是全版本固定数量。

| 验证对象 | 实际结果 |
| --- | --- |
| 改前基线 | 2.1.141 仅收到 `AskUserQuestion`、`Edit`、`Read`、`Write`，没有 `Bash`。 |
| CLI 2.1.141 | 22 个内置工具。实际通过 `Glob`、`Grep` 找到夹具文件和目标内容。子智能体开启时多出 `Agent`。 |
| CLI 2.1.345 | 21 个内置工具。没有独立 `Glob`、`Grep`；模拟模型显式请求 Bash 执行 `find`、`grep`，文件名和内容正确返回。开启子智能体时出现 `Agent`、`SendMessage`、`ListAgents`。 |
| [两版 Bash 授权与开发工具](../../src-tauri/src/runtime/tests/streaming/default_tools.rs) | 受限模式下拒绝一次、允许一次，逐项对照工具回包和临时文件；同一 PID 切至完全访问后无提示执行。实际取得 `node`、`npm`、`git`、`cargo` 的版本，另一个项目不产生标记文件。简单重定向在受限模式下可由 CLI 自行允许，测试用独立脚本覆盖必须确认的路径。 |
| [任务流和子智能体](../../src-tauri/src/runtime/tests/toolbar.rs) | 两版均完成建流、两步更新和一次整项结算。关闭 → 开启 → 关闭期间 PID 不变；子请求不获得嵌套 Agent，父请求收到子结果。 |
| [图片](../../src-tauri/src/runtime/tests/image_mcp.rs)和[写入](../../src-tauri/src/runtime/tests/streaming/relay_write.rs) | 两版均验证图片配置与权限切换、结果投递、Responses 文档创建与撤销、未声明工具拒绝和断流保护。 |

默认 Rust 回归 184 项库测试和 6 项应用测试通过，另 27 项默认忽略。单独运行真实 CLI：2.1.141 通过 9 项，2.1.345 通过 5 项；两版存在重叠，不与默认套件相加。Rust 格式、默认及 `lifecycle-probe` 严格 Clippy、前端类型检查、19 项前端单测通过。本次未改界面，未验证 Windows/Linux 实机、在线搜索或每个工具的全部行为。

## 0.1.61 补充：定时唤醒

2026-12-26 · macOS arm64

CLI 自带的 `ScheduleWakeup`、`CronCreate`、`CronDelete` 和 `CronList` 在空闲时自行发起请求，而中转只接受已排入队列的任务，所以到点也不会执行。启动参数现在关闭这四个工具，改由内置服务 `llsccaiWakeup` 提供 `lls-ccai-schedule-wakeup`、`lls-ccai-list-wakeups` 和 `lls-ccai-cancel-wakeup`。名称和参数沿用扩展，诊断工具 `llsccaiVscode` 按要求未加入。

- **发送。** 到点的消息走与手机发送相同的持久队列，发给当初设定它的会话。每一轮的提交编号固定，发送后、保存前退出也不会重发。上一轮还在队列中时，下一轮等待。
- **保存。** 列表在应用数据目录的 `wakeups.json`，不写入项目。已发送记录不含提示词和原因。扩展保存在项目的 `.LLSOAI/wakeups.json`，两者互不读取。
- **授权。** 设定跟随权限模式；列出和取消已预授权。每次调用须来自当前回答且只能用一次，子智能体没有这些工具。
- **未运行时。** 应用关闭或会话未打开时不发送，恢复后只补发一次。

验收：私有 CLI 在本机回环模拟模型下收到三个新工具，没有上述四个自带工具；设定 3 秒后唤醒、列出，到点后自动开始新一轮（[测试](../../src-tauri/src/runtime/tests/wakeups.rs)，按需运行）。默认 Rust 回归 1137 + 14 项、严格 Clippy、类型检查和前端单测通过，关于页与七种语言的浏览器测试 22 项通过。

界面沿用现有工具卡片和用户气泡，没有新增样式。以 `http_fetch` 卡片为参照，用 Chromium 夹具展开比对：深色 1120 px 与浅色 420 px 下，标题、参数和输出的字号、对齐一致，长编号正常折行，没有横向溢出。气泡只检查了长文本折行，换行由原有的 `<br>` 处理保留。未在打包后的应用中实测，也未验证 Windows 和电脑睡眠后的补发。
