# 启动即配置 · 历史验收记录

**当前行为见[私有工具必需检查](private-tools.md)。下文记录的是早期允许跳过的版本，不再适用于当前安装流程。**

2026-12-15 · ZoneCode 0.1.0 · macOS 27.2.1 arm64。此流程替代 [M3.1 原先的先选项目流程](m3-1.md)。

## 启动条件

- 没有引导记录、已有项目或已保存的模型供应商时，桌面端启动即显示「选择使用方式」。自动创建的空目录、空模型清单、系统里已经装好的 CLI 或 Node.js 都不算完成配置。仅网页预览不模拟本机配置。
- 在本机配置 → 下一步 → 准备本地环境；也可先从扩展导入。无需项目或登录。选择兼容 CLI 时不下载；只有所选脚本需要且本机缺少兼容 Node.js 时才提示安装。安装需单独确认。没有打开项目时不会创建工作区任务进程。
- 完成、点击「稍后再说」或在使用方式及环境页按 Esc 后，回到工作区，不自动选目录。重启不再自动弹窗；可从「设置 → 通用 → 准备本地环境」返回。中途中断则保留已选方式，旧版已有项目的未完成引导可以继续。已有配置读取异常时不按首次使用覆盖。

## 实测

| 范围 | 操作与结果 |
| --- | --- |
| macOS WKWebView | 用独立标识的生命周期探针和空临时数据目录启动。[原生首屏](first-launch/mac-fresh.png)直接显示 1 / 2，点击下一步到 CLI 预览，跳过后可打开项目，未留下 CLI 子进程。另用缺失 CLI 的旧项目验证跳过、保留草稿、原区重试、再跳过。两次均退出 0，未改用户设置。 |
| 页面和样式 | 在本地 Chromium、WebKit 对照[有项目时的同一向导](first-launch/legacy.png)与[无项目首屏](first-launch/mode.png)，实际悬停、切换方式、进入导入、跳过、取消下载、重试和重载。保留标题、卡片、勾选、按钮和间距，空配置不显示无意义的项目行。[320 px 德文首屏](first-launch/fresh-narrow.png)说明换行，主按钮完整可见；[长路径和 Node 提示](first-launch/narrow.png)无横向溢出。浏览器使用模拟原生接口。 |
| 回归 | `npm run typecheck`、`npm test`（18 通过）；`npm run test:e2e -- onboarding.spec.ts build.spec.ts settings.spec.ts --workers=3`（28 通过）。Rust 格式、Clippy `-D warnings` 通过，离线锁定测试 128 通过、14 忽略。含自动创建的空清单、已完成、单独有供应商、旧项目、导入中断、不可读配置等判断。 |
| 测试包 | `npm run package:test` 通过，macOS arm64 ZIP 6,203,665 字节，SHA-256 `14cd63339ec8cde8bb7d1a70a30e052e91633df06a458f860d4b4ce05e1c995d`。仅 ad hoc 签名，未公证，Gatekeeper 拒绝。没有覆盖应用程序目录中的安装版。Windows 和完整干净机下载未测。 |

原生复验：先 `npm run desktop:lifecycle-probe`，在允许辅助功能和窗口捕获的已解锁测试桌面分别运行 `swift tests/lifecycle/verify.swift --fresh fresh.png` 和 `swift tests/lifecycle/verify.swift --missing-cli legacy.png`，输出路径使用新的临时文件。只针对隔离探针，不需要清空个人配置。
