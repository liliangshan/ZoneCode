import { languages, translator, type Language, type Label } from '../i18n/index.ts';
import { protocol, VERSION, type Message } from '../../packages/chat-protocol/index.ts';
import type { ChatDraft, ChatPort } from '../../packages/chat-ui/index.js';
import { historyPort } from './taskHistory';
import { executionBridge, historyRow, projectHistory, toolDetail, type EditLease } from './execution';
import { submissionKey, type SendLedger } from './submissionEvidence';
import { keptStep } from './taskProjection';
import { keptSteps } from './reviewEvidence';
import { targetKey, type RuntimeState, type Target } from '../shell/projects';
import { checkedCatalog, modelName, type CatalogView } from '../settings/modelSettings';
import type { Provider } from '../settings/preferences';
import { invoke } from '@tauri-apps/api/core';
import { storageError, type AreaPolicy, type AreaView, type ModelChoices, type ModelKey } from './storage';

/** Only a native binding can transfer a draft or local File handles between areas.
 * A legacy view without that binding stays private to its original destination. */
export function conversationKey(view: AreaView, state?: RuntimeState) {
  if (view.state === 'open' && state?.conversationId && state.projectId === view.projectId
    && state.chatArea === view.chatArea && state.conversationId === view.queue.queueId) {
    return `${view.projectId}:conversation:${state.conversationId}`;
  }
  return targetKey(view);
}

/** Keep the existing unsent, window-local input only in a completely empty open area. */
export function isScratch(view: AreaView) {
  return view.state === 'open' && !view.messages.length && !view.queue.items.length && !view.queue.batch && !view.queue.paused
    && !view.draft.text && !view.draft.attachments.length;
}

/** A persisted draft is presentation data only. Substitute opaque IDs for paths in the shared chips. */
export function savedDraft(view: AreaView): ChatDraft | undefined {
  if (view.state !== 'open' || (!view.draft.text && !view.draft.attachments.length)) return;
  return { text: view.draft.text, start: 0, end: 0, direction: 'none', scrollTop: 0, bottom: true,
    attachments: view.draft.attachments.map(a => ({ path: a.resourceId, name: a.name })), attachmentsCollapsed: false };
}

type Model = { providerId: string; providerName: string; modelId: string; displayName: string };
type Selection = { normal: Model | null; taskFlow: Model | null; compaction: Model | null };

type Attachment = { path: string; name: string; selectedText?: string; startLine?: number; endLine?: number };
type Segment = { id: string; kind: string; text: string };
type Row = { id: string; role: 'user' | 'assistant'; createdAt: number; text?: string; segments: Segment[]; pending?: boolean };
type Item = { itemId: string; sequence: number; revision: number; state: 'waiting' | 'editing' | 'running'; text: string; attachments: Attachment[] };
type Output = (message: Message, initial?: number, executionId?: string) => void;
type Pick = (files: File[]) => void;

/** Only explicitly selected local files are retained, and never opened by path or uploaded. */
function pickedFiles(done: Pick) {
  const picker = document.createElement('input');
  picker.type = 'file';
  picker.multiple = true;
  picker.onchange = () => done(Array.from(picker.files ?? []));
  picker.click();
}

/** Resolve only a known local image, never a URL from pasted HTML. */
async function preview(file: Blob) {
  if (!/^image\/(png|jpe?g|webp|gif|bmp)$/i.test(file.type)) return null;
  return new Promise<string | null>(resolve => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === 'string' ? reader.result : null);
    reader.onerror = reader.onabort = () => resolve(null);
    reader.readAsDataURL(file);
  });
}

/** One offline presentation fixture per destination. No file execution, provider or CLI. */
function layoutArea(key: string, catalog: () => readonly Model[], language: () => Language, titleChanged: () => void) {
  let customTitle = '';
  /** Bind each new UI message to the live preference without mutating prior transcript entries. */
  function t(key: Label, values?: Record<string, string | number>) { return translator(language())(key, values); }
  let selection: Selection = { normal: null, taskFlow: null, compaction: null };
  /** Share the provider catalog, not another area's active model choices. */
  function refreshModels(initial?: number) {
    const models = catalog();
    /** Optional models use the renderer's combined provider/model key. */
    function optional(model: Model | null) {
      return { enabled: !!model, modelId: model ? `${model.providerId}/${model.modelId}` : '' };
    }
    output?.({ type: 'models/snapshot', normalModels: models, taskFlowModels: models, compactionModels: models,
      currentNormal: selection.normal, currentTaskFlow: optional(selection.taskFlow), currentCompaction: optional(selection.compaction) }, initial);
  }
  /** Resolve only configured IDs, without probing or restarting a provider. */
  function lookup(value: unknown) {
    const key = value as Partial<Model> | null;
    return catalog().find(m => m.providerId === key?.providerId && m.modelId === key?.modelId) ?? null;
  }
  const history: Row[] = [];
  const items: Item[] = [];
  const files = new Map<string, Blob>();
  const settings = new Map<string, Message>();
  let version = 1;
  let sequence = 0;
  let paused = false;
  let active: { id: string; item: Item; reply: Row; timer: ReturnType<typeof setTimeout> } | undefined;
  let output: Output | undefined;

  /** Publish a detached snapshot, never the mutable host items or raw attachment contents. */
  function snapshot(initial?: number) {
    const visible = items.map(({ attachments, ...item }) => ({ ...item, attachments: attachments.map(a => ({
      resourceId: a.path, name: a.name, image: files.get(a.path)?.type.startsWith('image/') ?? false,
    })) }));
    output?.({ type: 'queue/snapshot', snapshot: { queueId: key, version, paused: paused ? 'manual' : null, items: visible } }, initial);
    output?.({ type: 'chat/running', running: !!active }, initial, active?.id);
  }

  /** Update history before delivery, including while its renderer is detached. */
  function append(row: Row) {
    history.push(row);
    if (history.length === 1 && row.role === 'user' && !customTitle) titleChanged();
    output?.({ type: 'message/append', message: row });
  }

  /** A timer belongs to its exact execution; a late tick cannot finish a successor. */
  function patch(id: string, text: string, done: boolean) {
    if (!active || active.id !== id) return;
    const { reply } = active;
    reply.segments = [{ id: 'offline', kind: 'text', text }];
    reply.pending = !done;
    output?.({ type: 'message/patch', id: reply.id, segments: reply.segments, pending: !done });
    if (!done) return;
    clearTimeout(active.timer);
    active = undefined;
    items.shift();
    version++;
    advance();
  }

  /** Drive a deterministic visual example. Editing the head holds its place in FIFO order. */
  function advance() {
    if (!items.length) paused = false;
    const item = items[0];
    if (paused || active || !item || item.state !== 'waiting') { snapshot(); return; }
    item.state = 'running';
    item.revision++;
    const id = crypto.randomUUID();
    const text = [item.text, ...item.attachments.map(a => t('附件：{name}', { name: a.name }))].filter(Boolean).join('\n');
    const reply: Row = { id: `reply-${id}`, role: 'assistant', createdAt: Date.now(), pending: true, segments: [] };
    append({ id: `user-${id}`, role: 'user', createdAt: Date.now(), text, segments: [] });
    append(reply);
    active = { id, item, reply, timer: setTimeout(() => {
      if (!active || active.id !== id) return;
      patch(id, t('离线演示：可继续发送，下一条会进入等待队列。'), false);
      active.timer = setTimeout(() => patch(id, t('离线演示结束。未调用模型，也没有修改项目文件。'), true), 8000);
    }, 300) };
    snapshot();
  }

  /** Keep attachment IDs private to this project and area. */
  function remember(blob: Blob, name: string): Attachment {
    const path = `local:${crypto.randomUUID()}`;
    files.set(path, blob);
    return { path, name };
  }

  /** Correlate an action with its displayed row rather than position in an array. */
  function addressed(m: Message) {
    return items.find(row => m.queueId === key && row.itemId === m.itemId && row.revision === m.revision);
  }

  /** Validate the entire attachment change before replacing anything in the waiting item. */
  function attachmentsOf(input: unknown, previous: Attachment[] = []): Attachment[] | null {
    if (!Array.isArray(input) || input.length > 5) return null;
    const result: Attachment[] = [];
    for (const entry of input) {
      const a = entry?.resourceId ? previous.find(old => old.path === entry.resourceId) : entry;
      if (!a || typeof a.name !== 'string' || typeof a.path !== 'string' || a.path.startsWith('__pending__/')) return null;
      if (a.path.startsWith('local:') && !files.has(a.path)) return null;
      result.push(a);
    }
    return result;
  }

  /** Bind one subscription. Async picker, preview and clipboard results expire on detach. */
  function connect(target: Target, receive: (message: Message) => void): ChatPort {
    const route = Object.freeze({ ...target, subscription: crypto.randomUUID(), version: VERSION });
    const session = protocol(route, receive);
    let seq = 0;
    let live = true;
    /** Relay supported events through the shared protocol and its receipt/sequence checks. */
    const emit: Output = (message, initial, executionId) => {
      if (live) session.receive({ route, message: structuredClone(message), seq: ++seq,
        ...(initial === undefined ? {} : { initial }), ...(executionId ? { executionId } : {}) });
    };
    output = emit;
    /** Give one local explanation without affecting the current running state. */
    function notice(text: string) { if (live) receive({ type: 'toast', text }); }
    /** Do not replace an item on a stale revision, or fall back to a direct send. */
    function conflict() { snapshot(); notice(t('队列已变化，请核对最新内容。')); }
    /** Apply a queue edit atomically. Cancellation only discards the editor's unsaved changes. */
    function edit(m: Message) {
      const item = addressed(m);
      if (!item || item.state === 'running') return conflict();
      if (m.action === 'begin' && item.state === 'waiting') item.state = 'editing';
      else if (m.action === 'remove' && item.state === 'waiting') items.splice(items.indexOf(item), 1);
      else if (item.state === 'editing' && (m.action === 'cancel' || m.action === 'save')) {
        if (m.action === 'save') {
          const attachments = attachmentsOf(m.attachments ?? [], item.attachments);
          if (!attachments || typeof m.text !== 'string' || (!m.text.trim() && !attachments.length)) return notice(t('请保留文字或附件，最多添加 5 个附件。'));
          item.text = m.text.trim();
          item.attachments = attachments;
        }
        item.state = 'waiting';
      } else return conflict();
      item.revision++;
      version++;
      advance();
    }
    /** Read only images previously attached to the addressed row. */
    async function showImage(m: Message) {
      const item = addressed(m);
      const attachment = item?.attachments.find(a => a.path === m.resourceId);
      if (!item || !attachment) return conflict();
      const blob = files.get(attachment.path);
      const imageUrl = blob && await preview(blob);
      if (live && addressed(m) === item) emit({ ...m, type: 'queue/previewResult', image: imageUrl ? { imageUrl, alt: attachment.name } : null });
    }
    /** No feature-specific UI action is ever submitted as a user task. */
    function postMessage(message: Message) {
      if (!live) return;
      switch (message.type) {
        case 'log': return;
        case 'file/pick': return pickedFiles(addFiles);
        case 'file/importClipboardImages': {
          const images = Array.isArray(message.images) ? message.images : [];
          const results = images.map(({ src, clientId }) => {
            const parts = /^data:(image\/(?:png|jpeg|gif|webp|bmp));base64,(.+)$/i.exec(String(src));
            if (!parts) return { clientId };
            try {
              const bytes = Uint8Array.from(atob(parts[2]!), ch => ch.charCodeAt(0));
              return { clientId, attachment: remember(new Blob([bytes], { type: parts[1] }), `${t('粘贴图片')}.${parts[1]!.slice(6)}`) };
            } catch { return { clientId }; }
          });
          receive({ type: 'composer/clipboardImagesResult', results });
          return;
        }
        case 'clipboard/write': {
          const result = (ok: boolean) => emit({ type: 'clipboard/result', requestId: message.requestId, ok });
          if (!navigator.clipboard?.writeText) return result(false);
          void navigator.clipboard.writeText(String(message.text)).then(() => result(true), () => result(false));
          return;
        }
        case 'imageGeneration/configGet': return emit({ type: 'imageGeneration/state', requestId: message.requestId, state: { providers: [],
          config: { enabled: false, revision: 0, modelId: '', source: 'provider' } } });
        case 'imageGeneration/tasksList': return emit({ type: 'imageGeneration/taskUpdate', requestId: message.requestId, scopeId: key, tasks: [] });
        case 'imageGeneration/configCheck': case 'imageGeneration/configSave':
          return receive({ type: 'imageGeneration/saveResult', requestId: message.requestId, ok: false, error: t('图片服务尚未接入，未发送请求。') });
        case 'subagents/select': case 'autoCompact/select': case 'permissionMode/select': case 'reasoningEffort/select': case 'cacheTtl/select': {
          const type = message.type.replace('/select', '/current');
          const value = { ...message, type };
          settings.set(type, value);
          return receive(value);
        }
        case 'taskFlow/open': return notice(t('当前为离线演示，尚未连接 CC 任务流。'));
        case 'voice/open': return notice(t('当前版本未接入语音服务，未开启麦克风。'));
        case 'context/usage': return notice(t('当前区域有 {count} 条上下文记录。未连接模型，暂无用量数据。', { count: history.length }));
        case 'models/applyPair': {
          const normal = lookup(message.normal);
          const taskFlow = lookup(message.taskFlow);
          const compaction = lookup(message.compaction);
          if (!normal || (message.taskFlow && !taskFlow) || (message.compaction && !compaction)) {
            refreshModels();
            return notice(t('请选择已配置的普通模型，当前区域的选择未更改。'));
          }
          selection = { normal, taskFlow, compaction };
          refreshModels();
          return;
        }
      }
      if (!message.type.startsWith('queue/') && message.type !== 'user/cancel' && message.type !== 'webview/ready') {
        return notice(t('当前为离线演示，此功能尚未接入。'));
      }
      const { message: m, executionId } = session.request(message);
      switch (m.type) {
        case 'webview/ready': {
          emit({ type: 'i18n/update', language: language() }, version);
          emit({ type: 'session/init', replace: true, messages: history }, version);
          refreshModels(version);
          snapshot(version);
          settings.forEach(value => receive(value));
          break;
        }
        case 'queue/read': snapshot(); break;
        case 'queue/submit': {
          const { queueId, submissionId, draftRevision } = m;
          const attachments = attachmentsOf(m.attachments ?? []);
          if (!attachments) {
            session.rejectSubmission(m);
            return notice(t('附件不可用，原稿已保留。请重新选择附件。'));
          }
          items.push({ itemId: String(submissionId), sequence: ++sequence, revision: 1, state: 'waiting', text: String(m.text), attachments });
          version++;
          emit({ type: 'queue/receipt', queueId, submissionId, draftRevision, accepted: true, kind: 'saved' });
          advance();
          break;
        }
        case 'queue/pause': case 'queue/resume':
          if (m.version !== version) return conflict();
          paused = m.type === 'queue/pause';
          version++;
          advance();
          break;
        case 'queue/edit': edit(m); break;
        case 'queue/pick': {
          if (addressed(m)?.state !== 'editing') return conflict();
          pickedFiles(picked => {
            if (!live || addressed(m)?.state !== 'editing') return;
            emit({ ...m, type: 'queue/picked', attachments: picked.map(file => remember(file, file.name)) });
          });
          break;
        }
        case 'queue/preview': void showImage(m); break;
        case 'user/cancel':
          if (active && active.id === executionId && active.item.itemId === m.queueItemId) patch(active.id, t('已停止本条离线演示。'), true);
          break;
      }
    }
    /** Keep browser File objects local and attach them synchronously before any view switch. */
    function addFiles(picked: File[]) {
      if (!live || !picked.length) return;
      receive({ type: 'composer/addAttachments', attachments: picked.map(file => remember(file, file.name)), focus: true });
    }
    return {
      desktop: true, postMessage, addFiles,
      /** Disconnect the view only. Do not pause, stop or transfer an area's active item. */
      dispose() {
        live = false;
        if (output === emit) output = undefined;
      },
    };
  }
  return {
    connect, refreshModels,
    rename(title: string) { customTitle = title; titleChanged(); },
    summary() { return { summary: customTitle || history.find(row => row.role === 'user')?.text?.trim().split('\n')[0] || '',
      lastModified: history.at(-1)?.createdAt, busy: !!items.length }; },
    /** Export visible text and attachment labels, never bytes, private paths or pending drafts. */
    markdown() {
      return history.map(row => `## ${row.role === 'user' ? t('用户') : t('助手')}\n\n${row.text ?? row.segments.map(s => s.text).join('\n\n')}`).join('\n\n');
    },
  };
}

/** Only desktop-owned prompt chrome follows a locale switch. Never translate a question or its choices. */
const promptLabels = Object.fromEntries((Object.keys(languages) as Language[]).map(code => {
  const t = translator(code);
  return [code, { approvalTitle: t('等待授权'), approvalDeny: t('拒绝'), approvalAllow: t('允许'),
    decisionError: t('操作尚未完成。记录已保留，请核对任务结果。') }];
}));

/** One layout host for the lifetime of the window. Nothing here dispatches executable work. */
export type SelectionPreview = { token: string; changes: { provider: string; model: string; before: number; after: number; maxTokens: number; references: number; shared: number }[] };
export function createLayoutHost(initial: Language, onDefault: (model: ModelKey, revision: string, catalog?: CatalogView) => void, titleChanged: () => void = () => {}, confirmSelection?: (plan: SelectionPreview) => Promise<boolean>) {
  let language = initial;
  const drafts = new Map<string, ChatDraft>();
  // Only booleans and opaque identities survive a webview switch, not chat payloads.
  const taskChoices = new Map<string, boolean>();
  // Keep browser File handles with their window-local drafts; never use a filesystem path as a capability.
  const localFiles = new Map<string, Map<string, File>>();
  // Retain only the original send identity across same-window remounts.
  const sends: SendLedger = new Map();
  // Never expose an unresolved edit nonce to the iframe or transfer it to another area.
  const editLeases = new Map<string, EditLease>();
  function leaseFor(key: string): EditLease {
    const existing = editLeases.get(key);
    if (existing) return existing;
    const lease: EditLease = {
      id: crypto.randomUUID(), revisions: new Map(),
      forget() {
        if (!lease.refresh && !lease.revisions.size && editLeases.get(key) === lease) editLeases.delete(key);
      },
    };
    editLeases.set(key, lease);
    return lease;
  }
  const areas = new Map<string, ReturnType<typeof layoutArea>>();
  let models: readonly Model[] = [];
  let catalogRevision: string | undefined;
  let defaultModel: Model | undefined;
  let refreshPicker: (() => void) | undefined;
  // Offline samples use the same exclusive two-slot interaction, never desktop IPC.
  const samples = new Map<string, {main: string; parallel: string; entries: Map<string, number>}>();
  function sample(project: string) {
    let state = samples.get(project);
    if (!state) {
      const main = crypto.randomUUID(), parallel = crypto.randomUUID();
      state = { main, parallel, entries: new Map([[main, Date.now()], [parallel, Date.now()]]) };
      samples.set(project, state);
    }
    return state;
  }
  function sampleKey(target: Target) { return sample(target.projectId)[target.chatArea]; }
  function area(target: Target) {
    const key = sampleKey(target);
    let state = areas.get(key);
    if (!state) { state = layoutArea(key, () => models, () => language, titleChanged); areas.set(key, state); }
    return state;
  }
  let refreshOutcomes: ((next: Language) => void) | undefined;
  return {
    drafts, area, sampleKey,
    sampleTitle(target: Target) { return areas.get(sampleKey(target))?.summary().summary ?? ''; },
    sampleList(target: Target) {
      const state = sample(target.projectId);
      return [...state.entries].map(([id, created]) => {
        const detail = areas.get(id)?.summary();
        return { id, summary: detail?.summary || '', lastModified: detail?.lastModified ?? created,
          owner: state.main === id ? 'main' as const : state.parallel === id ? 'parallel' as const : null };
      });
    },
    changeSample(target: Target, id?: string) {
      const state = sample(target.projectId);
      if (area(target).summary().busy) throw '当前工作区还有未结束的任务，请先处理队列。';
      if (id && (!state.entries.has(id) || id === state.main || id === state.parallel)) throw '会话已被占用，请选择其他会话。';
      const next = id ?? crypto.randomUUID();
      if (!id) state.entries.set(next, Date.now());
      state[target.chatArea] = next;
    },
    /** Update synthetic outcomes only; changing locale must not reopen storage or rewrite message bodies. */
    setLanguage(next: Language) {
      if (language !== next) { language = next; refreshOutcomes?.(next); }
    },
    /** Replay a frozen projection once. This port is deliberately separate from the example queue. */
    history(view: AreaView, receive: Output, runtime: RuntimeState | undefined,
      bind: (update?: (state?: RuntimeState) => void) => void, previews: ReturnType<typeof import('./chatImages').chatImages>): ChatPort {
      let ready = false;
      /** Only localized fallback text changes in place when the user switches languages. */
      function update(next: Language) {
        for (const row of view.messages) if (!row.requestTrace?.task && (row.outcome || row.segments.some(s => s.id === 'relay-failed' || s.id === 'relay-unknown'))) {
          receive({ type: 'message/patch', id: row.id, segments: historyRow(row, next, view, previews).segments, historyOnly: true });
        }
      }
      const tasks = historyPort(view, receive);
      const modelPicker = view.state === 'open' && !!view.selection;
      let selected = view.state === 'open' ? view.selection : null;
      let policy = view.state === 'open' ? view.policy : null;
      const areaPolicy = modelPicker && !!policy;
      const destination = { projectId: view.projectId, chatArea: view.chatArea };
      let saving = false;
      let live = true;
      /** Notify only this document and only after a confirmed native write. */
      function savedNotice() {
        if (live) receive({ type: 'toast', level: 'success', text: translator(language)('已保存，下次请求生效。当前请求不变。') });
      }
      /** Restore only the changed control on failure, leaving other in-flight controls disabled. */
      function showControl(field: keyof AreaPolicy) {
        if (!policy || !live) return;
        if (field === 'permissionMode') receive({ type: 'permissionMode/current', mode: policy.permissionMode });
        if (field === 'reasoningEffort') receive({ type: 'reasoningEffort/current', effort: policy.reasoningEffort });
        if (field === 'subagents') receive({ type: 'subagents/current', enabled: policy.subagents === true });
        if (field === 'autoCompact') receive({ type: 'autoCompact/current', enabled: policy.autoCompact });
      }
      const pending = new Set<keyof AreaPolicy>();
      const destinationKey = conversationKey(view, runtime);
      const files = localFiles.get(destinationKey) ?? new Map<string, File>();
      if (areaPolicy) localFiles.set(destinationKey, files);
      const cli = view.state === 'open' && areaPolicy ? executionBridge(view, receive, () => language, workflow => {
        const key = workflow && selected?.taskFlow ? selected.taskFlow : selected?.normal;
        const model = key ? resolve(key) : defaultModel;
        return !saving && !pending.size && model && catalogRevision ?
          { providerId: model.providerId, modelId: model.modelId, revision: catalogRevision } : undefined;
      }, files, pickedFiles, previews, runtime?.generation, leaseFor(`${targetKey(view)}:${view.queue.queueId}`), sends) : undefined;
      bind(cli?.update);
      /** Send a single field rather than a stale copy of the area. Never infer another area's policy. */
      async function changePolicy(field: keyof AreaPolicy, value: unknown) {
        if (!areaPolicy || !live || !ready || !policy || pending.has(field)) return;
        pending.add(field);
        try {
          const saved = await invoke<AreaPolicy>('select_area_policy', { ...destination, change: { field, value } });
          if (!saved || saved[field] !== value) throw new Error('Invalid area receipt');
          policy = { ...policy, [field]: saved[field] };
          savedNotice();
        } catch (reason) {
          if (live) receive({ type: 'toast', level: 'error', text: translator(language)(storageError(reason, '区域设置保存失败，请重新加载后重试。')) });
        } finally { pending.delete(field); showControl(field); }
      }
      /** Resolve by both IDs. A disabled selection must not silently inherit another provider's default. */
      function resolve(key: ModelKey | null | undefined) {
        return key && models.find(item => item.providerId === key.providerId && item.modelId === key.modelId);
      }
      /** Show only the public model list, not endpoints, keys, other area preferences or test results. */
      function refresh() {
        if (!live || !modelPicker || !ready) return;
        const normal = selected?.normal ? resolve(selected.normal) : defaultModel;
        const taskFlow = resolve(selected?.taskFlow);
        const compaction = resolve(selected?.compaction);
        const optional = (item: Model | null | undefined) => ({ enabled: !!item, modelId: item ? `${item.providerId}/${item.modelId}` : '' });
        const unavailable = {
          normal: !!(catalogRevision && selected?.normal && !normal),
          taskFlow: !!(catalogRevision && selected?.taskFlow && !taskFlow),
          compaction: !!(catalogRevision && selected?.compaction && !compaction),
        };
        receive({ type: 'models/snapshot', normalModels: models, taskFlowModels: models, compactionModels: models,
          unavailable, currentNormal: normal ?? null, currentTaskFlow: optional(taskFlow), currentCompaction: optional(compaction) });
        if (!areaPolicy && Object.values(unavailable).some(Boolean)) {
          receive({ type: 'toast', level: 'warn', text: translator(language)('模型不可用，请重新选择。') });
        }
      }
      /** A write is bound to this document's immutable project/area, never the current sidebar focus. */
      async function apply(message: Message) {
        if (saving || !live || !ready || !modelPicker) return;
        const choices = { normal: message.normal, taskFlow: message.taskFlow, compaction: message.compaction } as ModelChoices;
        saving = true;
        try {
          if (!catalogRevision || !resolve(choices.normal) || (choices.taskFlow && !resolve(choices.taskFlow)) || (choices.compaction && !resolve(choices.compaction))) {
            throw '请选择已配置的普通模型，当前区域的选择未更改。';
          }
          const revision = catalogRevision;
          const prior = selected ?? { normal: null, taskFlow: null, compaction: null };
          const args = { ...destination, revision, choices, prior };
          let preview: string | undefined;
          if (prior.compaction?.providerId !== choices.compaction?.providerId || prior.compaction?.modelId !== choices.compaction?.modelId) {
            const impact = await invoke<SelectionPreview>('preview_selection', args);
            if (!live || !impact?.token || !confirmSelection || !await confirmSelection(impact)) return;
            if (!live || catalogRevision !== revision) throw '供应商配置已变化，请重新加载后重试。';
            preview = impact.token;
          }
          const receipt = await invoke<ModelChoices | [ModelChoices, CatalogView]>('select_models', { ...args, preview });
          const saved = Array.isArray(receipt) ? receipt[0] : receipt;
          const next = Array.isArray(receipt) ? checkedCatalog(receipt[1]) : undefined;
          if (!saved?.normal || (['normal', 'taskFlow', 'compaction'] as const).some(field =>
            saved[field]?.providerId !== choices[field]?.providerId || saved[field]?.modelId !== choices[field]?.modelId)) {
            throw new Error('Invalid selection receipt');
          }
          selected = saved;
          if (next && catalogRevision === revision) catalogRevision = next.revision;
          onDefault(saved.normal, revision, next);
          savedNotice();
        } catch (reason) {
          if (live) receive({ type: 'toast', level: 'error', text: translator(language)(storageError(reason, '模型不可用，请重新选择。')) });
        } finally { saving = false; refresh(); }
      }
      /** The CLI writes its session file shortly after it reports a call or its result. */
      async function showTool(message: Message) {
        const status = String(message.status), settled = !['running', 'queued', 'pending'].includes(status);
        const reply = (detail: ReturnType<typeof toolDetail> | null, failed = false) => {
          if (live) receive({ type: 'tool/detail', requestId: message.requestId, detail, failed });
        };
        try {
          for (let left = 4; ; left--) {
            const found = await invoke<Parameters<typeof toolDetail>[0] | null>('tool_detail', { ...destination, call: message.call });
            if (!live) return;
            if (left && (!found || settled && found.content == null)) { await new Promise(done => setTimeout(done, 300)); continue; }
            // Do not register the same large image twice and evict its live preview token.
            return reply(found && toolDetail(found, status, message.hasPreview === true ? undefined : previews));
          }
        } catch { reply(null, true); }
      }
      return {
        desktop: true, modelPicker, areaPolicy, historyMode: view.state === 'archived' ? 'archived' : isScratch(view) ? 'scratch' : 'saved',
        addFiles: cli?.addFiles,
        getState: () => ({ taskChoices, promptLabels }),
        /** Explicit composer and control messages can only reach this open area's native execution port. */
        postMessage(message) {
          if (live && ready && message.type.startsWith('taskHistory/')) { void tasks.post(message); return; }
          if (live && ready && message.type === 'tool/detail') { void showTool(message); return; }
          if (live && ready && message.type === 'clipboard/write') {
            const result = (ok: boolean) => { if (live) receive({ type: 'clipboard/result', requestId: message.requestId, ok }); };
            if (!navigator.clipboard?.writeText || typeof message.text !== 'string') return result(false);
            void navigator.clipboard.writeText(message.text).then(() => result(true), () => result(false));
            return;
          }
          if (live && ready && cli && message.type === 'file/release') {
            if (Array.isArray(message.paths)) for (const path of message.paths) files.delete(path);
            return;
          }
          if (live && ready && cli && (message.type.startsWith('queue/') || ['file/pick', 'file/importClipboardImages', 'user/cancel', 'askUser/answers', 'taskFlow/open', 'taskFlow/restoreChoice', 'context/usage', 'tokenBudget/compactNow'].includes(message.type))) { cli.post(message); return; }
          if (message.type === 'models/applyPair') { void apply(message); return; }
          if (message.type === 'reasoningEffort/select') { void changePolicy('reasoningEffort', message.effort); return; }
          if (message.type === 'permissionMode/select') { void changePolicy('permissionMode', message.mode); return; }
          if (message.type === 'subagents/select') { void changePolicy('subagents', message.enabled); return; }
          if (message.type === 'autoCompact/select') { void changePolicy('autoCompact', message.enabled); return; }
          if (ready || message.type !== 'webview/ready' || !live) return;
          ready = true;
          refreshOutcomes = update;
          // Initial history and its phase evidence come from the same open view.
          // No replay of a historical row can grant the panel a newer queue.
          const initial = cli?.initialRows ?? projectHistory(view, language, previews, runtime?.generation).rows;
          receive({ type: 'session/init', replace: true, historyOnly: true, messages: initial });
          if (view.state === 'open') {
            // A remount may precede the first matching runtime poll. The new
            // document starts read-only; only its own lookup can grant actions.
            const pendingSend = !!cli && sends.has(submissionKey(view));
            if (pendingSend) receive({type:'execution/input',enabled:false,submissionPending:true});
            receive({ type: 'queue/snapshot', snapshot: {...view.queue,generation:runtime?.generation,
              ...(view.queuePending || pendingSend ? {canManage:false}:{}),
              keptStep:keptStep(view,runtime?.generation),keptSteps:keptSteps(view,runtime?.generation)} });
          }
          if (areaPolicy) {
            showControl('permissionMode'); showControl('reasoningEffort'); showControl('autoCompact'); showControl('subagents');
          }
          if (modelPicker) { refreshPicker = refresh; refresh(); }
          cli?.update(runtime);
          cli?.restoreTodos();
        },
        /** Unmounting detaches display only, not the native owner or the process. */
        dispose() {
          live = false;
          tasks.dispose();
          bind(undefined);
          cli?.dispose();
          if (refreshOutcomes === update) refreshOutcomes = undefined;
          if (refreshPicker === refresh) refreshPicker = undefined;
        },
      };
    },
    /** Publish only enabled labels and IDs; never reinitialize the transcript. */
    setProviders(providers: readonly Provider[]) {
      catalogRevision = providers[0]?.revision;
      models = providers.filter(p => p.enabled !== false).flatMap(provider => provider.models.map(modelId => ({
        providerId: provider.id, providerName: provider.name, modelId, displayName: modelName(provider, modelId),
      })));
      const preferred = providers.find(p => p.enabled !== false && p.defaultModel);
      defaultModel = models.find(m => m.providerId === preferred?.id && m.modelId === preferred?.defaultModel);
      refreshPicker?.();
      areas.forEach(state => state.refreshModels());
    },
    /** Mount a new ordered subscription to the original area. */
    open(target: Target, receive: Output) { return area(target).connect(target, receive); },
  };
}
export type LayoutHost = ReturnType<typeof createLayoutHost>;
