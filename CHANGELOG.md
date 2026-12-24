# Version notes

## 0.1.18 — 2026-12-24 — unreleased internal test build

- **MCP tools → Import** separates VS Code, Cursor and root `.mcp.json` into tabs. Search, Select results and Import only affect the active file. Switching tabs clears pending selections and search text; already imported names remain unavailable in other tabs.
- No upgrade steps are needed.

## 0.1.17 — 2026-12-24 — unreleased internal test build

- **MCP tools → Import** scans the open project’s `.vscode/mcp.json`, `.cursor/mcp.json` and `.mcp.json` on demand. Filter and select multiple services. Each chosen service starts for a test and is saved encrypted and enabled only on success. No existing label or source file is overwritten.
- No upgrade steps are needed. Only import trusted project configurations: selected programs run as the current user.

## 0.1.16 — 2026-12-24 — unreleased internal test build

- Playwright Core 1.61.1 ships with the app. Setup now requires its full Chromium build (Chrome for Testing 149.0.7827.55), capable of both visible and background browsing. It does not use system Chrome or install the separate Headless Shell.
- **Settings → Local tools → Test browser window** opens a temporary, isolated window for five seconds.
- Run **Download and install** in setup to provision the private browser. Its revision follows the app, independently of system WebView and CLI updates.

## 0.1.15 — 2026-12-23 — unreleased internal test build

- The output of an opened tool call is easier to read: JSON is indented in small fixed-width type, terminal output and files are shown as they are, and formatted text uses a smaller size.
- No upgrade steps are needed.

## 0.1.14 — 2026-12-23 — unreleased internal test build

- Tool calls in a reply can be opened to show what was asked and what came back: MCP arguments and results, commands and their output, file changes, searches and returned images. This also works for earlier replies while the session record of the area exists.
- The details are read from the private session files of the CLI when a row is opened. They are not copied into the chat history.
- Calls of different MCP tools are no longer grouped under one “Tool” heading.
- No upgrade steps are needed.

## 0.1.13 — 2026-12-23 — unreleased internal test build

- The dialog for adding or editing an MCP tool takes 80% of the window width. Its title, messages and buttons stay in place while the fields between them scroll.
- No upgrade steps are needed.

## 0.1.12 — 2026-12-23 — unreleased internal test build

- Adding the SSH tool no longer damages the private npm folder. Before, the next start stopped at **文件校验失败** (verification failed).
- If the private tools are damaged anyway, setup offers them for download again. Before, **重新检测** (check again) could only repeat the error.
- No upgrade steps are needed.

## 0.1.11 — 2026-12-23 — unreleased internal test build

- MCP tools are **switched on in chat**. No start option is needed any more. Enabled tools run without an approval dialog, including those that change data, so test them with test databases and hosts.
- Not checked yet: real services, paid models, sleep and wake in the packaged app, and Windows. No upgrade steps are needed.

## 0.1.10 — 2026-12-23 — unreleased internal test build

- MCP tool packages are now always downloaded from the npm registry, whichever source was chosen during setup, because mirrors can lack a package. The setup choice still applies to the CLI and Node.js. If npm cannot be reached, add `NPM_CONFIG_REGISTRY` to the `env` of the tool; the error message says so.
- [The **MCP 工具** list](docs/verification/mcp.md) names calls that were sent without a result, also after a restart, and asks whether they took effect. The number is shown on the button in the chat.
- A tool can be limited to the main or the parallel area, and copied to another open workspace after a test there.
- Prepared for use in chat, still **switched off**: results are marked as external data for the model, cards show when a call waits for a free place and explain in the app language why a call was not run, workflow history keeps the service and tool names, and image copies of ended sessions are removed.
- The project menu no longer closes itself right after opening with the keyboard.
- No upgrade steps are needed. MCP tools stay off in chat until they have been checked with real services in the packaged app.

## 0.1.9 — 2026-12-23 — unreleased internal test build

- [Any number of MCP tools can be enabled](docs/verification/mcp.md). If they are too many for one request, tools marked **常用** (common) in the tool details are offered directly and the assistant searches for the others.
- Prepared for use in chat, still **switched off**: PNG, JPEG and WebP results are passed on within fixed size limits, and workflows can use the tools. A workflow waits for the user if the result of a call is unknown.
- Quitting during a call no longer lets the assistant continue with another model request.
- No upgrade steps are needed. MCP tools stay off in chat until they have been checked with real services in the packaged app.

## 0.1.8 — 2026-12-23 — unreleased internal test build

- [MCP tools stay ready between calls](docs/verification/mcp.md): a service is started by its first call, reused by later calls of the same conversation and closed after 30 idle minutes. At most six local services run at once. Editing or switching off a tool, resetting the conversation, closing the project and quitting close it right away.
- The **MCP 工具** list shows which services are running, in which area, for how long they have been idle and how much memory they use, and can close them. If a call is running, it asks first, because the result would be unknown. Memory is measured on macOS only.
- Using MCP tools in chat is still **switched off**, so no service runs yet outside a test. No upgrade steps are needed.

## 0.1.7 — 2026-12-23 — unreleased internal test build

- [MCP tools in chat](docs/verification/mcp.md) are built and tested against simulated services, but **switched off**, so the app behaves as in 0.1.6 and no upgrade steps are needed. They stay off until they have been checked with real MySQL and SSH services in the packaged app.
- With the internal switch on, the assistant can call the enabled tools of the workspace without an approval dialog. A card in the chat shows the service, tool, arguments, read-only declaration, state and result. A call that was sent but not answered is marked **待核对** (check needed), stays marked after a restart, and is never repeated automatically.

## 0.1.6 — 2026-12-23 — unreleased internal test build

- [MCP tools per workspace](docs/verification/mcp.md): the **MCP 工具** panel now adds, tests, edits, switches and removes tools for the current workspace. It has templates for SSH, MySQL, SQL Server and Redis with an explanation of every field, and accepts `npx`, `node` and HTTP configurations as JSON. Saving starts the tool once and stops it again; a failed test saves nothing. Passwords are stored encrypted on this computer. **Tools cannot be used in chat yet.**
- The earlier panel for one temporary, read-only connection is removed. It kept no settings, so there is nothing to migrate.

## 0.1.5 — 2026-12-23 — unreleased internal test build

- [Groundwork for third-party MCP tools](docs/verification/mcp.md): starting local services with the private Node.js tools, connecting to remote ones, reading their tool lists, checking arguments and preparing results. Nothing uses it yet, so the app behaves as in 0.1.4 and no upgrade steps are needed. MCP tools are still not available in chat.

## 0.1.4 — 2026-12-23 — unreleased internal test build

- The bundled setup now installs Claude Code CLI 2.1.352 (previously 2.1.141). **Upgrade note:** if ZoneCode still uses the CLI from the original setup, it asks you to prepare the local environment again and downloads only the new CLI. The download is larger: about 157 MB from the mainland China mirror or 332 MB from the international source. Each file now has 10 minutes to finish instead of 5. Tools already updated through **Check for updates** stay selected.
- [Newer CLI versions](docs/verification/mcp.md): messages with image attachments no longer fail, the assistant's to-do list appears again, and the first and later requests of a chat share the same cacheable prefix.
- Tools with optional arguments keep them optional on Responses endpoints.
- Groundwork for third-party MCP tools: argument validation and a CLI behaviour test suite. MCP tools are not available in chat yet.

## 0.1.3 — 2026-12-22 — unreleased internal test build

- [Tool update prompt](docs/verification/runtime-tools.md): ZoneCode now checks for new CLI, Node.js and npx versions shortly after startup and every 24 hours, using the download region chosen during setup. When compatible versions are available, a prompt appears at the bottom of the right panel. Later hides it for those versions. **Network note:** this background request is new. It retrieves public version information only and sends no account or project content. Setup and the Local tools page both state this.
- **Local tools** has its own category in Settings instead of sitting at the end of General. It lists installed and available versions. Updates still start only when you click Check for updates.

## 0.1.2 — 2026-12-22 — unreleased internal test build

- [Assistant identity](docs/verification/m3-4.md): when asked about its identity, model or app version, the assistant is instructed to name the running ZoneCode build separately from the configured model ID and CLI. The version comes from the app build, not the conversation history.

## 0.1.1 — 2026-12-22 — unreleased internal test build

### Added

- [Workspace navigation](docs/verification/profile.md): restart in the last open project and area. Closed, archived and removed projects stay closed. Restoring the view does not resubmit tasks.
- [Conversation titles](docs/verification/conversations.md): the sidebar and top bar show the selected conversation with distinct main and parallel icons. Use the pencil to rename it, or clear the name to restore the default summary.
- [Message copy](docs/verification/reply-usage.md): copy your message below its bubble or the final response next to its cache hit rate, without copying usage counts.

### Fixed

- [Model identification](docs/verification/m3-4.md): ordinary and workflow requests identify ZoneCode and the configured model ID instead of relying on the CLI's default label. This does not verify the provider's underlying model.
- [Runtime verification](docs/verification/credential-vault.md) shares the credential vault unlock instead of requesting separate Keychain access. **Upgrade note:** older component receipts are not imported. You may need to prepare the local tools again. After updating tools in this version, do not use the old build with the same profile.

### Maintenance

- Record the first failing layout check without storing chat text. Check version consistency across the desktop build, both lockfiles and these notes before building.

## 0.1.0 — unreleased internal test build

**No publisher signature.** This entry describes candidate source, not a downloadable release or an upgrade recommendation. No store submission, notarization or public deployment has taken place as part of these checks.

### Local desktop

- [Submission recovery](docs/ARCHITECTURE.md#recovery): when a receipt is missing, check the original submission in the same area. Reviewing or removing a held task keeps the draft. Retrying the runtime does not resend the message.
- [Chat display](docs/verification/project-evaluation-implementation.md#z28): message text no longer initiates image downloads. Authorized previews and file actions stay scoped to the current view. [Language changes](docs/verification/project-evaluation-implementation.md#z34) preserve selections, and [returning to a long chat](docs/verification/project-evaluation-implementation.md#z35) restores the reading position instead of jumping to the bottom.
- [Area startup and exit](docs/verification/project-evaluation-implementation.md#z30): a slow restart leaves the other area usable. Quitting ends local image waits without retrying the requests. It does not establish that a provider cancelled them.

- [CLI tool discovery](docs/verification/default-cli-tools.md): normal and resumed chats now use the private CLI’s built-in tool set instead of a fixed list. Bash can run development commands with the selected permission mode. Full access runs as the current OS user; shell changes do not necessarily have undo records.

- [Creating project documents](docs/verification/relay-write.md): the CLI can now use Write for checked project text files. Tool rejections and upstream HTTP errors show distinct diagnostics instead of an empty local HTTP 400. Interrupted responses still require review and are never automatically resent.

- [Image storage](docs/verification/image-cloud.md) supports AWS S3, Tencent COS, Aliyun OSS and compatible S3 endpoints. Test and save a connection before opting in to URL delivery. The default remains inline images. Cloud deletion is not enabled.

- [Local tools](docs/verification/runtime-tools.md) shows installed versions and the browser engine when available. A single check installs compatible private tool updates without restarting active sessions. ZoneCode itself is still updated separately.

- [Reply usage](docs/verification/reply-usage.md) now stays with its original reply across area switches, background completion and history reloads. Older messages without saved counts remain unchanged.

- [Conversations](docs/verification/conversations.md): use the top-right history and compose buttons to switch or start a conversation. A conversation can be active in only one area of a project. Preview remains in Project tools.
- [Chat shortcuts](docs/verification/chat-shortcuts.md): CC task flow uses a draft and built-in planning and status tools. Click context usage for the configured window, threshold and manual compaction. Subagents is now a per-area switch, not a second chat.
- Image generation and edit results now appear as one saved user message when delivered to the original chat model. Switching conversations restores the same message and previews without sending it again. Old task files are not imported into the conversation.
- [Image generation](docs/verification/image-tools.md) can now retrieve signed HTTPS results from a public image host separate from the model API. Download failures no longer appear as unsupported output formats. No generation request is automatically replayed.
- The shared image connection editor supports local validation, output formats, task history and manual generation. With image tools enabled, **Full access** skips individual approvals for all six tools, including billable generation and editing that uploads source images. **Restricted access** retains approval prompts. Switching modes updates the existing CLI before the next turn and does not change the active request. Results return to the originating area.

- [Manage individual models](docs/verification/model-settings.md) inside a provider. Set a display name, a context length (default 1,000,000), an output cap, sampling, cache policy and reasoning conversion. Compatible Chat and Responses gateways can opt into explicit session-scoped caching. Refresh keeps existing changes and disabled models.
- The sidebar lists projects below a persistent search field. Filter names and paths locally, including archived matches. Open a folder from the right side of the Projects heading.
- Open a project without signing in. Work in two independently queued chat areas, pause pending work, review an uncertain result and reopen archived history without starting a CLI.
- First launch opens a full-window wizard. Choose the language and region, install all missing private tools with one confirmation, add an enabled provider with a model, then set workspace defaults. The app verifies Claude Code CLI, Node.js and npx in its private directory. System installations and previous skips do not count.
- New projects inherit chat, workflow, compaction and optional image models, reasoning effort, auto-compaction and full-access preferences. Each area keeps its own choices; edits update defaults for future projects without rewriting other areas. Saving settings does not contact the provider. Sending requests or testing a connection may incur charges.
- Start fresh when the [per-user `.zonecode` directory](README.md#global-data-directory) is missing. Startup no longer scans or copies previous desktop profiles, tools or native setup preferences. Existing `.zonecode` data stays in use.
- [Encrypted credentials](docs/verification/credential-vault.md): one system-protected master key now covers provider, image and cloud credentials per profile. Re-enter keys in existing connections after upgrading. No legacy secrets are read, imported or removed. Re-test and enable cloud connections before using them. This does not change remote login, temporary MCP tokens or component update verification.
- Choose from seven display languages. Configure shortcuts and reminders for task results, questions and approvals. Export session diagnostics without message text; clearing the log does not clear chat.
- Use **Settings → About** for local notes, a manual stable-version check and the project releases page. The app does not automatically install downloads.

### Backups and compatibility

**Settings → Data and logs** exports a model configuration file (`.zcbackup`, schema 1). A legacy schema 0 sample can be previewed and merged. Confirm only after checking the model and endpoint list. Restore creates a pre-change copy, retains local additions, and does not replace credentials, project files, chats or tasks. Missing credentials must be entered again. Restore the pre-change copy through the same preview flow to undo configuration changes; do not replace the queue or the entire data directory. If a version cannot read a newer format, keep the original files and use a compatible version. See [migration checks](docs/verification/m6-5.md).

### Limits before release

- Production remote registration and dispatch are disabled. The controller must retain directory ownership across disconnects and support explicit reassignment before retesting.
- macOS test builds can now use a pinned, self-signed development certificate to preserve the app identity across rebuilds. This does not establish publisher trust or notarization. [Local signing](DISTRIBUTION.md#macos). No Windows NSIS or WebView2 installation has been verified. Native notification delivery, clean-machine first tasks and an actual in-place upgrade remain unverified.
- The base Git revision lacks application sources. Rebuild the full reviewed revision in a clean checkout on each target before considering distribution. See [test package policy](DISTRIBUTION.md) and [recorded evidence](docs/verification/m6-6.md).
