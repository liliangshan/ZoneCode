# 项目凭据验收记录

对应[项目凭据实施方案](../phase2-project-credentials-implementation.md)第 9.1 节。按任务编号追加实测结果。协议探针不代替正式产品验收。

首版后的修正和 0.1.75 复测见[补完善清单](project-credentials-followup.md)。以下保留各批次当时的验收结果。

## C0-01 · 真实 CLI 等待、取消和原执行续轮

2026-12-26 · macOS arm64 · ZoneCode 0.1.62 工作树 · CLI 2.1.352 · Node.js 22.24.0。仅验证，不升号。

**§4.2 结论：保持原工具调用等待。** 两次长测均等待 305.003 秒后在原会话继续，无需补发用户消息。305 秒是已验证的等待下限，不是 CLI 超时上限。C2 建议先给填写申请 240 秒的本机期限，留出回包时间；到期只结束原申请，不另起任务。填写时间与 HTTP 发网的 60 秒、登录后引用的 5 分钟分别计算。等待时释放区域锁，计为等待用户；CLI 取消、关闭项目或原执行失效时撤销申请。

### 怎么测

- [新探针](../../tests/credential-cli.test.mjs)复用 [SDK 管道夹具](../../tests/fixtures/mcp-cli.mjs)。在独立源码副本、临时工作区与空 CLI 配置中启动真实 CLI；本机回环模拟 Messages 模型及两个 HTTP 接口。测试宿主用内存模拟表单、凭据和一次性引用，未通过聊天或 `AskUserQuestion` 输入密钥。这里只验证工具协议，不是已经接通桌面管理器。
- 复跑：设置 `ZONECODE_TEST_CLI` 为已安装 CLI 的独立副本绝对路径，`ZONECODE_TEST_FORM_MS=305000`，用 `node --test tests/credential-cli.test.mjs tests/mcp-cli.test.mjs`。未指定 CLI 时探针跳过；默认等待 65 秒。只改变宿主保留回调的时间和测试护栏，不覆盖 CLI 工具超时设置。
- [原生 HTTP 对照](../../src-tauri/src/runtime/tests/http_mcp.rs)：`ZONECODE_TEST_SET` 指向含 CLI、Node 的工具副本，独立 Cargo 目标目录，`cargo test --manifest-path src-tauri/Cargo.toml --lib --offline --locked runtime::tests::http_mcp:: -- --include-ignored --test-threads=1`。首轮隔离副本缺 `tests/protocol.rs`，编译未进入测试，补齐该夹具后通过。

### 最终一轮结果

| 用例 | 预期 | 实测 |
| --- | --- | --- |
| P02 · 长等待与续轮 | 等待期间不先行发网，只续原调用 | 持有 305,003 ms；1 次用户输入、5 次模型请求、4 次权限请求、4 次工具回调；会话和各 `tool_use_id` 对应一致。登录与业务请求各 1 次 |
| P02 · 主动取消、表单过期 | 只结束原申请，迟到保存不再生效 | 两个独立场景各 2 次模型请求、1 次工具回调、1 份对应状态回执、0 次 API 请求。过期用 100 ms 的宿主模拟期限，不是 CLI 超时 |
| P02 · 停止执行 | 正确取消原 RPC，下一轮不收到迟到结果 | 发出中断后 4 ms 收到对应取消并结束原轮；同管道另发一次独立输入，共 2 次模型请求、1 次工具回调、0 次 API 请求。下一轮原调用为错误结果，未见迟到的保存回执 |
| P18 · 拒绝批准 | 不得启动 SDK 工具或发送请求 | 1 次权限请求、0 次工具回调、2 次模型请求、0 次 API 请求 |
| P18 · 早到与重复 | 批准记录未确认时不打开表单；重复投递无新操作 | 宿主刻意延后批准记账，真实回调先到，确认前未打开表单。分别在等待时和成功后重投原回调，共 2 次，均被探针拒绝，未增加 API 次数。重投由夹具注入，并非 CLI 主动重发 |
| P15 · 引用和泄漏检查 | 不改写认证值，只有引用可经过 CLI | 登录接口逐字核对合成值并返回另一合成 Token；模型从收到的工具结果取引用交给下一次创建，业务接口核对裸 Token 原值。引用消费后清空，未补认证前缀。成功场景扫描 5 次模型请求、CLI 输入/输出 13/72 帧及正常退出后 5 个配置目录文件，原文及其 Base64 命中均为 0；确认会话 JSONL 含对应调用编号 |

### 原生交叉检查与后续约束

- Node 共 22 项通过（新探针 5 项，既有 MCP 组含父测试 17 项），0 失败、0 跳过。Rust HTTP 组 3 项通过；原生控制与图片管道另选 6 项通过，覆盖双区、撤销、停止后不重放、早迟结果和许可消费。原生对照未使用新凭据功能。
- **早到可以实际发生。** 只在验证副本为 [`process.rs`](../../src-tauri/src/runtime/process.rs) 增加测试同步点：批准帧已写入并刷新，写线程在调用 `control_written` 前等读线程观察同一受限调用的 `tools/call`。复跑 `installed_cli_reads_pages_and_searches` 通过，等待 939 µs 便观察到回调。该时间是刻意安排的线程顺序下的一次观测，不是正常延迟承诺；没有在产品里加入等待或放宽权限。
- C2 要区分原模型的调用资格与用户批准。保留并复核原执行及参数；只有审批正在写入时才暂存对应早到回调，释放锁等待 [`control_written`](../../src-tauri/src/runtime/stream/controls.rs) 成功。失败、撤销或过期不能执行。取消按原请求号与 RPC 编号匹配，不能把中断 ACK 当成成功回执。发送后结果不明另按 §6.1 核对，不自动重放。
- **未验证：** CLI 的绝对超时上限、其他 CLI 版本和操作系统、真实供应商及外部业务、桌面表单和系统凭据库、正式 Rust 注入/脱敏/回执、项目归档与任务恢复。P02、P15、P18 这里只建立协议基线，正式验收留给 C2–C3。未执行打包、安装或提交。

## C1-01 · 凭据记录、修订与 URL 范围规则

2026-12-26 · macOS arm64 · Rust 1.99.1 · ZoneCode 0.1.62 工作树。C1 首个子任务，按实施方案 §9 在 C1 整批交付时统一维护版本。本次只实现内存规则，未注册工具、桌面命令或存储文件。

[记录与权限](../../src-tauri/src/storage/credentials.rs)将项目 UUID、记录内部身份、授权版本、条目修订和列表修订分开。敏感值由[只写输入类型](../../src-tauri/src/storage/credentials/value.rs)保留原始字符串；列表只投影说明、状态和重新解析出的域名。URL 授权和派生共用[范围判断](../../src-tauri/src/http_tool/scope.rs)，请求通过后保留已核对的 URL。没有新增认证方案字段或拼接规则。

| 用例 | 预期 | 本次纯规则实测 |
| --- | --- | --- |
| P04 · 4 项 | 只能选当前项目指定 ID，同域和同名前缀不能替代授权 | 全部通过。不同 ID 同前缀选中各自的值；大小写重复、错误范围、跨项目、旧修订均拒绝。改说明不撤销子项；父项换值、缩小范围、停用后再启用和同名重建都不能复活原授权。无关条目变更不阻断合法的单项刷新 |
| P05 · 4 项 | 保存、请求、派生采用相同的来源和路径边界 | 全部通过。覆盖目录有无尾斜杠、近似路径、默认与非默认端口、大小写、子域、IDNA、IPv4/IPv6、查询和片段。点段、反斜杠、编码分隔符、多重编码、异常主机、元数据地址和规范化后超长地址均拒绝；派生只能保持或缩小范围 |
| P17 · 4 项 | 拒绝额外认证参数与非法字段，值不改写 | 全部通过。表单字段与 HTTP 解析器拒绝额外认证前缀参数；验证 Header 名、单行值和字节上限，裸值与自带前缀的值在换值后保持一致。Body 的 JSON 对象和原始文本不互转，嵌套对象、数组中的重复键及转义等价键拒绝 |

**检查：** 独立副本、隔离 Cargo 目标目录，`cargo test --manifest-path src-tauri/Cargo.toml --lib --offline --locked -- --test-threads=2 storage::credentials:: http_tool::` 共 16 项通过、0 失败（[凭据用例](../../src-tauri/src/storage/credentials/tests.rs) 11 项、[HTTP 用例](../../src-tauri/src/http_tool/tests.rs) 5 项，其中 4 项是原有 HTTP 回归）。首次格式检查缺少副本中的 `tests/chat-probe/native.rs`，补齐后 `cargo fmt --check`、`cargo clippy --offline --locked --all-targets -- -D warnings` 和 `npm run version:check` 均通过。

**边界：** 上述 P04、P05、P17 仅验证纯规则；不以此声称已完成加密文件、DNS 绑定、重定向拦截、实际携密发网或模型工具验收。后续在 C1-02、C2-03 和 C3 分别验证。未改远程办公代码，未打包、安装或提交。

## C1-02 · 按项目加密存储和移除恢复

2026-12-26 · macOS arm64 · Rust 1.99.1 · 独立副本基线 0.1.63，合入当时并行区改动的 0.1.64 新副本另做复测。未变更版本、远程办公逻辑或配置备份格式。

[主库会话](../../src-tauri/src/storage/vault/mod.rs)按独立用途和项目 UUID 派生密钥；[密文格式](../../src-tauri/src/storage/credentials/sealed.rs)使用 `ring` 的 AES-256-GCM 和随机 nonce，认证文件头、格式版本、主库与项目身份。字段和值整体加密，值按原始字节保存，限制文件总计 4 MiB。[存储层](../../src-tauri/src/storage/credentials/disk.rs)按已登记的打开项目读写，使用现有项目写锁、私有文件句柄及原子发布，读取空项目不创建文件。仅在明确选择恢复时重新启用脱离项目的凭据，同时更新列表和条目修订。

| 编号 | 验证对象 | 实测结果 |
| --- | --- | --- |
| P01 · 2 项 | 两项目同 ID、重启和来源依赖 | 两个项目和 MCP 使用不同派生密钥；跨项目、跨主库读取拒绝，原件不被覆盖。重启后裸值、自带认证前缀的值、JSON 与原始文本均原样保留。删除来源后派生条目仍显示为已撤权 |
| P11 · 5 项 | 锁定、损坏、版本、文件权限、写入中断、并发及容量 | 锁定不读写；损坏、截断、外来、过新、超限文件不当空库。符号链接、硬链接、父目录链接与宽松文件权限被拒绝。两个同修订写入只成功一个。磁盘满或替换失败保留旧版，目录同步失败先核对发布结果，二次失败返回状态不明，旧修订不能再写 |
| P12 · 2 项 | 旧项目、改名、归档、配置备份与恢复 | 无凭据文件的项目未解锁即可冷启动，主区和并行区均准备成功。改名和归档恢复后密文不变；创建凭据前后配置备份逐字节一致，配置恢复及恢复前副本均不带入项目凭据，业务目录无新增文件 |
| P22 · 5 项 | 两条移除路径、重选和中断恢复 | [打开项目](../../src-tauri/src/storage/closing.rs)和[关闭、归档项目](../../src-tauri/src/storage/projects.rs)均可在锁定时移除；[重新登记](../../src-tauri/src/storage/mod.rs)复用 UUID 也不自动恢复。取消、无覆盖改名失败、双文件冲突、移除后索引未提交、恢复中断和替换同一路径均已验证。即使再移除和重选时密文完全相同，上一次登记的确认也不能恢复或清空 |

**复测记录：** [新增磁盘用例](../../src-tauri/src/storage/credentials/disk/tests.rs) 14 项全部通过。0.1.63 在独立目标目录运行 `cargo test --lib --offline --locked -- --test-threads=2 storage:: mcp::service:: runtime::tests::closing::`，265 通过、0 失败、0 忽略；`cargo fmt --check` 及 `cargo clippy --offline --locked --all-targets -- -D warnings` 通过。0.1.64 另跑 `storage::credentials::` 和 `storage::tests::projects::` 共 28 项通过，包含上述 14 项，不重复计数。`npm run version:check` 通过。

**未测：** 测试使用临时文件、模拟系统钥匙串和故障注入，未访问真实钥匙串，未在 Windows 真机或真实断电环境验证。主窗口命令、面板、模型调用及网络注入不属于本项。未打包、安装或提交。

## C1-03 · 桌面管理命令与双区一致性

2026-12-27 · macOS arm64 · Rust 1.99.1 · ZoneCode 0.1.64 工作树。独立源码副本、独立 Cargo 目标目录、临时项目与测试用系统凭据库。本项只接通原生命令，C1 整批结束时统一维护版本。

[桌面命令](../../src-tauri/src/workspace/credentials.rs)由 [workspace](../../src-tauri/src/workspace.rs) 维护主窗口选中项目，在 [main.rs](../../src-tauri/src/main.rs) 注册。先检查本地文档、WebView 和窗口身份，再解析完整请求；无效输入只返回固定错误码。未增加明文读取或导出命令，也未放宽 Tauri 窗口权限。

### 给 C1-04 的接口约定

- `credential_list` 接收 `projectId`。`ready` 返回 `scope`、列表 `revision`、`rows` 和本次新失效的自动项数量 `affected`；`recovery` 只返回 `scope`、确认用 `revision`、`reason` 和可用时的 `count`。以响应中的 `state` 区分，恢复态不能当空列表。`scope` 由原生端签发，包含 `projectId` 和 `view`，同项目切区保留，切项目后重新获取。首次打开面板应等选中项目的 `remember_workspace` 完成。
- 修改命令都提交原响应的 `scope`、`revision` 和 `action`。`credential_save` 的 `action.kind` 为 `create`、`keep` 或 `replace`，都带 `fields`，编辑时另带原 `id`；仅新增和替换带 `value`，二选一传 `text` 或 `json` 字符串。`credential_switch` 传 `id`、`enabled`，`credential_remove` 传 `id`，`credential_clear` 传项目总数 `confirmedCount`，不能传筛选数。`credential_restore` 的动作是 `restore`、`clear` 或 `setAside`，最后一种只适用于无法读取的文件。
- 主窗口统一调用 `watch_credentials` 传 `events` 通道。`credentials/changed` 只有事件类型、项目 ID 和已提交修订，`credentials/reload` 表示订阅落后，须重新查询。通知不是写入回执，不能据此重新提交一次操作。

### 验收证据

| 编号 | 预期 | 实测 |
| --- | --- | --- |
| P01 · 2 项 IPC | 两区共享一个版本，不能跨项目写入 | 从主区和并行区读取同一修订，并发提交只有一次成功，另一条返回 `staleRevision`。两个原生订阅者及主窗口通道观察同一修订。不同项目即使都还没有文件、初始修订相同，也不能交换表单。切回原项目时旧表单仍失效 |
| P11 · 5 项 IPC、1 项存储 | 拒绝时不写盘、不回显输入、不发成功通知 | 子窗口、错误文档、错误端口、未选中、锁定、未知字段、伪造来源或认证前缀参数、旧修订和错误清空数量被拒绝。已存在的密文逐字节不变，空项目不生成文件。保留值不改变归属；替换自动项转为用户项，停用父项只撤销仍依赖它的自动项。重复启停不再写入。另用磁盘满故障验证保存失败不发通知，成功替换裸值不沿用旧认证前缀 |
| P12 · 1 项 IPC | 同路径重选后仅当前项目的有效确认能恢复或清空 | 关闭中的项目拒绝原表单；重选后只得到待恢复摘要。错误确认、跨项目、旧表单和重复恢复均未改动密文。恢复和清空分别成功一次，均更新修订。损坏文件另测仅允许明确选择改名保留 |

[基础 IPC 测试](../../src-tauri/src/workspace/credentials/tests.rs)和[解锁场景](../../src-tauri/src/workspace/credentials/tests/unlocked.rs)使用 Tauri 模拟窗口、真实命令分发和通道拦截，未绕过命令级授权；`lifecycle-probe` 仅用于确保应用测试中的依赖库使用内存钥匙串。原始值仅在[存储测试](../../src-tauri/src/storage/credentials/disk/tests.rs)内部核对。

**运行结果：** 在独立副本的 `src-tauri` 下用 `--offline --locked` 运行。`cargo test --features lifecycle-probe --bin zonecode workspace::credentials::` 8 项通过；默认 `cargo test --bin zonecode` 16 项通过（包含其中 2 项）。`cargo test --lib -- --test-threads=2 storage:: runtime::tests::closing::` 最终 255 项通过、0 失败、0 忽略，包含单独跑过的 35 项存储、配置及项目测试。默认 `cargo check --bin zonecode`、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`npm run version:check` 通过。探针配置仍有原有的 macOS `system_language` 未使用警告。

**首轮失败与复核：** P12 首轮在第二次关闭时误用首次打开的作用域，先触发过期表单拒绝。改为每次关闭前重新读取当前作用域，另保留原表单失效断言。Clippy 首轮指出断言使用 `err().expect()`，现已改为不打印响应的模式匹配。存储和关闭组首次 254 通过、1 失败：`missing_result_never_confirms_success` 在 `runtime/tests/closing.rs:288` 收到 `ProjectBusy`；单独重跑 3 次，首次 `Io`，后两次通过。未改关闭实现或放宽断言，相同源码双线程整组复跑通过。该用例存在间歇性失败，未确定根因。

**未测：** 原生系统钥匙串和真实 WebView 窗口交互、Windows 真机、管理页样式和模型工具调用。本项没有前端变更，面板及浏览器验收在 C1-04。未打包、安装或提交。

## C1-04 · 双入口管理面板与 C1 批次验收

2026-12-27 · macOS arm64 · Node.js 25.8.1 · Rust 1.99.1。C1 从 0.1.64 升至 **0.1.65**，更新应用清单、两份锁文件、变更记录和七语「设置 → 关于」。复测时并行区已升至 0.1.66，保留两批记录，不回退、不重复升号。验证使用独立源码、Vite 缓存及 Cargo 目标目录。

### §10.2 · 管理页

[聊天工具栏](../../packages/chat-ui/legacy/index.html)在「MCP 工具」旁显示「项目凭据」，只发打开动作。[设置分类](../../src/settings/SettingsDialog.tsx)和[独立对话框](../../src/shell/PanelDialog.tsx)共用[管理面板](../../src/settings/CredentialPanel.tsx)与[编辑器](../../src/settings/CredentialEditor.tsx)。[浏览器用例](../../tests/browser/credentials.spec.ts)实际操作本机页面和聊天 iframe，在主文档以合成数据模拟 Tauri 命令与通知；原生 IPC、存储另外测试，不能合称桌面端到端测试。

| 对照或操作 | 实测结果 |
| --- | --- |
| [MCP 列表](../../src/settings/McpPanel.tsx)与聊天入口 | 两个常规列表对话框均宽 500 px，标题、项目行、按钮、分隔线及页脚对齐。开关字号、最小高度、圆角和背景计算值相同。凭据行用三行容纳名称、前缀和注入说明；域名、来源和搜索放在列表上方。悬停后可打开，Enter、End、Esc 操作下拉并回焦；关闭后聊天草稿未变，没有提交执行 |
| [供应商表单](../../src/settings/Providers.tsx)与[设置页](../../src/settings/SettingsDialog.tsx) | 密码框的内边距、边框宽度、圆角、背景与供应商密钥框一致，关闭自动填充和拼写检查。切换分类、关闭设置、返回及 Esc 触发未保存确认，默认焦点在「继续编辑」；选择继续保留输入，放弃后返回对应行或关闭窗口。保存中不能重复提交或按 Esc 退出 |
| 四条合成记录 | 下拉显示全部 4、`api.example.com` 1、`example.com` 3。后者与「自动」取交集只剩 `admin-token`，停用后域名仍为 3；切换「用户」为 2。按说明和名称搜索、无结果清除筛选均通过。将子域名条目改至主域名的 8443 端口后仅剩一个域名共 4 条；改回再删除子域名最后一条，自动回到全部 3 条。设置入口重开仍为 3 条且停用状态保留，切到另一项目没有旧记录 |
| 值与错误 | 新增、留空保留、替换自动项转用户均通过。夹具逐字核对裸值、自带前缀与内部空格的值、JSON 文本；保留时无 `value`。切换 Header / Body 要求确认并清空输入。无效 JSON 在原生命令中只返回行列，含中文的样例落在第 2 行第 5 列，浏览器光标对应且错误文字无输入。旧输入节点在保存卸载时已清空；合成复制、剪切、拖出事件被取消，浏览器存储和聊天未命中对应测试标记 |
| P11 · 解锁、故障与冲突 | 锁定时列表读取 0 次，手动重试解锁 1 次；模拟读取失败显示固定错误而非空列表，重试可恢复。大小写重复标志和磁盘满都没有成功写入；保存结果不明时清掉输入、禁用原表单，不自动重试。收到另一区修订通知后旧表单同样清空、保存禁用，焦点移到「取消」。过滤后清空仍确认项目总数，取消不写入 |
| P12 · 项目重选 | 无项目时提示先打开本地项目。模拟重选时先显示待决定的 4 条摘要、不显示旧列表；取消恢复写入 0 次，明确恢复后 4 条可见，另测确认清空后为 0。过新、外来、损坏文件分别提示原因，不出现新增入口；对不可读文件，二次确认后只提交改名保留动作。真实临时文件、改名、配置备份及恢复见 C1-02、C1-03 |

**布局实测：** Chromium 149.0.7827.55 和 WebKit 26.5，简中、繁中、英、日、韩、法、德，浅色与深色，1280×860、460×740、320×740，特大字号 17 px，共 84 组组合，每组实际打开两个入口。另用标准字号对照常规窗口。核对德语深色和法语浅色窄屏截图：列表筛选在窄容器改为单列，编辑器中间滚动，底部按钮可操作；长子域名、端口、长路径在输入框下完整折行，滚动至预览后整个测试地址在视口内。另测 HTTP 的 IPv6 开发地址、非默认端口和不加密警示，设置中切换到多行原始 Body。各检查容器及页面横向溢出不超过 1 px。截图仅用于本地比对。

### 检查与边界

- 0.1.65：`cargo fmt --check`、`cargo clippy --locked --offline --all-targets -- -D warnings` 通过。默认 `cargo test --locked --offline --no-fail-fast -- --test-threads=2` 库 1,172 通过、55 忽略，应用 16 通过，文档 0 项；无失败。另跑 `lifecycle-probe` 凭据 IPC 8 项通过，含无效 JSON 的坐标、无敏感回显和无写入通知断言。探针仍有 macOS `system_language::apply` 未使用警告。
- 0.1.65 与 0.1.66：`npm run version:check`、`npm run typecheck`、`npm run typecheck:chat`、`npm run build` 通过；Vite 提示有压缩后超过 500 kB 的块。`npm test` 分别 50 和 51 项通过，无失败或跳过。
- 0.1.66 合并快照：格式与 Clippy 通过；重新运行凭据 IPC 8 项、存储与 HTTP 规则 31 项，均通过。Playwright 原始配置双引擎共 **140 项通过**，0 失败、0 跳过：凭据 26、MCP 68、供应商 26、设置 8、关于与备份 6、聊天输入框 6。命令为 `playwright test credentials.spec.ts mcp.spec.ts providers.spec.ts settings.spec.ts releases.spec.ts composer.spec.ts --workers=3`。

**失败和复测：** 首次 Chromium 编辑冲突后焦点仍留在已禁用的输入框，已改为清空该字段并聚焦取消。初次联跑 134 通过、2 失败：两引擎的设置用例只认 1421，误报隔离端口 17427 上的本机聊天静态资源；恢复原始端口后设置组 8 项通过。补测时修正了测试中可空节点的类型错误；一次默认端口被占用，未启动测试，未复用或停止其他服务。端口可用后在独立副本用原配置完成以上联跑，未放宽网络断言。

**未测：** 真实 Tauri WebView 与操作系统钥匙串联动、系统剪贴板实物内容、Windows 真机；未执行默认忽略的外部环境用例。AI 发起填写、申请过期和携密 HTTP 请求属于 C2，引用与自动更新属于 C3，本次没有将它们计入管理页通过项。没有打包、安装或提交。

## C2-01 · 列表、角色过滤与一次性审批

2026-12-27 · macOS arm64 · Rust 1.99.1 · 真实 CLI 2.1.352、配套 Node.js 22.24.0 · 0.1.67 工作树。使用独立源码、Cargo 目标和 Vite 缓存，临时项目、内存钥匙串、合成值与本机回环模型。保留并行区版本以及当时已有的代理指令布局、重启、上传与远程答复逻辑；没有改远程办公协议。C2 在整批结束时升号。

[服务声明](../../src-tauri/src/http_tool/mod.rs)只新增 `credential_list`，模型全名为 `mcp__llsccaiHttp__credential_list`。可选 `domain`（精确主机）和 `search`（标志、名称、说明取包含匹配），结果为 `rows`，不返回值或内部授权标识。未声明创建、更新或携密请求。工具开放、绑定、消费分别由[代理](../../src-tauri/src/runtime/relay.rs)、[调用表](../../src-tauri/src/runtime/http_mcp.rs)和[执行校验](../../src-tauri/src/runtime/credentials.rs)负责。没有新增服务或 CLI 预授权。

| 编号 | 预期 | 实测 |
| --- | --- | --- |
| P13 | 只给顶层普通对话和正在执行的任务步骤 | [真实 CLI 角色用例](../../src-tauri/src/runtime/tests/credentials.rs)检查 9 次模型请求：普通父调用和父续轮可见，子智能体不可见但仍有普通 HTTP；压缩请求不可见；建计划和规划续轮不可见；执行步骤和查询后的续轮可见，收到当前项目摘要；提交完成后的续轮不再提供。另验证子调用不能绑定、未提供工具的回答不能授权、压缩和规划阶段旧调用拒绝 |
| P14 | 既有普通 HTTP 不改行为 | [HTTP 原用例](../../src-tauri/src/http_tool/tests.rs)及[原生运行时原用例](../../src-tauri/src/runtime/tests/http_mcp.rs)未改，覆盖 HTML、JSON、二进制、错误状态、请求头、同源及跨源跳转、停止条件和过载恢复。真实 CLI 场景回环页面只收到 3 次 GET，子智能体的 POST 被拒。额外给 GET、HEAD 传 `credential` 在启动请求前被拒，不降级成匿名请求 |
| P18 | 受限访问无有效批准不得执行，完全访问不能跨范围 | 真实 CLI 共 3 个用户轮次、6 次模型请求：受限允许、受限拒绝、完全访问。前两轮各出现一次审批，第三轮没有弹窗；仅允许和完全访问返回原项目条目。模型请求未命中合成值，结果未命中另一项目条目。项目、区域、执行、代次、会话、队列、模型请求、父调用、工具名、参数和回调 ID 不符均拒绝；复用旧调用 ID 不形成新授权 |
| P18 · 回调早到 | 只有原许可确认写入后才可消费一次 | [控制流](../../src-tauri/src/runtime/stream/controls.rs)先核对原提议，再区分等待决定、写入中和写入成功。测试截取原管道发送队列，控制写入准入与确认的先后：确认前 0 份列表结果，重复回调拒绝，成功后只向原请求号与 RPC 回 1 份。审批撤回、请求取消、RPC 取消、写入失败、审批记录落盘失败、关闭和篡改写入帧均没有返回列表。浏览器服务的同号撤销不影响 HTTP。另测审批期间凭据文件变更，旧许可只收到 `staleRevision` |

**隐私和界面：** 除原调用身份和参数外，列表审批绑定本机密文快照摘要；确认后在项目锁内复核，未在等用户期间持锁。[诊断副本](../../src-tauri/src/runtime/relay/copies.rs)对三种协议分别测试，成对移除列表过滤参数和对应结果，保留无关工具结果。只读卡片复用 MCP 布局，批准提示沿用现有权限窗口，七种语言都有文案。[浏览器用例](../../tests/browser/mcp-card.spec.ts)在 Chromium 和 WebKit 实际触发等待、选择允许、悬停、提交和键盘展开。与普通 MCP 卡片和 Edit 审批对照：320 px 下长域名在审批窗口换行，确认按钮可见，卡片标题按现有样式省略，展开可见工具全名、只读标记和成功状态，代码区单独滚动；1120 px 深色与 320 px 浅色均无卡片横向溢出。

**检查与复测：** `ZONECODE_TEST_SET` 指向仅含 CLI 与 Node 的工具副本。在隔离 `src-tauri` 运行 `cargo test --locked --offline --lib -- --include-ignored --test-threads=2 runtime::tests::credentials:: runtime::tests::http_mcp:: http_tool::tests::`，最终 18 通过、0 失败、0 忽略（新增 10，原 HTTP 8）。另跑审批、图片、第三方 MCP、浏览器、唤醒、压缩、任务工具及存储回归，126 通过、13 个可选环境用例按默认忽略。Clippy 全目标 `-D warnings`、定向 rustfmt、`git diff --check`、前端与聊天类型检查、`npm test` 51 项及 `npm run version:check` 通过。登记两项新 CLI 探针时发现 8 项既有探针未分类，补全名称和平台约束，核对 57 项分类与编译清单一致，未放宽检查。

- 测试编写期间首次扩充用例编译报 `E0425`（测试模块遮蔽同名运行时模块）、`E0624`（调用了私有方法），已显式导入运行时模块并使用现有 `reserve_checked_answer`，没有放宽产品可见性。
- Playwright `mcp-card.spec.ts execution.spec.ts` 首轮 57 通过、1 失败：WebKit 原提问卡在调整为 420 px 时瞬时宽度差为 34 px，预期不超过 1 px。原用例单独复跑 3 次均通过，未改样式或断言，整组重跑 58 通过，间歇差异原因未确定。
- 全仓 `cargo fmt --check` 仍报告并行区 `runtime/tests/fifo.rs:703` 和 `:743` 两处换行差异；本项文件格式已通过，未改该并行文件。没有运行本批全量 Rust、Windows 真机、真实钥匙串或原生窗口测试；P13/P18 的携密请求及记录级范围复核留给 C2-03。本次未打包、安装、提交，也未执行 C4、C5。

## C2-02 · 专用填写申请和原会话续轮

2026-12-27 · macOS arm64 · 0.1.67 工作树 · Rust 1.99.1 · CLI 2.1.352、配套 Node.js 22.24.0。独立源码副本、隔离编译目录、临时项目和内存钥匙串。C2 子项不单独升号。

**实现边界：** `llsccaiHttp` 仅新增 `credential_create` 的用户填写分支，未开放 `reference`、自动更新和携密 `http_fetch`。模型只提供 `id`、`name`、`description`、`urlPrefix`、`inject` 和 Header 的 `key`。沿用 C2-01 的逐工具过滤与批准写入确认。每区同一时刻接收一份[申请](../../src-tauri/src/runtime/credentials/fill.rs)，只存非敏感预填项、执行与队列身份、修订、时限和回包地址。等待时不持区域锁，暂停任务时钟，原 CLI 工具调用保持等待。

[主窗口命令](../../src-tauri/src/workspace/credentials.rs)对 `credential_pending` 核对项目、聊天区、会话和代次，只返回当前区的表单及另一区是否待填。`credentials/request` 只带随机申请编号。`credential_resolve` 核对主文档、选区令牌、请求号及修订，再在原执行下复核任务步骤、模型调用、队列、时限和用户修改后的字段；新建一律归 `user`。切区再回来、主文档重新订阅都会更换填写令牌，不影响两区共用的管理面板版本。敏感值只走专用提交命令，不进 `AskUserQuestion`、普通队列或聊天 iframe。

### P02、P19 实测

| 场景 | 实际结果 |
| --- | --- |
| P02 · 原调用与浏览器联合验证 | [真实 CLI 用例](../../src-tauri/src/runtime/tests/credentials/fill.rs)通过[测试专用子进程](../../tests/fixtures/credential-form.mjs)把本轮申请交给 Chromium、WebKit 中的实际 React 表单。浏览器编辑 ID 和地址、填写随机合成值、点击保存，测试管道核对原请求号、项目、区域、修订和值，再由 Rust 正式处理并向原 CLI 回包。每轮 3 条原始提交、6 次回环模型请求、0 次业务接口请求；原工具调用编号分别对应取消、保存和过期。只保存 1 条，模型收到用户实际选定的 ID、来源和修订，没有收到凭据值，未另发聊天消息 |
| P19 · 双区、切换和丢事件 | 主区受限访问先有 1 次批准，批准前没有表单；并行区完全访问仍需手填。两份申请同时存在，编号不同，交叉提交拒绝。先取消并行区，主区仍能取回原编号并保存。浏览器刻意不发并行区事件，轮询找回待填提示，主区草稿仍聚焦；稍后填写并切区、切回、整页重载，均只出现当前区预填项，旧敏感输入已清空 |
| P02 · 无人操作与超时 | 生产期限 240 秒。Chromium 联测的第三份真实 CLI 申请无 UI 参与，取回后 **239,996 ms** 收到原生到期通知，原调用返回 `requestExpired` 并正常续轮。迟到保存失败。该轮扫描临时配置及项目 41 个文件，合成标记命中 0 次；另断言模型请求、原生事件和普通队列未命中。常规快速用例推进测试时钟，浏览器另用 1.8 秒合成期限 |
| P19 · 竞争与撤销 | 同号双保存、保存与取消同步竞争均只有 1 个终态，另一方收到 `requestExpired`。停止、RPC 取消、关闭项目再取消关闭、切换代次、旧修订均不能迟到保存。重复标志和错误地址未写入，纠正后可继续同一申请。模拟写入成功后回包队列断开，仅留已提交的一条，不重开、不重写 |

### §10.2 · 填写窗口与聊天卡片

[专用窗口](../../src/settings/CredentialRequest.tsx)和手动管理页共用[编辑器](../../src/settings/CredentialEditor.tsx)。[浏览器用例](../../tests/browser/credentials.spec.ts)对照 MCP 编辑器、供应商密码框和 C1 管理表单。常规窗口两列、窄屏一列，区域名和「稍后填写」在顶部，长地址预览可完整折行，操作区留在底部。实际检查德语深色 1280、460、320 px 截图及中文浅色 IPv6 地址。双引擎 × 七语 × 双主题 × 三种宽度、17 px 字号共 84 组；预览完整进入视口，无横向溢出。另测预填文字不按 HTML 解释、地址初始聚焦、HTTP 警示、切换 Header / Body 清空、多行文本、关闭保护、Esc、延迟保存与重复提交。[聊天卡片](../../tests/browser/mcp-card.spec.ts)只显示等待填写、已保存或已取消，没有展开详情或输入控件。

### 检查、失败和未测项

- 真实联测复跑：`ZONECODE_TEST_SET` 指向 CLI、Node 副本；设置 `ZONECODE_TEST_FILL_BROWSER` 为 `chromium` 或 `webkit`，运行 `cargo test --locked --offline --lib installed_project_credential_fill -- --ignored --nocapture --test-threads=1`。另设 `ZONECODE_TEST_FILL_TIMEOUT=real` 走完整 240 秒，否则用测试时钟。两个引擎在最终代码上各复跑一次，分别检查 41 个临时文件，原值命中均为 0。延后回执进入原进程写队列时携带执行身份，写入前再次核对；切换执行和中断后不再准入。
- 原生凭据、HTTP 和历史详情用例 25 项通过，含真实 CLI；Tauri `lifecycle-probe` 命令分发 9 项通过。首轮 IPC 为 8 通过、1 失败：取消分支原为单元变体，额外字段没有在解析时被拒，未得到预期 `invalidRequest`。改为拒绝未知字段的空结构变体后通过，未放宽断言。相邻审批、关闭、计时、图片回调和存储组 161 通过、2 项默认忽略；58 个可选测试均已分类。原生探针仍有 `system_language::apply` 未使用警告。
- 浏览器 `credentials.spec.ts`、`mcp-card.spec.ts`、`execution.spec.ts` 先后 104 和 106 项通过（后者含并行区新增的卡片用例，不累加），最终另跑本项 20 项通过。`npm test` 51 项、两套类型检查、`npm run version:check`、全目标 Clippy `-D warnings`、定向 rustfmt 和 `git diff --check` 通过。全仓格式检查仍只报 `runtime/tests/fifo.rs:703`、`:743` 的并行区换行差异，未改该文件。
- 浏览器与真实 CLI 联测使用私有测试管道替代 Tauri 传输，主文档和选区授权另用 Tauri 模拟窗口实测。未在真实系统钥匙串、原生 WebView、Windows 真机或外部业务接口验证。没有打包、安装或提交；不将携密发网、自动凭据或远程确认计为本项完成。

## C2-03 · 受控 HTTP 请求、响应清理和最小回执

2026-12-27，macOS arm64，0.1.67 工作树，独立测试副本、独立 Cargo 目标目录及本机临时项目。只使用合成数据与回环服务。C2 的版本维护留在 C2-04 完成批次时统一进行。

- [入口与绑定](../../src-tauri/src/runtime/credentials.rs)：`http_fetch` 仅增加可选的 `credential` 标志。无权阶段从工具参数中移除该字段；绑定、控制写入和执行分别核对主回答、工具名、参数与权限。凭据在模型回答绑定时确定内部身份、授权版本、条目修订和规范目标。只改另一条记录不改变这次批准；选中条目停用后又启用仍需重新授权。
- [发送](../../src-tauri/src/runtime/credentials/fetch.rs)：先检查最终报文，在区域锁外解析 DNS。最后核对活动执行、队首、阶段、取消和访问模式；在同一个项目写锁下重新核对条目、父授权、范围及启用状态，登记后首次轮询唯一的发送，随即释放锁。网络共用 60 秒期限，无系统代理、共享 Cookie、跳转、自动重试或匿名回退。
- [回执](../../src-tauri/src/storage/credentials/receipt.rs)：仅在应用数据目录 `credential-receipts/<项目 UUID>.json` 记录项目、区域、会话、代次、执行、调用和阶段，私有原子写并回读。登记失败不发网。未发送返回 `notSent`；登记后不确定则保留 `unknown`，不声称撤销；收到响应区分 `undelivered` 和 `withheld`。原会话续轮出现对应调用的实际清理结果时才结清，结果摘要只在内存比较。占位结果不能结清，回执不改变凭据列表修订。重启与任务复核联测另归 C2-04。

### 合成服务实测

[原生端到端夹具](../../src-tauri/src/runtime/tests/credentials/fetch.rs)从实际 TCP 字节检查请求行、Header 和 Body；应拒绝的场景断言监听口无连接。服务应答前校验已持久登记，向原 CLI 管道返回后额外尝试重复回调。

| 编号 | 实测结果 |
| --- | --- |
| P04、P05 | 相同授权目录的两个身份各自只发送选中值，另一个目录及不存在的标志均不发送。跨协议、端口、主机、近似路径、路径大小写、点段、编码分隔符与多重编码均拒绝。请求带查询参数但不带片段。默认端口、大小写主机、子域及 IPv6 另由[范围测试](../../src-tauri/src/storage/credentials/tests.rs)核对 |
| P06 | 业务头有两个不同大小写同名项时，服务仍只收到一项；裸值、自带前缀值、显式 Cookie 均逐字相等。未选 Cookie 时额外 Cookie 被拒。JSON 顶层整体覆盖嵌套字段，保留业务字段与超长整数的原始数字表示；无业务 Body 时 JSON 源文原样发送。看似 JSON 的原始文本含首尾空白、换行，字节一致；有业务 Body 则拒绝。重复键、非对象、错误类型与编码均零请求 |
| P10 | 200、401、403、500 逐字节分块。业务计数保留，完整值、裸值、URL 编码、JSON 转义、Base64、密钥形状、敏感子对象均隐藏；只重建允许的媒体类型、长度、日期与重试时间。不回传原因短语、Cookie、认证头或自定义标识。重复键、不完整 JSON、疑似签发、未知结构、不确定的文本与 HTML、超 2 MiB 和断流均无正文；PDF 仅有类型、大小及状态信息，无 Base64。未收到响应即断开保留 `unknown`，触发任务复核。该组共 14 次请求，无重试 |
| P14 | 原 [HTTP 内容、错误和重定向测试](../../src-tauri/src/http_tool/tests.rs)及[真实 CLI 普通请求](../../src-tauri/src/runtime/tests/http_mcp.rs)未改动。普通请求仍可按旧规则跟随跳转并返回头与正文。只更新了 C2-01 中对尚未开放参数的阶段性断言，确认 `credential` 为可选项。三种请求归档格式及历史工具详情均区分普通与携密请求 |
| P17 | `prefix`、`scheme`、`authPrefix`、`authScheme`、`token_type`、`value` 放在顶层或 options 均拒绝；请求计数和列表修订不变。缺批、拒绝、改参、停用后重启用、权限降级和损坏回执均未发送 |
| P20 | 头按原有名称和值字节计数，32,768 字节通过，多 1 字节拒绝；合并后的 UTF-8 Body 1,048,576 字节通过，多 1 字节拒绝。GET、HEAD 无业务 Body 也不能用 Body 凭据。只收到两次恰好等于上限的请求 |
| P21 | [连接前策略](../../src-tauri/src/http_tool/credential.rs)使用合成解析集合，正反顺序混入内网、回环、链路本地、元数据、映射 IPv4 均整组拒绝；`localhost` 混入非回环同样拒绝。真实 CLI 通过本机 `localhost` 解析。301、302、303、307、308 各测同源与另一监听口，原服务共 10 次、跳转目标 0 次，结果无 `Location` 和跳转路径标记 |

### 权限及界面

- 真实 CLI、合成模型和本机 HTTP 服务分别走受限与完全访问。受限只询问一次；完全访问无弹窗。各收到一次原值 Header，模型续轮收到业务计数和脱敏占位，不含注入标记或测试密码。两轮后分别验证回执为空。
- 七语、双引擎补测将问题正文设为 17 px，分别使用 460 px 浅色和 320 px 深色。首轮没有横向溢出，但 WebKit 德语 320 px 截图中授权标签挤占正文，地址每行仅能显示一小段。仅为携密请求增加正文换行规则，保留其他授权卡片布局；新增正文可用宽度超过父容器 70% 的断言。
- [浏览器用例](../../tests/browser/mcp-card.spec.ts)对照 `credential_list` 的 `.ask-modal`。Chromium、WebKit 实际切换 320 px 深色 HTTP 和 1120 px 浅色 HTTPS；长名称和长目标自动折行，正文无横向溢出，底部按钮可见；前者显示传输不加密警示，后者不显示。检查选中前禁用、悬停、键盘焦点、Enter 提交、拒绝及允许。没有向窗口传入凭据值，业务 Body 不展示。已查看两种宽度截图及 WebKit 列表对照。修正后再看德语截图：460 px 标签单独一行，目标与选项完整可见；320 px 纵向滚动后目标利用正文全宽、操作按钮仍可见，未把视口外的内容计为同时可见。

### 检查、修正与未测项

- 指定 `ZONECODE_TEST_SET` 为 CLI 和 Node 工具副本，在独立 `src-tauri` 下执行 `cargo test --locked --offline --lib -- --include-ignored --test-threads=2 runtime::tests::credentials:: runtime::tests::http_mcp:: http_tool:: storage::credentials:: storage::sessions::tool_call::`，最终 **61 通过、0 失败、0 忽略**，含 6 项真实 CLI 测试。新增的 `installed_project_credential_fetch` 已登记，源码清单与编译产物 59 项可选用例一致。全目标 `cargo clippy --all-targets --locked --offline -- -D warnings` 通过。
- 隔离快照执行 `cargo test --locked --offline --no-fail-fast -- --test-threads=2`：库 1,203 通过、59 忽略，应用 17 通过，文档 0 项，均无失败。该快照之后收紧了子调用错误码、送达证明及响应键名过滤，在最终代码上重跑上述 61 项和全目标 Clippy，未重复计数。
- 首次类型检查 `TS2554`：单参数翻译包装器不接受名称插值，改用现有 `translator` 后两套类型检查通过。一次并发原生测试 7 通过、1 失败：合成服务的已接入套接字读到 `WouldBlock`（macOS 35）。将测试连接显式设为阻塞、保留 5 秒读期限，未改产品重试策略。P10 连续单跑 3 次及后续联跑均通过。
- `npm test` 51 项通过。`playwright test tests/browser/mcp-card.spec.ts tests/browser/execution.spec.ts tests/browser/credentials.spec.ts --workers=3`，最终 122 项通过、0 失败。`npm run version:check`、`git diff --check`、本项文件定向 rustfmt 通过。`cargo fmt --check` 仍仅报告 `runtime/tests/fifo.rs:703`、`:743` 两处并行区换行差异，未修改该文件。
- 直接引用原锁文件中已有的 `aho-corasick` 1.1.5、`mime` 0.3.18，在独立副本离线运行 `python3 -I scripts/notices.py` 及 `--check`，生成内容与原第三方声明一致。未访问外部业务服务、实际内网或元数据地址，未用真实密钥或系统钥匙串，未在 Windows 真机验证。未打包、安装、提交或发布。

## C2-04 · 空项目首次调试、中断恢复与防重复发送

2026-12-27 · ZoneCode 0.1.68 · macOS arm64 · Rust 1.99.1。测试使用真实 CLI 和 Node 独立副本、临时项目、测试专用内存钥匙串、回环模拟模型及 HTTP 服务。浏览器填写使用[独立管道夹具](../../tests/fixtures/credential-form.mjs)，主文档授权另外通过 Tauri 模拟窗口验证。不使用真实账号、外部业务接口或用户会话。以下仅保存断言和数量。

### 从空列表到首次 API 请求（P15、P18）

[首次调试用例](../../src-tauri/src/runtime/tests/credentials/fetch/recovery.rs)从 0 条凭据开始。受限访问下，`credential_list` → `credential_create` → 用户在专用窗口改标志并填写 → 原轮拿到实际标志和修订 → `http_fetch` 再单独批准。没有 `AskUserQuestion` 或额外用户消息。接口在审批前无连接；实际只收到 1 次 POST，唯一的 Authorization 值与输入一致，不补前缀。模拟响应包含原值、其 Base64、独立的密码和 Cookie 标记，续轮只得到业务计数和隐藏占位。

| 联测 | 用户提交 / 模型输入 / HTTP / 历史消息 | 扫描临时文件 | 标记命中 |
| --- | --- | --- | --- |
| Chromium | 1 / 4 / 1 / 2 | 41，含 2 份 CLI 会话文件、1 份请求存档、2 份 CLI 诊断日志 | 0 |
| WebKit | 1 / 4 / 1 / 2 | 41，同上 | 0 |

另检查原生事件、应用活动日志、队列、历史、模拟模型全部输入，均无合成标记。请求归档还断言没有目标路径和业务 Body。首轮未打开 CLI 调试日志，日志文件计数为 0，未据此推断日志安全；之后仅在测试启动器增加临时 `--debug-file` 并要求日志存在。两引擎分别重跑，表内记录的是打开日志后的结果。其他轮临时文件总量可能随 CLI 落盘时序变化。

### 故障注入与恢复（P09、P18、P23）

- [审批竞态](../../src-tauri/src/runtime/tests/credentials/fetch/recovery.rs)：在原进程写入准入与落盘确认之间触发早到及重复回调，确认前 0 连接。成功确认后原调用 1 次；撤回审批、取消 RPC、队列检查点写失败、确认后停用或删后同名重建，均 0 次。另跑 C2-03 缺批、拒绝、改参、策略降级与 C2-01 管道确认回归。旧批准不能用于新身份。
- [保存丢包](../../src-tauri/src/runtime/credentials/fill.rs)：填写申请预分配原生操作编号作为首次条目修订。切断响应管道后返回 `deliveryFailed`，重开存储、重新解锁并启动新 CLI，旧申请已失效，窗口不重弹。通过 `credential_list` 读回 1 行，初始条目修订与操作编号相符，列表修订未再改变，重复写入 0 次，HTTP 0 次。另注入发布后两次目录同步失败，结果标记不确定，重新读取能核对同一操作，不能再次提交。
- [回执发布](../../src-tauri/src/storage/credentials/disk/tests.rs)：模拟写满、发布后目录同步失败，发送函数首次轮询均为 0 次。后者如有可见登记则保守保留未知，不据此断言已发送。另将测试回执目录替换为普通文件，真实监听口 0 连接，原文件未覆盖。回执不影响凭据列表修订。
- [在途恢复](../../src-tauri/src/runtime/credentials/recovery.rs)：下列各行从独立项目开始。服务已读取完整 POST，才触发故障。销毁运行时、重开存储、解锁两次、启动新 CLI，检查原执行的待核对证据。即使复核队首后模型使用**新调用编号**提出同一请求，也在 DNS 前被拒。原结果缺失时仅补固定状态；同名普通 HTTP、其他区域、会话及代次不被替换。

| 故障 | 恢复阶段 | 原请求 / 额外请求 |
| --- | --- | --- |
| 回包前停止生成 | `unknown` | 1 / 0 |
| 回包前关闭运行时 | `unknown` | 1 / 0 |
| 回包前异常终止本次夹具拥有的 CLI | `unknown` | 1 / 0 |
| 收到业务数据后原 CLI 输入管道不可写 | `undelivered` | 1 / 0 |
| 收到被隐藏内容后原 CLI 输入管道不可写 | `withheld` | 1 / 0 |

- [任务复核](../../src-tauri/src/runtime/task_mcp.rs)：真实任务执行步骤收到不确定结果后，即使模型回报 `completed`，队首仍为 `unknown`、`requiresReview=true`、`flowDone=0`。普通继续被拒。重启后先核实已生效，再复核原步骤，进入手动暂停；观察 6 秒，模型和服务均 0 次新请求。显式 `ResumeFlow` 后模型重新发起该操作，原步骤按已核实的执行证据返回 `HTTP_CREDENTIAL_ALREADY_APPLIED`，任务可正常收尾，POST 总数仍为 1。最小回执不保存请求参数，不能按参数猜测是不是另一项操作：原会话同代次仍待核对时不放行后续携密请求；核实已生效的同一步骤重入也不再放行携密请求。普通 HTTP、无关步骤和其他会话不因本步骤的已生效记录而封锁。

### 界面与 C2 批次

- [MCP 待核对列表](../../src/settings/McpPanel.tsx)沿用既有行、操作区和工具栏计数；显示区域、执行编号缩写、结果未知 / 结果未送达 / 内容已隐藏，不显示请求参数、目标、响应或虚构时间。只有原阶段仍一致的本机操作才可登记已生效 / 未生效；活动中、跨项目及重复复核均被拒。确认仅写入核对结果，不触发发送。
- [浏览器实测](../../tests/browser/mcp.spec.ts)对照既有第三方 MCP 丢失调用列表，Chromium、WebKit 运行中德文 1120 px 深色和 320 px 浅色。已查看中文常规、德语窄屏和旧列表截图；状态正常换行，窄屏按钮移至下一行，列表纵向滚动，未出现横向溢出。悬停、聚焦、Enter 依次核对三项，计数归零，未发起执行。设置 → 关于对照通用页，展开查看新版文案，德语大字号 320 px 可换行。版本清单、锁文件、[变更记录](../../CHANGELOG.md)和七种语言版本摘要同步到 0.1.68。

### 复跑与检查边界

- 在独立源码副本、独立 Cargo 目标和 Vite 缓存运行。`ZONECODE_TEST_SET` 指向 CLI 与 Node 副本；`ZONECODE_TEST_FILL_BROWSER` 分别设为 `chromium`、`webkit`，串行运行 `cargo test --locked --offline --lib installed_project_credential_first_api -- --ignored --nocapture --test-threads=1`。`runtime::tests::credentials::fetch::recovery::` 组带 `--include-ignored` 执行全部故障联测。仅测试夹具启用 CLI 临时诊断，不改变桌面启动参数。
- `npm run typecheck`、`npm run typecheck:chat`、`npm test`（51 通过）、`npm run version:check`、`python3 -I scripts/notices.py --check`、`git diff --check` 通过。`playwright test tests/browser/{mcp,mcp-card,releases,credentials,execution}.spec.ts --workers=3` 两引擎 200 通过，含最初单跑的 10 个界面用例。`ZONECODE_TEST_CLI` 指向临时 CLI，`node --test tests/credential-cli.test.mjs tests/mcp-cli.test.mjs` 22 通过、0 跳过，原调用持有 65,002 ms。此处只复测管道，不将 C0 合成引用计为 C3 产品能力。
- Tauri `cargo test --locked --offline --features lifecycle-probe --bin zonecode workspace::credentials:: -- --test-threads=1` 9 通过、0 失败；探针配置有既存 `system_language::apply` 未使用警告。源码和编译清单均为 63 个可选测试。定向 rustfmt 通过；快照中的 `cargo fmt --check` 仍只报并行任务 `runtime/tests/fifo.rs:703` 和 `:743` 换行差异，未改该文件。
- 失败与修正：测试启动器首次使用结构体更新语法触发 `E0509`，改用现有 `controlled` 启动器。重启测试曾因异步工作线程尚持写租约报 `InUse`，现关闭运行时显式取消在途 HTTP，测试等待实际租约归一后再重开，超时直接失败。首次异常退出夹具调用 `abort` 同时切断了监管通道，未观察到退出；改为只终止夹具持有的子进程，保留真实读取和监管线程，五种故障均复测通过。
- 另选的两项既有第三方探针 `installed_workflow_waits_when_a_result_is_unknown`、`installed_cli_never_calls_a_lost_result_rejected` 与其他用例合跑时，75 通过、2 失败。两项都在 `runtime/tests.rs:63` 的 `stage_fixture` 返回 `Storage`，缺少该探针要求的 Node 22.22.0 和 npm 10.9.4 离线归档，未进入其第三方服务断言。未下载、安装或放宽验证；项目凭据本身的真实 CLI 联测使用独立工具副本，不依赖这些归档。
- 最终独立副本 `cargo test --locked --offline --no-fail-fast -- --test-threads=4`：库 1,208 通过、63 忽略，应用 17 通过，文档 0 项，0 失败。`cargo clippy --locked --offline --all-targets -- -D warnings` 通过。凭据、任务守卫、队列重启和回执回归另跑 231 通过、8 忽略。`cargo test --locked --offline --lib -- --include-ignored --nocapture --test-threads=2 runtime::tests::credentials:: runtime::tests::http_mcp:: storage::credentials:: storage::sessions::tool_call:: http_tool:: mcp::receipts::` 75 通过、0 失败、0 忽略，含 10 项真实 CLI；各组有重叠，不相加。最后的双引擎首次调试也在显式恢复保护生效后再次通过。
- 不涉及系统钥匙串、Windows 真机、原生 WebView、真实外部接口或断电实机。停进程仅针对临时测试 CLI；运行时关闭与存储重开不是整机断电。并行远程办公在验证期间继续修改 `remote/`、`storage/conversations.rs`、`workspace/execution.rs`，未覆盖这些改动；上述验证不包含其后续修改。未打包、安装、提交或发布。

## C3-01 · 一次性响应引用和自动创建

2026-12-27 · ZoneCode 0.1.69 · macOS arm64 · Rust 1.99.1。独立源码副本、独立 Cargo 目标和 Vite 缓存；真实 CLI、Node 临时副本，回环模拟模型及业务服务，合成测试数据、测试钥匙串。版本号来自并行批次，按方案 §9.1 不把子任务当成单独发版，C3 统一维护版本。

### P07、P16、P24 实测

- [候选](../../src-tauri/src/http_tool/credential/candidates.rs)与[清理](../../src-tauri/src/http_tool/credential/response.rs)：先验证完整性、媒体类型、重复键及成功状态，再从明确的令牌字段或独立 Cookie 生成随机引用。模型只收到固定字段和引用，不返回签发正文、原始响应头或 `token_type`。不合格的敏感值只隐藏，不能以输入参数直接交给 `credential_create`。普通 HTTP 不使用此分支。
- [引用池](../../src-tauri/src/storage/credentials/reference.rs)：候选值只在 Rust 内存中，单响应最多 16 个，池上限 128 个。按首次生成时间计时，单调钟和系统时间任一到期即失效，最长 300 秒。未证明原调用的清理结果已送到续轮时不能兑换。项目写锁内原子取走引用，复核访问模式、执行归属、来源内部身份和修订、响应目标、注入位置及范围，发布失败也不放回。审批仅显示标志、目标前缀和头名，不打开填写表单。

| 用例 | 断言及观察 |
| --- | --- |
| P07 · 真实 CLI | [受限访问联测](../../src-tauri/src/runtime/tests/credentials/fetch/recovery.rs)：同一次执行共 4 次模型输入，分别批准带凭据登录、自动创建、业务请求。服务只收到 1 次登录和 1 次业务请求。登录同时返回两个不同 Token、Cookie、密码回显和类型；只有合格值出现为引用。保存结果含 `automatic` 和修订；未兑换的引用在执行结束时清除。实测扫描 40 个临时文件，含 1 份 CLI 会话、1 份请求存档、2 份日志；文件、模型输入和检查的工具事件均无明文或 Base64 合成标记命中。引用本身按协议会经过 CLI，不是明文读接口 |
| P07 · 归属与到期 | [执行用例](../../src-tauri/src/runtime/tests/credentials/fetch/references.rs)逐项更换项目、主/并行区、会话、代次、上下文、执行、队列项、任务步骤，8 种调用全部拒绝，原引用仍可由原执行使用。模拟截止时间已到，空闲清理线程释放候选后兑换失败；未实等五分钟。来源仅改说明、停止生成、关闭、关库、正常结束均撤销未用引用 |
| P16 · 原样发送 | 同一自动条目依次使用裸值、自带前缀值、裸值，3 次登录、3 次业务请求。每次服务只收到一个 Authorization，逐字等于对应字符串，未拼接类型或沿用旧前缀。最后一次 401，额外请求 0。创建走产品工具；两次刷新用测试专用入口调用既有记录更新规则，**不计为已接通 `credential_update`**。真实 CLI 另验了创建后发裸值、返回 401、0 重试 |
| P24 · 不合格响应 | 401、500、跳转、200 带错误标记、负错误码、问题文档、声明非 UTF-8、重复媒体类型、重复键、截断 JSON、密码、私钥、嵌套敏感值重复出现在 Token 中、空白、非字符串及伪造引用均不发可用引用。注入值及业务头/正文原文、URL 编码、Base64 回显不能兑换；非法引用不进入用户填写分支 |
| P24 · Cookie | [作用域](../../src-tauri/src/storage/credentials/cookie.rs)同时约束来源、协议、有效端口、路径边界、Secure、过期/删除及当前进程会话。两个同名不同路径的 Cookie 各只发送自己的一个原始键值对，不合并。扩宽、错头、相似路径、跨主机、端口或协议、过期、重复属性及无交集路径均拒绝。401 中的删除只撤销对应路径，另一路仍可用。[重开存储](../../src-tauri/src/storage/credentials/disk/tests.rs)后持久项仍受限，会话项和未用引用不可用，密文中未找到测试明文或未用引用 |
| P24 · 竞争和提交 | 两线程同步竞争同一引用，成功 1 次，只多 1 条自动记录。已占用后改头或越界不可重试。注入发布后目录同步两次失败，重读匹配原生操作修订，返回 `commitVisibleCheckDurability`；换标志再次兑换失败，列表修订不变。父项停用再启用、删除再同名重建，旧引用、旧授权均未复活，旧子项 0 次发网 |

### 界面与复测

- [自动创建审批](../../tests/browser/mcp-card.spec.ts)复用既有携密 HTTP 确认框，七种语言分别在 Chromium、WebKit 以 17 px 正文、1120 px 浅色及 320 px 深色运行。对照德语窄屏请求审批和中文常规截图，长标志和 URL 换行，正文可纵向滚动，无横向溢出；保留 HTTP 明文提示，选中允许前按钮不可用，悬停、聚焦、Enter 确认只提交一次。卡片无表单、值、引用或详情入口。
- 首次 CLI 混跑时回环模型端收到另一测试的 `GET /json/list`，未放宽断言，改串行隔离后连续 3 次通过。浏览器首次两组 109 通过、1 失败：WebKit 既有提问卡在切换到 420 px 后瞬时测得横向差值 34 px（要求 ≤1 px）。原断言单跑 3 次通过，两组复跑 110/110 通过，未修改该提问卡或其断言。
- 又检查了[任务摘要](../../src/bridge/taskProjection.ts)。它会丢弃工具输入，不能靠输入区分自动保存和等待填写。改为只传布尔状态，普通卡和任务行都不保留创建参数。320 px 同屏对照：用户填写显示「等待填写」，收到自动创建标识后显示「执行中」，成功均显示「已保存」，0 次详情读取。双引擎定向 18/18 通过，最终 `mcp-card`、`credentials`、`execution` 三组 138/138 通过。两次验证范围有重叠，不累加。
- `npm run typecheck`、`npm run typecheck:chat`、`npm test`（51 通过）、`npm run version:check`、`python3 -I scripts/notices.py --check`、`git diff --check` 和本次目标文件 rustfmt 检查通过。源码和编译清单按名匹配 64 个可选测试，含新增的 `installed_project_credential_exchange`。全工程 `cargo fmt --check` 在隔离回归快照报 `remote/registration/tests.rs:243` 和 `runtime/tests/fifo.rs:703,743`。另取较新格式快照，初次缺少主 crate 之外的测试模块，补齐后仅余 `runtime/tests/fifo.rs:704,744` 换行差异，未改并行任务文件。
- 最终隔离副本：`cargo test --locked --offline --lib -- --test-threads=1 --include-ignored --nocapture p07_renewal p07_p24_cookie runtime::tests::credentials::fetch::references:: p10_errors_chunks` 10/10 通过。`ZONECODE_TEST_SET` 指向独立工具副本，`--ignored --test-threads=1` 串行跑 `installed_project_credential_exchange`、`installed_project_credential_first_api`、`installed_project_credential_fetch`，3/3 通过；首次调试仍为 1 次用户提交、4 个模型输入、1 个 HTTP 请求、2 条历史消息，标记命中 0。
- `cargo test --locked --offline --no-fail-fast -- --test-threads=4 --quiet`：库 1,218 通过、64 忽略，应用 17 通过，文档 0 项，0 失败。`cargo clippy --locked --offline --all-targets -- -D warnings` 通过。另跑凭据、普通 HTTP、历史和回执组 74 通过、11 忽略；`lifecycle-probe` 桌面凭据 IPC 9/9 通过，仍有既有 `system_language::apply` 未使用警告。
- 未测 Windows 真机、系统钥匙串、真实 WebView、外部业务接口及整机断电。并行远程办公后续的 `remote/registration`、`runtime/context.rs` 和 `runtime/tests/fifo*` 变更不在原生回归快照内。未打包、安装、提交或发布；自动更新和跨会话维护留给 C3-02，未执行 C4、C5。

## C3-02 · 跨会话更新、授权失效和用户接管

2026-12-27 · ZoneCode 0.1.69 · macOS arm64 · Rust 1.99.1。使用隔离源码、独立 Cargo 目标和 Vite 缓存、测试钥匙串、合成数据、回环服务与真实 CLI 副本。C3 尚未单独发版，版本维护随 C3-03 统一进行。

### 工具与写入约束

- [`credential_update`](../../src-tauri/src/http_tool/mod.rs)只接受 `id`、条目 `revision`，以及 `name`、`description`、`urlPrefix`、`reference` 中至少一项；空说明可清除，省略值保留。未知参数、空修订、非字符串及无效引用不进入填写窗口。只在顶层对话和执行步骤提供，受限模式单独批准，完全访问不绕过项目和来源检查。只返回标志、来源及新修订或固定错误码，不发网络请求。
- [执行授权](../../src-tauri/src/runtime/credentials.rs)绑定原执行、阶段、调用编号和参数；[存储](../../src-tauri/src/storage/credentials/reference.rs)在登记、显示审批及锁内提交时核对当前条目。面板按项目列表修订提交，模型按条目身份、授权版本和修订提交；无关记录变更不影响已批准的更新。保留初始工具事件供任务复核，卡片、详情和历史不展示引用及原始参数。
- [出站选择](../../src-tauri/src/storage/credentials.rs)在请求前记住可更新条目的内部身份和修订，原登录项可更新其有效子项，自动项只能刷新自己。即使后来知道新修订，旧响应也不能覆盖被编辑、替换或重建的记录。更新和创建共用一次性占用；Cookie 更新还要匹配名称、Secure 和新旧范围，提交时整体替换值及限制。

### P03、P08、P16、P17、P24 实测

| 场景 | 预期与实际观察 |
| --- | --- |
| P03、P16 · [两会话真实 CLI](../../src-tauri/src/runtime/tests/credentials/fetch/recovery/update.rs) | 会话一登录、自动创建、发业务请求。真实切换会话后队列号和代次均变化，会话二不带上轮未用引用，重新列出条目、改名、重新登录换值、使用，再从自身响应刷新。共 12 次模型输入、10 次独立批准、2 次登录、3 次业务请求；最后仍是 1 条用户凭据和 1 条自动凭据。三次均只有一条 Authorization，依次等于裸值、自带前缀值、裸值。未拼 `token_type`，401 后 0 重试。分次运行扫描 51–52 个临时文件，其中 3 份 CLI 会话文件、2 份请求存档、3 份日志；模型输入、界面事件和文件中原值及 Base64 标记命中 0 |
| P03 · [用户修改与接管](../../src-tauri/src/runtime/tests/credentials/fetch/references/updates.rs) | 只改名称仍为自动，但旧父响应和旧自身引用均不能覆盖新修订。桌面提交新值同时转为用户所有，已登记的迟到更新、按旧修订或当前修订重新发起的改名与换值全部失败，密文摘要不变。随后停用父项，接管项仍能原样发送新值。两线程同步竞争桌面替换与自动更新，只有一个提交，实际请求值和来源与获胜者一致 |
| P08、P24 · 授权和身份 | 同域不同登录来源、同父兄弟项、跨项目/区域/会话/代次/执行、过期或重复使用均被拒。改父项名称不撤销子项；停用再启用、删除再同名创建、换值、收窄目标、换注入方式均撤销旧授权，子项 0 次发网。已批准后接管、禁用父项、重建同名目标、改参、缺批准、重复回调均不写入；无关项目内条目新增不阻止原批准 |
| P08、P17 · 输入与范围 | 保持或收窄到子路径成功，旧路径随后不可用。换主机、协议、端口、相似目录、扩大路径、编码歧义、停用项更新、指定来源/启停/值/认证格式/内部编号均被拒。只改元数据不改变实际发送值。对拒绝组比较前后密文摘要、修订及监听端口，未写入、未建立新连接 |
| P16、P24 · 兑换和提交 | [原值序列](../../src-tauri/src/runtime/tests/credentials/fetch/references.rs)已从测试专用刷新入口切换到产品调用，3 次登录与 3 次业务请求逐次比对，401 后无重发。自动来源不能再派生。另用同一父响应引用并发新建与换值，只有一个成功；发布后目录同步故障重读匹配操作修订，报告 `commitVisibleCheckDurability`，旧新修订均无法二次兑换。Cookie 换名、换为 Token、错路径或新限制未覆盖整个前缀均被拒，收窄后只发送新的键值对 |

### §10.2 浏览器验收

- [管理页](../../tests/browser/credentials.spec.ts)在聊天与设置入口分别对照现有 MCP 列表和供应商密钥表单。检查开关高度、背景和圆角、输入框内边距及边框，实际打开筛选下拉、切换来源、搜索、修改、停用、删除和切项目。管理页按来源停用、来源删除、原授权失效、Cookie 到期或撤销分别说明原因，开关不可用；编辑时旧值为空且保留接管说明，填入新值后显示由用户管理。另一区改动会清除旧输入并禁用保存。复测专用填写、Header/Body 切换、JSON 错误、取消、关闭保护、解锁及申请过期。
- [更新审批](../../tests/browser/mcp-card.spec.ts)对照携密 HTTP 和自动创建卡。元数据变更与换值分开提示，显示原名称、标志、修改后的名称、说明、头名、完整目标及 HTTP 警告。七语、Chromium/WebKit、常规和 460/320 px、深浅主题、大字号与长路径；实测悬停、焦点、Enter、拒绝和允许，分别只送一次决定，无表单或详情。查看中德文截图，窄屏长地址换行，底部操作可见。
- 首跑新增 28 项，25 通过，日语 Chromium、德语两引擎的失效原因在 320 px 超宽 13/35 px。仅对状态文字允许换行，原断言 28/28 通过。首次完整三组 165 通过、1 失败：既有 WebKit MCP 详情收起后仍有 2 个展开区，期望 1 个。未改该断言，单跑 3 次通过，`credentials`、`mcp-card`、`execution` 两引擎复跑 166/166 通过。

### 复跑与检查边界

- `ZONECODE_TEST_SET` 指向测试 CLI 与 Node 副本，`cargo test --locked --offline --lib -- --test-threads=1 --nocapture --include-ignored runtime::tests::credentials:: runtime::tests::http_mcp:: storage::credentials:: http_tool:: storage::sessions::tool_call:: mcp::receipts::`：95 通过，0 失败、0 忽略，含 12 项实际 CLI 测试。更新工具的 3 次调用均保留不带参数的开始事件和非只读卡，三类协议的请求存档均省略私有参数及回包。`cargo clippy --locked --offline --all-targets -- -D warnings` 通过。`lifecycle-probe` 凭据 IPC 9/9 通过，仍有既有 `system_language::apply` 未使用警告。可选测试清单与编译结果按名核对 65 项。
- `npm run typecheck`、`npm run typecheck:chat`、`npm test`（51 通过）、`npm run version:check`、`python3 -I scripts/notices.py --check`、`git diff --check` 和凭据快照定向 rustfmt 通过。并行会话随后更改 `runtime/stream.rs`、`runtime/stream/controls.rs` 和相邻样式，另取整合副本，真实 CLI 更新、审批及存储等 13/13 通过，界面与两入口 32/32 通过。查看整合版中德文截图，320 px 的状态说明已换行，460 px 授权框和常规编辑器的按钮可见。各组存在重叠，不相加。
- 整合副本 `cargo fmt --check` 未通过，差异仅在并行远程调用 `runtime/stream.rs:696,776` 和 `runtime/tests/fifo.rs:704,744`，未覆盖。Windows 真机、系统钥匙串、原生 WebView、外部业务接口、整机断电及并行会话后续修改未测。Rust 全量及首版总验收留给 C3-03。本次未执行 C4、C5，未打包、安装、提交或发布。

## C3-03 · 首版全量回归与交付判断

2026-12-27 · C3 批次 **0.1.70**，随后并行远程办公升到 **0.1.71**。macOS arm64 · Rust 1.99.1 · Node.js 25.8.1 · CLI 2.1.352 及配套 Node.js 22.24.0 · Chromium 149.0.7827.55、WebKit 26.5。开测前可用空间 134 GiB。原生、浏览器及整合复测均用临时源码副本，Cargo 目标和 Vite 缓存与主目录隔离。仅用测试钥匙串、临时项目、合成值和回环模拟服务；不记录请求原文、密钥、引用或个人路径。

### §10.1 · P01–P24 判定

| 编号 | 结果 | 实测证据与界限 |
| --- | --- | --- |
| P01 | 通过 | 新增[四区联测](../../src-tauri/src/runtime/tests/credentials/fetch/recovery/isolation.rs)：两个项目使用相同标志和 URL，主区、并行区各请求一次，逐次核对唯一请求头，只见所属项目的值。跨项目替换密文被拒，原件不覆盖。双区订阅观察同一提交修订 |
| P02 | 通过 | 空项目发起专用表单，用户修改预填标志，保存为 `user` 并在原执行继续。两引擎分别实跑 1 次提交、4 次模型输入、1 次 HTTP、2 条历史消息。取消、关闭、超时无二次提交，未借普通提问或消息收取秘密 |
| P03 | 通过 | [真实切换会话](../../src-tauri/src/runtime/tests/credentials/fetch/recovery/update.rs)后重读修订、改名、重新登录换值及自身刷新成功。只改说明仍为自动；用户换值同时接管，迟到更新、旧引用、重读新修订后的自动更新均不能覆盖。接管与更新竞争只有一方提交 |
| P04 | 通过 | [实际报文](../../src-tauri/src/runtime/tests/credentials/fetch.rs)验证同域不同目录、同前缀不同身份。错误标志、缺失记录、目录不符时 0 次连接；仅注入明确指定的条目，无匿名回退 |
| P05 | 通过 | [规则矩阵](../../src-tauri/src/storage/credentials/tests.rs)覆盖主机大小写、默认端口、子域、IPv6、尾斜杠。监听口验证换协议/端口/主机、相似路径、点段、反斜杠、编码斜杠及多重编码均无请求。合法查询保留，片段不发送 |
| P06 | 通过 | 两个大小写不同的同名业务头被唯一凭据头替代，裸值与自带前缀逐字匹配；显式 Cookie 不附加其他项。JSON 只按顶层覆盖，长整数精度保留，原始文本保留空格与换行。重复键、冲突 Body、内容类型冲突均在发送前拒绝 |
| P07 | 通过 | [引用用例](../../src-tauri/src/runtime/tests/credentials/fetch/references.rs)验证多 Token 与 Cookie 独立签发，回显无引用。未证实送达、身份不符、跨区、跨会话、重复、超时兑换均拒绝。5 分钟上限用签发时刻及模拟截止核对，未实等 5 分钟。停止、结束、关库或重开清除未用引用 |
| P08 | 通过 | [更新用例](../../src-tauri/src/runtime/tests/credentials/fetch/references/updates.rs)核对身份、父授权和条目修订。仅允许保持或缩小范围；换站点/端口/字段、指定来源、启停、更新停用项或兄弟项均被拒，密文摘要不变；撤权后无新请求 |
| P09 | 通过 | 批准后发网前停用或同名重建，0 次请求。表单保存后截断回包，重启读回同一行及修订，0 次重复写入。目录同步不明时重读操作修订，引用不重新开放；发出后断线保留待核对状态 |
| P10 | 通过 | 逐字节分块的 200、401、403、500 均清除注入值、敏感字段和编码回显。3xx、下载、超 2 MiB、重复键、不完整 JSON 不泄露原文；二进制无 Base64。仅重建安全头，区分未发送、未知、隐藏和未送达 |
| P11 | 通过 | [存储故障](../../src-tauri/src/storage/credentials/disk/tests.rs)覆盖锁定、链接、损坏、版本不符、写满、竞争和同步失败。两个同修订编辑仅 1 次成功。四区联测再损坏 A 的测试密文，A 携密调用 0 次发网，原件未变；A 普通聊天成功，B 仍可携密调用。含先前请求，A/B 共 2/3 次 |
| P12 | 通过 | 旧项目无凭据文件仍能打开两区，改名和归档再恢复保留修订。新增凭据前后配置备份逐字节一致，恢复和自动备份不导出或覆盖凭据。移除再登记须用户恢复或清空，旧视图决定无效 |
| P13 | 通过 | [CLI 角色](../../src-tauri/src/runtime/tests/credentials.rs)与原生守卫覆盖父对话、子智能体、压缩、规划与执行。无权时不提供三个凭据工具及携密参数，伪造绑定和过期执行被拒，子智能体普通 GET/HEAD 权限未扩大 |
| P14 | 既有用例通过 | [普通 HTTP](../../src-tauri/src/http_tool/tests.rs)和[运行时用例](../../src-tauri/src/runtime/tests/http_mcp.rs)与保留的 0.1.64 携密发网前副本逐字节一致。HTML、JSON、二进制、404、响应头、跨源去敏、跳转及过载通过，真实 CLI 页面收到 3 次 GET。无独立 0.1.61 应用，不声称曾与该二进制逐字节对跑 |
| P15 | 通过 | 检查模拟模型输入、工具事件、CLI 会话文件、历史、存档、测试诊断日志。最终串行轮：更新扫描 52 个文件（会话 3、存档 2、日志 3），四区隔离 62 个（5、4、4），首次请求 40 个（1、1、2）；合成原值命中均为 0。登录及更新另查 Base64，三种协议存档剔除私有调用对。CLI 仅经过临时句柄，不得其明文 |
| P16 | 通过 | 实际 `credential_create`、`credential_update` 两会话共 12 次模型输入、10 次逐项批准、2 次登录、3 次业务请求。裸值、自带前缀值、裸值依次逐字一致，各只有一个 Authorization；未拼接 `token_type`，最后 401 保留实际状态、0 重试 |
| P17 | 通过 | 创建、更新及请求追加认证格式、前缀、来源、值或其他未知字段均拒绝。修订不变、目标 0 次连接；允许的值不增删认证前缀 |
| P18 | 通过 | 缺审批、拒绝、撤回、确认写入或检查点失败、改参和重复回调均未产生额外操作。早到回调在批准和管道写入确认前 0 次发网，确认后仅原调用 1 次；完全访问仍核对身份与范围 |
| P19 | 通过 | [双区同时待填](../../src-tauri/src/runtime/tests/credentials/fill.rs)，交叉提交拒绝；取消并行区不影响主区保存。漏通知可恢复，切区与重载不保留旧输入。重复提交或保存取消竞争仅一个终态。WebKit 配合真实 CLI，原生无界面到期通知实测 240,000 ms，迟到提交拒绝 |
| P20 | 通过 | 合并后 Header 32,768 字节、Body 1,048,576 字节各成功一次，多 1 字节均拒绝；GET、HEAD 使用 Body 凭据同样拒绝。服务仅收到两次边界内请求 |
| P21 | 通过 | 合成 DNS 结果混入内网、回环、链路本地、元数据或映射地址时整组拒绝；`localhost` 非回环拒绝。301、302、303、307、308 同源及异源各测一次，原服务共 10 次、跳转目标 0 次，不回显 Location。未访问真实云元数据服务 |
| P22 | 通过 | 打开、关闭、归档三种移除路径均覆盖。取消、改名失败、双文件冲突、恢复中断和同路径再登记保留原件，不静默启用，不复用旧确认 |
| P23 | 通过 | [CLI 故障与任务复核](../../src-tauri/src/runtime/tests/credentials/fetch/recovery.rs)：登记失败不发送。停止、关闭、异常退出、正常或隐藏回包丢失五种情况分别只发 1 次 POST，重启换调用号后均 0 次重放。未知任务上报完成也不前进，核对后不自动续轮，显式恢复原步骤未多发 |
| P24 | 通过 | 密码、私钥、回显和错误响应不产生可兑换候选。Cookie 保留主机、协议、端口、路径和寿命，禁止混合和换名，401 删除不影响另一路径。并发兑换、创建与更新竞争都只提交一次。停用再启用、换值、改目标、换字段及删除再同名重建均不能复活旧授权 |

### §10.2 · 界面和实际交互

- [管理与专用填写](../../tests/browser/credentials.spec.ts)：对照「MCP 工具」列表和供应商密钥表单，沿用行、开关、输入框、焦点、间距及底部操作。实测两入口、七语、两引擎、深浅色、特大字号 17 px、1280/460/320 px，共 84 个管理页组合，另有常规字号。下拉计数为全部 4、主域 3、子域 1，主域加自动仅剩 1 项。搜索、停用、改 URL、删除最后一项后回退、切项目、焦点恢复均符合预期。
- 实际触发预填、完整目标、IPv6 与端口、明文 HTTP 提示、长子域名、多行 Body、切换清除、JSON 错误定位、重复标志、未保存关闭保护、加载、解锁重试、保存、撤权、接管、另一编辑器冲突及超时。旧输入框卸载后为空，合成值未进入聊天、复制事件、浏览器存储或错误提示。[审批与工具卡](../../tests/browser/mcp-card.spec.ts)验证拒绝、允许、悬停、聚焦和 Enter；不提供值或引用的详情入口。
- 对照本轮德语、法语窄屏截图和中文常规截图：320 px 下长地址完整折行，失效原因不压住开关，表单中间可滚动、底部按钮可用；460 px 法语多行输入正常。另查看[设置 → 关于和备份预览](../../tests/browser/releases.spec.ts)，对照通用页，德语 320 px 大字号可以键盘展开，版本、接管说明正常换行，没有横向滚动。模拟桌面边界不等于真实 WebView，实际保存、发网和续轮另有原生及 CLI 联测。

### §10.3 · 命令、失败和复测

- **Rust 默认全量（0.1.70）：** `cargo test --locked --offline --no-fail-fast -- --test-threads=4 --quiet`：库 1,233 通过、65 忽略，应用 17 通过，文档 0 项，0 失败。此后只新增了可选的四区 CLI 用例，单跑通过。最终库测试清单 1,299 项，66 个可选用例与[按名分组清单](../../tests/verify-inventory.mjs)一致，未把未运行项算作通过。
- **凭据与普通 HTTP：** `ZONECODE_TEST_SET` 指向临时 CLI 和 Node 副本，`cargo test --locked --offline --lib -- --include-ignored --test-threads=1 --nocapture runtime::tests::credentials:: runtime::tests::http_mcp:: storage::credentials:: http_tool:: storage::sessions::tool_call:: mcp::receipts:: runtime::tests::fifo::task_history::` 97 通过、0 失败、0 忽略，其中 13 项真实 CLI。配置备份实际模块是 `storage::catalog::backup::`，另与 `storage::task_history::`、`runtime::tests::fifo::task_history::`、`runtime::tests::toolbar::cc_flow::guards::`、`runtime::tests::conversations::` 合跑，184 通过、2 忽略，含 4 个备份用例。各组交叠，不相加。
- **桌面与 CLI：** `cargo test --locked --offline --features lifecycle-probe --bin zonecode workspace::credentials:: -- --test-threads=1` 9 通过，探针构建仍有既有 `system_language::apply` 未使用警告。另设 `ZONECODE_TEST_FILL_BROWSER` 分别为 `chromium`、`webkit`，各跑 `installed_project_credential_fill` 和 `installed_project_credential_first_api`，各 2/2 通过。WebKit 再设 `ZONECODE_TEST_FILL_TIMEOUT=real`，实等通过。`ZONECODE_TEST_CLI` 指向临时 CLI，`node --test --test-concurrency=1 tests/dual-cli.test.mjs tests/credential-cli.test.mjs tests/mcp-cli.test.mjs` 23 通过、0 跳过，双区各自的上下文、切换和停止互不影响；原调用持有 65,010 ms，标记命中 0。
- **前端与浏览器：** 初次复制误排除依赖的 `dist` 和 `tests/types`，导致 `TS2307`、`TS6053`、Vite 启动失败。仅从现有依赖及源码补齐，未安装。`npm run typecheck`、`npm run typecheck:chat`、`npm test`（51 通过、0 跳过）通过。首轮浏览器 344 通过、118 失败：临时端口与任务流、设置测试的固定回环白名单不符；并行文件树新增 `list_files` 后，旧夹具报告额外命令或额外警告。恢复仓库原端口 1421，沿用并行项目夹具，另给执行、会话、供应商、队列夹具只模拟本项目根目录的空列表，未放宽网络限制、业务断言或权限。`playwright test tests/browser/{credentials,mcp,mcp-card,releases,execution,flow-authority,flow-generation,task-history,conversations,projects,settings,providers}.spec.ts --workers=2` 复测 **462/462 通过**，两引擎各 231 项。
- **版本和差异：** 按 `CONTRIBUTING.md` 从 0.1.69 升至 0.1.70。对照任务开始时的快照，`package.json`、npm 锁文件两处、Cargo 清单及锁文件的 `zonecode` 包行只替换了版本号。Tauri 继续继承 Cargo 版本，未改变依赖和数据格式。追加了[变更记录](../../CHANGELOG.md)和[七语版本说明](../../src/i18n/releases.ts)，保留历次验收记录和版本条目。并行远程办公随后独立升至 0.1.71，已核对上一个条目仍完整，不回退、不重复升号。两个版本的 `npm run version:check` 均通过，`python3 -I scripts/notices.py --check` 与 `git diff --check` 通过。比对了跟踪文件差异及未跟踪清单；本任务新增路径为四区 CLI 测试，未将历史截图、运行数据、项目密文或安装产物加到交付内容。
- **整合复测（0.1.71）：** `npm run typecheck`、`npm run typecheck:chat` 和 `npm test`（51 项）通过。双项目、首次调试、自动创建、跨会话更新、父授权、用户接管、备份及任务复核等 9/9 通过，桌面 IPC 9/9 通过。浏览器 `credentials`、`mcp-card`、`releases` 首次 145 通过、1 失败：既有 WebKit 提问卡在切换 420 px 后立即测量，差值 34 px。改为先确认 iframe 进入窄屏再检查布局，保留 ≤1 px 阈值。两引擎各重复 3 次均通过，三组重跑 146/146 通过。查看新版德语 320 px 截图，0.1.71 标签及 C3 说明仍可见。
- **未通过的工程检查：** 0.1.70 和 0.1.71 两个整合快照均执行 `cargo fmt --check`（退出 1）与 `cargo clippy --locked --offline --all-targets -- -D warnings`（退出 101）。格式差异位于 `runtime/shared.rs:1221`、`runtime/stream.rs:696,776`、`runtime/tests/fifo.rs:704,744`、`storage/files/tests/copies.rs:71`。Clippy 报 `large_enum_variant`：`remote/protocol.rs:651` 的 `HostFrame`、`runtime/stream/controls.rs:17,140` 的 `Authority` 和 `Flight`。未覆盖并行任务的这些改动，也未降低检查级别。凭据代码及专用测试定向 rustfmt 通过。另取接入并行审批前的 C3 快照，保持凭据实现及用例一致并同步至 0.1.70，同一严格 Clippy 通过，核心用例 76 通过、11 忽略。此对照不能代替整合版的检查结果。
- **最后一轮（0.1.71）：** 同一默认全量命令复跑，库 1,233 通过、66 忽略，应用 17 通过，文档 0 项，共 1,250 通过、0 失败。其余九组浏览器 316/316 通过，与上述三组共 462 项。之后并行区补充远程审批逻辑，再取快照串行复测首次填写、原审批、跨会话更新、备份和任务复核等 10/10 通过。测试后并行区还在修改远程操作和审批时限，未将其后续编辑算入此前的全量结果。
- **文档附加检查：** 全仓 `verifyDocs` 因既有缺失路径和失效行号锚点失败，例如旧 `reset-context.spec.ts`、`FileInspector.tsx` 和 `response_layout_tests.rs` 行号。未改无关历史文档。对本次方案与验收记录单独按清单检查，28 + 106 个本地引用及锚点均可解析；§9.1 的 12 个任务和本节 24 个用例顺序一致、无重复，之前的验收正文完整保留。

### §10.4 · 首版判断

**本地 C1–C3 功能达到首版使用条件，当前整合工作树未通过全部工程检查。** 两套同域凭据可按目录和身份分别管理、筛选和使用；从专用表单到首次 API 请求、登录后自动创建、跨会话刷新与用户接管均已实测。凭据原样保存、原样发送，不补认证前缀。越界不发网，旧批准、旧引用和迟到更新不能覆盖用户修改；结果不明时保留证据先核对，不自动重发。并行代码的格式和 Clippy 报错需在对应工作合并后重新验证，不能将此次结果表述为全仓检查通过。

**未测和排除项：** Windows 真机、实际系统钥匙串与原生 WebView、外部模型/业务服务、真实断电和其他 CLI 版本未测。故障由临时目录和进程夹具注入，DNS 边界使用合成解析集。可选网络、平台、第三方工具链与控制器测试不计入默认全量通过数。C4 浏览器登录、C5 凭据远程审批未实施或验收；浏览器执行的是桌面界面测试。未打包、安装、提交、打标签、推送或发布。
