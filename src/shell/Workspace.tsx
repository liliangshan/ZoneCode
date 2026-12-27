import { translator, type Label } from '../i18n';
import { VaultProvider } from '../settings/VaultNotice';
import { CredentialRequest } from '../settings/CredentialRequest';
import { desktopProject, mergeRuntimes, storageError, type Startup, type StoredProject } from '../bridge/storage';
import { DisplayLanguage, useText } from '../i18n/context';
import { useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { Onboarding } from '../settings/Onboarding';
import { useBrowserOpened, useSystemControls } from './systemControls';
import { SettingsDialog, type Category } from '../settings/SettingsDialog';
import { RuntimeWatch, useRuntimeUpdates } from '../settings/runtimeUpdates';
import { typography, usePreferences, type Provider } from '../settings/preferences';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { OfficeContext, useOfficeState } from '../bridge/office';
import { createLayoutHost, type SelectionPreview } from '../bridge/layoutHost';
import type { Area } from '../../packages/chat-protocol/index.ts';
import mark from '../mark.png?inline';
import { DEFAULT_COMPACTION_CONTEXT, DEFAULT_CONTEXT, details, loadCatalog, newModel, previewProvider, type CatalogView } from '../settings/modelSettings';
import { emptyDock, layout, open, type Dock, type Tab } from './dock/model';
import { PreviewDock } from './dock/PreviewDock';
import { release } from './dock/drag';
import { ChatPane } from './ChatPane';
import { ConversationControls, type ConversationActions } from './ConversationControls';
import { Icon } from './Icon';
import { PanelDialog, type Panel } from './PanelDialog';
import { CloseDialog, type CloseRequest } from './CloseDialog';
import type { ClosePlan } from './projects';
import { ProjectList } from './ProjectList';
import { ProjectDialog, type ProjectPrompt, type ProjectCommand } from './ProjectActions';
import { ConversationHeading, ConversationTitleDialog, useConversationTitles, type TitleEdit } from './ConversationTitle';
import { displayName, makeExample, targetKey, type Project, type RuntimeState, type Status, type Target } from './projects';

/** React to native window size and system appearance changes without replacing the chat. */
function useMedia(query: string) {
  const [matches, setMatches] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const media = matchMedia(query);
    /** Refresh only when a layout threshold is crossed. */
    const sync = () => setMatches(media.matches);
    media.addEventListener('change', sync);
    sync();
    return () => media.removeEventListener('change', sync);
  }, [query]);
  return matches;
}

/** Follow the window width: the right panel shares the room that the chat leaves. */
function useWindowWidth() {
  const [width, setWidth] = useState(() => window.innerWidth);
  useEffect(() => {
    const sync = () => setWidth(window.innerWidth);
    window.addEventListener('resize', sync);
    sync();
    return () => window.removeEventListener('resize', sync);
  }, []);
  return width;
}

function SelectionConfirmation({ plan, decide }: { plan: SelectionPreview; decide: (ok: boolean) => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const t = useText();
  useLayoutEffect(() => {
    const el = dialog.current!; el.showModal(); return () => el.close();
  }, []);
  return <dialog className="panel-dialog model-editor context-editor" ref={dialog} aria-labelledby="selection-impact"
    onCancel={e => { e.preventDefault(); decide(false); }} onKeyDown={e => e.stopPropagation()}>
    <div className="provider-form"><h2 id="selection-impact">{t('确认上下文变更')}</h2>
      {plan.changes.map((row, i) => <div key={i} className="context-impact">
        <strong>{row.provider} / {row.model}</strong><span>{row.before} → {row.after} tokens</span>
        <small>{t('使用区域 {total} 个，其中压缩引用 {count} 个', { total:row.shared, count:row.references })}</small>
        {row.maxTokens > row.after && <small>{t('有 {count} 个模型的最大输出超过新长度，将一并调低至 {length}。', { count:1, length:row.after })}</small>}
      </div>)}
      <div className="settings-actions"><button onClick={() => decide(false)}>{t('取消')}</button>
        <button className="filled" onClick={() => decide(true)}>{t('保存')}</button></div>
    </div>
  </dialog>;
}

/** Restore native project identities before mounting the chat. Navigation remains separate from selection. */
export function Workspace({ startup }: { startup: Startup }) {
  const preferences = usePreferences(startup);
  const { prefs } = preferences;
  const t = translator(prefs.language);
  const office = useOfficeState(startup.office);
  const [catalog, setCatalog] = useState<CatalogView | null>(() => isTauri() ? null : {providers: [], defaultContextLength: DEFAULT_CONTEXT});
  const providers = catalog?.providers ?? null;
  const contextDefault = { length: catalog?.defaultContextLength ?? DEFAULT_CONTEXT, compaction: catalog?.defaultCompactionContextLength ?? DEFAULT_COMPACTION_CONTEXT, revision: catalog?.revision };
  function imported(next: Provider[] | CatalogView) {
    setCatalog(old => Array.isArray(next)
      ? { ...old, providers: next, revision: next[0]?.revision, defaultContextLength: old?.defaultContextLength ?? DEFAULT_CONTEXT }
      : next);
  }
  const [, refreshSampleTitles] = useReducer((n: number) => n + 1, 0);
  const [confirmation, confirm] = useState<{ plan: SelectionPreview; resolve: (ok: boolean) => void }>();
  const [host] = useState(() => createLayoutHost(prefs.language, (key, revision, next) => {
    setCatalog(current => current && current.revision === revision ? next ?? { ...current, providers: current.providers.map(row => ({
      ...row, defaultModel: row.id === key.providerId ? key.modelId : null,
    })) } : current);
  }, refreshSampleTitles, plan => new Promise(resolve => confirm({ plan, resolve }))));
  useLayoutEffect(() => {
    document.documentElement.lang = prefs.language;
    host.setLanguage(prefs.language);
  }, [host, prefs.language]);
  const [projects, setProjects] = useState<Project[]>(startup.projects);
  // Resume an older project-bound wizard when possible. A fresh desktop needs no selected folder.
  const firstProject = useRef(startup.setup?.finished === false
    ? startup.projects.find(p => p.id === startup.setup?.projectId && !p.archived && !p.closed && !p.closing)
    : undefined);
  const [guide, setGuide] = useState(() => startup.setup?.finished === false || !!startup.setup?.repair);
  const [region, setRegion] = useState(startup.setup?.region);
  const observed = projects.some(p => !!p.runtimes && !p.archived);
  const [runtimeWarning, setRuntimeWarning] = useState<Label>();
  const pendingRestarts = useRef(new Set<string>());
  const [restartingKeys, setRestartingKeys] = useState<ReadonlySet<string>>(new Set());
  function markRestarting(key: string, active: boolean) {
    setRestartingKeys(previous => {
      if (previous.has(key) === active) return previous;
      const next = new Set(previous);
      if (active) next.add(key); else next.delete(key);
      return next;
    });
  }
  /** Refresh process facts without opening a chat, touching storage or scheduling another CLI. */
  function applyRuntime(rows: RuntimeState[]) {
    setProjects(previous => {
      const next = previous.map(p => mergeRuntimes(p, rows));
      return next.some((p, i) => previous[i] !== p) ? next : previous;
    });
  }
  useEffect(() => {
    if (!observed) return;
    let live = true;
    let timer: number;
    /** Serialize snapshot requests. Do not let a slow poll delay or repeat a user's retry. */
    async function refresh() {
      let delay = 1500;
      try {
        const rows = await invoke<RuntimeState[]>('runtime_states');
        if (!live) return;
        if (rows.some(row => row.status === 'starting')) delay = 250;
        applyRuntime(rows);
        setRuntimeWarning(undefined);
      } catch {
        if (live) setRuntimeWarning('无法读取进程状态，请重试。');
      } finally {
        if (live) timer = window.setTimeout(refresh, delay);
      }
    }
    timer = window.setTimeout(refresh, 150);
    return () => { live = false; window.clearTimeout(timer); };
  }, [observed]);
  /** Request a retry for the displayed failed generation only. No optimistic PID or idle transition. */
  async function retryArea(projectId: string, chatArea: Area) {
    const project = projects.find(row => row.id === projectId);
    if (project?.example) return retryExample(projectId, chatArea);
    const slot = project?.runtimes?.[chatArea];
    const key = targetKey({ projectId, chatArea });
    if (slot?.failure === 'missing' && startup.setup && !project?.archived && !project?.closing) {
      setGuide(true);
      return;
    }
    if (!slot?.failure || project?.archived || pendingRestarts.current.has(key)) return;
    pendingRestarts.current.add(key);
    markRestarting(key, true);
    try {
      const reply = await invoke<RuntimeState>('retry_runtime', { projectId, chatArea, generation: slot.generation });
      if (reply.projectId !== projectId || reply.chatArea !== chatArea) throw new Error('Foreign area');
      applyRuntime([reply]);
    } catch {
      applyRuntime([{ ...slot, failure: 'unavailable' }]);
    } finally { pendingRestarts.current.delete(key); markRestarting(key, false); }
  }
  /** Restart either a failed slot or an idle live CLI in place without losing the conversation. */
  async function restartArea(projectId: string, chatArea: Area): Promise<Label | undefined> {
    const project = projects.find(row => row.id === projectId);
    if (!project || project.example || project.archived || project.closing || project.closed) return;
    const slot = project.runtimes?.[chatArea];
    const key = targetKey({ projectId, chatArea });
    if (!slot || pendingRestarts.current.has(key)) return;
    if (slot.failure) {
      await retryArea(projectId, chatArea);
      return;
    }
    if (slot.status !== 'idle' || slot.outcome === 'unknown' || slot.recoveryPending) return;
    pendingRestarts.current.add(key);
    markRestarting(key, true);
    try {
      const reply = await invoke<RuntimeState>('restart_runtime', { projectId, chatArea, generation: slot.generation });
      if (reply.projectId !== projectId || reply.chatArea !== chatArea) throw new Error('Foreign area');
      applyRuntime([reply]);
      return undefined;
    } catch (reason) {
      return storageError(reason, '无法重启 CLI，请重试。');
    } finally { pendingRestarts.current.delete(key); markRestarting(key, false); }
  }
  const [target, setTarget] = useState<Target | null>(() => guide ? null : startup.lastWorkspace ?? null);
  const pendingRestore = useRef(guide ? startup.lastWorkspace : null);
  // Serialize writes so a slow earlier selection cannot win after a rapid area switch.
  const navigationWrite = useRef(Promise.resolve());
  const [navigationWarning, setNavigationWarning] = useState<Label>();
  function remember(next: Target) {
    if (startup.lastWorkspace === undefined) return;
    navigationWrite.current = navigationWrite.current.then(() => invoke<void>('remember_workspace', { ...next }))
      .then(() => setNavigationWarning(undefined), () => setNavigationWarning('无法保存上次打开的工作区。'));
  }
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set());
  const [panel, setPanel] = useState<Panel | 'settings' | null>(null);
  const [settingsStart, setSettingsStart] = useState<Category>();
  const updates = useRuntimeUpdates();
  const [providerError, setProviderError] = useState<Label>();
  const catalogRequested = useRef(false);
  const { ui, size } = typography(prefs);
  const catalogTarget = startup.setup && projects.some(p => p.id === target?.projectId && !p.archived && !p.closing && !p.closed);
  useEffect(() => {
    if (providers || catalogRequested.current || (panel !== 'settings' && !catalogTarget)) return;
    catalogRequested.current = true;
    void loadCatalog().then(snapshot => setCatalog(previous => previous ?? snapshot), reason => {
      setProviderError(storageError(reason, '模型配置读取失败。请检查供应商和模型文件，原文件未改动。'));
    });
  }, [panel, providers, catalogTarget]);
  useLayoutEffect(() => { if (providers) host.setProviders(providers); }, [host, providers]);
  const [picking, setPicking] = useState(false);
  const [prompt, setPrompt] = useState<ProjectPrompt>();
  const [closeRequest, setCloseRequest] = useState<CloseRequest>();
  const [closeError, setCloseError] = useState<Label>();
  const [promptError, setPromptError] = useState<Label>();
  const [actionError, setActionError] = useState<{ id: string; label: Label }>();
  const [reveal, setReveal] = useState<{ id: string; archived: boolean; historyOnly?: boolean }>();
  const [error, setError] = useState('');
  const [leftHidden, setLeftHidden] = useState(false);
  const [rightHidden, setRightHidden] = useState(false);
  const [drawer, setDrawer] = useState<'left' | 'right' | null>(null);
  // Tabs last for this run only. Each project keeps its own.
  const [docks, setDocks] = useState<Readonly<Record<string, Dock>>>({});
  const [rightWidth, setRightWidth] = useState<number>();
  const [dragging, setDragging] = useState(false);
  const chatPath = useRef<((path: string) => void) | undefined>(undefined);
  const busy = useRef(false);
  const systemDark = useMedia('(prefers-color-scheme: dark)');
  const dark = prefs.theme === 'system' ? systemDark : prefs.theme === 'dark';
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = dark ? 'dark' : 'light';
    root.style.fontFamily = ui;
    root.style.fontSize = `${size}px`;
  }, [dark, ui, size]);
  const compact = useMedia('(max-width: 679px)');
  const singleSide = useMedia('(max-width: 999px)');
  const current = projects.find(p => p.id === target?.projectId);
  const left = compact ? drawer === 'left' : !leftHidden;
  const windowWidth = useWindowWidth();
  const leftWidth = !compact && left ? 270 : 0;
  const dock = (current && docks[current.id]) ?? emptyDock;
  const rightLayout = layout(windowWidth, leftWidth, dock.tabs.length > 0, rightWidth);
  // Whether tabs would need a drawer here, open or not.
  const tight = layout(windowWidth, leftWidth, true).drawer;
  const right = !!current && (rightLayout.drawer ? drawer === 'right' : !rightHidden);
  const overlay = (compact && left) || (rightLayout.drawer && right);
  const runtime = target && current ? current.runtimes?.[target.chatArea] : undefined;
  const conversationId = target && current?.example ? host.sampleKey(target) : runtime?.conversationId;
  const titles = useConversationTitles(projects, host, !!startup.conversationTitles);
  const [editing, setEditing] = useState<TitleEdit>();
  const currentTitle = current && target ? titles.title(current, target.chatArea) : undefined;
  const canEditTitle = current && target && conversationId && currentTitle !== undefined && !current.archived && !current.closed && !current.closing
    && (current.example || (startup.conversationTitles && runtime && !runtime.recoveryPending && runtime.status !== 'starting'));
  const editTitle = canEditTitle ? () => setEditing({ ...target, queueId: conversationId,
    generation: runtime?.generation, title: currentTitle }) : undefined;
  const editingCurrent = editing && editing.projectId === target?.projectId && editing.chatArea === target.chatArea
    && editing.queueId === conversationId && editing.generation === runtime?.generation && canEditTitle;
  useLayoutEffect(() => {
    if (editing && !editingCurrent) setEditing(undefined);
  }, [editing, editingCurrent]);
  const delays = useRef(new Set<number>());

  useEffect(() => {
    const timers = delays.current;
    return () => timers.forEach(id => window.clearTimeout(id));
  }, []);
  useEffect(() => { setDrawer(null); }, [compact, singleSide, tight]);
  useEffect(() => {
    if (!overlay || panel || prompt || closeRequest || guide) return;
    /** Escape closes the drawer without changing the chat destination. */
    function dismiss(event: KeyboardEvent) {
      if (event.key === 'Escape') setDrawer(null);
    }
    window.addEventListener('keydown', dismiss);
    return () => window.removeEventListener('keydown', dismiss);
  }, [overlay, panel, prompt, closeRequest, guide]);

  /** Only the arrow modifies a folder's disclosure; choosing a row always opens its parent. */
  function fold(id: string) {
    setFolded(previous => {
      const next = new Set(previous);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  }
  /** Resolve a concrete project/area at the user gesture, never by filtered row index. */
  function select(project: Project, chatArea: Area) {
    const nextTarget = { projectId: project.id, chatArea };
    setTarget(nextTarget);
    if (!project.example && !project.archived && !project.closed && !project.closing && !project.pendingRelease && !project.pendingConfirmation) {
      remember(nextTarget);
    }
    setFolded(previous => {
      if (!previous.has(project.id)) return previous;
      const next = new Set(previous);
      next.delete(project.id);
      return next;
    });
    setDrawer(null);
  }
  /** Update one stable identity only after the native writer has committed the requested change. */
  function updateRow(row: Project, removed = false) {
    const previous = projects.find(item => item.id === row.id);
    if (isTauri() && catalog && !row.example && (removed || !previous || previous.closed !== row.closed || previous.archived !== row.archived)) {
      void loadCatalog().then(next => setCatalog(current => current === catalog ? next : current),
        () => setProviderError('供应商配置已变化，请重新加载后重试。'));
    }
    setProjects(previous => {
      const index = previous.findIndex(p => p.id === row.id);
      const next = previous.slice();
      if (removed) return next.filter(p => p.id !== row.id);
      if (index < 0) next.push(row); else next[index] = row;
      if (row.example) return next;
      return next.sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned)
        || (a.name < b.name ? -1 : a.name > b.name ? 1 : a.id.localeCompare(b.id)));
    });
  }
  /** Reveal the existing restore button without opening a chat, reading history or dispatching a command. */
  function locate(row: Project) {
    setReveal({ id: row.id, archived: !!row.archived });
    setFolded(previous => {
      const next = new Set(previous);
      next.delete(row.id);
      return next;
    });
    if (row.archived) {
      if (compact) setDrawer('left'); else setLeftHidden(false);
    }
  }
  /** Reuse the original area state on repeat opens. An archived selection must not replace the active chat. */
  function openProjectRow(row: Project) {
    updateRow(row);
    locate(row);
    if (!row.archived) select(row, 'main');
    setPanel(null);
    setPrompt(undefined);
  }
  const viewEpoch = useRef(0);
  useLayoutEffect(() => { viewEpoch.current++; }, [target, panel, prompt, closeRequest, guide, editing]);
  /** A late folder result may update the list, but cannot take over a different view. */
  function opened(row: StoredProject, epoch: number) {
    const project = desktopProject(row);
    if (epoch !== viewEpoch.current) { updateRow(project); return; }
    openProjectRow(project);
    if (row.detachedCredentials && row.state === 'open' && !row.removed && !row.closing &&
        !row.pendingRelease && !row.pendingConfirmation) setPanel('credentials');
  }
  /** Keep the dialog open after a failed save. Menu failures belong to the original project row. */
  async function command(project: Project, kind: ProjectCommand, name?: string) {
    if (busy.current || project.example) return;
    setActionError(undefined);
    setPromptError(undefined);
    if ((kind === 'rename' || kind === 'remove') && name === undefined) {
      setPrompt({ kind, project });
      return;
    }
    busy.current = true;
    setPicking(true);
    const epoch = viewEpoch.current;
    try {
      const expected = project.archived ? 'archived' : project.closed ? 'closed' : 'open';
      const action = kind === 'rename' ? { kind, name } : { kind };
      const saved = await invoke<StoredProject | { confirmation: ClosePlan; error?: string; pendingGate?: boolean; pendingRelease?: Project['pendingRelease'] }>('project_action', { projectId: project.id, expected, action });
      if ('confirmation' in saved) {
        const plan = saved.confirmation;
        if (plan.projectId !== project.id || plan.intent.kind !== kind || !plan.intent.token) throw '项目状态已变化，请重新打开项目列表。';
        setPrompt(undefined);
        setCloseError(saved.error ? storageError(saved.error, '操作尚未完成。记录已保留，请核对任务结果。') : undefined);
        setCloseRequest({ project, plan, stopping: !!saved.error && saved.pendingGate !== true,
          pendingRelease: saved.pendingRelease === 'stop' ? 'stop' : undefined });
        return;
      }
      const state = kind === 'archive' ? 'archived' : kind === 'close' ? 'closed' :
        kind === 'restore' || kind === 'reopen' ? 'open' : expected;
      if (saved.projectId !== project.id || saved.path !== project.path || !!saved.removed !== (kind === 'remove')
        || (!saved.removed && saved.state !== state)) throw '项目状态已变化，请重新打开项目列表。';
      if (kind === 'restore' || kind === 'reopen') { opened(saved, epoch); return; }
      const row = desktopProject(saved);
      updateRow(row, saved.removed);
      setPrompt(undefined);
      if (kind === 'close' || kind === 'archive' || kind === 'remove') {
        setTarget(current => current?.projectId === project.id ? null : current);
      }
      if (kind === 'archive' || kind === 'rename') locate(row);
    } catch (reason) {
      const label = storageError(reason, '项目保存失败。请检查数据目录和项目配置，源文件未改动。');
      if (prompt) setPromptError(label);
      else setActionError({ id: project.id, label });
    } finally {
      busy.current = false;
      setPicking(false);
    }
  }
  /** Reopen an interrupted decision only on explicit review, never on startup or viewing history. */
  function reviewClose(project: Project) {
    if (busy.current || !project.closing) return;
    const plan = project.pendingConfirmation;
    const pendingRelease = project.pendingRelease;
    if (pendingRelease === 'stop' || pendingRelease === 'review' || pendingRelease === 'cancel') {
      const frozen = plan?.projectId === project.id && plan.intent.token === project.closing.token && plan.intent.kind === project.closing.kind;
      setCloseError(undefined);
      setCloseRequest({project, pendingRelease, review: pendingRelease === 'review',
        plan: frozen ? plan : {projectId: project.id, name: project.name, intent: project.closing, affected: []}});
      return;
    }
    if (plan && plan.projectId === project.id && plan.intent.kind !== 'exit' && plan.intent.kind === project.closing.kind &&
        plan.intent.token === project.closing.token && plan.intent.token) {
      setCloseError('操作尚未完成。记录已保留，请核对任务结果。');
      setCloseRequest({project, plan});
      return;
    }
    setCloseError(undefined);
    setCloseRequest({ project, review: true, plan: { projectId: project.id, name: project.name, intent: project.closing, affected: [] } });
  }
  /** A cancelled decision leaves the mounted chat alone. Never infer completion from a stop request. */
  async function decideClose(confirm: boolean) {
    if (!closeRequest || busy.current) return;
    const { project, plan, review, stopping, pendingRelease } = closeRequest;
    if (!confirm && (review || stopping || pendingRelease)) {
      if (pendingRelease || stopping) updateRow({ ...project, closing: plan.intent, pendingRelease,
        pendingConfirmation: pendingRelease === 'cancel' ? plan : undefined, runtimes: undefined });
      setCloseRequest(undefined);
      return;
    }
    const decision = pendingRelease ?? (!confirm ? 'cancel' : review ? 'review' : 'stop');
    busy.current = true;
    setPicking(true);
    setCloseError(undefined);
    try {
      const saved = await invoke<StoredProject>('resolve_close', { projectId: project.id, token: plan.intent.token, decision });
      if (saved.pendingRelease === decision && saved.projectId === project.id && saved.path === project.path &&
          saved.closing?.token === plan.intent.token && saved.closing.kind === plan.intent.kind && saved.state === 'open' && !saved.removed) {
        setCloseRequest({ ...closeRequest, pendingRelease: decision });
        return;
      }
      const removed = decision === 'stop' && plan.intent.kind === 'remove';
      const state = decision === 'cancel' ? 'open' : decision === 'stop' && plan.intent.kind === 'archive' ? 'archived' : 'closed';
      if (saved.projectId !== project.id || saved.path !== project.path || saved.closing || saved.state !== state || !!saved.removed !== removed) {
        throw '项目状态已变化，请重新打开项目列表。';
      }
      const row = desktopProject(saved);
      updateRow(row, removed);
      setCloseRequest(undefined);
      if (decision !== 'cancel') setTarget(current => current?.projectId === project.id ? null : current);
      if (row.archived) locate(row);
    } catch (reason) {
      if (decision === 'stop') setCloseRequest({ ...closeRequest, stopping: true });
      setCloseError(storageError(reason, '操作尚未完成。记录已保留，请核对任务结果。'));
    } finally {
      busy.current = false;
      setPicking(false);
    }
  }
  /** Publish only public native receipts. A credential is never part of the live catalog. */
  async function addProvider(provider: Provider, key?: string, editing = false) {
    if (isTauri()) {
      const { id, name, protocol, models, revision, baseUrl, enabled } = provider;
      const edit = { id, name, protocol, models, ...(baseUrl ? { baseUrl } : {}), ...(editing ? { revision, enabled: enabled !== false } : {}) };
      const rows = await invoke<Provider[] | null>(editing ? 'edit_provider' : 'add_provider', { provider: edit, ...(key ? { apiKey: key } : {}) });
      if (Array.isArray(rows)) { imported(rows); return; }
      if (startup.setup || editing) throw new Error('Invalid catalog receipt');
    }
    const previous = new Map((editing ? details(provider) : []).map(m => [m.modelId, m]));
    const row = previewProvider(provider, provider.models.map(id => previous.get(id) ?? newModel(id, contextDefault.length)));
    imported(editing ? (providers ?? []).map(p => p.id === provider.id ? row : p) : [...(providers ?? []), row]);
  }
  /** The renderer can request a single child name; only the native picker supplies the parent path. */
  async function openProject() {
    if (!isTauri()) { setPanel('samples'); return; }
    if (busy.current) return;
    busy.current = true;
    setPicking(true);
    setActionError(undefined);
    setPromptError(undefined);
    const epoch = viewEpoch.current;
    try {
      const row = await invoke<StoredProject | null>('choose_workspace', { language: prefs.language });
      if (row) opened(row, epoch);
    } catch (reason) {
      if (epoch !== viewEpoch.current) return;
      setError(t(storageError(reason, '无法访问所选目录，请检查文件夹是否存在和访问权限。'))); setPanel('error');
    } finally {
      busy.current = false;
      setPicking(false);
    }
  }
  /** Demonstrate a single area recovering independently in the explicitly labeled browser sample. */
  function retryExample(id: string, area: Area) {
    /** Update the addressed sample only, even if the user switches before the timer fires. */
    function setStatus(status: Status) {
      setProjects(list => list.map(p => p.id !== id || !p.example ? p : { ...p, status: { ...p.status, [area]: status } }));
    }
    setStatus('starting');
    const timer = window.setTimeout(() => { setStatus('idle'); delays.current.delete(timer); }, 900);
    delays.current.add(timer);
  }
  /** Secondary panes become overlays before the central composer would lose its minimum width. */
  function showInspector(show: boolean) {
    if (rightLayout.drawer) setDrawer(show ? 'right' : null);
    else setRightHidden(!show);
  }
  /** A tab can turn the panel into a drawer. Open it in the form it will have. */
  function changeDock(projectId: string, change: (dock: Dock) => Dock) {
    const next = change(docks[projectId] ?? emptyDock);
    const drawerNext = layout(windowWidth, leftWidth, next.tabs.length > 0, rightWidth).drawer;
    setDocks(previous => ({ ...previous, [projectId]: next }));
    if (drawerNext) setDrawer('right');
    else { setDrawer(null); setRightHidden(false); }
  }
  function openTab(projectId: string, tab: Tab) { changeDock(projectId, dock => open(dock, tab)); }
  /** Hide the drawer only after the browser has taken its picture of the dragged row. */
  function drag(on: boolean) {
    if (on) window.setTimeout(() => setDragging(true));
    else { release(); window.setTimeout(() => setDragging(false)); }
  }
  /** The prompt only navigates. Installing still needs a click in settings. */
  function openRuntime() { setSettingsStart('runtime'); setPanel('settings'); }
  function closeSettings() { setSettingsStart(undefined); setPanel(null); }
  const conversationControls = useRef<ConversationActions>(null);
  const conversationMenu: ConversationActions = {
    create: () => conversationControls.current?.create(),
    list: opener => conversationControls.current?.list(opener),
  };
  /** The account, the gear menu and settings start with this computer, the top bar and the composer with the open project. */
  const device = () => setPanel('device'), remote = () => setPanel('remote');

  const systemWarning = useSystemControls(!!startup.systemEvents, {
    projects, current, target, select, settings: () => setPanel('settings'),
    // Reveal history in an existing sidebar only. Do not cover it with a drawer or focus Restore.
    reveal: row => { if (left && !compact) setReveal({ id: row.id, archived: true, historyOnly: true }); },
    blocked: !!(panel || prompt || closeRequest || guide || picking || editing),
  });
  // The page that the model opens belongs to one chat area. It never takes the user away from another one.
  useBrowserOpened(!!startup.systemEvents, opened => {
    if (!current || !target || targetKey(opened) !== targetKey(target)) return;
    openTab(target.projectId, { id: 'browser' });
  });
  const warning = preferences.warning || runtimeWarning || systemWarning || navigationWarning;
  return <DisplayLanguage.Provider value={prefs.language}><VaultProvider initial={startup.vault}><OfficeContext.Provider value={office}><div className="workspace-shell" data-left={left} data-right={right} data-dragging={dragging}>
    <RuntimeWatch enabled={!!startup.setup && !guide} />
    {warning && panel !== 'settings' && !guide && <div className="language-warning" role="alert">{t(warning)}</div>}
    {overlay && <button className="drawer-shade" aria-label={t('收起浮层')} onClick={() => setDrawer(null)} />}
    {left && <ProjectList projects={projects} target={target} folded={folded} picking={picking} conversationTitle={titles.title}
      projectError={startup.projectError && t(startup.projectError)}
      onOpen={openProject}
      onCommand={command} onReview={reviewClose} reveal={reveal} onRevealed={() => setReveal(undefined)}
      actionError={actionError && { id: actionError.id, message: t(actionError.label) }}
      onSelect={select} onFold={fold} onRetry={retryArea} onRemote={device}
      preferences={preferences} updates={!!updates.available && !(right && !dock.active && updates.prompt)} onSettings={action => action === 'remote' ? device() : setPanel(action)} onHide={() => compact ? setDrawer(null) : setLeftHidden(true)} />}
    <div className="workbench">
      <header className="topbar">
        {!left && <button className="icon-button" aria-label={t('展开左栏')} title={t('展开左栏')} onClick={() => compact ? setDrawer('left') : setLeftHidden(false)}><Icon name="left" /></button>}
        <div className="destination" aria-live="polite">
          {current && target ? <>
            <span className="truncate" title={current.path}>{displayName(current, projects)}</span>
            <span className="slash">/</span>
            <ConversationHeading area={target.chatArea} title={currentTitle} edit={editTitle} />
          </> : <span className="truncate">{t('工作区')}</span>}
        </div>
        <div className="toolbar">
          <button className="remote-button" aria-label={t('远程办公')} title={t('远程办公')} onClick={remote}><Icon name="office" /><span>{t('远程办公')}</span></button>
          <ConversationControls key={target ? targetKey(target) : 'none'} actions={conversationControls} onRemote={remote} runtime={runtime} sample={!!current?.example} host={host}
            areas={current?.runtimes}
            target={current && !current.archived && !current.closing && !current.closed ? target : null}
            changed={state => { if (state) { applyRuntime([state]); if (current && state.chatArea !== target?.chatArea) select(current, state.chatArea); } else setTarget(old => old && { ...old }); }} />
          {current && !right && <button className="icon-button" aria-label={t('展开右栏')} title={t('展开右栏')} onClick={() => showInspector(true)}><Icon name="right" /></button>}
        </div>
      </header>
      <div className="work-row">
        <main className="center">
          {current && target ? <>
            <ChatPane key={`${target.projectId}:${target.chatArea}:${conversationId ?? ''}:${!!current.archived}:${!!current.closing}`} host={host} providers={providers} target={target} prefs={prefs} dark={dark} onRemote={remote}
              pathTarget={chatPath} runtime={runtime} restarting={restartingKeys.has(targetKey(target))} onRestart={() => retryArea(target.projectId, target.chatArea)} onRestartCli={() => restartArea(target.projectId, target.chatArea)} conversations={current.archived || current.closing || current.closed ? undefined : conversationMenu} onInspector={!right && !current.archived && !current.closing ? () => showInspector(true) : undefined} onTools={setPanel} mode={current.example ? 'example' : current.closing ? 'review' : current.archived ? 'archived' : 'open'} />
          </> : <div className="welcome">
            <img alt="" src={mark} width="52" height="52" />
            <h1>ZoneCode</h1>
            <p>{t('打开一个文件夹，开始处理项目。')}</p>
            <button className="primary" onClick={() => openProject()} disabled={picking}><Icon name="folder" size={17} />{t('打开项目')}</button>
          </div>}
        </main>
        {current && target && <PreviewDock key={current.id} project={current} area={target.chatArea} dock={dock} setDock={change => changeDock(current.id, change)}
          shown={right} drawer={rightLayout.drawer} width={rightLayout.width} resize={setRightWidth} collapse={() => showInspector(false)} openRuntime={openRuntime} dragging={drag}
          addPath={!current.archived && !current.closing && !current.closed && (current.example || runtime?.executionReady) ? path => chatPath.current?.(path) : undefined} />}
      </div>
    </div>
    {isTauri() && startup.vault && current && target && runtime && conversationId && runtime.contextGeneration !== undefined &&
      !current.example && !current.archived && !current.closed && !current.closing &&
      !current.pendingConfirmation && !current.pendingRelease && <CredentialRequest
        key={`${targetKey(target)}:${conversationId}:${runtime.generation}:${runtime.contextGeneration}`}
        queueId={conversationId} generation={runtime.generation} contextGeneration={runtime.contextGeneration}
        project={current.name} target={target} navigation={navigationWrite.current}
        blocked={!!(panel || prompt || closeRequest || guide || picking || editing)}
        switchArea={()=>select(current,target.chatArea==='main'?'parallel':'main')}/>}
    {editing && editingCurrent && <ConversationTitleDialog edit={editing} host={host} saved={titles.saved}
      close={() => setEditing(current => current === editing ? undefined : current)} />}
    {confirmation && <SelectionConfirmation plan={confirmation.plan} decide={ok => { confirmation.resolve(ok); confirm(undefined); }} />}
    {closeRequest && <CloseDialog request={closeRequest} busy={picking} error={closeError} decide={decideClose} />}
    {prompt && <ProjectDialog prompt={prompt} busy={picking} error={promptError} cancel={() => setPrompt(undefined)}
      submit={name => command(prompt.project, prompt.kind, name)} />}
    {guide && startup.setup && <Onboarding region={region} language={preferences.languageChoice}
      changeLanguage={preferences.changeLanguage} warning={preferences.warning} onRegion={setRegion}
      providers={providers} addProvider={addProvider} imported={imported} contextDefault={contextDefault} done={states => {
        applyRuntime(states); setGuide(false);
        // A setup/repair screen must not mount a chat until native inheritance completes.
        if (pendingRestore.current) {
          setTarget(pendingRestore.current);
          pendingRestore.current = null;
        } else if (firstProject.current) {
          select(firstProject.current, 'main');
        }
        firstProject.current = undefined;
      }} />}
    {panel === 'settings' ? <SettingsDialog {...preferences} warning={warning} projects={projects} conversationTitle={titles.title} project={current} target={target} navigation={navigationWrite.current} providers={providers}
      initial={settingsStart} prepare={startup.setup ? () => { closeSettings(); setGuide(true); } : undefined}
      providerError={providerError} imported={imported} contextDefault={contextDefault} addProvider={addProvider} onClose={closeSettings} /> :
      panel && <PanelDialog panel={panel} project={current} projects={projects} conversationTitle={titles.title} target={target} navigation={navigationWrite.current} error={error}
        onSample={sample => openProjectRow(projects.find(p => p.path === sample.path) ?? makeExample(sample))} onClose={() => setPanel(null)} />}
  </div></OfficeContext.Provider></VaultProvider></DisplayLanguage.Provider>;
}
