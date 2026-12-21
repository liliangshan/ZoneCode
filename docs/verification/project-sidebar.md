# 项目侧栏与本地搜索

2026-12-15 · ZoneCode 0.1.0 · macOS arm64 本地测试构建

## 页面验收

在本机浏览器打开改前工作区、聊天菜单的「搜索记录」和右栏「项目工具」作对照。以用户截图为改前位置说明，保留原项目行、折叠控件、状态标识和底部入口。复用欢迎页图标、聊天搜索框的高度与焦点样式，以及侧栏按钮的圆角和悬停色。

- [浅色工作区，1040 × 715](project-sidebar/light.png) · [深色桌面侧栏](project-sidebar/sidebar.png)：图标在 ZoneCode 左侧，搜索框不需要点击展开，也不抢焦点。「项目」和「打开项目」在同一行，标题居左，打开按钮与桌面端的「＋」居右。实测悬停、打开、折叠和切换，列表独立滚动。
- [路径筛选](project-sidebar/filter.png)：页面初始列出项目。输入名称或路径立即过滤，忽略大小写及首尾空格。同名目录仍显示父路径。匹配归档时临时展开，清空后还原折叠状态。点清空或按 Esc 恢复列表，保留输入焦点；打开被过滤的项目会解除筛选并定位该行。
- [320 px 中文长项目名](project-sidebar/narrow.png) · [320 px 德文长路径与空结果](project-sidebar/narrow-filter.png)：长名称在项目行内省略，长查询在输入框内滚动；清空、打开和新建按钮可见，侧栏无横向溢出。有搜索词时按 Esc 仅清空，再按 Esc 收起抽屉。

## 验证范围

- [侧栏浏览器用例](../../tests/browser/projects.spec.ts)：模拟桌面启动时 `list_projects` 调用一次。过滤、无匹配、清空与 Esc 前后的 IPC 调用列表完全相同。搜索不切换聊天、不改草稿，也不启动归档项目。正常运行状态轮询与搜索无关。
- `npm run typecheck`、18 项前端单测通过。首次启动回归时手动预览占用 Vite 项目锁；停止该预览后重新运行 `npm run test:e2e -- --workers=3`，Chromium、WebKit 各 121 项通过。Rust 离线测试库 138 项、应用 5 项通过，默认忽略 18 项；格式、默认和 lifecycle-probe 严格 Clippy、源码声明及 VS Code 诊断通过。
- 在独立配置的 macOS WKWebView 测试应用中选择 Alpha，点击标题行「打开项目」，系统文件夹选择框出现。取消后原草稿和四个 CLI 子进程保持不变。未选择用户目录、未替换已安装应用，未做 Windows 或 Linux 实机验证。
- `CARGO_NET_OFFLINE=true npm run package:test` 构建和审计通过，另行核对源码指纹、ZIP 摘要与 `codesign` 完整性。macOS arm64 ZIP 为 6,923,794 字节，SHA-256 `0f35008482676d593af6fb3e2acda328f76e46c463a4d00b4f9086ee29b7ee13`。仅 ad hoc 签名，未公证，Gatekeeper 拒绝（退出码 3），未发布。
