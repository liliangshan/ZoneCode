import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from 'react';
import type { Area } from '../../../packages/chat-protocol/index.ts';
import { useText } from '../../i18n/context';
import { BrowserPanel } from '../BrowserPanel';
import { Icon } from '../Icon';
import { PagePreview } from '../PagePreview';
import type { Project } from '../projects';
import { RuntimeNotice } from '../RuntimeNotice';
import { Changes, DiffView } from './Changes';
import { FileTree } from './FileTree';
import { changeTab, close, closeMany, fileTab, open, type Dock, type Tab } from './model';
import { SourceView } from './SourceView';
import { panelId, TabStrip } from './TabStrip';
import './dock.css';

const webTabs = {
  browser: { label: '浏览器', empty: '没有打开的网页。' },
  preview: { label: '浏览器预览', empty: '尚未连接预览页面' },
} as const;

/** Count returns from another application, where the files may have changed. The chat frame does not count. */
function useReturns() {
  const [count, setCount] = useState(0);
  useEffect(() => {
    let away = false, timer = 0;
    const leave = () => { timer = window.setTimeout(() => { away = !document.hasFocus(); }); };
    const enter = () => { window.clearTimeout(timer); if (away) setCount(n => n + 1); away = false; };
    window.addEventListener('blur', leave);
    window.addEventListener('focus', enter);
    return () => { window.clearTimeout(timer); window.removeEventListener('blur', leave); window.removeEventListener('focus', enter); };
  }, []);
  return count;
}

/** The right panel: the project's file tree is pinned first, and opened files/tools appear beside it. */
export function PreviewDock({ project, area, dock, setDock, shown, drawer, width, resize, collapse, openRuntime, addPath, dragging }: {
  project: Project; area: Area; dock: Dock; setDock: (change: (dock: Dock) => Dock) => void; shown: boolean; drawer: boolean;
  width: number; resize: (width?: number) => void; collapse: () => void; openRuntime: () => void;
  addPath?: (path: string) => void; dragging: (on: boolean) => void;
}) {
  const t = useText();
  const [changes, setChanges] = useState(false);
  const [refresh, reload] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const returns = useReturns();
  const panel = useRef<HTMLElement>(null);
  const covered = useCallback((on: boolean) => setMenuOpen(on), []);
  const { tabs, active } = dock;
  const idle = project.example || project.archived || project.closing || project.closed;
  const version = `${refresh}:${returns}:${project.runtimes?.main?.queueVersion}:${project.runtimes?.parallel?.queueVersion}`;
  const again = () => reload(n => n + 1);
  const show = (tab: Tab) => setDock(now => open(now, tab));

  function content(tab: Tab, visible: boolean) {
    const shared = { projectId: project.id, active: visible, version };
    if ('file' in tab) return <SourceView {...shared} path={tab.file} refresh={again} addPath={addPath} openFile={path => show(fileTab(path))} />;
    if ('change' in tab) return <DiffView {...shared} change={tab.change} updated={again} />;
    if (idle) return <p className="dock-empty">{t(webTabs[tab.id].empty)}</p>;
    if (tab.id === 'browser') return visible && <BrowserPanel key={area} projectId={project.id} chatArea={area} />;
    return <PagePreview projectId={project.id} active={visible && !menuOpen} />;
  }
  return <>
    {shown && !drawer && tabs.length > 0 && <Splitter panel={panel} width={width} resize={resize} />}
    <aside hidden={!shown} className="inspector" id="inspector" ref={panel} aria-label={t('项目工具')} data-drawer={drawer} style={{ width }}>
      <TabStrip projectId={project.id} dock={dock} collapse={collapse} addPath={addPath} dragging={dragging} covered={covered}
        show={id => setDock(now => ({ ...now, active: id }))} remove={id => setDock(now => close(now, id))}
        removeMany={(id, bulk) => setDock(now => closeMany(now, id, bulk))} />
      <div className="dock-panel dock-files" id="tool-files" hidden={active !== null} role="tabpanel" aria-label={t('文件目录')}>
        <div className="dock-quick-tools">
          <button className="dock-tool-btn" aria-expanded={changes} aria-controls="tool-changes" onClick={() => setChanges(!changes)}>
            <Icon name="changes" size={13} /><span>{t('本次修改')}</span>
          </button>
          {!idle && <button className="icon-button dock-refresh" title={t('刷新')} aria-label={t('刷新')} onClick={again}><Icon name="retry" size={14} /></button>}
        </div>
        <div className="tool-content dock-changes-box" id="tool-changes" hidden={!changes}>
          {idle ? t('暂无修改记录') : changes && <Changes projectId={project.id} version={version} active={shown && active === null} open={change => show(changeTab(change))} />}
        </div>
        {idle ? <p className="dock-empty">{t('尚未读取项目文件')}</p>
          : <FileTree projectId={project.id} active={shown && active === null} version={version} openFile={path => show(fileTab(path))} addPath={addPath} dragging={dragging} />}
        <RuntimeNotice open={openRuntime} />
      </div>
      {tabs.map(tab => <div key={tab.id} className="dock-panel" id={panelId(tab.id)} role="tabpanel" hidden={active !== tab.id}
        aria-label={'file' in tab ? tab.file : 'change' in tab ? tab.change.path : t(webTabs[tab.id].label)}>
        {content(tab, shown && active === tab.id)}
      </div>)}
    </aside>
  </>;
}

/** Move the edge without rendering on every frame. The width is stored when the pointer lets go. */
function Splitter({ panel, width, resize }: { panel: RefObject<HTMLElement | null>; width: number; resize: (width?: number) => void }) {
  const t = useText();
  const start = useRef<{ x: number; width: number; now: number }>(undefined);
  function move(event: PointerEvent<HTMLDivElement>) {
    const from = start.current, node = panel.current;
    if (!from || !node) return;
    const room = node.parentElement!.clientWidth - 480;
    from.now = Math.round(Math.max(360, Math.min(room, from.width + from.x - event.clientX)));
    node.style.width = `${from.now}px`;
  }
  function stop() {
    const from = start.current;
    start.current = undefined;
    if (from && from.now !== from.width) resize(from.now);
  }
  function key(event: KeyboardEvent) {
    const step = event.key === 'ArrowLeft' ? 16 : event.key === 'ArrowRight' ? -16 : 0;
    if (!step) return;
    event.preventDefault();
    resize(Math.max(360, Math.min(panel.current!.parentElement!.clientWidth - 480, width + step)));
  }
  return <div className="dock-splitter" role="separator" aria-orientation="vertical" tabIndex={0} aria-label={t('调整右栏宽度')} title={t('调整右栏宽度')}
    aria-valuenow={Math.round(width)} aria-valuemin={360} onKeyDown={key} onDoubleClick={() => resize()}
    onPointerDown={event => {
      if (event.button) return;
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      start.current = { x: event.clientX, width, now: width };
    }} onPointerMove={move} onPointerUp={stop} onPointerCancel={stop} />;
}
