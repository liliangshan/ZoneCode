# Z36 · 本地候选与图片复核

2026-12-19 · 路径均相对 ZoneCode 根。只列目录清单，不含截图内容、识别文本或运行参数。不用于自动暂存。复核口径及限制见[当前索引](../../ARCHITECTURE.md#inventory)。

<a id="files"></a>
## 候选文件

按 `tests/verify-inventory.mjs` 的 `candidates()` 生成，共 540 项；每项只归一类。只列已跟踪或未被排除的预定源码根和精确命名的配置、锁文件与合成夹具。截图与旧运行记录另存，不是这一清单的输入。

### 入口、锁、许可与项目说明（17）

```text
.gitattributes
.gitignore
CHANGELOG.md
CONTRIBUTING.md
DISTRIBUTION.md
LICENSE
README.md
TEST_BUILD.txt
THIRD_PARTY_NOTICES.txt
index.html
package-lock.json
package.json
playwright.config.ts
rust-toolchain.toml
tsconfig.chat.json
tsconfig.json
vite.config.ts
```

### 共享协议和聊天组件（31）

```text
packages/chat-protocol/README.md
packages/chat-protocol/contract.json
packages/chat-protocol/index.ts
packages/chat-protocol/samples.json
packages/chat-ui/README.md
packages/chat-ui/adapters/vscode.js
packages/chat-ui/assets.d.ts
packages/chat-ui/assets.js
packages/chat-ui/index.d.ts
packages/chat-ui/index.js
packages/chat-ui/layout.js
packages/chat-ui/legacy/LICENSE
packages/chat-ui/legacy/cacheSolution.js
packages/chat-ui/legacy/chatPolish.css
packages/chat-ui/legacy/clipboard.js
packages/chat-ui/legacy/imageGeneration.css
packages/chat-ui/legacy/imageGeneration.js
packages/chat-ui/legacy/index.html
packages/chat-ui/legacy/main.js
packages/chat-ui/legacy/markdownLinks.js
packages/chat-ui/legacy/permissionPicker.css
packages/chat-ui/legacy/permissionPicker.js
packages/chat-ui/legacy/remoteOffice.css
packages/chat-ui/legacy/remoteOffice.js
packages/chat-ui/legacy/style.css
packages/chat-ui/legacy/taskHistory.js
packages/chat-ui/legacy/taskQueue.js
packages/chat-ui/legacy/theme.css
packages/chat-ui/legacy/thinking.js
packages/chat-ui/taskEvidence.d.ts
packages/chat-ui/taskEvidence.js
```

### 桌面页面及桥（83）

```text
src/bridge/attachments.ts
src/bridge/chatImages.ts
src/bridge/execution.ts
src/bridge/images.ts
src/bridge/layoutHost.ts
src/bridge/office.ts
src/bridge/requestProjection.ts
src/bridge/reviewEvidence.ts
src/bridge/storage.ts
src/bridge/submissionEvidence.ts
src/bridge/taskHistory.ts
src/bridge/taskProjection.ts
src/bridge/tauri.ts
src/i18n/cloud.ts
src/i18n/context.ts
src/i18n/conversations.ts
src/i18n/desktop.ts
src/i18n/files.ts
src/i18n/index.ts
src/i18n/management.ts
src/i18n/mcp.ts
src/i18n/office.ts
src/i18n/onboarding.ts
src/i18n/preview.ts
src/i18n/projects.ts
src/i18n/providers.ts
src/i18n/releases.ts
src/i18n/runtimeTools.ts
src/i18n/settings.ts
src/i18n/shell.ts
src/i18n/shortcuts.ts
src/i18n/system.ts
src/main.tsx
src/mark.png
src/settings/AccessChoice.tsx
src/settings/CloudSettings.tsx
src/settings/Diagnostics.tsx
src/settings/McpPanel.tsx
src/settings/ModelEditor.tsx
src/settings/Onboarding.tsx
src/settings/ProviderDetails.tsx
src/settings/ProviderModels.tsx
src/settings/Providers.tsx
src/settings/Releases.tsx
src/settings/RemoteOffice.tsx
src/settings/RuntimeTools.tsx
src/settings/SettingsDialog.tsx
src/settings/VaultNotice.tsx
src/settings/WorkspaceModels.tsx
src/settings/cloud.css
src/settings/mcp.css
src/settings/modelSettings.ts
src/settings/office.css
src/settings/onboarding.css
src/settings/preferences.ts
src/settings/providerDetails.css
src/settings/providerModels.css
src/settings/runtimeTools.css
src/settings/settings.css
src/shell.css
src/shell/ChatPane.tsx
src/shell/CloseDialog.tsx
src/shell/ConversationControls.tsx
src/shell/Dropdown.tsx
src/shell/FileInspector.tsx
src/shell/HistoryActions.tsx
src/shell/Icon.tsx
src/shell/ImageDialog.tsx
src/shell/PagePreview.tsx
src/shell/PanelDialog.tsx
src/shell/ProjectActions.tsx
src/shell/ProjectList.tsx
src/shell/QuickMenu.tsx
src/shell/ShortcutDialog.tsx
src/shell/Workspace.tsx
src/shell/conversations.css
src/shell/dropdown.css
src/shell/files.css
src/shell/imageDialog.css
src/shell/preview.css
src/shell/projects.ts
src/shell/shortcuts.css
src/shell/systemControls.ts
```

### 原生代码、锁、图标与配置（203）

```text
src-tauri/Cargo.lock
src-tauri/Cargo.toml
src-tauri/build.rs
src-tauri/capabilities/main.json
src-tauri/icons/128x128.png
src-tauri/icons/128x128@2x.png
src-tauri/icons/32x32.png
src-tauri/icons/icon.icns
src-tauri/icons/icon.ico
src-tauri/icons/icon.png
src-tauri/src/lib.rs
src-tauri/src/main.rs
src-tauri/src/preview.rs
src-tauri/src/preview_probe.rs
src-tauri/src/protocol.rs
src-tauri/src/providers/cli.rs
src-tauri/src/providers/decode.rs
src-tauri/src/providers/discovery.rs
src-tauri/src/providers/discovery_tests.rs
src-tauri/src/providers/images/completion.rs
src-tauri/src/providers/images/media.rs
src-tauri/src/providers/images/mod.rs
src-tauri/src/providers/images/tests.rs
src-tauri/src/providers/images/tests/delivery.rs
src-tauri/src/providers/images/tests/shutdown.rs
src-tauri/src/providers/images/tools.rs
src-tauri/src/providers/mod.rs
src-tauri/src/providers/model_tests.rs
src-tauri/src/providers/routing.rs
src-tauri/src/providers/shortcuts.rs
src-tauri/src/providers/terminal_tests.rs
src-tauri/src/providers/tests.rs
src-tauri/src/public_https.rs
src-tauri/src/remote/mod.rs
src-tauri/src/remote/registration.rs
src-tauri/src/remote/registration/operations.rs
src-tauri/src/remote/registration/operations/photos.rs
src-tauri/src/remote/registration/reports.rs
src-tauri/src/remote/registration/tests.rs
src-tauri/src/remote/registration/tests/waits.rs
src-tauri/src/remote/routing.rs
src-tauri/src/remote/service.rs
src-tauri/src/remote/tests.rs
src-tauri/src/runtime/attachments.rs
src-tauri/src/runtime/closing.rs
src-tauri/src/runtime/context.rs
src-tauri/src/runtime/conversations.rs
src-tauri/src/runtime/environment/mod.rs
src-tauri/src/runtime/environment/npm.rs
src-tauri/src/runtime/environment/packages.rs
src-tauri/src/runtime/environment/tests.rs
src-tauri/src/runtime/environment/updates.rs
src-tauri/src/runtime/environment/updates/tests.rs
src-tauri/src/runtime/flow_delay.rs
src-tauri/src/runtime/image_delivery.rs
src-tauri/src/runtime/image_mcp.rs
src-tauri/src/runtime/launch.rs
src-tauri/src/runtime/launch/job.rs
src-tauri/src/runtime/mod.rs
src-tauri/src/runtime/presentation.rs
src-tauri/src/runtime/presentation/task.rs
src-tauri/src/runtime/process.rs
src-tauri/src/runtime/projects.rs
src-tauri/src/runtime/queue.rs
src-tauri/src/runtime/queue/unadmitted.rs
src-tauri/src/runtime/relay.rs
src-tauri/src/runtime/shared.rs
src-tauri/src/runtime/shared/images.rs
src-tauri/src/runtime/stream.rs
src-tauri/src/runtime/stream/controls.rs
src-tauri/src/runtime/submission.rs
src-tauri/src/runtime/task_mcp.rs
src-tauri/src/runtime/task_mcp/tests.rs
src-tauri/src/runtime/tests.rs
src-tauri/src/runtime/tests/attachments.rs
src-tauri/src/runtime/tests/checkpoints.rs
src-tauri/src/runtime/tests/closing.rs
src-tauri/src/runtime/tests/closing/ownership.rs
src-tauri/src/runtime/tests/controls.rs
src-tauri/src/runtime/tests/controls/demo.rs
src-tauri/src/runtime/tests/controls/installed.rs
src-tauri/src/runtime/tests/conversations.rs
src-tauri/src/runtime/tests/fifo.rs
src-tauri/src/runtime/tests/fifo/batch.rs
src-tauri/src/runtime/tests/fifo/cross.rs
src-tauri/src/runtime/tests/fifo/cross/photos.rs
src-tauri/src/runtime/tests/fifo/cross/photos/faults.rs
src-tauri/src/runtime/tests/fifo/reconnect.rs
src-tauri/src/runtime/tests/fifo/reports.rs
src-tauri/src/runtime/tests/fifo/reports/ack.rs
src-tauri/src/runtime/tests/fifo/reports/consistency.rs
src-tauri/src/runtime/tests/fifo/task_history.rs
src-tauri/src/runtime/tests/fifo/timing.rs
src-tauri/src/runtime/tests/fifo/upgrade.rs
src-tauri/src/runtime/tests/image_mcp.rs
src-tauri/src/runtime/tests/image_mcp/paid_callbacks.rs
src-tauri/src/runtime/tests/image_mcp/scoped_calls.rs
src-tauri/src/runtime/tests/mcp.rs
src-tauri/src/runtime/tests/model_scope.rs
src-tauri/src/runtime/tests/poison.rs
src-tauri/src/runtime/tests/shortcuts.rs
src-tauri/src/runtime/tests/streaming.rs
src-tauri/src/runtime/tests/streaming/default_tools.rs
src-tauri/src/runtime/tests/streaming/relay_write.rs
src-tauri/src/runtime/tests/streaming/relay_write/ownership.rs
src-tauri/src/runtime/tests/streaming/request_trace.rs
src-tauri/src/runtime/tests/toolbar.rs
src-tauri/src/runtime/tests/toolbar/cc_flow.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/early.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency/submissions.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/consistency/submissions/peer.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/followup.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/projections/tool_results.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/recovery/followup.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/cancellation.rs
src-tauri/src/runtime/tests/toolbar/cc_flow/guards/settlement/durability.rs
src-tauri/src/runtime/timing.rs
src-tauri/src/runtime/todos.rs
src-tauri/src/runtime/workflow.rs
src-tauri/src/storage/activity.rs
src-tauri/src/storage/atomic.rs
src-tauri/src/storage/backup.rs
src-tauri/src/storage/batch.rs
src-tauri/src/storage/catalog.rs
src-tauri/src/storage/closing.rs
src-tauri/src/storage/cloud/mod.rs
src-tauri/src/storage/cloud/objects.rs
src-tauri/src/storage/cloud/relay.rs
src-tauri/src/storage/cloud/sign.rs
src-tauri/src/storage/cloud/tests.rs
src-tauri/src/storage/cloud/tests/wait.rs
src-tauri/src/storage/conversations.rs
src-tauri/src/storage/defaults.rs
src-tauri/src/storage/files/images.rs
src-tauri/src/storage/files/mod.rs
src-tauri/src/storage/files/tests.rs
src-tauri/src/storage/files/unix.rs
src-tauri/src/storage/files/windows.rs
src-tauri/src/storage/images.rs
src-tauri/src/storage/import.rs
src-tauri/src/storage/macos.rs
src-tauri/src/storage/management.rs
src-tauri/src/storage/mod.rs
src-tauri/src/storage/model_settings.rs
src-tauri/src/storage/policy.rs
src-tauri/src/storage/profile.rs
src-tauri/src/storage/projects.rs
src-tauri/src/storage/recovery.rs
src-tauri/src/storage/recovery/history.rs
src-tauri/src/storage/reports.rs
src-tauri/src/storage/sessions.rs
src-tauri/src/storage/sessions/todo_file.rs
src-tauri/src/storage/system.rs
src-tauri/src/storage/task_history.rs
src-tauri/src/storage/task_history/detail.rs
src-tauri/src/storage/task_history/tests.rs
src-tauri/src/storage/tests.rs
src-tauri/src/storage/tests/atomic_saves.rs
src-tauri/src/storage/tests/backup.rs
src-tauri/src/storage/tests/defaults.rs
src-tauri/src/storage/tests/import.rs
src-tauri/src/storage/tests/profile.rs
src-tauri/src/storage/tests/projects.rs
src-tauri/src/storage/tests/recovery.rs
src-tauri/src/storage/transcript.rs
src-tauri/src/storage/vault/backend.rs
src-tauri/src/storage/vault/format.rs
src-tauri/src/storage/vault/mod.rs
src-tauri/src/storage/vault/tests.rs
src-tauri/src/storage/vault/tests/wait.rs
src-tauri/src/storage/windows.rs
src-tauri/src/tools/local.rs
src-tauri/src/tools/mod.rs
src-tauri/src/tools/remote.rs
src-tauri/src/tools/tests.rs
src-tauri/src/tools/wire.rs
src-tauri/src/workspace.rs
src-tauri/src/workspace/background.rs
src-tauri/src/workspace/cloud.rs
src-tauri/src/workspace/execution.rs
src-tauri/src/workspace/files.rs
src-tauri/src/workspace/images.rs
src-tauri/src/workspace/mcp.rs
src-tauri/src/workspace/notifications.rs
src-tauri/src/workspace/notifications/macos.m
src-tauri/src/workspace/notifications/macos.rs
src-tauri/src/workspace/notifications/windows.rs
src-tauri/src/workspace/onboarding.rs
src-tauri/src/workspace/preview/mod.rs
src-tauri/src/workspace/preview/observe.js
src-tauri/src/workspace/preview/snapshot.rs
src-tauri/src/workspace/probe.rs
src-tauri/src/workspace/providers.rs
src-tauri/src/workspace/releases.rs
src-tauri/src/workspace/startup_window.rs
src-tauri/tauri.conf.json
src-tauri/tauri.macos.conf.json
src-tauri/tauri.windows.conf.json
```

### 构建、资源与许可工具（7）

```text
scripts/audit-package.mjs
scripts/build-test.mjs
scripts/mac-signing.mjs
scripts/notices.py
scripts/notices/objc2-LICENSE.md
scripts/notices/webview2-rs-MIT.txt
scripts/package-policy.mjs
```

### 验证入口、夹具和测量脚本（105）

```text
tests/browser/attachments.spec.ts
tests/browser/build.spec.ts
tests/browser/chat-adapter.spec.mjs
tests/browser/chat-content.spec.ts
tests/browser/chat-probe.spec.mjs
tests/browser/closing.spec.ts
tests/browser/composer.spec.ts
tests/browser/consistency.spec.ts
tests/browser/conversations.spec.ts
tests/browser/desktop-language.spec.ts
tests/browser/desktopQueue.ts
tests/browser/execution-process.spec.ts
tests/browser/execution.spec.ts
tests/browser/executionDesktop.ts
tests/browser/fifo.spec.ts
tests/browser/files.spec.ts
tests/browser/image-cloud.spec.ts
tests/browser/languages.spec.ts
tests/browser/long-conversation.spec.ts
tests/browser/mcp.spec.ts
tests/browser/model-scope.spec.ts
tests/browser/office.spec.ts
tests/browser/onboarding.spec.ts
tests/browser/prepack.spec.ts
tests/browser/preview.spec.ts
tests/browser/projects.spec.ts
tests/browser/providers.spec.ts
tests/browser/queue-batch.spec.ts
tests/browser/recovery.spec.ts
tests/browser/releases.spec.ts
tests/browser/riverPng.ts
tests/browser/runtime-tools.spec.ts
tests/browser/runtime.spec.ts
tests/browser/settings.spec.ts
tests/browser/shortcuts.spec.ts
tests/browser/storage.spec.ts
tests/browser/submission-evidence.spec.ts
tests/browser/submission-recovery.spec.ts
tests/browser/submission-width.spec.ts
tests/browser/system.spec.ts
tests/browser/task-history.spec.ts
tests/browser/usability.spec.ts
tests/browser/website.spec.mjs
tests/browser/workspace.spec.ts
tests/build.test.mjs
tests/chat-probe/browser.js
tests/chat-probe/build.mjs
tests/chat-probe/fixture.js
tests/chat-probe/host.css
tests/chat-probe/host.js
tests/chat-probe/index.html
tests/chat-probe/native.js
tests/chat-probe/native.rs
tests/chat-probe/tauri.conf.json
tests/chat-probe/verify-macos.swift
tests/chat-probe/verify-native.mjs
tests/check-core.mjs
tests/check.mjs
tests/demo/drawer.txt
tests/demo/run.mjs
tests/dual-cli.test.mjs
tests/fixtures.test.mjs
tests/fixtures/cli-probe.mjs
tests/fixtures/config-v0.zcbackup
tests/fixtures/controlled-cli.mjs
tests/fixtures/mcp-stdio.mjs
tests/fixtures/mcp-stdio.py
tests/fixtures/model-sink.mjs
tests/fixtures/runtime-cli.mjs
tests/fixtures/sandbox.mjs
tests/fixtures/website/check.mjs
tests/fixtures/website/index.html
tests/i18n.test.mjs
tests/lifecycle/mcp_exit.py
tests/lifecycle/tauri.conf.json
tests/lifecycle/verify.swift
tests/performance/long-conversation.ts
tests/performance/measure.ts
tests/preview-probe/build.mjs
tests/preview-probe/capture.ps1
tests/preview-probe/capture.swift
tests/preview-probe/drawer.css
tests/preview-probe/driver.rs
tests/preview-probe/index.html
tests/preview-probe/observe.js
tests/preview-probe/panel.css
tests/preview-probe/panel.js
tests/preview-probe/project.mjs
tests/preview-probe/project.rs
tests/preview-probe/read.js
tests/preview-probe/tauri.conf.json
tests/preview-probe/verify.mjs
tests/protocol.rs
tests/protocol.test.mjs
tests/remote-owner/cross_test.go
tests/remote-owner/office_test.go
tests/remote-owner/ownership_test.go
tests/remote-owner/reconnect_test.go
tests/remote-owner/reports_test.go
tests/remote-owner/run.mjs
tests/types/chat-ui.ts
tests/verify-inventory.mjs
tests/verify.mjs
tests/verify.test.mjs
tests/workspace-macos.swift
```

### 方案与证据文本（94）

```text
docs/ARCHITECTURE.md
docs/chat-execution-task-flow-fixes-implementation.md
docs/chat-execution-task-flow-followup-implementation.md
docs/chat-execution-task-flow-implementation.md
docs/chat-execution-task-flow-plan.md
docs/chat-execution-task-flow-prepack-consistency-followup-implementation.md
docs/chat-execution-task-flow-prepack-consistency-implementation.md
docs/chat-execution-task-flow-prepack-implementation.md
docs/chat-execution-task-flow-prepack-recovery-implementation.md
docs/credential-vault-plan.md
docs/desktop-ui.md
docs/implementation-plan.md
docs/project-evaluation-implementation.md
docs/project-evaluation-report.md
docs/standalone-chat-app.md
docs/verification-ci.md
docs/verification/cc-flow.md
docs/verification/chat-execution-task-flow-fixes.md
docs/verification/chat-execution-task-flow-followup.md
docs/verification/chat-execution-task-flow-prepack-consistency.md
docs/verification/chat-execution-task-flow-prepack-recovery.md
docs/verification/chat-execution-task-flow-prepack.md
docs/verification/chat-execution-task-flow.md
docs/verification/chat-shortcuts.md
docs/verification/conversations.md
docs/verification/credential-vault.md
docs/verification/default-cli-tools.md
docs/verification/first-launch.md
docs/verification/image-cloud.md
docs/verification/image-tools.md
docs/verification/local-signing.md
docs/verification/m0-1.md
docs/verification/m0-2.md
docs/verification/m0-3.md
docs/verification/m0-4.md
docs/verification/m0-5.md
docs/verification/m0-6.md
docs/verification/m1-1.md
docs/verification/m1-2.md
docs/verification/m1-3.md
docs/verification/m1-4.md
docs/verification/m1-5.md
docs/verification/m1-6.md
docs/verification/m1-7.md
docs/verification/m2-1.md
docs/verification/m2-2.md
docs/verification/m2-3.md
docs/verification/m2-4.md
docs/verification/m2-5.md
docs/verification/m2-6.md
docs/verification/m3-1.md
docs/verification/m3-2.md
docs/verification/m3-3.md
docs/verification/m3-4.md
docs/verification/m3-5.md
docs/verification/m3-6.md
docs/verification/m3-7.md
docs/verification/m3-8.md
docs/verification/m4-1.md
docs/verification/m4-2.md
docs/verification/m4-3.md
docs/verification/m4-4.md
docs/verification/m4-5.md
docs/verification/m5-1.md
docs/verification/m5-2.md
docs/verification/m5-3.md
docs/verification/m5-4.md
docs/verification/m5-5.md
docs/verification/m5-6.md
docs/verification/m6-1.md
docs/verification/m6-2.md
docs/verification/m6-3.md
docs/verification/m6-4.md
docs/verification/m6-5.md
docs/verification/m6-6.md
docs/verification/model-fetch.md
docs/verification/model-settings.md
docs/verification/private-tools.md
docs/verification/profile.md
docs/verification/project-evaluation-implementation.md
docs/verification/project-evaluation-implementation/inventory.md
docs/verification/project-sidebar.md
docs/verification/provider-entry.md
docs/verification/queue-batch.md
docs/verification/queue-timing.md
docs/verification/relay-write.md
docs/verification/reply-usage.md
docs/verification/request-trace.md
docs/verification/runtime-tools.md
docs/verification/setup-wizard.md
docs/verification/startup-window.md
docs/verification/task-history.md
docs/verification/task-process.md
docs/zonecode-task-flow.md
```

<a id="screens"></a>
## 图片复核

图片按路径顺序编号。引用检查在本清单生成前进行，按解析后的本地链接计；其次只匹配文件名。每张用本机图像解码、元数据与离线文字识别检查。路径、标识（含邮箱或长数字）、语境（如连接和授权用语）是可能需要遮罩的信号，并不证明存在私人信息。元数据标记包括 EXIF 或 XMP。`—` 只表示未命中，不能排除小字、像素或误识别。相同字节标首个编号，不删任一副本。

本轮截图另有人工目检，仅保留在本地验收材料中；参考图用于定位样式来源，历史图用于复核原结果。历史和参考图不因自动检查而获分享许可。无直接引用的图片保留待核对，不用来支持本轮结论。

| 编号 | 相对路径 | 用途 | 引用 | 复核标记 | 保留依据 |
| ---: | --- | --- | --- | --- | --- |
| 1 | `docs/references/desktop-layout.png` | 参照 | 链接 | — | 布局来源 |
| 2 | `docs/references/extension-composer.png` | 参照 | 链接 | — | 布局来源 |
| 3 | `docs/references/general-settings.png` | 参照 | 链接 | — | 布局来源 |
| 4 | `docs/references/language-menu.png` | 参照 | 链接 | 语境 | 布局来源 |
| 5 | `docs/references/model-providers.png` | 参照 | 链接 | — | 布局来源 |
| 6 | `docs/verification/cc-flow/cc-de.png` | 历史 | 链接 | — | 历史复核 |
| 7 | `docs/verification/cc-flow/cc-digits.png` | 历史 | 链接 | — | 历史复核 |
| 8 | `docs/verification/cc-flow/cc-held.png` | 历史 | 链接 | — | 历史复核 |
| 9 | `docs/verification/cc-flow/cc-wait.png` | 历史 | 链接 | — | 历史复核 |
| 10 | `docs/verification/chat-execution-task-flow/after-320.png` | 历史 | 链接 | — | 历史复核 |
| 11 | `docs/verification/chat-execution-task-flow/after-760.png` | 历史 | 链接 | — | 历史复核 |
| 12 | `docs/verification/chat-execution-task-flow/batch-long.png` | 历史 | 链接 | 语境 | 历史复核 |
| 13 | `docs/verification/chat-execution-task-flow/batch-success.png` | 历史 | 链接 | — | 历史复核 |
| 14 | `docs/verification/chat-execution-task-flow/before-320.png` | 历史 | 链接 | — | 历史复核 |
| 15 | `docs/verification/chat-execution-task-flow/before-760.png` | 历史 | 链接 | — | 历史复核／同 11 |
| 16 | `docs/verification/chat-execution-task-flow/cc-digits.png` | 历史 | 链接 | — | 历史复核 |
| 17 | `docs/verification/chat-execution-task-flow/cc-held.png` | 历史 | 链接 | — | 历史复核 |
| 18 | `docs/verification/chat-execution-task-flow/cc-wait.png` | 历史 | 链接 | — | 历史复核 |
| 19 | `docs/verification/chat-execution-task-flow/contrast-fixed.png` | 历史 | 链接 | — | 历史复核 |
| 20 | `docs/verification/chat-execution-task-flow/contrast.png` | 历史 | 链接 | — | 历史复核 |
| 21 | `docs/verification/chat-execution-task-flow/extension-320.png` | 历史 | 链接 | — | 历史复核 |
| 22 | `docs/verification/chat-execution-task-flow/extension-760.png` | 历史 | 链接 | — | 历史复核 |
| 23 | `docs/verification/chat-execution-task-flow/history-code.png` | 历史 | 链接 | — | 历史复核 |
| 24 | `docs/verification/chat-execution-task-flow/history-detail.png` | 历史 | 链接 | — | 历史复核 |
| 25 | `docs/verification/chat-execution-task-flow/process-final.png` | 历史 | 链接 | — | 历史复核 |
| 26 | `docs/verification/chat-execution-task-flow/process-open.png` | 历史 | 链接 | — | 历史复核 |
| 27 | `docs/verification/chat-execution-task-flow/scoped.png` | 历史 | 链接 | — | 历史复核 |
| 28 | `docs/verification/chat-execution-task-flow-fixes/z09-auto-320.png` | 历史 | 链接 | — | 历史复核 |
| 29 | `docs/verification/chat-execution-task-flow-fixes/z09-auto-760.png` | 历史 | 链接 | — | 历史复核 |
| 30 | `docs/verification/chat-execution-task-flow-fixes/z09-gap-320.png` | 历史 | 链接 | — | 历史复核 |
| 31 | `docs/verification/chat-execution-task-flow-fixes/z09-gap-760.png` | 历史 | 链接 | — | 历史复核 |
| 32 | `docs/verification/chat-execution-task-flow-fixes/z09-reconnect-320.png` | 历史 | 链接 | — | 历史复核 |
| 33 | `docs/verification/chat-execution-task-flow-fixes/z09-reconnect-760.png` | 历史 | 链接 | — | 历史复核 |
| 34 | `docs/verification/chat-execution-task-flow-fixes/z10-desktop-cleared.png` | 历史 | 链接 | — | 历史复核 |
| 35 | `docs/verification/chat-execution-task-flow-fixes/z10-desktop-todo.png` | 历史 | 链接 | — | 历史复核 |
| 36 | `docs/verification/chat-execution-task-flow-fixes/z10-todos-320-dark-de.png` | 历史 | 链接 | — | 历史复核 |
| 37 | `docs/verification/chat-execution-task-flow-fixes/z10-todos-320-light-de.png` | 历史 | 链接 | — | 历史复核 |
| 38 | `docs/verification/chat-execution-task-flow-fixes/z10-todos-760-dark-zh-cn.png` | 历史 | 链接 | — | 历史复核 |
| 39 | `docs/verification/chat-execution-task-flow-fixes/z10-todos-760-light-zh-cn.png` | 历史 | 链接 | — | 历史复核 |
| 40 | `docs/verification/chat-execution-task-flow-fixes/z10-todos-contrast.png` | 历史 | 链接 | — | 历史复核 |
| 41 | `docs/verification/chat-execution-task-flow-followup/z12-cancel-recovery.png` | 历史 | 链接 | — | 历史复核 |
| 42 | `docs/verification/chat-execution-task-flow-followup/z12-reread-320.png` | 历史 | 链接 | — | 历史复核 |
| 43 | `docs/verification/chat-execution-task-flow-followup/z12-reread-760.png` | 历史 | 链接 | — | 历史复核 |
| 44 | `docs/verification/chat-execution-task-flow-followup/z12-successor.png` | 历史 | 链接 | — | 历史复核 |
| 45 | `docs/verification/chat-execution-task-flow-followup/z13-batch-long.png` | 历史 | 链接 | — | 历史复核 |
| 46 | `docs/verification/chat-execution-task-flow-followup/z13-same-revision.png` | 历史 | 链接 | 语境 | 历史复核 |
| 47 | `docs/verification/chat-execution-task-flow-followup/z13-successor.png` | 历史 | 链接 | — | 历史复核 |
| 48 | `docs/verification/chat-execution-task-flow-followup/z13-todo-log.png` | 历史 | 链接 | — | 历史复核 |
| 49 | `docs/verification/chat-execution-task-flow-followup/z13-todos-320-light-de.png` | 历史 | 链接 | — | 历史复核 |
| 50 | `docs/verification/chat-execution-task-flow-followup/z13-todos-760-dark-zh-cn.png` | 历史 | 链接 | — | 历史复核 |
| 51 | `docs/verification/chat-execution-task-flow-followup/z13-todos-contrast.png` | 历史 | 链接 | — | 历史复核 |
| 52 | `docs/verification/chat-execution-task-flow-followup/z13-verified-gap.png` | 历史 | 链接 | — | 历史复核 |
| 53 | `docs/verification/chat-execution-task-flow-prepack/cancel-recovery.png` | 历史 | 文件名 | — | 历史复核／同 41 |
| 54 | `docs/verification/chat-execution-task-flow-prepack/failed.png` | 历史 | 文件名 | — | 历史复核 |
| 55 | `docs/verification/chat-execution-task-flow-prepack/narrow.png` | 历史 | 文件名 | — | 历史复核 |
| 56 | `docs/verification/chat-execution-task-flow-prepack/reread-320.png` | 历史 | 文件名 | — | 历史复核 |
| 57 | `docs/verification/chat-execution-task-flow-prepack/reread-760.png` | 历史 | 文件名 | — | 历史复核 |
| 58 | `docs/verification/chat-execution-task-flow-prepack/review-recovered.png` | 历史 | 链接 | — | 历史复核 |
| 59 | `docs/verification/chat-execution-task-flow-prepack/runtime-retry.png` | 历史 | 链接 | — | 历史复核 |
| 60 | `docs/verification/chat-execution-task-flow-prepack/successor.png` | 历史 | 文件名 | — | 历史复核／同 44 |
| 61 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-batch-long.png` | 历史 | 链接 | — | 历史复核 |
| 62 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-middle-cleared.png` | 历史 | 链接 | — | 历史复核 |
| 63 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-successor-paused.png` | 历史 | 链接 | — | 历史复核 |
| 64 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-successor-review.png` | 历史 | 链接 | — | 历史复核 |
| 65 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-todo-log.png` | 历史 | 链接 | — | 历史复核／同 48 |
| 66 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-todos-320-dark-de.png` | 历史 | 链接 | — | 历史复核 |
| 67 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-todos-760-light-zh-cn.png` | 历史 | 链接 | — | 历史复核 |
| 68 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-todos-contrast.png` | 历史 | 链接 | — | 历史复核 |
| 69 | `docs/verification/chat-execution-task-flow-prepack/z16-chromium-verified-gap.png` | 历史 | 链接 | 语境 | 历史复核 |
| 70 | `docs/verification/chat-execution-task-flow-prepack/z16-webkit-middle-cleared.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 71 | `docs/verification/chat-execution-task-flow-prepack/z16-webkit-successor-paused.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 72 | `docs/verification/chat-execution-task-flow-prepack/z16-webkit-successor-review.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 73 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-contrast.png` | 历史 | 链接 | — | 历史复核 |
| 74 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f45-confirmed.png` | 历史 | 链接 | — | 历史复核 |
| 75 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f45-pending.png` | 历史 | 链接 | — | 历史复核 |
| 76 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f47.png` | 历史 | 链接 | — | 历史复核 |
| 77 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f48.png` | 历史 | 链接 | — | 历史复核 |
| 78 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f49.png` | 历史 | 链接 | — | 历史复核 |
| 79 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f50.png` | 历史 | 链接 | — | 历史复核 |
| 80 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f51-stable.png` | 历史 | 链接 | — | 历史复核 |
| 81 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f51.png` | 历史 | 链接 | — | 历史复核 |
| 82 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f52-stable.png` | 历史 | 链接 | — | 历史复核 |
| 83 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-f52.png` | 历史 | 链接 | — | 历史复核 |
| 84 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-gate.png` | 历史 | 链接 | — | 历史复核 |
| 85 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-leading-double.png` | 历史 | 链接 | — | 历史复核 |
| 86 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-leading-remount.png` | 历史 | 链接 | 语境 | 历史复核 |
| 87 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-leading-single.png` | 历史 | 链接 | 语境 | 历史复核 |
| 88 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-lease.png` | 历史 | 链接 | — | 历史复核 |
| 89 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-paused-de.png` | 历史 | 链接 | — | 历史复核 |
| 90 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-proof-recovered.png` | 历史 | 链接 | — | 历史复核 |
| 91 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-proof-reference.png` | 历史 | 链接 | — | 历史复核 |
| 92 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-proof-reload.png` | 历史 | 链接 | 语境 | 历史复核 |
| 93 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-proof-wrong.png` | 历史 | 链接 | 语境 | 历史复核 |
| 94 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-review-de.png` | 历史 | 链接 | — | 历史复核 |
| 95 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-review-zh.png` | 历史 | 链接 | — | 历史复核 |
| 96 | `docs/verification/chat-execution-task-flow-prepack-consistency/chromium-summary.png` | 历史 | 链接 | — | 历史复核 |
| 97 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f45-confirmed.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 98 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f45-pending.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 99 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f47.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 100 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f48.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 101 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f49.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 102 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f50.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 103 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f51-stable.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 104 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f51.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 105 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f52-stable.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 106 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-f52.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 107 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-gate.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 108 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-leading-double.png` | 历史 | 链接 | — | 历史复核 |
| 109 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-leading-remount.png` | 历史 | 链接 | — | 历史复核 |
| 110 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-leading-single.png` | 历史 | 链接 | — | 历史复核 |
| 111 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-lease.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 112 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-paused-de.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 113 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-proof-recovered.png` | 历史 | 链接 | — | 历史复核 |
| 114 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-proof-reference.png` | 历史 | 链接 | — | 历史复核 |
| 115 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-proof-reload.png` | 历史 | 链接 | — | 历史复核 |
| 116 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-proof-wrong.png` | 历史 | 链接 | — | 历史复核 |
| 117 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-review-de.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 118 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-review-zh.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 119 | `docs/verification/chat-execution-task-flow-prepack-consistency/webkit-summary.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 120 | `docs/verification/chat-execution-task-flow-prepack-recovery/z17-chromium-summary.png` | 历史 | 链接 | — | 历史复核 |
| 121 | `docs/verification/chat-execution-task-flow-prepack-recovery/z17-webkit-summary.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 122 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-checkpointSync.png` | 历史 | 链接 | — | 历史复核 |
| 123 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-de-light.png` | 历史 | 链接 | — | 历史复核 |
| 124 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-gate.png` | 历史 | 链接 | — | 历史复核 |
| 125 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-release-cancel.png` | 历史 | 链接 | — | 历史复核 |
| 126 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-release-stop.png` | 历史 | 链接 | — | 历史复核 |
| 127 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-chromium-reviewSync.png` | 历史 | 链接 | — | 历史复核 |
| 128 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-checkpointSync.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 129 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-de-light.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 130 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-gate.png` | 历史 | 链接 | 元数据 | 历史复核／同 107 |
| 131 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-release-cancel.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 132 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-release-stop.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 133 | `docs/verification/chat-execution-task-flow-prepack-recovery/z18-webkit-reviewSync.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 134 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-before-chromium-live-only.png` | 历史 | 链接 | — | 历史复核 |
| 135 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-batch-long.png` | 历史 | 链接 | — | 历史复核 |
| 136 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-de-paused.png` | 历史 | 链接 | — | 历史复核 |
| 137 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-de-review.png` | 历史 | 链接 | — | 历史复核 |
| 138 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-live-only.png` | 历史 | 链接 | — | 历史复核 |
| 139 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-tail-cleared.png` | 历史 | 链接 | — | 历史复核 |
| 140 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-third.png` | 历史 | 链接 | — | 历史复核 |
| 141 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-todos-contrast.png` | 历史 | 链接 | — | 历史复核 |
| 142 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-chromium-zh-cn-review.png` | 历史 | 链接 | — | 历史复核 |
| 143 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-de-paused.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 144 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-de-review.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 145 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-live-only.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 146 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-tail-cleared.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 147 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-third.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 148 | `docs/verification/chat-execution-task-flow-prepack-recovery/z19-webkit-zh-cn-review.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 149 | `docs/verification/chat-shortcuts/compact.png` | 历史 | 链接 | — | 历史复核 |
| 150 | `docs/verification/chat-shortcuts/empty.png` | 历史 | 链接 | — | 历史复核 |
| 151 | `docs/verification/chat-shortcuts/flow.png` | 历史 | 链接 | — | 历史复核 |
| 152 | `docs/verification/chat-shortcuts/resume.png` | 历史 | 链接 | — | 历史复核 |
| 153 | `docs/verification/chat-shortcuts/usage.png` | 历史 | 链接 | — | 历史复核 |
| 154 | `docs/verification/conversations/buttons.png` | 历史 | 链接 | — | 历史复核 |
| 155 | `docs/verification/conversations/desktop.png` | 历史 | 链接 | — | 历史复核 |
| 156 | `docs/verification/conversations/narrow.png` | 历史 | 链接 | — | 历史复核 |
| 157 | `docs/verification/credential-vault/cloud.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 158 | `docs/verification/credential-vault/image.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 159 | `docs/verification/credential-vault/locked.png` | 历史 | 链接 | 语境 | 历史复核 |
| 160 | `docs/verification/credential-vault/recovery.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 161 | `docs/verification/credential-vault/refill.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 162 | `docs/verification/dropdown/language-open.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 163 | `docs/verification/dropdown/menu.png` | 历史 | 链接 | — | 历史复核 |
| 164 | `docs/verification/dropdown/models-open.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 165 | `docs/verification/dropdown/opens-up.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 166 | `docs/verification/dropdown/region-open.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 167 | `docs/verification/first-launch/fresh-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 168 | `docs/verification/first-launch/legacy.png` | 历史 | 链接 | 语境 | 历史复核 |
| 169 | `docs/verification/first-launch/mac-fresh.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 170 | `docs/verification/first-launch/mode.png` | 历史 | 链接 | 语境 | 历史复核 |
| 171 | `docs/verification/first-launch/narrow.png` | 历史 | 链接 | 路径 | 历史复核 |
| 172 | `docs/verification/image-cloud/editor.png` | 历史 | 链接 | 语境 | 历史复核 |
| 173 | `docs/verification/image-cloud/global.png` | 历史 | 链接 | — | 历史复核 |
| 174 | `docs/verification/image-cloud/narrow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 175 | `docs/verification/image-tools/access-de.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 176 | `docs/verification/image-tools/access-narrow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 177 | `docs/verification/image-tools/access.png` | 历史 | 链接 | 语境 | 历史复核 |
| 178 | `docs/verification/image-tools/custom.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 179 | `docs/verification/image-tools/delivered-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 180 | `docs/verification/image-tools/delivered.png` | 历史 | 链接 | — | 历史复核 |
| 181 | `docs/verification/image-tools/delivery-failed.png` | 历史 | 链接 | — | 历史复核 |
| 182 | `docs/verification/image-tools/delivery-history.png` | 历史 | 链接 | — | 历史复核 |
| 183 | `docs/verification/image-tools/inline-generated-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 184 | `docs/verification/image-tools/inline-generated.png` | 历史 | 无直接引用 | — | 待判归属 |
| 185 | `docs/verification/image-tools/inline-read-large.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 186 | `docs/verification/image-tools/inline-read-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 187 | `docs/verification/image-tools/inline-read.png` | 历史 | 链接 | — | 历史复核 |
| 188 | `docs/verification/image-tools/narrow.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 189 | `docs/verification/image-tools/provider.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 190 | `docs/verification/image-tools/result.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 191 | `docs/verification/launch-fix/configured.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 192 | `docs/verification/launch-fix/fresh.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 193 | `docs/verification/launch-fix/repair.png` | 历史 | 链接 | 元数据 | 历史复核／同 192 |
| 194 | `docs/verification/launch-fix/startup-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 195 | `docs/verification/launch-fix/startup.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 196 | `docs/verification/m0-1-macos.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 197 | `docs/verification/m0-3-first.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 198 | `docs/verification/m0-3-second.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 199 | `docs/verification/m0-3-stopped.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 200 | `docs/verification/m0-5-initial.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 201 | `docs/verification/m1-1-tauri-320.png` | 历史 | 链接 | — | 历史复核 |
| 202 | `docs/verification/m1-1-vscode-320.png` | 历史 | 链接 | — | 历史复核 |
| 203 | `docs/verification/m1-1-vscode-760.png` | 历史 | 链接 | — | 历史复核 |
| 204 | `docs/verification/m1-2-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 205 | `docs/verification/m1-2-restored.png` | 历史 | 链接 | — | 历史复核 |
| 206 | `docs/verification/m1-2-settings.png` | 历史 | 链接 | — | 历史复核 |
| 207 | `docs/verification/m1-2-wide.png` | 历史 | 链接 | — | 历史复核 |
| 208 | `docs/verification/m1-4-folded.png` | 历史 | 链接 | — | 历史复核 |
| 209 | `docs/verification/m1-4-macos.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 210 | `docs/verification/m1-4-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 211 | `docs/verification/m1-4-projects.png` | 历史 | 链接 | — | 历史复核 |
| 212 | `docs/verification/m1-4-welcome.png` | 历史 | 链接 | — | 历史复核 |
| 213 | `docs/verification/m1-5-narrow.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 214 | `docs/verification/m1-5-stream.png` | 历史 | 链接 | — | 历史复核 |
| 215 | `docs/verification/m1-5-wide.png` | 历史 | 链接 | 语境 | 历史复核 |
| 216 | `docs/verification/m1-6-empty.png` | 历史 | 链接 | 语境 | 历史复核 |
| 217 | `docs/verification/m1-6-general.png` | 历史 | 链接 | 语境 | 历史复核 |
| 218 | `docs/verification/m1-6-inward.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 219 | `docs/verification/m1-6-menu.png` | 历史 | 链接 | — | 历史复核 |
| 220 | `docs/verification/m1-6-narrow-provider.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 221 | `docs/verification/m1-6-providers.png` | 历史 | 链接 | 语境 | 历史复核 |
| 222 | `docs/verification/m1-7-de-320-dark.png` | 历史 | 链接 | 标识+元数据 | 历史复核 |
| 223 | `docs/verification/m1-7-de-320-light.png` | 历史 | 链接 | 标识 | 历史复核 |
| 224 | `docs/verification/m1-7-de-320-provider.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 225 | `docs/verification/m1-7-de-760-dark.png` | 历史 | 链接 | 标识+元数据 | 历史复核 |
| 226 | `docs/verification/m1-7-de-760-light.png` | 历史 | 链接 | 标识 | 历史复核 |
| 227 | `docs/verification/m1-7-de-760-provider.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 228 | `docs/verification/m1-7-fr-320-dark.png` | 历史 | 链接 | 标识+元数据 | 历史复核 |
| 229 | `docs/verification/m1-7-fr-320-light.png` | 历史 | 链接 | 标识 | 历史复核 |
| 230 | `docs/verification/m1-7-fr-320-provider.png` | 历史 | 链接 | — | 历史复核 |
| 231 | `docs/verification/m1-7-fr-760-dark.png` | 历史 | 链接 | 标识+元数据 | 历史复核 |
| 232 | `docs/verification/m1-7-fr-760-light.png` | 历史 | 链接 | 标识 | 历史复核 |
| 233 | `docs/verification/m1-7-fr-760-provider.png` | 历史 | 链接 | — | 历史复核 |
| 234 | `docs/verification/m2-1-failure.png` | 历史 | 链接 | — | 历史复核 |
| 235 | `docs/verification/m2-1-general.png` | 历史 | 链接 | — | 历史复核 |
| 236 | `docs/verification/m2-1-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 237 | `docs/verification/m2-1-providers.png` | 历史 | 链接 | — | 历史复核 |
| 238 | `docs/verification/m2-2-uncertain.png` | 历史 | 链接 | — | 历史复核 |
| 239 | `docs/verification/m2-3-archive.png` | 历史 | 链接 | — | 历史复核 |
| 240 | `docs/verification/m2-3-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 241 | `docs/verification/m2-4-failed.png` | 历史 | 链接 | — | 历史复核 |
| 242 | `docs/verification/m2-4-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 243 | `docs/verification/m2-5-archive.png` | 历史 | 链接 | — | 历史复核 |
| 244 | `docs/verification/m2-5-menu.png` | 历史 | 链接 | — | 历史复核 |
| 245 | `docs/verification/m2-5-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 246 | `docs/verification/m2-6-confirm.png` | 历史 | 链接 | 语境 | 历史复核 |
| 247 | `docs/verification/m2-6-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 248 | `docs/verification/m2-6-review.png` | 历史 | 链接 | — | 历史复核 |
| 249 | `docs/verification/m2-6-window.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 250 | `docs/verification/m3-1-import.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 251 | `docs/verification/m3-1-installed.png` | 历史 | 链接 | 路径 | 历史复核 |
| 252 | `docs/verification/m3-1-mode.png` | 历史 | 链接 | 语境 | 历史复核 |
| 253 | `docs/verification/m3-1-narrow.png` | 历史 | 链接 | 路径 | 历史复核 |
| 254 | `docs/verification/m3-1-offline.png` | 历史 | 链接 | — | 历史复核 |
| 255 | `docs/verification/m3-2-details.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 256 | `docs/verification/m3-2-form.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 257 | `docs/verification/m3-2-import.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 258 | `docs/verification/m3-2-narrow.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 259 | `docs/verification/m3-2-picker.png` | 历史 | 链接 | — | 历史复核 |
| 260 | `docs/verification/m3-3-access.png` | 历史 | 链接 | 语境 | 历史复核 |
| 261 | `docs/verification/m3-3-disabled.png` | 历史 | 链接 | — | 历史复核 |
| 262 | `docs/verification/m3-3-main.png` | 历史 | 链接 | — | 历史复核 |
| 263 | `docs/verification/m3-3-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 264 | `docs/verification/m3-3-parallel.png` | 历史 | 链接 | — | 历史复核 |
| 265 | `docs/verification/m3-3-picker.png` | 历史 | 链接 | — | 历史复核 |
| 266 | `docs/verification/m3-4-permission.png` | 历史 | 链接 | 语境 | 历史复核 |
| 267 | `docs/verification/m3-4-question.png` | 历史 | 链接 | — | 历史复核 |
| 268 | `docs/verification/m3-4-stream.png` | 历史 | 链接 | — | 历史复核 |
| 269 | `docs/verification/m3-4-unknown.png` | 历史 | 链接 | — | 历史复核 |
| 270 | `docs/verification/m3-5-edit.png` | 历史 | 链接 | — | 历史复核 |
| 271 | `docs/verification/m3-5-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 272 | `docs/verification/m3-5-review.png` | 历史 | 链接 | — | 历史复核 |
| 273 | `docs/verification/m3-6-command.png` | 历史 | 链接 | — | 历史复核 |
| 274 | `docs/verification/m3-7-damage.png` | 历史 | 链接 | 语境 | 历史复核 |
| 275 | `docs/verification/m3-7-history.png` | 历史 | 链接 | 语境 | 历史复核 |
| 276 | `docs/verification/m3-7-narrow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 277 | `docs/verification/m3-8-allow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 278 | `docs/verification/m3-8-cancel.png` | 历史 | 链接 | 语境 | 历史复核 |
| 279 | `docs/verification/m3-8-mixed.png` | 历史 | 链接 | — | 历史复核 |
| 280 | `docs/verification/m4-1-approval.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 281 | `docs/verification/m4-1-install.png` | 历史 | 链接 | — | 历史复核 |
| 282 | `docs/verification/m4-1-picker.png` | 历史 | 链接 | — | 历史复核 |
| 283 | `docs/verification/m4-2-flow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 284 | `docs/verification/m4-2-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 285 | `docs/verification/m4-2-preview.png` | 历史 | 链接 | 语境 | 历史复核 |
| 286 | `docs/verification/m4-3-conflict.png` | 历史 | 链接 | — | 历史复核 |
| 287 | `docs/verification/m4-3-diff.png` | 历史 | 链接 | 语境 | 历史复核 |
| 288 | `docs/verification/m4-3-files.png` | 历史 | 链接 | 语境 | 历史复核 |
| 289 | `docs/verification/m4-3-observed.png` | 历史 | 链接 | 语境 | 历史复核 |
| 290 | `docs/verification/m4-4-entry.png` | 历史 | 链接 | 语境 | 历史复核 |
| 291 | `docs/verification/m4-4-missing.png` | 历史 | 链接 | — | 历史复核 |
| 292 | `docs/verification/m4-4-observer.png` | 历史 | 链接 | — | 历史复核 |
| 293 | `docs/verification/m4-5/chromium-before-desktop.png` | 历史 | 链接 | — | 历史复核 |
| 294 | `docs/verification/m4-5/chromium-before-phone.png` | 历史 | 链接 | — | 历史复核 |
| 295 | `docs/verification/m4-5/chromium-compact-desktop.png` | 历史 | 链接 | — | 历史复核／同 293 |
| 296 | `docs/verification/m4-5/chromium-compact-phone.png` | 历史 | 链接 | — | 历史复核 |
| 297 | `docs/verification/m4-5/chromium-drawer-desktop.png` | 历史 | 链接 | — | 历史复核／同 293 |
| 298 | `docs/verification/m4-5/chromium-drawer-phone.png` | 历史 | 链接 | — | 历史复核 |
| 299 | `docs/verification/m4-5/chromium-narrow.png` | 历史 | 链接 | — | 历史复核 |
| 300 | `docs/verification/m4-5/chromium-unavailable.png` | 历史 | 链接 | — | 历史复核 |
| 301 | `docs/verification/m4-5/webkit-before-desktop.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 302 | `docs/verification/m4-5/webkit-before-phone.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 303 | `docs/verification/m4-5/webkit-compact-desktop.png` | 历史 | 链接 | 元数据 | 历史复核／同 301 |
| 304 | `docs/verification/m4-5/webkit-compact-phone.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 305 | `docs/verification/m4-5/webkit-drawer-desktop.png` | 历史 | 链接 | 元数据 | 历史复核／同 301 |
| 306 | `docs/verification/m4-5/webkit-drawer-phone.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 307 | `docs/verification/m4-5/webkit-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 308 | `docs/verification/m4-5/webkit-unavailable.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 309 | `docs/verification/m5-1/email.png` | 历史 | 链接 | 标识 | 历史复核 |
| 310 | `docs/verification/m5-1/narrow.png` | 历史 | 链接 | 标识+语境+元数据 | 历史复核 |
| 311 | `docs/verification/m5-1/offline.png` | 历史 | 链接 | 标识+语境 | 历史复核 |
| 312 | `docs/verification/m5-1/reference.png` | 历史 | 链接 | — | 历史复核 |
| 313 | `docs/verification/m5-1/settings.png` | 历史 | 链接 | 语境 | 历史复核 |
| 314 | `docs/verification/m5-2/occupied.png` | 历史 | 链接 | 标识+语境+元数据 | 历史复核 |
| 315 | `docs/verification/m5-2/reference.png` | 历史 | 链接 | 标识+语境+元数据 | 历史复核 |
| 316 | `docs/verification/m6-2/chromium-details.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 317 | `docs/verification/m6-2/chromium-email.png` | 历史 | 链接 | 标识 | 历史复核／同 309 |
| 318 | `docs/verification/m6-2/chromium-fr-760-light.png` | 历史 | 链接 | 标识 | 历史复核 |
| 319 | `docs/verification/m6-2/chromium-history.png` | 历史 | 链接 | 语境 | 历史复核 |
| 320 | `docs/verification/m6-2/chromium-offline.png` | 历史 | 链接 | 标识+语境 | 历史复核／同 311 |
| 321 | `docs/verification/m6-2/chromium-read-only.png` | 历史 | 链接 | — | 历史复核 |
| 322 | `docs/verification/m6-2/chromium-receipt.png` | 历史 | 链接 | — | 历史复核 |
| 323 | `docs/verification/m6-2/chromium-same-name.png` | 历史 | 链接 | 语境 | 历史复核 |
| 324 | `docs/verification/m6-2/chromium-wide.png` | 历史 | 链接 | 语境 | 历史复核 |
| 325 | `docs/verification/m6-2/mac-project.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 326 | `docs/verification/m6-2/mac-restored.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 327 | `docs/verification/m6-2/webkit-chosen.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 328 | `docs/verification/m6-2/webkit-de-320-dark.png` | 历史 | 链接 | 标识+元数据 | 历史复核 |
| 329 | `docs/verification/m6-2/webkit-inward.png` | 历史 | 链接 | 元数据 | 历史复核／同 218 |
| 330 | `docs/verification/m6-2/webkit-narrow.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 331 | `docs/verification/m6-2/webkit-parallel.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 332 | `docs/verification/m6-3/archive-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 333 | `docs/verification/m6-3/archive.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 334 | `docs/verification/m6-3/data.png` | 历史 | 链接 | — | 历史复核 |
| 335 | `docs/verification/m6-3/keys.png` | 历史 | 链接 | — | 历史复核 |
| 336 | `docs/verification/m6-3/mac-settings.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 337 | `docs/verification/m6-3/narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 338 | `docs/verification/m6-3/reference.png` | 历史 | 链接 | 语境 | 历史复核 |
| 339 | `docs/verification/m6-4/cancelled.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 340 | `docs/verification/m6-4/downloading.png` | 历史 | 链接 | — | 历史复核 |
| 341 | `docs/verification/m6-4/install.png` | 历史 | 链接 | — | 历史复核 |
| 342 | `docs/verification/m6-4/mac-setup.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 343 | `docs/verification/m6-4/offline.png` | 历史 | 链接 | — | 历史复核 |
| 344 | `docs/verification/m6-5/about.png` | 历史 | 链接 | — | 历史复核 |
| 345 | `docs/verification/m6-5/mac-about.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 346 | `docs/verification/m6-5/narrow.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 347 | `docs/verification/m6-5/preview.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 348 | `docs/verification/m6-5/reference.png` | 历史 | 链接 | 语境 | 历史复核／同 338 |
| 349 | `docs/verification/m6-6/about.png` | 历史 | 链接 | — | 历史复核 |
| 350 | `docs/verification/m6-6/reference.png` | 历史 | 链接 | 语境 | 历史复核／同 338 |
| 351 | `docs/verification/m6-6/unsigned-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 352 | `docs/verification/model-fetch/editor.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 353 | `docs/verification/model-fetch/picker-failed.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 354 | `docs/verification/model-fetch/picker-narrow.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 355 | `docs/verification/model-fetch/picker.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 356 | `docs/verification/model-settings/cache.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 357 | `docs/verification/model-settings/connection-test-menu.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 358 | `docs/verification/model-settings/connection-test-narrow.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 359 | `docs/verification/model-settings/connection-test-single.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 360 | `docs/verification/model-settings/connection-test.png` | 历史 | 链接 | 路径+语境 | 历史复核 |
| 361 | `docs/verification/model-settings/editor-narrow.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 362 | `docs/verification/model-settings/editor.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 363 | `docs/verification/model-settings/models-narrow.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 364 | `docs/verification/model-settings/models.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 365 | `docs/verification/private-tools/mac-fresh.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 366 | `docs/verification/private-tools/mac-repair.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 367 | `docs/verification/private-tools/mode.png` | 历史 | 链接 | — | 历史复核 |
| 368 | `docs/verification/private-tools/narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 369 | `docs/verification/private-tools/ready.png` | 历史 | 链接 | — | 历史复核 |
| 370 | `docs/verification/private-tools/required.png` | 历史 | 链接 | — | 历史复核 |
| 371 | `docs/verification/project-evaluation-implementation/z26-after.png` | 本轮 | 链接 | — | 本轮复测 |
| 372 | `docs/verification/project-evaluation-implementation/z26-before.png` | 本轮 | 链接 | — | 本轮复测 |
| 373 | `docs/verification/project-evaluation-implementation/z26-read-de.png` | 本轮 | 链接 | — | 本轮复测 |
| 374 | `docs/verification/project-evaluation-implementation/z26-read-zh.png` | 本轮 | 链接 | — | 本轮复测 |
| 375 | `docs/verification/project-evaluation-implementation/z28-markdown-after.png` | 本轮 | 链接 | — | 本轮复测 |
| 376 | `docs/verification/project-evaluation-implementation/z28-markdown-before.png` | 本轮 | 链接 | — | 本轮复测／同 375 |
| 377 | `docs/verification/project-evaluation-implementation/z28-markdown-wide.png` | 本轮 | 链接 | — | 本轮复测 |
| 378 | `docs/verification/project-evaluation-implementation/z34-de-after.png` | 本轮 | 链接 | — | 本轮复测 |
| 379 | `docs/verification/project-evaluation-implementation/z34-de-before.png` | 本轮 | 链接 | — | 本轮复测 |
| 380 | `docs/verification/project-evaluation-implementation/z34-fr-wide.png` | 本轮 | 链接 | — | 本轮复测 |
| 381 | `docs/verification/project-evaluation-implementation/z35-reading-after.png` | 本轮 | 链接 | — | 本轮复测 |
| 382 | `docs/verification/project-evaluation-implementation/z35-reading-before.png` | 本轮 | 链接 | — | 本轮复测 |
| 383 | `docs/verification/project-sidebar/filter.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 384 | `docs/verification/project-sidebar/light.png` | 历史 | 链接 | 语境 | 历史复核 |
| 385 | `docs/verification/project-sidebar/narrow-filter.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 386 | `docs/verification/project-sidebar/narrow.png` | 历史 | 链接 | — | 历史复核 |
| 387 | `docs/verification/project-sidebar/sidebar.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 388 | `docs/verification/provider-entry/manual-settings.png` | 历史 | 链接 | 语境 | 历史复核 |
| 389 | `docs/verification/provider-entry/manual-setup.png` | 历史 | 链接 | — | 历史复核 |
| 390 | `docs/verification/provider-entry/narrow-3.png` | 历史 | 链接 | — | 历史复核 |
| 391 | `docs/verification/queue-batch/batch-editor.png` | 历史 | 链接 | — | 历史复核 |
| 392 | `docs/verification/queue-batch/batch-failed.png` | 历史 | 链接 | — | 历史复核 |
| 393 | `docs/verification/queue-batch/batch-long.png` | 历史 | 链接 | — | 历史复核 |
| 394 | `docs/verification/queue-batch/batch-success.png` | 历史 | 链接 | — | 历史复核 |
| 395 | `docs/verification/relay-write/failed.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 396 | `docs/verification/relay-write/restored.png` | 历史 | 链接 | — | 历史复核 |
| 397 | `docs/verification/reply-usage/background.png` | 历史 | 链接 | — | 历史复核 |
| 398 | `docs/verification/reply-usage/live.png` | 历史 | 链接 | — | 历史复核 |
| 399 | `docs/verification/reply-usage/restored.png` | 历史 | 链接 | — | 历史复核 |
| 400 | `docs/verification/runtime-tools/narrow.png` | 历史 | 链接 | 语境 | 历史复核 |
| 401 | `docs/verification/runtime-tools/updated.png` | 历史 | 链接 | 语境 | 历史复核 |
| 402 | `docs/verification/runtime-tools/versions.png` | 历史 | 链接 | 语境 | 历史复核 |
| 403 | `docs/verification/setup-progress/access-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 404 | `docs/verification/setup-progress/access.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 405 | `docs/verification/setup-progress/defaults.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 406 | `docs/verification/setup-progress/fresh.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 407 | `docs/verification/setup-progress/image.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 408 | `docs/verification/setup-progress/progress-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 409 | `docs/verification/setup-progress/progress.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 410 | `docs/verification/setup-wizard/defaults.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 411 | `docs/verification/setup-wizard/editor.png` | 历史 | 链接 | 路径+语境+元数据 | 历史复核 |
| 412 | `docs/verification/setup-wizard/fresh.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 413 | `docs/verification/setup-wizard/language.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 414 | `docs/verification/setup-wizard/narrow-1.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 415 | `docs/verification/setup-wizard/narrow-2.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 416 | `docs/verification/setup-wizard/narrow-3.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 417 | `docs/verification/setup-wizard/narrow-4.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 418 | `docs/verification/setup-wizard/new-reference.png` | 历史 | 链接 | 路径 | 历史复核 |
| 419 | `docs/verification/setup-wizard/providers.png` | 历史 | 链接 | 语境+元数据 | 历史复核 |
| 420 | `docs/verification/setup-wizard/repair.png` | 历史 | 链接 | 元数据 | 历史复核／同 192 |
| 421 | `docs/verification/setup-wizard/tools.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 422 | `docs/verification/startup-window.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 423 | `docs/verification/task-history/batch-detail.png` | 历史 | 链接 | — | 历史复核 |
| 424 | `docs/verification/task-history/history-code.png` | 历史 | 链接 | 语境 | 历史复核 |
| 425 | `docs/verification/task-history/history-detail.png` | 历史 | 链接 | — | 历史复核 |
| 426 | `docs/verification/task-history/history-list.png` | 历史 | 链接 | — | 历史复核 |
| 427 | `docs/verification/task-process/delivered.png` | 历史 | 链接 | — | 历史复核 |
| 428 | `docs/verification/task-process/direct-narrow.png` | 历史 | 链接 | 元数据 | 历史复核 |
| 429 | `docs/verification/task-process/process-final.png` | 历史 | 链接 | — | 历史复核 |
| 430 | `docs/verification/task-process/process-open.png` | 历史 | 链接 | — | 历史复核 |
