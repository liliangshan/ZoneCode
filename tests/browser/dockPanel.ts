import { expect, type Page } from '@playwright/test';

/** Pull the edge of the right panel to the left with the mouse, as far as the chat allows. */
export async function widen(page: Page) {
  const edge = (await page.getByRole('separator', { name: '调整右栏宽度' }).boundingBox())!;
  await page.mouse.move(edge.x + edge.width / 2, edge.y + 200);
  await page.mouse.down();
  await page.mouse.move(edge.x - 100, edge.y + 210, { steps: 4 });
  await page.mouse.move(300, edge.y + 210, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => (await page.locator('.chat-area, .center').first().boundingBox())!.width).toBe(480);
}

const long = `${'很长的文件名-'.repeat(12)}结尾.md`;
/** One project with files, two ready areas and a recorder. No real path or file is read. */
export async function project(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(long => {
    if (window !== top) return;
    const projectId = crypto.randomUUID(), providerId = crypto.randomUUID(), revision = crypto.randomUUID();
    const calls: any[] = [];
    const queues = [crypto.randomUUID(), crypto.randomUUID()].map(queueId => ({ queueId, paused: null, version: 1, items: [] as any[] }));
    const area = (name: string) => name === 'main' ? 0 : 1;
    const states = ['main', 'parallel'].map((chatArea, i) => ({ projectId, chatArea, generation: i + 1, status: 'idle', conversationId: queues[i]!.queueId,
      contextGeneration: 0, executionReady: true, failure: null, pid: 220 + i, cwd: '/fixture/site', queueVersion: 1 }));
    const folders: Record<string, [string, boolean][]> = {
      '': [['docs', true], ['src', true], ['readme.md', false], [long, false]],
      docs: [['旅行 计划 (草稿) #1.md', false], ['plan.md', false], ['a`b.txt', false]],
      src: [['pages', true], ['index.ts', false], ...Array.from({ length: 60 }, (_, i) => [`part-${String(i).padStart(2, '0')}.ts`, false] as [string, boolean])],
      'src/pages': [['index.ts', false], ['huge.bin', false]],
    };
    let session = '';
    Object.assign(window, { isTauri: true, dockTest: { calls, folders, texts: {} as Record<string, string>, ignored: false, ignoreError: '', revealError: '', mediaTag: 'v1', dropped: null as { name: string; path: string }[] | null,
      browserOpened: undefined as undefined | (() => void) }, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {}, convertFileSrc: (path: string, scheme: string) => `/${scheme}/${encodeURIComponent(path)}`,
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { systemEvents: true, projects: [{ projectId, displayName: '河畔网站', path: '/fixture/site', state: 'open', runtimes: structuredClone(states) }], setup: { finished: true } };
        if (command === 'watch_system') return;
        if (command === 'watch_browser') {
          Reflect.get(window, 'dockTest').browserOpened = () => args.channel.onmessage({ projectId, chatArea: 'main' });
          return;
        }
        if (command === 'runtime_states') return structuredClone(states);
        if (command === 'load_preferences') return null;
        if (command === 'list_providers') return [{ id: providerId, revision, protocol: 'anthropic', models: ['local/model'], defaultModel: 'local/model', enabled: true, name: '本机样例' }];
        if (command === 'load_area') return structuredClone({ ...args, state: 'open', messages: [{ id: 'one', role: 'assistant', createdAt: Date.now(), segments: [{ id: 'body', kind: 'text', text: '历史消息' }] }],
          imageContext: 0, queue: queues[area(args.chatArea)], draft: { text: '', attachments: [] },
          policy: { reasoningEffort: 'auto', autoCompact: false, permissionMode: 'acceptEdits' }, selection: { normal: null, taskFlow: null, compaction: null } });
        calls.push({ command, ...structuredClone(args) });
        if (command === 'list_files') {
          const rows = folders[args.path]; if (!rows) throw 'unavailable';
          return rows.map(([name, directory]) => ({ name, directory }));
        }
        if (command === 'media_version') { const { mediaTag } = Reflect.get(window, 'dockTest'); if (!mediaTag) throw 'unavailable'; return mediaTag; }
        if (command === 'read_file') return Reflect.get(window, 'dockTest').texts[args.path] ?? Array.from({ length: 300 }, (_, i) => `${args.path} ${i + 1}${i === 5 ? ' long'.repeat(60) : ''}`).join('\n');
        // Like the native side: one surface, and the last page to open owns it.
        if (command === 'preview_action') {
          if (args.action.path === 'site/broken.html') throw 'unavailable';
          if (args.action.kind === 'open') session = args.scope.sessionId;
          if (session !== args.scope.sessionId) throw 'stale';
          if (args.action.kind === 'close') session = '';
          return null;
        }
        if (command === 'ignore_private') {
          const state = Reflect.get(window, 'dockTest');
          if (args.add && state.ignoreError) throw state.ignoreError;
          return state.ignored ||= args.add;
        }
        if (command === 'reveal_file') {
          const { revealError } = Reflect.get(window, 'dockTest');
          if (revealError) throw revealError;
          return null;
        }
        if (command === 'dropped_files') { const { dropped } = Reflect.get(window, 'dockTest'); if (!dropped) throw 'unavailable'; return dropped; }
        if (command === 'file_changes') return [];
        if (command === 'submit_execution') {
          const { text, attachments, submissionId, draftRevision, target = args.input } = args.input, i = area(target.chatArea), queue = queues[i]!;
          const itemId = crypto.randomUUID();
          queue.items.push({ itemId, revision: 1, sequence: queue.items.length + 1, state: 'waiting', text, attachments: attachments.map((a: any) => ({ name: a.name, resourceId: crypto.randomUUID(), image: false })) });
          states[i]!.queueVersion = ++queue.version;
          return { projectId, chatArea: target.chatArea, generation: target.generation, queueId: queue.queueId, kind: 'saved', submissionId, draftRevision, itemId, version: queue.version, execution: null };
        }
        if (command === 'change_queue') {
          const change = args.change ?? args, i = queues.findIndex(q => q.items.some(item => item.itemId === change.itemId)), item = queues[i]?.items.find(item => item.itemId === change.itemId);
          if (!item || change.action !== 'begin') throw 'STALE';
          item.state = 'editing'; item.revision++; states[i]!.queueVersion = ++queues[i]!.version; return;
        }
        throw command;
      },
    } });
  }, long);
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.goto('/');
  await page.locator('[data-area=main]').first().click();
  const tools = page.locator('.inspector'), chat = page.frameLocator('iframe');
  await expect(chat.locator('[data-cli-input]')).toBeVisible();
  const draft = chat.locator('[data-role=composer]');
  const row = (name: string) => tools.getByRole('treeitem', { name, exact: true });
  const tab = (name: string) => tools.getByRole('tab', { name, exact: true });
  const calls = (command?: string) => page.evaluate(command => (Reflect.get(window, 'dockTest').calls as any[]).filter(c => !command || c.command === command), command);
  await expect(row('docs')).toBeVisible();
  return { errors, tools, chat, draft, row, tab, calls, long, pills: chat.locator('.attachment-pill') };
}
