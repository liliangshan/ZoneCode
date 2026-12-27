# Version notes

## 0.1.95 — 2026-12-28 — unreleased internal test build

- **Chat thumbnails.** Image previews are now at most 200 px tall. Click a thumbnail to open the larger view.
- **Upgrade.** No migration required. Original images are unchanged.

## 0.1.94 — 2026-12-28 — unreleased internal test build

- **Image previews during execution.** Images stay with the Read step that returned them, so later commands, text and usage appear below them. On success, the same previews remain visible with the answer. Failed or stopped tasks keep them in the execution details.
- **Upgrade.** No migration required. This changes only how the chat displays previews.

## 0.1.93 — 2026-12-28 — unreleased internal test build

- **Local MCP programs.** Add or import trusted stdio servers by installed program name or absolute executable path, including Python, uvx and Docker. Arguments remain separate; no shell command line is evaluated. Save and import still start the program and verify its tool list before enabling it.
- **Upgrade.** No migration required. Existing `node` and `npx` entries still use the private toolchain. Install other programs separately. Older builds cannot start the new custom commands.

## 0.1.92 — 2026-12-28 — unreleased internal test build

- **Cumulative task time.** Model requests and final replies show elapsed task time next to the timestamp. Each request keeps its own reading. Time in the queue, on pause or waiting for your input is excluded.
- **Upgrade.** No migration required. Older requests without a duration keep their timestamp only. Older builds may show plain text instead of execution details for new turns.

## 0.1.91 — 2026-12-28 — unreleased internal test build

- **Request timestamps.** In execution details, each cache hit rate now shows when that model request finished, in local time. Usage corrections and reopening a conversation keep the same time. The final reply still shows only its own timestamp next to Copy.
- **Upgrade.** No migration required. Prior requests without a recorded completion time remain undated. Older builds may show plain text instead of execution details for new turns.

## 0.1.90 — 2026-12-28 — unreleased internal test build

- **Chat timestamps.** User messages show the local submission date and time before Copy. Final replies show the completion date and time after Copy. Copy still copies only the message text.
- **Upgrade.** No migration required. Older messages retain their recorded times, which may be the same for both sides of a turn.

## 0.1.89 — 2026-12-28 — unreleased internal test build

- **Claude Code restore.** Scan local histories in the background and preview verified conversations as they arrive. Use the manual title, automatic title or first visible question. Large tool logs no longer count against a raw file or aggregate byte limit. Sessions that start in the selected directory and later use its subdirectories can be restored as history. Skipped records are grouped by reason. Long restored histories open on the latest 80 messages; search includes earlier pages.
- **Upgrade.** No migration or automatic scan. Reopen the restore drawer to check previously skipped records. Restoring creates a separate text conversation; tool calls, results and permissions are not transferred. Text continuation still requires a compatible CLI and conversation.

## 0.1.88 — 2026-12-27 — unreleased internal test build

- **Model context.** Setup and Settings now separate compaction (1,000,000 tokens) and regular (512,000 tokens) defaults. Save a default or preview and update just that group. Explicit compaction selections in either area of open projects take priority. Changing a selection, reopening a project and restoring a backup recalculate affected limits. Existing requests keep their original budget. A configured limit is not a provider capacity guarantee.
- **Conversation restore.** From the conversation list, preview a local Claude Code conversation and restore its visible text into a separate chat in either area. Compatible conversations can continue with text context; others are labeled history only. No automatic model request, original tool calls, permissions or account settings are imported.
- **Upgrade.** No bulk synchronization or history scan on upgrade. If you save a nonstandard compaction default, use 0.1.88 or later to read the catalog. Reset the compaction default to 1,000,000 before downgrading; older versions reject the additional field. Back up your settings before changing versions.

## 0.1.87 — 2026-12-27 — unreleased internal test build

- **OpenAI Chat Completions.** Ordinary chat and tool follow-ups now send `x-session-id` and `x-zcode-app-version` under the same conditions as Responses. Compatible gateways can reuse the same backend without explicit prompt caching. Chat message formatting and cache parameters are unchanged. No migration required.

## 0.1.86 — 2026-12-27 — unreleased internal test build

- **Responses chat routing.** Chat turns and tool results now send the same session UUID and ZoneCode version in `x-session-id` and `x-zcode-app-version`. Compatible gateways can keep a chat on the same backend without explicit prompt caching. Turning off cache hints with explicit caching disabled omits both headers.
- No migration required. Gateways that include the app version in their routing key may select a new backend after an upgrade. A stable route does not guarantee a cache hit.

## 0.1.85 — 2026-12-27 — unreleased internal test build

- **Responses requests.** ZoneCode now includes its version in the User-Agent, retaining the CLI product when available. The model ID comes before the conversation in both the outgoing JSON and new redacted request copies. No cache settings, output limits or sampling parameters changed. No migration required; cache hits still depend on the upstream service.

## 0.1.84 — 2026-12-27 — unreleased internal test build

- **Remote office.** A delayed timer alone no longer looks like a sleeping computer. Remote stops and question answers reserve room for their reply before acting. If the request expires while waiting, the desktop does not interrupt the task or send an answer later.
- No migration. A lost reply remains unconfirmed; check the original task rather than submitting it again.

## 0.1.83 — 2026-12-27 — unreleased internal test build

- **Responses chat cache routing.** Ordinary chat and its tool follow-ups now send a consistent session identifier in `user` and `metadata` so compatible gateways can group requests. These fields contain no device or account identifiers. Disabling cache hints without explicit caching omits them. The explicit cache key, retention options and `store: false` are unchanged.
- No migration or configuration changes. The first request may warm a new cache. Actual reuse depends on the upstream service.

## 0.1.82 — 2026-12-27 — unreleased internal test build

- **Remote office load checks.** Added an offline, dual-area simulation for 1, 10, 50 and 100 projects. It measures cold starts, renewal gaps, writer queues, control delays and delivery of 300 historical results after lost acknowledgements. No application, protocol or data changes; no migration required.

## 0.1.81 — 2026-12-27 — unreleased internal test build

- **Force continue.** The message sent to the model now matches the active interface language in all seven locales. English sends “Continue” once, as shown in the chat, queue and button hint. The original message and attachments are not resent. Existing messages and drafts are unchanged; no migration required.

## 0.1.80 — 2026-12-27 — unreleased internal test build

- **Stopping an ordinary task.** Once the CLI confirms your stop, the previous response folds and the next queued task starts. With an empty queue you can send a new message immediately. Closing the local stream during a stop no longer causes a false model disconnect after a completed tool call.
- No migration. Genuine connection failures, unresolved actions and previously paused queues still require review or an explicit resume. Stopped tasks are not replayed.

## 0.1.79 — 2026-12-27 — unreleased internal test build

- **Files toolbar.** Removed the Browser and Browser preview buttons. Changes and refresh stay in place. Open HTML files directly from the tree. Pages opened by the assistant still appear in their own tab. No migration required.

## 0.1.78 — 2026-12-27 — unreleased internal test build

- **Remote office regression coverage.** The isolated connection test checks that a signed-out project can complete and move a local conversation without contacting the controller. The test runner reports only bounded counters on FIFO timeouts. No application behavior, data format or upgrade steps changed.

## 0.1.77 — 2026-12-27 — unreleased internal test build

- **Default context length.** Set a default in setup or Settings → Model providers, starting at 512,000 tokens. Apply it only to new models or explicitly update all existing models across providers, including disabled ones. The dialog warns if an output limit must also be reduced.
- No automatic migration. Older models keep their configured windows, including the previous implicit 1,000,000. The next request uses the saved model settings. After saving a custom global default, use this version or newer to read the catalog.

## 0.1.76 — 2026-12-27 — unreleased internal test build

- **Remote notifications.** Task history keeps the original outcome and shows why reporting ended. Opening a completion notice checks the original account, device, chat and execution. The receipt separates the result, controller acknowledgement and App push status. It cannot rerun work or approve another request.
- Update the controller, Web, mini-program and Android clients together for receipt links. Earlier notices without a verified locator may only show a summary or require a refresh. No data migration.

## 0.1.75 — 2026-12-27 — unreleased internal test build

- **Project credentials.** Request cards distinguish unsent, received, hidden and uncertain results. Check outstanding requests in MCP tools even when the service list fails. A receipt read error is shown separately; retrying the read never resends a request.
- Reopening a removed folder prompts you to restore or clear its credentials. Stale forms close and editing a raw body preserves its format. Large responses stay out of CLI previews; ordinary cookie preferences no longer hide unrelated business data.
- No migration. Values are sent as entered, without adding authentication prefixes. Verify uncertain effects before sending another request.

## 0.1.74 — 2026-12-27 — unreleased internal test build

- **Remote result delivery.** After a lost confirmation, the desktop reports the original result without running the task again or resuming paused work. Only a matching confirmation clears that result. The controller rejects contradictory outcomes and deduplicates completion notices across protocol versions.
- Update the controller as well. Existing results and pending reports remain in place. No schema migration. Older external notices without proof of a managed directory are suppressed rather than redirected.

## 0.1.73 — 2026-12-27 — unreleased internal test build

- **Remote voice, models and tool progress.** Reconfirming a voice draft reuses its submission ID. Choose a model for the original idle chat from a fresh, single-use list. Shared tasks show active built-in tool names, not arguments, results or private integrations.
- Update the voice relay, controller and viewers together for recording-bound grants. No data migration. Existing queued work is unchanged.

## 0.1.72 — 2026-12-27 — unreleased internal test build

- **Ordered remote photos.** Preview or reorder up to five photos on a queued mobile task. The desktop verifies the entire selection before saving it. A failed transfer leaves the previous revision intact, and expired staging files do not affect saved work.
- Uploads and previews are limited to the original viewer and open chat. Update the controller and viewers together. No data migration; Markdown and generated files are not enabled for this host.

## 0.1.71 — 2026-12-27 — unreleased internal test build

- **One-time remote tool decisions.** Compatible viewers can allow or deny a verified read or write of README.md, CHANGELOG.md or NOTES.md in the project root during a shared turn. Other operations still require desktop confirmation. Ordinary questions never grant permissions.
- The first accepted decision owns the original prompt. Expired or disconnected approvals cannot be replayed. A delivery receipt confirms the decision, not tool execution. If delivery is uncertain, check on the computer.
- No migration. Update the controller and viewers together; older versions continue to show the desktop wait notice.

## 0.1.70 — 2026-12-27 — unreleased internal test build

- **Automatic project credentials.** The assistant can save eligible tokens or individual cookies from an authorized API response using a one-time reference. A new conversation in the same project can refresh an automatic entry with a fresh reference. Values are sent exactly as issued, without adding an authentication prefix.
- An automatic credential cannot expand its scope. Revoking the original authorization disables dependent entries. Replacing a value yourself puts you in control and blocks later automatic changes. Settings explains why a credential is unavailable.
- No manual migration is needed. Existing user credentials remain user-managed. Project credentials are not included in configuration backups. After a restart, sign in again for session cookies.

## 0.1.69 — 2026-12-27 — unreleased internal test build

- **Remote questions and queue handoff.** On compatible controllers, answer ordinary questions on the web or in the mini-program. A status becomes read-only at 90 seconds and its questions disappear at 300 seconds. Tool approvals still require the desktop.
- Switching conversations or resetting context invalidates old views of that area. Reopen the queue before making changes. Other areas stay connected; an interrupted handoff checks the recorded change instead of repeating work.
- No manual migration. Update the controller and viewers together for remote answers. Older connections keep desktop-only questions; a changed area waits for a compatible controller before accepting remote writes.

## 0.1.68 — 2026-12-27 — unreleased internal test build

- **Project API requests.** The assistant can list credential metadata and request a private desktop form. Enter values there, not in chat. The same turn can use the saved ID with `http_fetch`. The app sends the value as entered, without adding an authentication prefix. Restricted access asks for one request at a time.
- Credentialed requests do not follow redirects or retry automatically. Responses are filtered before reaching the CLI. If delivery is uncertain, check the actual outcome in MCP tools before using project credentials again in that conversation. Confirming an outcome does not resend the request.
- No migration is required. Existing project credentials and plain HTTP requests keep their previous behavior.

## 0.1.67 — 2026-12-27 — unreleased internal test build

- **Responses prompt caching.** Ordinary chats now send the initial instructions once as the first developer message. New system reminders stay where they occurred, so adding a reminder after a tool call no longer changes the start of the conversation.
- No migration or cache setting changes. The first request after upgrading may need to warm the new prefix. Cache reuse still depends on the provider.

## 0.1.66 — 2026-12-27 — unreleased internal test build

- **Remote folders.** With a compatible controller, the desktop groups folder registrations and renews unchanged areas together. A missing confirmation is retried independently. Other folders keep their grants, and a closed folder stays closed.
- Each area still needs a confirmed status before it can accept work. An oversized registration is identified in Remote office. No migration is required; older controllers keep individual registration and renewal.

## 0.1.65 — 2026-12-27 — unreleased internal test build

- **Project credentials:** open the same manager from the chat toolbar or Settings. Filter by domain and source, search, add, edit, disable or delete entries. The two areas share an encrypted store for the current project. Saved values are never displayed or given an automatic authentication prefix.
- No migration. Credentials stay on this computer, outside the project and configuration backups. Removing and reselecting a project requires an explicit restore or clear decision. This release covers local management only; AI requests are not connected yet.

## 0.1.64 — 2026-12-26 — unreleased internal test build

- **Desktop decisions.** The web and miniapp workbenches now distinguish a request for approval from a question. Answer or approve on the computer. If you can stop the shared task, you can still stop that same run while it waits. Stopping does not undo an action already approved.
- Update the controller and viewing client for both messages. No data migration. Wait notices contain no question text, choices or tool arguments.

## 0.1.63 — 2026-12-26 — unreleased internal test build

- **Shared task replies.** Open Task results on the web or in the miniapp to see up to 20 completed, failed or cancelled tasks from the current shared conversation. Open a successful task to read or copy its verified final reply. Missing or unverified replies are not replaced with progress text.
- Private tasks, prompts, intermediate steps and local attachment lists are not included in result reads. No data migration. The controller must support remote results; old tasks without matching ownership and reply evidence cannot be recovered by upgrading.

## 0.1.62 — 2026-12-26 — unreleased internal test build

- **Remote tasks use one queue.** The updated web and miniapp clients check the original submission after a lost reply instead of sending it again. Stop targets the execution you saw, never its replacement.
- No data migration. These changes require the updated web or miniapp client; updating the desktop alone does not update either client.

## 0.1.61 — 2026-12-26 — unreleased internal test build

- **The AI can set wake-ups.** At the set time ZoneCode sends a message into the same conversation, once or repeatedly, so the AI can check on something later. Ask it to list or cancel them.
- The message appears in the chat as yours, with a heading that says it is a wake-up. If a task is running, it waits in the queue. A repeating wake-up does not send the next message until the previous one is done.
- Wake-ups survive a restart, but fire only while ZoneCode is running and that conversation is open. A missed one is sent once as soon as that is the case again.
- Setting a wake-up follows the usual permission mode. Listing and cancelling need no permission. Subagents cannot use these tools.
- They replace the CLI's own `ScheduleWakeup` and `Cron` tools, which never fired in ZoneCode.
- Each project can have up to 100 wake-ups. They are saved in ZoneCode's own data folder, not in the project.
- No upgrade steps.

## 0.1.60 — 2026-12-26 — unreleased internal test build

- **Pictures, videos and PDF files open in the right panel**, without the 1 MiB limit. That limit still applies to text files.
- Pictures: PNG, JPEG, GIF, WebP, BMP, ICO, AVIF, SVG, HEIC and TIFF. They fit the panel. **Actual size** in the toolbar, or a double click, shows every pixel. SVG files now open as a picture, and **View source** shows their text.
- Videos: MP4, M4V, MOV, WebM, OGV, MKV and AVI, with the system's player. MP4 and MOV files are read in parts while they play. A video pauses when you switch to another tab.
- Which formats work depends on the system. For example, macOS does not play AVI, and Windows does not show HEIC. A message says so when a file cannot be shown.
- Pictures, PDF files and, on macOS, WebM videos are loaded whole, so a very large one needs as much memory.
- Files are read from the project on this computer only. Nothing is uploaded.
- No upgrade steps.

## 0.1.59 — 2026-12-26 — unreleased internal test build

- **The AI is now told to add `.LLSOAI/` to `.gitignore` by itself** before it saves sensitive data there, without asking first. It keeps the rest of the file and mentions the change. The usual permission for editing files still applies.
- If files in `.LLSOAI/` were already committed, it is told to warn you, because the rule does not cover those.
- No upgrade steps.

## 0.1.58 — 2026-12-26 — unreleased internal test build

- **The built-in instructions now tell the AI to save sensitive data in `.LLSOAI/`**, not in source code or other files that may be committed. You can still name another place.
- When the repository's `.gitignore` does not cover `.LLSOAI/`, the AI is told to warn you and offer to add it. It should change the file only after you agree.
- It is also told not to touch the MCP service settings there, and to read the copies of requests and errors only when you refer to them.
- These are instructions to the model, not a technical block. Subagents do not receive them.
- No upgrade steps.

## 0.1.57 — 2026-12-26 — unreleased internal test build

- **Right-click any file or folder in Files** to open its location in Finder or File Explorer, with the item selected.
- **Requests and errors are now kept in the project** under `.LLSOAI/zonecode/`, sorted by day and session: the latest request and a copy from before each compaction in `chat/`, and every failed request in `error/`, with its details and the request as separate files. This is on by default.
- Known API keys, passwords, tokens and private keys are replaced before a file is written, and pictures are left out. Your messages, code and tool results stay in the copy. **Check a file before you share it.**
- Copies are deleted after 7 days, and each session keeps at most 50 failures per day. Only files that ZoneCode wrote there are deleted. The folder has its own `.gitignore`, so new copies are not committed.
- These files do not open in ZoneCode. Drag a file or folder into the chat, or choose **Add to chat**, to add its path.
- No upgrade steps.

## 0.1.56 — 2026-12-26 — unreleased internal test build

- **Files now lists the `.LLSOAI` folder**, with a note that sensitive data belongs there. Its text files can be opened. The MCP service settings in it (`zonecode-mcp`) and common secret files such as `.env` stay hidden.
- While the project's `.gitignore` does not cover `.LLSOAI`, the note says so and offers **Add to .gitignore**. The file is changed only when you click it. The rest of the file is kept.
- The rule does not affect files that were already committed. Remove those from the repository yourself.
- What you read in `.LLSOAI` is not kept for the list of changes.
- No upgrade steps.

## 0.1.55 — 2026-12-26 — unreleased internal test build

- **Markdown and HTML files open as a formatted page** in the right panel instead of source. **View source** in the toolbar switches between the two.
- Links in a Markdown document to its headings and to other project files work. Web addresses are only shown, and pictures appear as their description. Nothing in the document runs or loads from the network.
- An HTML page runs in the same isolated view as **Browser preview**, without network access, so anything it loads from the internet is missing. When a page cannot be shown, its source is shown instead.
- There is one such view. Going back to another HTML tab, or to **Browser preview**, after the view was used elsewhere opens the page again from the start.
- New dependency: `marked` 18.4.1 (MIT), used only to split Markdown into its parts.
- No upgrade steps.

## 0.1.54 — 2026-12-26 — unreleased internal test build

- **Right-click a tab in the right panel** to close it, the other tabs, the tabs to its right, or all tabs. **Files** now has this menu too.
- **Browser** and **Browser preview** stay open when several tabs are closed. Close them with the × on their tab, which is now always visible.
- No upgrade steps.

## 0.1.53 — 2026-12-26 — unreleased internal test build

- **Overview** in the right panel now stays on the left. With many tabs open, only the tabs next to it scroll.
- No upgrade steps.

## 0.1.52 — 2026-12-26 — unreleased internal test build

- **Files dragged in from Finder or Explorer** now add only their path, like files dragged from the right panel. Folders work too. Nothing is uploaded or copied, so the size does not matter. A file inside the project gets its relative path, any other file its full path.
- The model reads the file itself. For a file outside the project it may ask for permission first.
- Pasted images and files picked with the attach button are still attached. So is anything without a file on disk, such as an image dragged out of a web page.
- No upgrade steps.

## 0.1.51 — 2026-12-26 — unreleased internal test build

- **Files open in tabs on the right.** The file list is now a tree that stays open next to the files. Each file, each change and the web preview has its own tab. Tabs of a project stay until you quit ZoneCode. Opening, switching or closing a tab does not touch the chat or your draft.
- The right panel can be made wider or narrower with the mouse or the arrow keys. A double click restores its width. In a narrow window it opens over the chat. The button at the top right shows and hides it.
- **Drag a file, a folder or a file tab into the chat** to add its path to your message, or choose **Add to chat** in its menu. Only the path is sent, never the content, so the size does not matter. The model reads the file itself if it needs to. A message takes up to 20 paths.
- The hint **Drop files here** is now shown while you drag files from Finder or Explorer over the chat, too.
- **Left sidebar:** larger text for projects and areas. It still follows the text size in Settings. The **+** button is gone; **Open project** is the only entry. To start in a new folder, create it in the system folder window.
- No upgrade steps.

## 0.1.50 — 2026-12-26 — unreleased internal test build

- **Phones and tablets in the built-in browser:** choose iPhone SE, iPhone 17, iPhone 17 Pro Max, Galaxy S24 or iPad at the right of the Browser toolbar. The page gets the screen size, touch input and user agent of that device and is reloaded. The mouse then taps and swipes like a finger. **Landscape** turns the device without a reload.
- Every browser has its own device and keeps its sign-ins when you change it. A new browser starts as a computer.
- The model can do the same with the new tool `browser_device`, for example to check a page on a phone and take a screenshot.
- The engine is always Chromium. An emulated iPhone does not show how Safari itself behaves.
- No upgrade steps.

## 0.1.49 — 2026-12-26 — unreleased internal test build

- **Every tab in the Browser panel is now a separate browser** with its own cookies, storage and sign-ins. Nothing is shared between tabs, between Main and Parallel, or between browsers that the model opens in the same area. Both areas can keep their browsers open at the same time.
- Tabs are numbered, and the model names the number, so it can work with several accounts side by side. **Browser 1** of each area keeps its sign-ins. Any other browser starts empty and is cleared when you close it.
- A window that a page opens, such as a sign-in window, stays in the same tab. **Back** returns to the page that opened it.
- **Upgrade note:** Main keeps the sign-ins that a project had so far. Parallel starts without any, so sign in there again.

## 0.1.48 — 2026-12-26 — unreleased internal test build

- **Downloads in the built-in browser** now go to your own Downloads folder instead of ZoneCode's data folder. An existing file is never replaced; the new one gets a number. macOS may ask once whether ZoneCode may use the folder. If it may not, the Browser panel says so.
- Downloaded files are marked as coming from the internet, so macOS and Windows check them as usual when you open them.
- Files that 0.1.47 downloaded stay in `.zonecode/.downloads` in your home folder. Move them yourself if you still need them. No other upgrade steps.

## 0.1.47 — 2026-12-26 — unreleased internal test build

- **Uploads in the built-in browser:** when you click an upload button on a page, ZoneCode opens the file window of the system and gives your choice to the page. The model can now upload files as well.
- **Settings → Security** controls which files the model may upload. **Ask each time** (default) asks before every file from outside the project, even with full access. Files of the project follow the area's access setting. **Allow automatically** uploads any file without asking, in every project and area, so use it only with pages you trust.
- **Downloads** are saved in ZoneCode's own data folder, separately for each project, and are never opened automatically. The Browser panel shows their progress and can show them in Finder or Explorer. The model is told where a file was saved. Removing a download from the list keeps the file.
- No upgrade steps.

## 0.1.46 — 2026-12-26 — unreleased internal test build

- **Remote Work** opened from the bottom left or from Settings is now an overview of this computer: its connection, and every project with its own switch for remote access. With more than five projects you can search, and you can show only those that need a decision. **Disconnect** and **Sign out** apply to all projects, so they are only here.
- Opened from the top bar or below the chat, Remote Work shows the current project: which app controls the folder, whether a phone can use each area now, local tasks, and **results that are not on the phone yet**. A folder that has to wait because the connection is full is shown as "Waiting to sync".
- **Results that could not be sent** are listed with their reason. Most go out by themselves once you are connected or signed in again. If the folder or this computer has been registered elsewhere since, they cannot be delivered. **Stop sending** then ends the attempts, up to 20 results at a time. Results, history and queues on this computer stay as they are, and nothing is recorded as delivered. Results that another account started are only counted.
- If such results keep you from switching conversations, the chat now says so. **See why** opens the page for that project.
- **Quitting** while tasks are running: if you decide to stay, the remote connection and the open folders carry on.
- Closing a folder now tells the service at once instead of after up to 5 seconds.
- Results from 0.1.45 and earlier that are still waiting did not record their account. They are sent as before if nothing about the registration has changed. Otherwise they are listed for you to check. Going back to an earlier version does not stop the sending. No upgrade steps.
- Tested with simulated phones and an isolated controller, not yet with a real phone ([R2 record](docs/verification/remote-office-r2.md#r2-04)).

## 0.1.45 — 2026-12-26 — unreleased internal test build

- **Built-in browser:** the model can open web pages in the bundled Playwright Core and the installed full Chromium, click, type, choose and scroll, run scripts, take screenshots, and read a page's text, source and console. No system browser or WebView is used.
- **Browser** in the right-hand tools shows the same page live and opens by itself when the model opens one. You can use the page there with mouse and keyboard, switch tabs, view its text, source and console, and copy a screenshot.
- Each chat area has its own tabs. Sign-ins are kept per project, apart from your own browser. Only `http` and `https` addresses can be opened; serve local files with a development server. File downloads are not supported.
- Browser tools follow the area's access setting: **Restricted access** asks first, including before reading a page.
- Uses the Chromium from the setup wizard. If it is missing, install it under Settings → Local tools. No other upgrade steps.

## 0.1.44 — 2026-12-25 — unreleased internal test build

- **Anthropic chat:** like the VS Code extension, ZoneCode now forwards the CLI's `thinking.display` with its declared `anthropic-beta` headers instead of changing `updates` to `summarized`. Supported services can return progress notes between tool calls. No changes to reasoning effort or timeouts. No upgrade steps.

## 0.1.43 — 2026-12-25 — unreleased internal test build

- **Remote connection:** the service accepts 240 messages a minute from one sign-in, goes on counting after a reconnect, and ends a connection that sends more. ZoneCode now divides them among all open folders. Stops, keeping folders online, answers to phones, and progress with results each have a part that nothing else can use up. Folders and phones take turns.
- **Results from while you were offline** are now sent a few at a time: at most 2 per folder and 8 in total. A result that the service has not confirmed is sent again after about 5, 10, 20, 40 and then every 60 seconds. Stopping a task, changing a queue and staying online do not wait for them.
- After a restart or a reconnect, ZoneCode goes on from the service's own count. As long as the service gives none, Remote Work shows "Reconnecting" and nothing is sent.
- About 14 folders fit into one connection. If more are authorized and open, the others wait until one of them is closed. Remote Work does not show this yet.
- An updated service also answers a phone at once that a folder is busy if it asks too often. Earlier ones work as well. Tested with simulated phones and an isolated controller, not yet with a real phone. No upgrade steps ([R2 record](docs/verification/remote-office-r2.md#r2-03)).

## 0.1.42 — 2026-12-25 — unreleased internal test build

- **Task queue:** the queue now uses the same compact checklist as the adjacent to-do panel. Waiting tasks have an empty circle, running tasks a spinner, and completed tasks a checkmark and strikethrough. Hover or focus a row for its actions, including View for results. Pause, stop and review controls stay visible. No changes to scheduling or saved tasks. No upgrade steps.

## 0.1.41 — 2026-12-25 — unreleased internal test build

- **Force continue:** for an ordinary chat task awaiting review with the CLI available, the right-hand queue action now sends just `继续` in the same chat before waiting tasks. The old result stays unknown. Neither the original prompt nor its attachments are resent, and the draft is untouched. Check any changes already made before continuing. The adjacent skip action still just moves on. No upgrade steps.

## 0.1.40 — 2026-12-25 — unreleased internal test build

- **Paused queue:** when the CLI has stopped, a paused queue now offers **Restart CLI** after review. Restart keeps the draft and does not resend the skipped task or start any waiting tasks. Click **Resume** to continue. The chat now identifies a confirmed skip instead of still asking for review. No upgrade steps.

## 0.1.39 — 2026-12-25 — unreleased internal test build

- **Model picker:** the model, task-flow, compaction and cache-TTL choices now use ZoneCode's own dropdown in the dialog instead of the system select. The menu follows the theme, supports arrows, Home/End, type-ahead, Enter and Escape, closes on an outside click, and opens upward when short of space. The dialog cards, trigger, model identifier and footer have been refreshed. No upgrade steps.

## 0.1.38 — 2026-12-25 — unreleased internal test build

- **Cache hit rate:** a model service that reports cache reads but leaves out a zero cache write no longer hides the result. The footer shows that write as 0 and computes the hit rate, as the CLI does. Stored replies with the same gap show it too, and `cache_creation` breakdowns are read when the total field is absent. No upgrade steps.
- **Tool cards:** Bash no longer has a terminal icon before its name, in the task process list and in the tool card. Other tools keep their icons.

## 0.1.37 — 2026-12-25 — unreleased internal test build

- **Temporary errors of a model service** no longer end a task at once. ZoneCode sends the request again after HTTP 408, 429 and 5xx, or if it cannot connect, up to 10 times and for about 5 minutes, as the CLI does in the VS Code extension. Tools that have already run do not run again. A gateway that reports a timeout may still have been charged for the first attempt.
- The chat shows this in one line that is updated in its place: the error and the attempt, then that the service answered again, that all attempts failed, or that you stopped them. It is shown while the task is open here and is not part of the saved history.
- **Fixed:** once a conversation contained a call of an MCP tool, every request to an Anthropic provider failed with HTTP 400, `messages.0.content.0.text.content: Extra inputs are not permitted`. ZoneCode had added an empty `content` field to the other blocks of the history. Such conversations work again without a reset.
- A connection lost in the middle of an answer still ends the task for review, and compaction still has a single attempt. No upgrade steps.

## 0.1.36 — 2026-12-25 — unreleased internal test build

- **Writing files:** ZoneCode no longer stops a task with "Write blocked" because it cannot take a snapshot, for example for files outside the project, in a new folder, named `.env`, over 1 MB or in larger batches. As in the VS Code extension, the CLI and its access mode decide. Such a file is written but does not appear in the list of changes and cannot be undone there.
- **Full access** no longer asks for single commands. The CLI has checks of its own, for example for `cd folder && rm -rf ./*`, that ask in every mode; ZoneCode now allows them, as the extension does. A wrong delete command therefore runs at once. Use restricted access if you want to be asked. Questions from the model and paid image calls are unchanged.
- **Conversations go on after a restart** also if no task in them has succeeded yet. Before, a conversation whose tasks had all failed, been stopped or ended without a known result started from nothing, although the chat still showed its messages. No task is sent again by this. A reset and a new conversation still start empty.
- If the CLI's file of a conversation is missing or damaged, ZoneCode starts a new one and says so above the chat, instead of failing to start.
- Upgrade: for such a conversation from an earlier version, ZoneCode finds the CLI file of its last task by the task's ID. Nothing has to be done.

## 0.1.35 — 2026-12-25 — unreleased internal test build

- **Work from a phone:** the folders that you have authorized and that are open here are now used by the one remote connection. A phone can see their progress, answer questions and add, edit or stop tasks in both areas. Folders without access are never mentioned to the service. Closing one folder, or ending its access, does not interrupt the others.
- A paused queue whose next task came from a phone needs the phone connection to go on. **Continue** waits for it for up to 4.5 seconds, and otherwise says why the queue stays paused. Nothing continues by itself after a reconnect.
- Rights end at once with the connection, the access, the folder or the conversation that they belong to, also for a task that is just being prepared. A message that a phone was editing is released then, also if the CLI was restarted meanwhile. Results are reported until the service has saved them. You can switch conversations while a phone is connected, unless such a report is still waiting.
- **Fixed:** checking the access of a folder while it is open no longer reports a conflict with ZoneCode itself.
- Needs a service with the [mounted protocol](docs/verification/remote-office-r1a.md#r1a-04). With an older one, Remote Work still says that it is not updated yet. Tested with simulated phones and an isolated controller, not yet with a real phone. No upgrade steps ([R2 record](docs/verification/remote-office-r2.md#r2-02)).

## 0.1.34 — 2026-12-25 — unreleased internal test build

- **Remote connection:** while you are signed in and this computer is registered, ZoneCode keeps one encrypted connection to the service. The app itself holds it, so it stays open when you hide the window, and closes when you quit. Remote Work shows its real state: online, reconnecting, disconnected by you, in use by another ZoneCode, or why the service refused it.
- **Disconnect** in Remote Work ends it until you choose **Reconnect**. Neither a restart nor a returning network reconnects by itself. Sign-in, folder access and local tasks are not affected.
- After an interruption, a change of network or sleep it reconnects by itself, at first after one second and then up to every 30 seconds. A second running ZoneCode does not take the connection over. When a sign-in ends, ZoneCode stops trying and asks you to sign in again.
- Changing the access of one folder no longer interrupts the others, and a list that could not be read no longer ends anything.
- Phone task dispatch remains disabled: an online computer does not accept phone tasks yet. After the update, a signed-in, registered computer connects without being asked. With an older service, Remote Work says that it is not updated yet, and nothing else changes. No other upgrade steps ([R2 record](docs/verification/remote-office-r2.md#r2-01)).

## 0.1.33 — 2026-12-25 — unreleased internal test build

- **Remote office, not visible yet:** ZoneCode and the controller now agree on which opening of a folder each message belongs to. Once phone tasks are available, a message from before a folder was closed and opened again, or from before a reconnect, has no effect, and the edits in other folders are not interrupted.
- After a change of network, the same ZoneCode will continue at once instead of waiting 90 seconds for the old connection. A second running copy cannot take the connection over.
- Phone task dispatch remains disabled. ZoneCode now needs a controller with this protocol as soon as it connects; the VS Code extension is unaffected. No upgrade steps for this version ([R1a record](docs/verification/remote-office-r1a.md#r1a-04)).

## 0.1.32 — 2026-12-25 — unreleased internal test build

- **Web search:** the CLI's WebSearch no longer fails with `422 ZC_LOCAL_REQUEST_REJECTED`. Its separate search request now reaches the model service, which has to support web search itself. Anthropic, Responses and Chat Completions providers are mapped as in the VS Code extension. Without a search, the tool reports `ZC_SEARCH_UNAVAILABLE`; a Chat Completions answer without sources is marked as unverified.
- **Web pages:** the CLI's WebFetch is switched off, as in the VS Code extension. Its place is taken by a built-in tool, `http_fetch`, which sends the request from ZoneCode and returns readable text without a second model request. With restricted access it asks first. Subagents can only read with it. It does not use a system proxy.
- Restart ZoneCode, so that running CLIs get the new tool. No other upgrade steps.

## 0.1.31 — 2026-12-25 — unreleased internal test build

- **macOS:** the context menu of the page and other parts drawn by the system, such as file dialogs, now use the language chosen in Settings instead of English. After changing the language, restart ZoneCode to update them. No upgrade steps.

## 0.1.30 — 2026-12-25 — unreleased internal test build

- **Chat:** the model's visible thinking is shown at its place in the process. A block is open while it is being written and folds when the next step starts; opening or closing it by hand is remembered. It is saved with the conversation on this computer and is not part of the final answer, its copy, task details or remote reports.
- Tasks that ran before this version have no saved thinking. If you go back to an older version, tasks from this one appear there as plain text without their steps.

## 0.1.29 — 2026-12-25 — unreleased internal test build

- **Anthropic providers:** requests now carry the CLI's product name, with ZoneCode added, and its `metadata.user_id`, as the VS Code extension already does. Gateways use them to recognize Claude Code and keep its beta features. Without them, tasks failed with HTTP 400 on `thinking.adaptive.display`.
- ZoneCode now asks for summarized thinking, which needs no beta feature. No upgrade steps.

## 0.1.28 — 2026-12-25 — unreleased internal test build

- **Anthropic providers:** temperature and Top P are never sent, whatever the model settings say. Both fields and the sampling mode are disabled for these models, with a note. Saved values are kept. Other protocols are unchanged. No upgrade steps.

## 0.1.27 — 2026-12-25 — unreleased internal test build

- **Anthropic providers:** newer Claude models reject any `temperature`, but ZoneCode added its default of 1 to every request. A temperature or Top P of 1 is now left out, which is the same setting for models that accept it. Other values you set are still sent.
- You can switch a conversation from another provider to Claude. Thinking converted from the other model has no valid signature and is no longer sent back to Anthropic.
- No upgrade steps.

## 0.1.26 — 2026-12-25 — unreleased internal test build

- **Anthropic providers:** tasks no longer fail at once with HTTP 400. ZoneCode passed on the CLI's `thinking.display` setting but dropped the `anthropic-beta` header that declares it. Both are now sent together, only to Anthropic-protocol providers. No upgrade steps.

## 0.1.25 — 2026-12-25 — unreleased internal test build

- **Long answers no longer stop after 90 seconds.** That limit applied to the whole model response, so writing a long document or thinking at a high level ended with “Connection to the model service was interrupted”. A response now ends early only after 5 minutes without any data.
- If a connection to the model service cannot be established, ZoneCode tries up to two more times before giving up. A request that was already sent is still never repeated.
- **Chat:** when the CLI has stopped, the chat now says why nothing can be sent and offers **Restart**. Before, the only way back was the small retry icon in the project list. Restarting does not resend any task; a task with an unknown result is still reviewed first.
- No upgrade steps.

## 0.1.24 — 2026-12-25 — unreleased internal test build

- **Chat:** the questions and options in an expanded AskUserQuestion card now use the same text size and line spacing as its output. No upgrade steps.

## 0.1.23 — 2026-12-25 — unreleased internal test build

- **Remote office → Switch to ZoneCode:** a folder managed by the VS Code extension on the same computer can now change hands in both directions. Both areas move together. Local chats, running processes, task queues and credentials stay where they are, and other folders are unaffected.
- ZoneCode does not switch while the other app may still have unfinished tasks. It lists them by computer, area and state, without their text. Finish or stop them there and check again. If that app cannot do so, **Force takeover** needs your account password, pauses the folder for up to 10 minutes and shows the list once more. Accepting it does not stop those tasks and never runs them again.
- Withdrawing remote access keeps the folder's history. Granting it again, from either app, checks earlier unfinished tasks first. A phone page that was still open loses its access at once.
- If a reply is lost, ZoneCode looks up the original decision instead of sending it again. Restarting, reconnecting or signing in never moves a folder.
- Correcting “another computer” no longer fails because of a folder that one app has already released. If both apps still have access, the folders to release are listed.
- Upgrade order: migrate and update the controller first, then the extension (3.2.168 or later to switch back from VS Code), then ZoneCode. Phone task dispatch remains disabled ([R1a record](docs/verification/remote-office-r1a.md#r1a-03)).

## 0.1.22 — 2026-12-24 — unreleased internal test build

- **Remote office → See who uses it:** a folder that another app has registered now shows the computer, the app and what to do next. Update an older VS Code extension (3.2.167 or later), then confirm whether it runs on the same computer. If that app was removed or cannot be updated, you can take the folder over after checking its unfinished tasks. Each answer needs your account password, lists every other folder it affects, and can be corrected later. Nothing is taken over automatically.
- Each installed app now registers its own identity on the computer, stored in the system credential store separately from the computer credential. This happens with your next confirmed folder action.
- If another app recovers or removes this computer's registration, ZoneCode now says so and registers again under a new name. Before, it kept reporting a conflict, even after signing in again. A computer name that is already in use is reported as such.
- Upgrade order: migrate and update the controller first, then the extension, then ZoneCode. With an older controller, existing folder access keeps working and the new check reports that it is unavailable. Phone task dispatch remains disabled ([R1a record](docs/verification/remote-office-r1a.md)).

## 0.1.21 — 2026-12-24 — unreleased internal test build

- **Remote office:** the same folder registered under another spelling is now reported as a conflict instead of a separate project. This covers escaped drive letters and characters, a trailing or repeated separator, letter case, and accents stored in another form. Nothing is taken over automatically.
- Groundwork for one managing app per folder: the desktop, extension and controller now derive the same folder identity, and the controller can store its owner independently of being online ([R1a record](docs/verification/remote-office-r1a.md)). Not connected yet; production registration and dispatch remain disabled.
- No upgrade steps.

## 0.1.20 — 2026-12-24 — unreleased internal test build

- **Chat menu:** **创建新会话** replaces **重置上下文**, with **会话列表** below it. The list opens the same date-grouped drawer as the top bar. Starting a conversation keeps the previous one, and its draft, available in the list.
- Creating or switching is still blocked while the area has unfinished tasks. No upgrade steps.

## 0.1.19 — 2026-12-24 — unreleased internal test build

- Remote office test infrastructure: isolated controller probes now check per-scenario evidence and distinguish measured results, baseline gaps and unsupported capabilities. Added [R0 protocol fixtures and measurements](docs/verification/remote-office-r0.md) for legacy routes, mixed queue traffic and slow storage. Production registration and dispatch remain disabled.
- No changes to the desktop interface or upgrade steps.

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
