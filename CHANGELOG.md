# Version notes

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
