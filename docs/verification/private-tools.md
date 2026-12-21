# 启动引导 · 必需的私有工具

2026-12-15 · ZoneCode 0.1.0 · macOS arm64。**历史记录：**本轮验证在[可跳过的旧流程](first-launch.md)之后。当前界面、批量下载方式及测试包请看[四步配置向导](setup-wizard.md)。

## 当时的行为

首次启动没有配置时，先选择「在本机配置」或「从 VS Code 扩展导入」。点「下一步」后，本机配置直接进入检测；导入流程确认后也进入同一检测页。导入并非必选，但不能代替必需组件检查。旧版已有项目、供应商或跳过记录而私有工具不完整时，直接进入补装页。

只识别 ZoneCode 应用数据目录下的 `.runtime`。macOS 为 `~/Library/Application Support/dev.zonecode.desktop/.runtime/`，不查系统 PATH、Homebrew、扩展目录或旧版手选的 CLI 路径。空目录、外部链接、错误版本和损坏的文件不算就绪。检测不下载，不自动安装 MCP 服务，也不需要登录或先选项目。

| 组件 | 固定版本 | macOS arm64 下载字节 | 检查对象 |
| --- | --- | ---: | --- |
| Claude Code CLI | 2.1.141 | 207,076,896 | `claude-2.1.141`，独立程序的 SHA-256、版本及启动参数支持 |
| Node.js | 22.22.0 | 49,923,798 | `node-22.22.0`，官方归档及解包后程序分别核对 SHA-256，检查版本 |
| npx | 10.9.4 | 2,714,849 | 官方 npm 包 `npm-10.9.4/bin/npx-cli.js`，校验归档和 2,274 项文件，用私有 Node.js 离线检查版本 |

三项均缺失时，固定下载量合计 259,715,543 字节，约 259.7 MB，不含应用本身、网络开销或失败重试。须逐项点击「下载」，先准备 Node.js 才能下载或验证 npx。中断或取消后留在向导，只重试缺失项；已有正确的 npm 文件时，修复 Node.js 后重新验证，无需重下 npx。三项均就绪才可点击「开始使用」，原生端在保存前再次验证。Esc、点击遮罩、旧版跳过请求不能绕过检查。仅打开的项目可启动任务进程。

[检测逻辑](../../src-tauri/src/runtime/environment/mod.rs) · [版本、来源和校验](../../src-tauri/src/runtime/environment/packages.rs) · [npx 安装](../../src-tauri/src/runtime/environment/npm.rs) · [原生向导](../../src-tauri/src/workspace/onboarding.rs) · [界面](../../src/settings/Onboarding.tsx)

## 核验结果

- macOS 原生 WKWebView：临时空目录[首次启动](private-tools/mac-fresh.png)与[已有项目补装](private-tools/mac-repair.png)均显示三项，npx 等待 Node.js，「开始使用」禁用。实测 Esc 后仍在向导，重新检测可用，任务 CLI 子进程为 0。没有替换已安装的应用或真实配置。
- 界面以同一向导的[使用方式页](private-tools/mode.png)和设置卡片为参照，保留标题、分隔线和操作按钮样式。Chromium 与 WebKit 实测[缺失与悬停](private-tools/required.png)、[全部就绪](private-tools/ready.png)、取消、重试、失效回执和重新进入。[320 px 德文](private-tools/narrow.png)的说明、来源和按钮换行显示，无横向溢出，底部操作可滚动到达。浏览器模拟原生回执，不等同公网下载。
- `npm run typecheck`、`npm test`（18 通过）、全量浏览器回归（222 通过，两个引擎各 111）。首次局部回归的 4 次失败源于「重新检测」同时匹配提示和按钮，限定按钮角色后局部 30 项及全量均通过。VS Code 相关文件诊断无错误或警告。
- Rust 格式及 Clippy 通过，默认离线测试 128 通过、15 忽略；单独运行含真实发行样本的环境和 JS MCP 分项 9 通过，与默认测试有重叠，不累加。用独立临时目录回放固定版本的发行文件，验证缺 Node.js、损坏 npm、单项修复、重启复用和私有 JS 工具运行。两个活动区域各一个 CLI，归档和关闭项目均为 0，系统 PATH 不变。
- `npm run package:test` 通过。测试 ZIP 6,830,100 字节，SHA-256 `be699c4a094fbe82637837e548da907468a159586472386c756f8155f41cfa1f`。无发行签名或公证，Gatekeeper 拒绝。未做 Windows 实机或完整干净机公网下载安装，不把临时目录回放记为该项通过。

复测用例：[浏览器](../../tests/browser/onboarding.spec.ts)、[Rust](../../src-tauri/src/runtime/environment/tests.rs)、[macOS 原生驱动](../../tests/lifecycle/verify.swift)。运行参数及本地样本要求见 [README](../../README.md#checks)。
