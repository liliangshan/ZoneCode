import { useOffice } from '../bridge/office';
import { useText } from '../i18n/context';
import mark from '../mark.png?inline';
import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { ProjectMenu, type MenuAnchor, type ProjectCommand } from './ProjectActions';
import type { Area } from '../../packages/chat-protocol/index.ts';
import { Icon } from './Icon';
import { QuickMenu, type QuickAction } from './QuickMenu';
import type { PreferenceProps } from '../settings/preferences';
import { areas, areaName, displayName, labels, reasons, type Project, type Target } from './projects';

interface Props {
  projects: readonly Project[];
  projectError?: string;
  target: Target | null;
  folded: ReadonlySet<string>;
  picking: boolean;
  onFold: (id: string) => void;
  conversationTitle: (project: Project, area: Area) => string | undefined;
  onSelect: (project: Project, area: Area) => void;
  onRetry: (id: string, area: Area) => void;
  onHide: () => void;
  onOpen: () => void;
  onCreate: () => void;
  onReview: (p: Project) => void;
  onCommand: (p: Project, kind: ProjectCommand) => void;
  reveal?: { id: string; archived: boolean; historyOnly?: boolean };
  onRevealed: () => void;
  actionError?: { id: string; message: string };
  onRemote: () => void;
  preferences: PreferenceProps;
  updates?: boolean;
  onSettings: (action: QuickAction) => void;
}

/** Project disclosure and search only affect the navigation tree, never the active destination. */
export function ProjectList({ projects, projectError, target, folded, picking, conversationTitle, onFold, onSelect, onRetry, onHide, onOpen, onRemote, preferences, updates, onSettings, onCreate, onReview, onCommand, reveal, onRevealed, actionError }: Props) {
  const t = useText();
  const { snapshot: { email } } = useOffice();
  const searchInput = useRef<HTMLInputElement>(null);
  const [search, setSearch] = useState('');
  const [archives, setArchives] = useState(false);
  const [showArchivedMatches, setShowArchivedMatches] = useState(true);
  const [anchor, setAnchor] = useState<MenuAnchor>();
  const dismiss = useCallback(() => setAnchor(undefined), []);
  const menuProject = projects.find(row => row.id === anchor?.id);
  const destination = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (!reveal) return;
    if (search) setSearch('');
    if (reveal.archived && !archives) setArchives(true);
    if (search || (reveal.archived && !archives)) return;
    const button = destination.current;
    if (!button || button.disabled) return;
    button.scrollIntoView({ block: 'nearest' });
    if (reveal.archived && !reveal.historyOnly) button.focus({ preventScroll: true });
    onRevealed();
  }, [reveal, search, archives, picking, onRevealed]);
  const term = search.trim().toLocaleLowerCase();
  const matches = term ? projects.filter(p => p.name.toLocaleLowerCase().includes(term) || p.path.toLocaleLowerCase().includes(term)) : projects;
  const visible = matches.filter(p => !p.archived);
  const archived = matches.filter(p => p.archived);
  // Searching reveals archived hits without changing the user's normal disclosure state.
  const archivesOpen = term ? showArchivedMatches && archived.length > 0 : archives;
  function clearSearch() {
    setSearch('');
    searchInput.current?.focus();
  }
  /** Reuse the same routing, disclosure and keyboard controls for both lifecycle groups. */
  function projectRow(p: Project) {
    const name = displayName(p, projects);
    const expanded = !folded.has(p.id);
    const selected = target?.projectId === p.id;
    const focusHere = reveal?.id === p.id;
    const moreLabel = t('{name}的更多操作', { name });
    return <section key={p.id} data-project={p.path} aria-label={p.path} data-archived={p.archived || undefined}
      data-closed={p.closed || undefined} data-pinned={p.pinned || undefined}>
      <div className={`folder-row${selected && !expanded ? ' folded-current' : ''}`}
        onContextMenu={event => {
          const trigger = event.currentTarget.querySelector<HTMLButtonElement>('.more-project');
          if (!trigger || picking) return;
          event.preventDefault();
          setAnchor({ id: p.id, trigger, x: event.clientX, y: event.clientY });
        }}>
        {p.closed ? <span className="closed-indent" /> : <button className="disclosure" aria-label={`${expanded ? t('折叠') : t('展开')} ${name}`} aria-expanded={expanded}
          aria-controls={`areas-${p.id}`} onClick={() => onFold(p.id)}><Icon name="chevron" size={13} /></button>}
        <button className="folder-name" title={p.path} ref={focusHere && !p.archived ? destination : undefined}
          onClick={() => p.closed ? onCommand(p, 'reopen') : onSelect(p, 'main')} disabled={p.closed && picking}>
          <Icon name={p.pinned && !p.archived ? 'pin' : 'folder'}/><span className="truncate">{name}</span>
          {p.closed && <span className="closed-label">{t('已关闭')}</span>}
        </button>
        {!p.closing && !p.example && <button className="icon-button more-project" title={moreLabel} aria-label={moreLabel}
          aria-haspopup="menu" aria-expanded={anchor?.id === p.id} disabled={picking}
          onClick={event => anchor?.id === p.id ? dismiss() : setAnchor({ id: p.id, trigger: event.currentTarget })}>•••</button>}
      </div>
      {actionError?.id === p.id && <div className="runtime-error" role="alert">{actionError.message}<br />{p.path}</div>}
      {!p.closed && <div hidden={!expanded} id={`areas-${p.id}`}>
        {areas.map(area => {
          const status = p.status[area];
          const active = selected && target.chatArea === area;
          const runtime = p.runtimes?.[area];
          const uncertain = runtime?.outcome === 'unknown';
          const problem = uncertain ? t('操作尚未完成。记录已保留，请核对任务结果。') : runtime?.failure && t(reasons[runtime.failure]);
          const waiting = status === 'running' && runtime?.waitingFor;
          const stateLabel = t(waiting === 'permission' ? '等待授权' : waiting === 'question' ? '待回答' : labels[status]);
          const description = problem || (runtime?.pid ? `${stateLabel} · PID ${runtime.pid} · ${runtime.cwd ?? p.path}` : undefined);
          const areaLabel = t(areaName[area]);
          const summary = conversationTitle(p, area);
          const title = summary === undefined ? areaLabel : summary || t('新会话');
          const retryLabel = t('重试{area}', { area: areaLabel });
          return <div className="area-row" data-active={active} key={area}>
            <button className="area-link" data-area={area} aria-current={active ? 'page' : undefined}
              aria-describedby={problem ? `issue-${p.id}-${area}` : undefined}
              title={summary === undefined ? `${p.path} · ${areaLabel}` : `${p.path} · ${areaLabel} · ${title}`} onClick={() => onSelect(p, area)}>
              <span className="area-title"><span className="area-symbol" role="img" aria-label={areaLabel} aria-hidden={summary === undefined} title={areaLabel}><Icon name={area} size={15} /></span>
                <span className="truncate" dir="auto" title={title}>{title}</span>
              </span>
              <span className="small-status" data-status={waiting ? 'waiting' : status} title={description}>{p.closing || uncertain ? t('待核对') : p.archived ? t('只读') : <><span className="dot" />{stateLabel}</>}</span>
            </button>
            {(!uncertain || runtime?.recoveryPending === true) && (status === 'failed' || status === 'missing') && !p.archived && !p.closing && <button className="retry" aria-label={retryLabel} title={p.example ? t('重试示例状态') : retryLabel}
              onClick={() => onRetry(p.id, area)}><Icon name="retry" size={13} /></button>}
            {problem && <span className="runtime-error" id={`issue-${p.id}-${area}`}>{problem}</span>}
          </div>;
        })}
      </div>}
      {p.closing && <button className="nav-button restore-project" disabled={picking} onClick={() => onReview(p)}>
        <Icon name="info" size={14} />{t('核对关闭操作')}</button>}
      {p.archived && <button className="nav-button restore-project" ref={focusHere ? destination : undefined}
        disabled={picking} onClick={() => onCommand(p, 'restore')}><Icon name="retry" size={14} />{t('恢复并打开')}</button>}
    </section>;
  }
  return <aside className="sidebar" aria-label={t('项目导航')} id="projects">
    <div className="sidebar-head">
      <span className="sidebar-brand"><img src={mark} width={28} height={28} alt="" />ZoneCode</span>
      <button className="icon-button" title={t('收起左栏')} aria-label={t('收起左栏')} onClick={onHide}><Icon name="left" /></button>
    </div>
    <div className="project-tools">
      <div className="search">
        <Icon name="search" size={15} />
        <input ref={searchInput} aria-label={t('搜索项目')} placeholder={t('搜索项目或路径')} value={search}
          onChange={event => { setSearch(event.target.value); setShowArchivedMatches(true); }}
          onKeyDown={event => {
            if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (search) { event.stopPropagation(); clearSearch(); }
          }} />
        {search && <button aria-label={t('清空搜索')} title={t('清空搜索')} onClick={clearSearch}><Icon name="close" size={14} /></button>}
      </div>
      <div className="project-open">
        <h2 className="section-label">{t('项目')}</h2>
        <button className="nav-button" onClick={onOpen} disabled={picking}><Icon name="add" size={15} />{t('打开项目')}</button>
        {isTauri() && <button className="icon-button" aria-label={t('新建文件夹')} title={t('新建文件夹')} onClick={onCreate} disabled={picking}><Icon name="plus" /></button>}
      </div>
    </div>
    <div className="project-tree">
      {!visible.length && !archived.length && <p className="empty-list" role={projectError ? 'alert' : undefined}>{projectError ?? (term ? t('没有匹配的项目') : t('暂无项目'))}</p>}
      {visible.map(projectRow)}
      {(!term || archived.length > 0) && <button className="archive nav-button" aria-expanded={archivesOpen}
        onClick={() => term ? setShowArchivedMatches(!archivesOpen) : setArchives(!archives)}>
        <Icon name="archive"/>{t('已归档项目（{count}）', { count: archived.length })}<Icon name="chevron" size={13} />
      </button>}
      {archivesOpen && (archived.length ? archived.map(projectRow) : <p className="empty-list">{t('暂无已归档项目')}</p>)}
    </div>
    {anchor && menuProject && <ProjectMenu project={menuProject} anchor={anchor} dismiss={dismiss}
      run={kind => onCommand(menuProject, kind)} />}
    <div className="sidebar-foot">
      <button onClick={onRemote} className="nav-button office-account" aria-haspopup="dialog" aria-label={email || t('远程办公')}>
        <Icon name="user" size={18} /><span className="truncate">{email || t('远程办公')}</span>
        {email && <span role="tooltip" className="office-email" dir="auto">{email}</span>}
      </button>
      <QuickMenu {...preferences} updates={updates} onAction={onSettings} />
    </div>
  </aside>;
}
