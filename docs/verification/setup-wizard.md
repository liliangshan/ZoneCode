# 首次配置 · 四步全窗口向导

2026-12-15 · ZoneCode 0.1.0 · macOS arm64 本地测试构建。本文取代[逐项下载的旧界面](private-tools.md)。不要求登录或预选文件夹。已完成设置的用户可从「设置 → 通用 → 准备本地环境」重新进入，不必清除数据。

## 下载进度、图片模型与访问权限 · 2026-12-15

- [macOS 空配置启动](setup-progress/fresh.png)：`.zonecode/.runtime` 不存在时，直接根据平台、架构和区域生成三项下载清单，不搜索系统安装或运行版本探测。用户点一次「下载安装」并发下载缺项；已有私有目录时只核对其中指定版本的组件。旧目录内三项工具全部有效也不会被复用。
- [下载进度](setup-progress/progress.png) · [320 px 窄窗口](setup-progress/progress-narrow.png)：沿用安装页的组件卡片和底部操作区。原生端读取每个下载临时文件实际写入的字节数，界面按本次缺项的总字节数计算百分比。模拟 53,445,835 / 114,100,619 字节显示 46%；拒绝倒退、越界和过期进度。100% 表示传输结束，仍显示校验安装状态，直到三项全部就绪。
- [图片模型选择](setup-progress/image.png)：工作区与聊天区均列出已启用供应商的所有已配置模型，不按聊天协议筛选，并提示只选择支持生图的模型。实测非 OpenAI 聊天协议下可选择、保存并重新读取图片模型。是否能实际生成图片取决于所选服务的图片接口，不能根据下拉列表判断。
- [访问权限菜单](setup-progress/access.png) · [全局工作区模型](setup-progress/defaults.png) · [320 px 德文长说明](setup-progress/access-narrow.png)：在本机浏览器打开聊天工具栏的访问权限菜单，对照用户截图，复用其双行标题说明、左侧勾选和键盘操作。首次创建模板时预选「完全访问」，保存时记住选择；已配置的「受限访问」不变。实测鼠标悬停、切换、键盘选择、Esc 只关闭菜单并恢复焦点。窄窗口可完整显示并滚动，无横向溢出。此次调整的是模板预选和菜单，不更改 CLI 执行端的逐次授权逻辑。
- 运行 `npm run typecheck`、`npm test`（18 项）、`npm run test:e2e`（Chromium、WebKit 各 120 项）均通过。Rust 默认离线测试 138 个库用例、5 个应用用例通过，18 项默认忽略；另行运行本地发行样本的旧工具隔离和并发失败补装两项，均通过。格式、两套严格 Clippy 和相关文件 VS Code 诊断通过。
- 浏览器进度使用模拟 IPC，原生测试检查真实文件字节数，macOS 隔离 WKWebView 验证了首次引导和手动安装入口。未执行整套公网下载或真实供应商生图，未替换已安装的应用。macOS arm64 测试 ZIP 为 6,923,481 字节，SHA-256 `331360c06c8f77a1c19be621b382286aa680333ddffa295a21094ebb417c0c34`，仅 ad hoc 签名，未公证，Gatekeeper 拒绝。下方各轮截图和记录为历史基线。

## 自定义下拉菜单 · 2026-12-15 复验

以截图中的 macOS 系统菜单为改前状态，本地打开 ZoneCode [齿轮 → 语言子菜单](dropdown/menu.png)和引导页对照。新[下拉组件](../../src/shell/Dropdown.tsx)用于语言、区域、供应商协议及详情模型、四种工作区模型和思考模式。沿用同端菜单的圆角、阴影和右侧勾选，使用引导页的焦点色，不改语言和区域联动规则。

- [中文深色菜单](dropdown/language-open.png)：菜单与字段同宽，留 6 px 间距，选中项有浅色底和勾，悬停项单独高亮。「跟随系统」与手动语言分组。切换到英文后，[区域菜单](dropdown/region-open.png)默认非中国大陆。
- [320 × 395 反向展开](dropdown/opens-up.png) · [320 px 浅色长选项](dropdown/models-open.png)：下方不足时向上展开。收起时省略长名称，展开时可换行、列表独立滚动，无横向溢出。实测点击、方向键、首字母定位、Home/End、Enter、空格、Tab、Esc 及点外收起。Esc 收起菜单不退出供应商编辑器。
- 修复 WebKit 的 Tab 焦点跳过和 Chromium 长输入框失焦滚动引起的菜单误关后，相关测试 50 通过；全量 230 通过（Chromium、WebKit 各 115），前端单测 18 通过，类型检查通过。macOS 隔离 WKWebView 通过辅助功能实际展开语言列表、Esc 收起并进入组件页。连续启动第二个测试窗口曾因未激活而超时，空配置、已有项目缺工具两种场景分开运行均通过。
- 本轮 macOS arm64 测试 ZIP 为 6,886,871 字节，SHA-256 `831205a2f68dd9007f1e007c9897abed311cf9df7e3a376f7428243d19efe407`。清单与完整性检查通过，仅 ad hoc 签名，未公证，Gatekeeper 拒绝，未发布。下方记录为改版前基线。

## 四步向导初版 · 界面与交互验收

本地打开 [new 引导参考页](setup-wizard/new-reference.png)，参考分步导航、语言与区域联动、供应商和工作区模型的先后顺序。ZoneCode 把语言和组件分成两页，保留本应用的标题、主题、按钮、[供应商编辑器](m3-2-form.png)和开关；不提供外部 CLI 路径或跳过按钮。

| 步骤 | 实测结果 | 320 px 德文浅色 |
|---|---|---|
| [1 · 语言与区域](setup-wizard/language.png) | 首屏覆盖整个窗口。悬停区域选择框，切换七种语言，简体中文建议中国大陆，其他语言建议非中国大陆。无法读取系统语言时显示英文。手动改选区域后点击下一步，重载仍保留选择。 | [单列选择框](setup-wizard/narrow-1.png) |
| [2 · 安装组件](setup-wizard/tools.png) | 只检查私有目录。缺一项或多项时只有一个「下载安装」，无逐行按钮。悬停、点击、取消、断网、保留部分成功项、手动重试及过期结果都已覆盖。就绪后恢复「下一步」，不会自动跳页。 | [长来源和底部操作](setup-wizard/narrow-2.png) |
| [3 · 配置模型](setup-wizard/providers.png) | 空列表或只有停用供应商时不能继续。打开[编辑器](setup-wizard/editor.png)，录入并保存含模型的供应商后可继续；也可预览并确认导入。编辑时隐藏向导操作区，保存不会发送模型请求。 | [长名称和换行按钮](setup-wizard/narrow-3.png) |
| [4 · 全局工作区模型](setup-wizard/defaults.png) | 实际选择普通、任务流、压缩、图片模型及思考模式，切换自动压缩和全部访问权限。两开关初始均关闭，截图为主动打开后状态。返回再进入可保留未提交选择。完成前重新检查三项工具。 | [长选项与说明](setup-wizard/narrow-4.png) |

Chromium 和 WebKit 均实测 1040 × 715 和 320 × 710。修复 WebKit 原生下拉菜单按最长选项撑宽的问题后，四页均无横向溢出；长名称限制在选择框内，按钮可滚动至完全可见并点击。浏览器采用模拟的桌面 IPC，不把点击安装算作公网传输。

macOS 独立 WKWebView 测试应用分别使用[空配置](setup-wizard/fresh.png)和[已有项目、缺少私有工具](setup-wizard/repair.png)。两次均从第一步进入安装页，按 Esc 无法跳过，重新检测后仍需手动点击唯一的安装按钮，任务 CLI 子进程为 0。原生测试未点击公网下载或使用真实账户。

## 组件校验与项目继承

只检查应用数据目录 `.runtime`，不查系统 PATH、Homebrew、扩展目录或历史 CLI 路径。下表为 macOS arm64 三项全缺时的固定包体积，不含网络开销或重试。

| 组件 | 中国大陆 · npmmirror（字节） | 非中国大陆 · 官方节点（字节） |
|---|---:|---:|
| Claude Code CLI 2.1.141 | 61,461,972 | 207,076,896 |
| Node.js 22.22.0 | 49,923,798 | 49,923,798 |
| npx（npm 10.9.4） | 2,714,849 | 2,714,849 |
| 合计 | 114,100,619 | 259,715,543 |

[批量安装](../../src-tauri/src/runtime/environment/packages.rs)并发传输已确认的缺项，先验证私有 Node.js，再用它验证 npx。大陆 CLI 是压缩归档，先校验归档，再比对解出的程序和官方独立程序的 SHA-256。macOS 与 Windows 的 arm64、x64 均核对了版本和镜像配置，不能据此认定 Windows 原生运行通过。macOS arm64 以真实发行归档替代网络传输，注入 CLI 下载失败后 Node.js 与 npx 均保留，重试仅处理 CLI，最后三项复查通过。

[全局模板](../../src-tauri/src/storage/defaults.rs)保存在 `models/workspace.json`，存储模型标识和偏好，不含密钥。新项目两区继承模板。旧项目按区域优先保留本地选择、明确关闭的开关及「跟随普通模型」；旧版没有图片配置的区域补齐一次，之后设置为「暂不设置」的区域不会随其他项目改变。图片模型可选；当前版本列出全部已启用供应商的已配置模型，实际生成还要求服务支持图片生成接口及内嵌 PNG。修改项目模型、图片、思考模式、自动压缩和访问模式会刷新相应默认值，不覆盖其他已配置区域。全局普通模型随工作区模型配置保存，供应商详情里的测试选择不改变默认值。`.zcbackup` 保留普通模型默认值，不迁移其他工作区角色或访问权限。

[临时目录测试](../../src-tauri/src/storage/tests/defaults.rs)覆盖重启、旧项目补齐、新项目继承、同项目两区隔离、旧版数据、失效引用和写入失败回滚；[备份测试](../../src-tauri/src/storage/tests/backup.rs)覆盖普通模型往返恢复和拒绝过期预览。

## 复验与测试包

- `npm run typecheck`、`npm test`（18 通过）、`npm run test:e2e -- --workers=3`（228 通过，Chromium 和 WebKit 各 114）。[向导用例](../../tests/browser/onboarding.spec.ts) · [项目切换用例](../../tests/browser/model-scope.spec.ts)
- `src-tauri` 中 `cargo fmt --check`、默认及 `--features lifecycle-probe` 两组 `cargo clippy --offline --locked --all-targets -- -D warnings` 通过。`cargo test --offline --locked`：库 129 通过、17 忽略，应用 5 通过。另行提供 `ZONECODE_TEST_MIRROR_CLI`、`ZONECODE_TEST_NODE_ARCHIVE`、`ZONECODE_TEST_NPM_ARCHIVE` 三个本地归档，运行 `cargo test --offline --locked --lib runtime::environment::packages::tests -- --ignored`，2 项通过。
- `npm run desktop:lifecycle-probe` 后分别运行 `swift tests/lifecycle/verify.swift --fresh fresh.png` 和 `swift tests/lifecycle/verify.swift --missing-cli repair.png`。两条路径通过。相关文件 VS Code 诊断 0 错误、0 警告；`python3 -I scripts/notices.py --check` 通过。
- `CARGO_NET_OFFLINE=true npm run package:test` 构建和审计通过；另行核对源码输入指纹、ZIP 摘要及 `codesign --verify --strict --deep`。内含 7 个原生文件、20 项前端资源。Vite 报告一个大于 500 kB 的 JS 分块，构建成功。
- `ZoneCode-0.1.0-macos-arm64-TEST-UNSIGNED.zip`：6,884,608 字节；SHA-256 `ee96d7f07f0384263f470e4752091765f4d36eeba845d58cee26db304a41e00c`，目录 `test-packages/macos-arm64/<SHA-256>/`。

**仅供本地测试。** ad hoc 签名，无 Developer ID 和公证，Gatekeeper 拒绝（退出码 3）。未做 Windows 实机或干净系统从公网下载到首任务的完整验证。未替换已安装应用或扩展，未修改真实用户数据，未发布。
