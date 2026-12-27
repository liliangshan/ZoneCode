# 分组上下文与会话恢复 · 0.1.88

## H01 补充 · 0.1.89 会话标题与大记录（2026-12-28）

- [原生读取](../../src-tauri/src/storage/conversations/external.rs)按 JSONL 逐行解析并累计内容散列。移除单文件 64 MiB 和列表累计 256 MiB 限制。最多检查最近 500 份，单行最多 4 MiB，每份保留的问答文字最多 16 MiB、10000 条，不截断超限记录冒充完整记录。未检查、超限、不匹配与无法读取／无有效提问分别计数。
- 仍只读标准目录顶层的独立会话。初始消息必须在所选目录，后续允许同目录树下的工作目录，不允许 `..` 或相邻目录。记录中的路径只作比对，不用于打开文件。切换过子目录的记录只恢复历史，不恢复 CLI 上下文。标题依次取同会话最新有效手动标题、自动标题、首条有效提问；不向模型请求生成标题。
- [抽屉](../../src/shell/RestoreChats.tsx)用本地通道显示已检查数和当前记录进度。先查小记录，按修改时间展示；已核验项可在扫描结束前预览。切换范围、重新加载、关闭抽屉后丢弃原通道及旧预览的结果，通知原生停止扫描。扫描不保存正文，预览只保留末 6 条各 500 字符；确认时重新核对来源，只写独立会话的问答文字，不回放工具、权限或隐藏内容。工具结果中独有的信息需要重新读取。
- [聊天区](../../packages/chat-ui/legacy/main.js)只对新增恢复会话的不可变文字前缀分页，每页 80 条，从末页开始；搜索读取全部恢复文字并定位对应页。切页保留导入后新增消息和草稿。分页约束的是渲染节点，不是磁盘或 IPC 分页；加载区域时仍读取完整的已保存历史。

### 本次验收

- 独立副本、macOS arm64。只读核验本机来源时只统计数量，不记录标题、正文、路径或会话标识，未导入真实记录。写入和续聊测试只使用合成记录、临时数据目录及本机回环。
- 浏览器对照 0.1.88 会话抽屉、恢复预览及「关于」截图，进度条沿用同端自动拉取的细条和主题色。检查悬停、键盘预览、后台扫描时切换范围／关闭、旧回调、加载失败重试、手动选择区域和历史模式。七语 320 px 长标题、分组提示与预览无横向溢出；德语浅色双行按钮调整为等高，中文深色已加载项可直接打开。合成长记录首屏仅渲染最近 80 条，翻页、跨页搜索及返回最新不覆盖追加消息和草稿。关于页仍可键盘展开。
- Rust 存储、会话、转录相关测试 64 通过、6 项按标记跳过，其中 `installed_external_chat_text_resume` 另跑通过，其余 5 项未运行。合成 65 MiB 工具内容和 9 MiB 可见文字，验证逐条通知、取消、有限预览、写入与重新读取及超限提示。真实私有 CLI 接本机回环：导入时零请求，主动发问后工具前后两段可见回答均保留，合成工具参数、返回值和思考内容未发送。`cargo fmt --check` 通过；Clippy 检查库与桌面程序时仅在命令行排除下文所列的既有 `large_enum_variant`。
- 0.1.91 合并工作树：Chromium + WebKit `conversations`、`copies`、`storage`、`releases` 共 96/96；`npm test` 55/55。版本、桌面和聊天类型检查及前端构建通过，Vite 仍有大于 500 kB 的分块提示。未打包或安装。

## 0.1.88 原始验收记录

2026-12-27 · macOS arm64，独立副本，临时数据根和合成记录。未扫描真实 Claude Code 历史，未同步真实模型，未调用外部模型，未覆盖 0.1.87 应用。

## C01–C06 · 默认值与重算

- 引导第 3 步与设置 → 模型供应商共用[分组编辑器](../../src/settings/ContextDefault.tsx)。压缩默认 `1000000`，普通默认 `512000`；可单独保存、单独同步。按[当前打开项目的显式引用](../../src-tauri/src/storage/context_groups.rs)划分，按记录 UUID 去重，关闭、归档、移除、模板和跟随普通不计。共享模型以压缩为准，已停用项仍纳入，已删除项不写。预览按当前组默认值与模型现值的差异统计自定义值，历史数据没有手动编辑标记。
- 保存本组时核对目录修订和原生引用快照，显示实际变更、停用及最大输出下调数；可展开核对具体模型、项目和区域。用户在聊天里保存压缩变更后还需确认影响。只向桌面宿主显示计数，不把项目列表传给聊天 iframe。任务绑定后不受影响，下一次按新窗口派发；没有按名称限制模型或探测 2M 能力。
- 原生端在项目打开、重新加入并打开、模板首次继承、最后引用解除以及原 UUID 恢复时处理受影响模型。备份预览用本机当前默认重算恢复项；确认前重新检查项目分组。模型、项目、模板跨文件写入通过[可恢复发布记录](../../src-tauri/src/storage/context_commit.rs)区分提交前和提交后，失败不提交未确认的界面选择。非默认的压缩长度会写入新字段；回退旧版前请恢复 `1000000`，不要用旧版强行读写新目录。

## H01 · 会话列表 → 从 Claude Code 恢复

- [独立入口](../../src/shell/RestoreChats.tsx)默认只查当前项目，点击上级工作区才改查父目录。只读当前用户标准 `.claude/projects` 中对应的直接会话文件，不搜索子代理目录或自定义配置根。按目录编码、文件 UUID、消息工作目录及来源会话同时核验。预览最多显示末 6 条文字、每条 500 个字符，确认时重新核对源内容。只在确认后写入独立的新会话，不覆盖源文件、旧草稿、队列或另一区。
- [解析与重建](../../src-tauri/src/storage/conversations/external.rs)只提取用户和助手可见文字，不携带工具输入、工具结果、隐藏思考、权限、配置或附件。单份文件 64 MiB、单行 4 MiB、可见文本 8 MiB 或 10000 条；单次列表最多 500 份、累计读取 256 MiB。过大、损坏或归属不符的记录跳过并提示；可解析的损坏尾行之前的文字仍可查看。
- 当前仅对相同工作目录、来源与私有 CLI 均为 `2.1.352`、未损坏、首条用户末条助手、文字不超过 512 KiB 的记录提供文字上下文续聊。可以取消勾选。其他情况仅恢复显示历史，明确提示不恢复 CLI 上下文。创建新的私有会话标识和文字链，不沿用外部授权或会话 ID。不会自动发出模型请求，用户后续主动发送消息才带上文字历史。来源去重范围为目标项目内的两个区域。

## 验收结果

- Rust 1.99.1：`cargo test --manifest-path src-tauri/Cargo.toml --offline --locked --lib -- --test-threads=2 storage::tests:: storage::catalog:: runtime::tests::conversations:: runtime::tests::model_scope:: runtime::tests::projects:: runtime::tests::transcript:: providers::tests::model_tests:: runtime::tests::streaming::compaction::responses::`：101 通过，6 项按标记跳过。包含写入中断重开、目录提交前后恢复、备份重算、双区切换、旧会话切回、损坏尾行、同名目录、来源变动与重复恢复。旧备份断言原先期望恢复手填值，按 C06 改为验证预览及落盘均按本机默认值，其他设置完全相同。模板继承有变化时改用新修订复查。
- 另外使用 `--ignored --test-threads=1` 分两轮跑 `installed_external_chat_text_resume installed_conversation_handoff installed_responses_cache installed_every_protocol_calls_once_and_continues` 4/4 和 `runtime::tests::transcript::` 3/3。包含上一条跳过的 5 项；需要联网下载更新的 `updated_conversation_handoff` 未运行。真实 CLI 与本机回环确认：建立恢复会话时未发送模型请求，用户提交新问题后能看到原问答与新问题，不含合成隐藏思考。源记录按字节未变。
- Node 25.8.1：`npm run build` 通过（Vite 提示主包超过 500 kB）；`npm run version:check`、`npm run typecheck`、`npm run typecheck:chat`、`python3 -I scripts/notices.py --check`、`git diff --check` 通过，`npm test` 55/55。`playwright test tests/browser/{conversations,model-scope,providers,onboarding,releases,projects}.spec.ts --workers=3`：Chromium 和 WebKit 180/180。修改前模型选择夹具缺少 `list_files`，补入空目录响应；新确认层和旧选择校验参数加入后，原断言相应更新并复跑。
- 浏览器参照 0.1.87 引导模型卡、供应商设置、聊天模型弹窗和会话抽屉：两组沿用原行高和编辑按钮；展开同步影响可见停用模型与区域，压缩切换显示新旧值并可 Esc 取消，恢复可切换来源和目标，历史模式有单独提示。七语 320 px、中文深色、德语浅色及大字号设置下长文换行，无横向溢出。关于页仍可键盘展开。未测 Windows 或全量原生套件。
- `cargo clippy --manifest-path src-tauri/Cargo.toml --offline --locked --lib --bins -- -D warnings` 仍受 3 项原有 `large_enum_variant` 阻止：`remote/protocol.rs:651`、`runtime/stream/controls.rs:17,143`，文件与 0.1.87 相同。仅在命令行附加 `-A clippy::large_enum_variant` 后其余检查通过，未改项目规则。
