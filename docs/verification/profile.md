# 全新安装与主窗口启动验收

2026-12-15 · ZoneCode 0.1.0 · macOS arm64。此记录取代旧版桌面数据迁移说明。

## 当前行为

[桌面入口](../../src-tauri/src/workspace.rs)通过 Tauri `home_dir()` 取得系统用户主目录。[配置目录](../../src-tauri/src/storage/profile.rs)只取其下的 `.zonecode`。Windows 对应 `%USERPROFILE%\.zonecode`，macOS 和 Linux 对应 `~/.zonecode`。路径支持不代表已适配 Linux 私有工具下载和凭据后端。

没有 `.zonecode` 或目录为空时，按全新安装初始化，显示「语言与区域」。不搜索、复制、锁定或删除旧应用数据目录，不读取旧系统的界面和引导偏好，不沿用旧目录里的工具。用户主动导入供应商或恢复备份的功能保留。已有 `.zonecode` 继续使用，不因重新安装而清空。

全局工作区模板在 `models/workspace.json`，界面偏好在 `preferences.json`，区域和引导状态在 `setup.json`。项目、会话和私有工具分别在 `projects/`、`sessions/`、`.runtime/`。供应商、独立图片和云存储凭据现保存在 [本机加密库](credential-vault.md) 中，系统安全存储托管业务主密钥。旧业务凭据不迁移。

## 2026-12-22 补验：恢复最后工作区

[原生偏好](../../src-tauri/src/storage/system.rs)把最后一次有效选择保存到当前配置的 `last-workspace.json`，只记录版本、项目 ID 和区域，不写路径、正文、会话或执行标识。项目重命名或列表顺序变化不影响定位。主窗口按选择顺序保存，折叠、筛选和查看归档记录不改变它。只在项目仍打开、无关闭流程且向导已完成时自动显示该区，当前会话仍由原有会话索引决定。无记录或记录无法核实时不猜测目标。

[原生测试](../../src-tauri/src/storage/tests/profile.rs)在临时配置中关闭并重开存储，验证并行区恢复、切回主区、偏好与引导互不覆盖、写入失败保留原值及归档保护。[浏览器测试](../../tests/browser/projects.spec.ts)以手动选择后的侧栏、顶栏和聊天为参照。首轮刷新后未选中，修复后 Chromium 和 WebKit 均恢复原项目的并行区、草稿和暂停队列；再切到另一项目主区，320 px 下仍显示正确项目，不自动弹出侧栏。不调用项目选择器、切换会话或提交任务。已关闭、待关闭、已归档、已移除的项目均未自动挂载。浏览器使用隔离 IPC，未启动真实用户应用。

## 启动问题与复验

macOS 两次挂起报告分别记录了 20.68 秒和 22.68 秒的未响应。主线程采样显示旧版启动执行 `open_profile → copy_tree → atomic::stage → sync_all`，等待逐文件磁盘同步。新版已删除该复制路径。私有工具校验和运行时启动改在后台执行，界面等待就绪信号，不会因重新加载界面再次启动进程。

- [目录用例](../../src-tauri/src/storage/tests/profile.rs)：临时主目录内预置三种旧版路径，并保持旧写锁占用。新配置的项目列表、供应商、偏好和引导状态为空；旧项目及工具样本不变。另测新目录重启复用、互斥、链接拒绝及损坏文件保护。
- [工具隔离](../../src-tauri/src/runtime/environment/tests.rs)：单独运行 `fresh_profile_ignores_verified_tools_in_old_directory`。旧目录中三项真实发行样本均通过校验，新配置仍显示三项缺失，没有创建或复制 `.runtime`。
- 本地浏览器以原[工作区欢迎页](m1-4-welcome.png)为参照，复用图标、标题、字号和居中布局。模拟延迟回执后，[1040 px 启动页](launch-fix/startup.png)与 [320 px 启动页](launch-fix/startup-narrow.png)均可见，窄窗口无横向溢出。收到回执后进入第一步，实际切换德语并核对布局。浏览器使用模拟 IPC。
- 在独立 macOS WKWebView 测试应用中，分别操作[空配置](launch-fix/fresh.png)和[已有项目缺工具](launch-fix/repair.png)窗口，展开语言菜单、按 Esc、进入安装页并重新检测，均未启动任务 CLI。另用完整工具样本启动[已配置窗口](launch-fix/configured.png)，两个项目四个区域就绪，打开设置并成功读取版本。测试使用临时主目录，没有修改安装版和真实用户配置。
- 浏览器回归 236 项通过；前端单测 18 项通过。默认 Rust 测试 136 个库用例和 5 个应用用例通过，18 项默认忽略；工具隔离单独通过。格式、两套严格 Clippy、类型检查和相关文件 VS Code 诊断通过。
- `npm run package:test` 构建和审计通过，另核对构建指纹、ZIP 摘要和 `codesign --verify --strict --deep`。macOS arm64 内测 ZIP 为 6,912,039 字节，SHA-256 `1888259943310eaa648402b25a3f6cc7b27ea080a4375ea2c65646826a630f3c`。仅 ad hoc 签名，未公证，Gatekeeper 拒绝。Windows 和 Linux 未实机验证，未发布。
