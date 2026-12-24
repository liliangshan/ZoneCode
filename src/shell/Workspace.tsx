import { translator, type Label } from '../i18n';
import { VaultProvider } from '../settings/VaultNotice';
import { desktopProject, mergeRuntimes, storageError, type Startup, type StoredProject } from '../bridge/storage';
import { DisplayLanguage, useText } from '../i18n/context';
import { useEffect, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { Onboarding } from '../settings/Onboarding';
import { useSystemControls } from './systemControls';
import { SettingsDialog, type Category } from '../settings/SettingsDialog';
import { RuntimeWatch, useRuntimeUpdates } from '../settings/runtimeUpdates';
import { typography, usePreferences, type Provider } from '../settings/preferences';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { OfficeContext, useOfficeState } from '../bridge/office';
import { createLayoutHost } from '../bridge/layoutHost';
import type { Area } from '../../packages/chat-protocol/index.ts';
import mark from '../mark.png?inline';
import { details, newModel, previewProvider } from '../settings/modelSettings';
import { FileInspector } from './FileInspector';
import { PagePreview } from './PagePreview';
import { RuntimeNotice } from './RuntimeNotice';
import { ChatPane } from './ChatPane';
import { ConversationControls } from './ConversationControls';
import { Icon } from './Icon';
import { PanelDialog, type Panel } from './PanelDialog';
import { CloseDialog, type CloseRequest } from './CloseDialog';
import type { ClosePlan } from './projects';
import { ProjectList } from './ProjectList';
import { ProjectDialog, type ProjectPrompt, type ProjectCommand } from './ProjectActions';
import { ConversationHeading, ConversationTitleDialog, useConversationTitles, type TitleEdit } from './ConversationTitle';
import { displayName, makeExample, targetKey, type Project, type RuntimeState, type Status, type Target } from './projects';

const tools = [
  { id: 'preview', label: '浏览器预览', icon: 'preview', empty: '尚未连接预览页面' },
  { id: 'files', label: '文件目录', icon: 'folder', empty: '尚未读取项目文件' },
  { id: 'changes', label: '本次修改', icon: 'changes', empty: '暂无修改记录' },
] as const;
type Tool = typeof tools[number]['id'];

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

/** Mount native reads only in the expanded section of an open project. Keep the existing preview separate. */
function Inspector({ project, active, shown, toggle, close, openRuntime }: {
  shown: boolean;
  project: Project; active: Tool | null; toggle: (tool: Tool) => void; close: () => void; openRuntime: () => void;
}) {
  const t = useText();
  return <aside hidden={!shown} className="inspector" aria-label={t('项目工具')} id="inspector">
    <div className="inspector-title"><strong className="truncate" title={project.path}>{project.name}</strong>
      <button className="icon-button" onClick={close} title={t('关闭项目工具')} aria-label={t('关闭项目工具')}><Icon name="close" size={15} /></button>
    </div>
    <p className="path" title={project.path}>{project.path}</p>
    <h2 className="section-label">{t('项目工具')}</h2>
    {tools.map(tool => <div key={tool.id}>
      <button className="nav-button" aria-expanded={active === tool.id} aria-controls={`tool-${tool.id}`}
        onClick={() => toggle(tool.id)}><Icon name={tool.icon} />{t(tool.label)}<Icon name="chevron" size={13} /></button>
      <div className="tool-content" id={`tool-${tool.id}`} hidden={active !== tool.id}>
        {project.example || project.archived || project.closing || project.closed ? t(tool.empty)
          : tool.id === 'preview' ? <PagePreview key={project.id} projectId={project.id} active={shown && active === 'preview'} />
          : shown && active === tool.id && <FileInspector key={project.id} project={project} changes={tool.id === 'changes'} />}
      </div>
    </div>)}
    <RuntimeNotice open={openRuntime} />
  </aside>;
}

/** Restore native project identities before mounting the chat. Navigation remains separate from selection. */
export function Workspace({ startup }: { startup: Startup }) {
  const preferences = usePreferences(startup);
  const { prefs } = preferences;
  const t = translator(prefs.language);
  const office = useOfficeState(startup.office);
  const [providers, setProviders] = useState<Provider[] | null>(() => isTauri() ? null : []);
  const [, refreshSampleTitles] = useReducer((n: number) => n + 1, 0);
  const [host] = useState(() => createLayoutHost(prefs.language, (key, revision) => {
    setProviders(rows => rows?.[0]?.revision === revision ? rows.map(row => ({
      ...row, defaultModel: row.id === key.providerId ? key.modelId : null,
    })) : rows);
  }, refreshSampleTitles));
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
    try {
      const reply = await invoke<RuntimeState>('retry_runtime', { projectId, chatArea, generation: slot.generation });
      if (reply.projectId !== projectId || reply.chatArea !== chatArea) throw new Error('Foreign area');
      applyRuntime([reply]);
    } catch {
      applyRuntime([{ ...slot, failure: 'unavailable' }]);
    } finally { pendingRestarts.current.delete(key); }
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
    void invoke<Provider[]>('list_providers').then(rows => setProviders(previous => previous ?? rows), reason => {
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
  const [tool, setTool] = useState<Tool | null>(null);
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
  const right = !!current && (singleSide ? drawer === 'right' : !rightHidden);
  const overlay = (compact && left) || (singleSide && right);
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
  useEffect(() => { setDrawer(null); }, [compact, singleSide]);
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
      const row = desktopProject(saved);
      if (kind === 'restore' || kind === 'reopen') { openProjectRow(row); return; }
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
      if (Array.isArray(rows)) { setProviders(rows); return; }
      if (startup.setup || editing) throw new Error('Invalid catalog receipt');
    }
    setProviders(list => editing ? (list ?? []).map(p => {
      if (p.id !== provider.id) return p;
      const previous = new Map(details(p).map(m => [m.modelId, m]));
      return previewProvider(provider, provider.models.map(id => previous.get(id) ?? newModel(id)));
    }) : [...(list ?? []), provider]);
  }
  /** The renderer can request a single child name; only the native picker supplies the parent path. */
  async function openProject(child?: string) {
    if (!isTauri()) { setPanel('samples'); return; }
    if (busy.current) return;
    busy.current = true;
    setPicking(true);
    setActionError(undefined);
    setPromptError(undefined);
    try {
      const row = await invoke<StoredProject | null>('choose_workspace', { language: prefs.language, ...(child ? { child } : {}) });
      if (row) openProjectRow(desktopProject(row));
    } catch (reason) {
      const label = storageError(reason, '无法访问所选目录，请检查文件夹是否存在和访问权限。');
      if (child) setPromptError(label);
      else { setError(t(label)); setPanel('error'); }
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
    if (singleSide) setDrawer(show ? 'right' : null);
    else setRightHidden(!show);
  }
  /** The prompt only navigates. Installing still needs a click in settings. */
  function openRuntime() { setSettingsStart('runtime'); setPanel('settings'); }
  function closeSettings() { setSettingsStart(undefined); setPanel(null); }
  /** The account, top bar, settings and composer all share a single remote panel. */
  function remote() { setPanel('remote'); }

  const systemWarning = useSystemControls(!!startup.systemEvents, {
    projects, current, target, select, settings: () => setPanel('settings'),
    // Reveal history in an existing sidebar only. Do not cover it with a drawer or focus Restore.
    reveal: row => { if (left && !compact) setReveal({ id: row.id, archived: true, historyOnly: true }); },
    blocked: !!(panel || prompt || closeRequest || guide || picking || editing),
  });
  const warning = preferences.warning || runtimeWarning || systemWarning || navigationWarning;
  return <DisplayLanguage.Provider value={prefs.language}><VaultProvider initial={startup.vault}><OfficeContext.Provider value={office}><div className="workspace-shell" data-left={left} data-right={right}>
    <RuntimeWatch enabled={!!startup.setup && !guide} />
    {warning && panel !== 'settings' && !guide && <div className="language-warning" role="alert">{t(warning)}</div>}
    {overlay && <button className="drawer-shade" aria-label={t('收起浮层')} onClick={() => setDrawer(null)} />}
    {left && <ProjectList projects={projects} target={target} folded={folded} picking={picking} conversationTitle={titles.title}
      projectError={startup.projectError && t(startup.projectError)}
      onOpen={() => openProject()} onCreate={() => { setPromptError(undefined); setPrompt({ kind: 'create' }); }}
      onCommand={command} onReview={reviewClose} reveal={reveal} onRevealed={() => setReveal(undefined)}
      actionError={actionError && { id: actionError.id, message: t(actionError.label) }}
      onSelect={select} onFold={fold} onRetry={retryArea} onRemote={remote}
      preferences={preferences} updates={!!updates.available && !(right && updates.prompt)} onSettings={setPanel} onHide={() => compact ? setDrawer(null) : setLeftHidden(true)} />}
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
          <ConversationControls key={target ? targetKey(target) : 'none'} runtime={runtime} sample={!!current?.example} host={host}
            target={current && !current.archived && !current.closing && !current.closed ? target : null}
            changed={state => { if (state) applyRuntime([state]); else setTarget(old => old && { ...old }); }} />
        </div>
      </header>
      <div className="work-row">
        <main className="center">
          {current && target ? <>
            <ChatPane key={`${target.projectId}:${target.chatArea}:${conversationId ?? ''}:${!!current.archived}:${!!current.closing}`} host={host} providers={providers} target={target} prefs={prefs} dark={dark} onRemote={remote}
              runtime={runtime} onReset={state => applyRuntime([state])} onInspector={!right && !current.archived && !current.closing ? () => showInspector(true) : undefined} onTools={() => setPanel('mcp')} mode={current.example ? 'example' : current.closing ? 'review' : current.archived ? 'archived' : 'open'} />
          </> : <div className="welcome">
            <img alt="" src={mark} width="52" height="52" />
            <h1>ZoneCode</h1>
            <p>{t('打开一个文件夹，开始处理项目。')}</p>
            <button className="primary" onClick={() => openProject()} disabled={picking}><Icon name="folder" size={17} />{t('打开项目')}</button>
          </div>}
        </main>
        {current && <Inspector key={current.id} project={current} active={tool} shown={right} close={() => showInspector(false)} openRuntime={openRuntime}
          toggle={id => setTool(tool === id ? null : id)} />}
      </div>
    </div>
    {editing && editingCurrent && <ConversationTitleDialog edit={editing} host={host} saved={titles.saved}
      close={() => setEditing(current => current === editing ? undefined : current)} />}
    {closeRequest && <CloseDialog request={closeRequest} busy={picking} error={closeError} decide={decideClose} />}
    {prompt && <ProjectDialog prompt={prompt} busy={picking} error={promptError} cancel={() => setPrompt(undefined)}
      submit={name => prompt.kind === 'create' ? openProject(name) : command(prompt.project, prompt.kind, name)} />}
    {guide && startup.setup && <Onboarding region={region} language={preferences.languageChoice}
      changeLanguage={preferences.changeLanguage} warning={preferences.warning} onRegion={setRegion}
      providers={providers} addProvider={addProvider} imported={setProviders} done={states => {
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
    {panel === 'settings' ? <SettingsDialog {...preferences} warning={warning} projects={projects} project={current} target={target} providers={providers}
      initial={settingsStart} prepare={startup.setup ? () => { closeSettings(); setGuide(true); } : undefined}
      providerError={providerError} imported={setProviders} addProvider={addProvider} onClose={closeSettings} /> :
      panel && <PanelDialog panel={panel} project={current} target={target} error={error}
        onSample={sample => openProjectRow(projects.find(p => p.path === sample.path) ?? makeExample(sample))} onClose={() => setPanel(null)} />}
  </div></OfficeContext.Provider></VaultProvider></DisplayLanguage.Provider>;
}
