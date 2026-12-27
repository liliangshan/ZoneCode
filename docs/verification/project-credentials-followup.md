# 项目凭据首版补完善清单

2026-12-27 · 对照[实施方案](../phase2-project-credentials-implementation.md)和[首版验收](project-credentials.md)。先列项，再逐项实施；每项有实际验证证据后才勾选。初始状态全部未完成。

## 修改清单

- [x] F01 · 大响应送达：按最终 JSON 的 UTF-16 单元计数，超限隐藏正文。边界、分块清理、真实 CLI 联测 3/3 通过；约 105 KB 响应后下一次 GET 正常到达，回执归零。
- [x] F02 · 取消关闭：暂存无正文和引用的终态，取消后重验原调用并仅交付一次。关闭、停止、审批回归 4/4 通过，无新连接，回执结清。
- [x] F03 · 普通 Cookie：安全订单正文保留，Cookie 值及编码回显隐藏，签发响应仍不返回正文。订单对照、签发及作用域等 19/19 通过。
- [x] F04 · 过期填写申请：两区查询均重验修订，通知触发清除旧草稿。原生 7 通过，双引擎 6/6 通过；可选 CLI 的表单和真实超时在 F11 补测通过。
- [x] F05 · Body 编辑：桌面摘要返回格式，不回传值，模型列表不新增字段。重开、替换、原样发送及冲突拒绝，原生 4/4、双引擎 4/4 通过。
- [x] F06 · 请求卡片：原生事件只含调用号、阶段和可选 HTTP 码；普通及任务卡不提供详情，未知或未送达触发待核对计数。真实 CLI 与恢复 3/3、双引擎 8/8 通过；对照 MCP 卡，查看 1120 px 常规和 320 px 任务行截图，五种状态及计数均可见。
- [x] F07 · 独立核对入口：配置损坏、版本过新时均能核对，320 px 对照原 MCP 待核对区域。初测 4 例把重复只读刷新计为写入，改为断言唯一写操作和参数，双引擎 12/12 通过。
- [x] F08 · 回执读取异常：无记录和读取失败分开，角标显示「!」，重试只读，保留原件、阻止发网。初测合成文件权限过宽，改用 0600 后原生 3/3 通过。双引擎 14/14 通过；对照同屏 MCP 核对框，常宽暗色中文、320 px 亮色德语大字均可换行，键盘重试后恢复真实计数。
- [x] F09 · 选择失败分类：仅原调用、原执行且队列仍有效时给出固定原因。受限审批与完全访问均验证缺失、越界、停用、锁定，错参和重复回调仅通用拒绝，不建回执、不连接。含真实 CLI 损坏项目隔离、审批时序和策略降级共 6/6 通过。
- [x] F10 · 重选目录：原生只提示有无待恢复文件，不解锁、不恢复。项目打开后复用原凭据面板，迟到的选择和列表不覆盖新视图。三种移除状态等原生 7/7、双引擎 16/16 通过；常宽亮色中文和 320 px 暗色德语大字对照原恢复、清空弹窗，取消后焦点归位，确认前零写入。
- [x] F11 · 整体验收：0.1.75 和七语说明已同步。凭据与普通 HTTP 105/105、桌面 IPC 9/9、前端单元 54/54、真实 CLI 桥接 23/23、双引擎定向复测 560/560 通过。全仓仍有失败，详见下方实测与未测范围；勾选表示完成验收记录，不表示全仓通过。
  - [x] F11 补查 · Z27 仅允许 9 个明确的凭据源码、测试和验收文件名。8 个排除反例通过；独立目录实际放入 7 个模拟私有文件和 1 个普通源码，只新增普通源码。

## 范围

凭据原样保存、原样发送。只调整本功能及对应测试；不改并行远程办公逻辑，不批量格式化共享文件，不降低 Clippy 级别。全仓检查单列结果。C4、C5、安装、打包、提交和发布不在本批范围内。

## F11 · 整体验收记录

2026-12-27 · macOS arm64 · Rust 1.99.1 · Node 25.8.1 · Chromium 149.0.7827.55 / WebKit 26.5。以下针对 **0.1.75 整合快照**，使用独立源码、Vite 缓存和临时测试项目。沿用已有本地依赖、合成数据与回环服务，不接触用户凭据。并行区的 0.1.74 版本记录单独保留，旧版首验数据不改。各组用例有交集，不累加。

### 已核实

- `npm run version:check`、`git diff --check`、`python3 -I scripts/notices.py --check` 均通过。版本已同步 npm、Cargo 清单和锁文件、变更记录及「设置 → 关于」七种语言。不需要迁移，不改变凭据发送格式。
- `npm run typecheck` 和 `npm run typecheck:chat` 通过。第一次 `npm test` 为 52 通过、2 失败（隔离副本缺 `.gitignore`，两个构建配置断言报 `ENOENT`）。只补齐该文件后 54/54 通过，无跳过，未执行打包。
- `node --test --test-concurrency=1 tests/dual-cli.test.mjs tests/credential-cli.test.mjs tests/mcp-cli.test.mjs`：23/23 通过。真实 CLI 等待填写 65,002 ms，原调用只恢复一次，两个请求各一次，合成标记命中 0。取消、拒绝、过期、双区上下文及停止隔离均通过。

- 「设置 → 关于」实看：与同一版本说明中原有远程办公文案比对，1120 px 亮色中文 Chromium、320 px 暗色德语最大字号 WebKit 均可悬停并用 Enter 展开；显示 0.1.75，新增首句字号、颜色和换行与相邻说明一致，两端段落横向溢出均为 0 px。另在每个引擎切换全部七语，首句各不相同，1120 和 320 px 均通过宽度断言。
- 配置备份、任务历史、会话切换及任务流保护组独立复测：184 通过、2 个可选用例忽略、0 失败，包含全部 4 个 `storage::catalog::backup::` 用例。
- 真实 CLI + 浏览器表单：`ZONECODE_TEST_FILL_BROWSER` 分别选择 Chromium 和 WebKit，重跑 `installed_project_credential_fill`、`installed_project_credential_first_api`，两端各 2/2 通过。另设 `ZONECODE_TEST_FILL_TIMEOUT=real`，无界面等待 240,109 ms 后收到过期通知，迟到提交无效。
- 重选目录补测（模拟桌面 IPC）：两引擎从锁定状态打开含旧凭据的项目，锁定期间未读取条目；显式解锁后才展示待恢复数量，按 Escape 关闭，全程零写入。
- 本批涉及的 47 个源码、测试及版本文件逐一核对：程序和用例与冻结快照一致，补查的两个校验脚本以修正后复测的版本为准。补完善清单、首版验收和实施方案中的链接与锚点分别通过 2、107、28 项，不包含其他会话后续写入。

### Rust 与真实 CLI

- `cargo test --locked --offline --no-fail-fast -- --test-threads=4 --quiet` 首轮退出 101：库 1,246 通过、1 失败、67 忽略，应用 17 通过，文档 0 项。唯一失败为并行区 `remote::tests::isolated_secure_roundtrip`，`src-tauri/src/remote/tests.rs:855` 的测试域读取返回 `Err(Vault)`。原副本同一二进制不改代码，`--exact --test-threads=1` 单项复测通过。未把单跑结果改写成全量首轮通过。
- 依照 C3-03 范围运行 `cargo test --locked --offline --lib -- --include-ignored --test-threads=1`，指定项目凭据、普通 HTTP、工具调用、回执、任务历史等七个过滤条件：**105/105 通过，0 忽略**，其中真实 CLI 14 项。覆盖原样请求、首次登录、跨会话更新、两项目同名凭据隔离、超限响应、断连重启与人工核对。
- `cargo test --locked --offline --features lifecycle-probe --bin zonecode workspace::credentials:: -- --test-threads=1`：9/9 通过。探针构建有既有 `workspace/system_language.rs:29` 的 `apply` 未使用警告。

### 浏览器回归

全仓 `playwright test --workers=4` 发现 58 个测试文件，两端各 939 项。首轮 **1,724 通过、154 失败**，不能算全绿。直接运行 Playwright 漏了 `tests/chat-probe/build.mjs`，70 项缺 `tests/.data/chat-probe/index.html`；其他 84 项中 66 项明确出现 `list_files`，4 项出现 `dropped_files`。与首版相同的 12 组共 486 项，首轮 483 通过，Chromium 的凭据英文长表单点击超时、供应商夹具收到 `check_environment_updates`、任务流切换后未及时看到草稿。首轮名为 F04–F10 的新增浏览器用例共 24 项全部通过。首验范围包括 `credentials`、`mcp`、`mcp-card`、`releases`、`execution`、`flow-authority`、`flow-generation`、`task-history`、`conversations`、`projects`、`settings`、`providers`。其他失败涉及行内链接、文件面板、历史恢复等；未为凑通过数修改无关界面或弱化断言。

改用 `npm run test:e2e -- … --workers=2`，按仓库约定先生成聊天测试页面，再对上述 12 组及 `chat-probe` 复测，**560/560 通过**。其中首验范围 486/486（每引擎 243），聊天探针 74/74（每引擎 37）；首轮三项失败均在原断言下通过，没有增加超时、重试或跳过。该结果不能替代 58 个文件的全仓检查。

首轮 154 项失败全部按原用例复测：上面覆盖 73 项，其余 81 项按首轮失败 ID 复测，5 通过、**76 仍失败**（每引擎 38）。其中 66 项出现额外 `list_files`，4 项出现 `dropped_files`，4 项超时，2 项 `lookup-catchup` 计数不符。按文件分别为 `closing` 20、`shortcuts` 18、`model-scope` 10、`system` 8、`recovery` 6、`runtime` 4、`submission-recovery` 4、`usability` 4、`lookup-catchup` 2。均在上述 12 组及聊天探针以外。根因未逐项确认，不将它们一概归因于并行修改。

### 全仓工程检查与清单差异

- `node --test tests/verify.test.mjs`：无 Git 元数据的副本初测 12/18；补齐仓库输入并在临时目录初始化空 Git 后为 15/18，修正上面的凭据文件误判后为 16/18。剩余 Z27、Z36 都在 `verifyDocs()` 检查旧文档时失败，例如 `docs/phase1-signoff-recheck.md` 指向已不存在的 `tests/browser/reset-context.spec.ts`。没有放宽文档校验、改动历史验收或并行区文件。
- 按名称单独校验 `tests/verify-inventory.mjs` 的可选测试分组，编译清单与源码一致，共 67 项（CLI 43、浏览器 2、归档 6、网络 5、控制器 9、平台 2），不是 67 项都已运行。该脚本的另一个检查 `rustList()` 未通过：`docs/verification-ci.md:57` 的 216 个历史基线名称中，3 个 `remote::registration::tests::waits` 名称在快照中不存在：`z31_continue_already_stale_revision_never_requests_catalog`、`z31_office_failed_refresh_cannot_reissue_a_lease_on_old_registration`、`z31_reconcile_rechecks_before_presence_and_on_completion`。未删除基线或改动并行用例。

本批 22 个 Rust 文件逐文件 `rustfmt --check` 通过，含共享文件的凭据相关片段。以下是同一整合快照的全仓结果，未对并行区应用格式化、修改枚举或关闭告警：

- `cargo fmt --check` 退出 1：`src-tauri/src/runtime/tests/fifo.rs:704,744` 和 `src-tauri/src/storage/files/tests/copies.rs:71` 的三处换行。
- `cargo clippy --locked --offline --all-targets -- -D warnings` 退出 101：`clippy::large_enum_variant`，`src-tauri/src/remote/protocol.rs:651` 的 `HostFrame`、`src-tauri/src/runtime/stream/controls.rs:17,143` 的 `Authority`、`Flight`。后者与凭据审批共用文件，报错在远程审批的数据结构，未改这些定义。
- **隔离对照，不是当前全仓结果：** 另取 C3 的 0.1.70 基线副本，叠加本批凭据修改，`stream.rs`、`stream/controls.rs` 只取凭据片段。首次选取时相邻片段合并，保护断言中止；拆开后发现漏拷 `http_tool/credential.rs`，报 `E0308`。补齐同一快照的调用方后，同一条严格 Clippy 命令通过。旧基线 `cargo fmt --check` 仍有 `remote/registration/tests.rs:243` 和 `runtime/tests/fifo.rs:703,743` 三处格式差异。

### 结论和未测范围

本批凭据修正通过定向回归，**不能据此宣称全仓通过**。请求按用户提供的值保存与发送，不补、删或推断认证前缀。读取异常不等于无记录，核对和重读不会再次发出业务请求；重选目录不会自动恢复旧值。

未验证 Windows 真机、原生系统文件选择器及正式 WebView、真实业务账号与外部服务、整机断电。凭据场景使用合成数据和隔离测试库；浏览器模拟桌面 IPC，不等于安装包实测。未执行 C4/C5，未打包、安装、提交或发布。
