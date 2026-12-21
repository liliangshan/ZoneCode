import { invoke } from '@tauri-apps/api/core';
import { useLayoutEffect, useRef, useState } from 'react';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon } from './Icon';
import { CodePreview } from './ShortcutDialog';
import './preview.css';

type Scope = { projectId: string; sessionId: string };
type Bounds = { x: number; y: number; width: number; height: number };
type Action = { kind: 'open'; bounds: Bounds; path: string } | { kind: 'layout'; bounds: Bounds }
  | { kind: 'hide' | 'close' | 'read' | 'capture' | 'reload' | 'back' | 'forward' }
  | { kind: 'navigate'; path: string } | { kind: 'click'; page: string; target: string };
type Report = { page: string; width: number; path: string; title: string; text: string; errors: string[];
  controls: { name: string; target: string }[] };
const unavailable = '预览不可用，页面未验证。请检查入口文件和系统 WebView。文件修改不受影响。';
const notReady = '页面不可见、未就绪或已变化，请重新读取。';
let pending: Promise<unknown> = Promise.resolve();

/** Serialize the single native surface across React unmounts, including close during a slow open. */
function send(scope: Scope, action: Action) {
  const result = pending.then(() => invoke<unknown>('preview_action', { scope, action }));
  pending = result.catch(() => undefined);
  return result;
}

/** The site's return value is untrusted. Only bounded text and opaque identifiers may reach React. */
function report(value: unknown): Report {
  const v = value as Report;
  if (!v || typeof v.page !== 'string' || !/^[a-f0-9]{32}$/.test(v.page) || !Number.isSafeInteger(v.width)
    || ![v.title, v.path, v.text].every(s => typeof s === 'string') || !Array.isArray(v.errors) || !v.errors.every(s => typeof s === 'string')
    || !Array.isArray(v.controls) || v.controls.length > 40 || !v.controls.every(c => typeof c?.name === 'string' && typeof c.target === 'string' && /^[a-f0-9]{24}$/.test(c.target))) throw 'loading';
  return v;
}

/** Extra native surfaces cannot sit above a shell modal or a collapsed panel. Measure in logical pixels. */
function measure(slot: HTMLElement): Bounds | undefined {
  if (document.querySelector('dialog[open]') || document.visibilityState !== 'visible') return;
  const rect = slot.getBoundingClientRect();
  const x = Math.ceil(rect.left), y = Math.ceil(rect.top);
  const width = Math.floor(rect.right) - x, height = Math.floor(rect.bottom) - y;
  if (x < 0 || y < 48 || width < 100 || height < 64 || x + width > innerWidth || y + height > innerHeight) return;
  return { x, y, width, height };
}

/** Keep one live child for this open project. Collapsing only hides it; changing project destroys it. */
export function PagePreview({ projectId, active }: { projectId: string; active: boolean }) {
  const t = useText();
  const slot = useRef<HTMLDivElement>(null);
  const session = useRef<Scope | null>(null);
  const [path, setPath] = useState('index.html');
  const [mobile, setMobile] = useState(false), [opened, setOpened] = useState(false);
  const [busy, setBusy] = useState(false), [error, setError] = useState<Label>();
  const [data, setData] = useState<Report>();
  const [image, setImage] = useState<string>();
  const [width, setWidth] = useState(0);
  const [attempt, retry] = useState(0);
  useLayoutEffect(() => () => {
    const scope = session.current;
    session.current = null;
    if (scope) void send(scope, { kind: 'close' }).catch(() => {});
  }, [projectId]);
  useLayoutEffect(() => {
    const node = slot.current;
    if (!node || !opened) return;
    const scope = session.current ?? { projectId, sessionId: crypto.randomUUID() };
    let live = true, frame = 0, last = '';
    /** Only emit changed geometry. A hidden document cannot initiate navigation. */
    function sync() {
      if (!node || !live) return;
      const bounds = active ? measure(node) : undefined;
      const key = JSON.stringify(bounds ?? null);
      if (last === key) return;
      last = key;
      if (!bounds && !session.current) return;
      const first = !session.current;
      session.current = scope;
      if (bounds) setWidth(bounds.width);
      if (first) setBusy(true);
      const action: Action = !bounds ? { kind: 'hide' } : first ? { kind: 'open', path, bounds } : { kind: 'layout', bounds };
      void send(scope, action).then(() => {
        if (session.current === scope && first) setBusy(false);
      }, reason => {
        if (session.current !== scope) return;
        if (first || reason === 'stale') {
          session.current = null; setOpened(false); setBusy(false);
          setError(reason === 'editedUnverified' ? '文件已修改，预览未启动，页面未验证。请检查系统 WebView 后重试。'
            : reason === 'address' ? '只能打开当前项目内的 HTML 相对路径。' : unavailable);
        } else if (live && bounds) setError(notReady);
      });
    }
    /** Coalesce layout, window and dialog mutations, including opening the project settings. */
    function schedule() { cancelAnimationFrame(frame); frame = requestAnimationFrame(sync); }
    const resize = new ResizeObserver(schedule); resize.observe(node); resize.observe(document.body);
    const dialogs = new MutationObserver(schedule);
    dialogs.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['open', 'data-left', 'data-right'] });
    window.addEventListener('resize', schedule); document.addEventListener('visibilitychange', sync);
    sync();
    return () => {
      live = false; cancelAnimationFrame(frame); resize.disconnect(); dialogs.disconnect();
      window.removeEventListener('resize', schedule); document.removeEventListener('visibilitychange', sync);
    };
  }, [projectId, opened, active, mobile, attempt]);

  /** Never let a previous page's text or screenshot stand in for a later navigation or failed action. */
  async function run(action: Action) {
    const scope = session.current;
    if (!scope || busy || !active) return;
    setBusy(true); setError(undefined); setData(undefined); setImage(undefined);
    try {
      const result = await send(scope, action);
      if (session.current !== scope) return;
      if (action.kind === 'close') { session.current = null; setOpened(false); return; }
      if (action.kind === 'read') {
        const next = report(result);
        setData(next); setPath(next.path.replace(/^\//, ''));
      } else if (action.kind === 'capture') {
        const png = (result as { image?: unknown })?.image;
        if (typeof png !== 'string' || !png.startsWith('data:image/png;base64,iVBOR')) throw 'capture';
        setImage(png);
      } else if (action.kind === 'click') {
        const updated = await send(scope, { kind: 'read' });
        if (session.current === scope) setData(report(updated));
      }
    } catch (reason) {
      if (session.current !== scope) return;
      setError(reason === 'address' ? '只能打开当前项目内的 HTML 相对路径。' : reason === 'capture' ? '未取得当前页面的截图。'
        : ['loading','hidden','stale'].includes(String(reason)) ? notReady : unavailable);
    } finally { setBusy(false); }
  }
  /** Opening a local HTML entry is an explicit user gesture, never a side effect of selecting a project. */
  function go() {
    if (busy || !path.trim()) return;
    if (opened && session.current) void run({ kind: 'navigate', path: path.trim() });
    else { setError(undefined); setOpened(true); retry(v => v + 1); }
  }
  return <section className="page-preview" data-open={opened} data-mobile={mobile} aria-busy={busy}>
    <form className="preview-address" onSubmit={e => { e.preventDefault(); go(); }}>
      {opened && <>
        <button type="button" className="icon-button back" disabled={busy} title={t('后退')} aria-label={t('后退')} onClick={() => run({ kind:'back' })}><Icon name="chevron" size={14}/></button>
        <button type="button" className="icon-button" disabled={busy} title={t('前进')} aria-label={t('前进')} onClick={() => run({ kind:'forward' })}><Icon name="chevron" size={14}/></button>
        <button type="button" className="icon-button" disabled={busy} title={t('刷新')} aria-label={t('刷新')} onClick={() => run({ kind:'reload' })}><Icon name="retry" size={14}/></button>
      </>}
      <input aria-label={t('项目网页路径')} autoComplete="off" spellCheck={false} value={path} title={path} onChange={e => setPath(e.target.value)} />
      <button type="submit" disabled={busy || !path.trim()}>{t('打开网页')}</button>
    </form>
    {error && <p role="alert">{t(error)}</p>}
    {!opened ? <><p>{t('在隔离视图中打开项目内的静态 HTML。仅运行可信项目。')}</p><CodePreview /></> : <>
      <div className="preview-tools">
        <button aria-pressed={mobile} disabled={busy} onClick={() => { setMobile(!mobile); setData(undefined); setImage(undefined); }}>{t(mobile ? '自适应宽度' : '手机宽度')}</button>
        <span>{width} px</span>
        <button disabled={busy} onClick={() => run({kind:'read'})}>{t('读取页面')}</button>
        <button disabled={busy} onClick={() => run({kind:'capture'})}>{t('截图')}</button>
        <button className="icon-button" disabled={busy} aria-label={t('关闭网页')} title={t('关闭网页')} onClick={() => run({kind:'close'})}><Icon name="close" size={14}/></button>
      </div>
      <div className="preview-slot" ref={slot} />
      {(data || image) && <div className="preview-output">
        {data && <><strong>{data.title} · {data.width} px</strong>
          <div className="preview-tools">{data.controls.map(c => <button disabled={busy} key={c.target} onClick={() => run({kind:'click',page:data.page,target:c.target})}>{t('点击：{name}', {name:c.name})}</button>)}</div>
          <details open={data.errors.length > 0}><summary>{t('控制台错误')} ({data.errors.length})</summary><pre>{data.errors.join('\n')}</pre></details>
          <pre>{data.text}</pre></>}
        {image && <img src={image} alt={t('截图')} />}
      </div>}
    </>}
  </section>;
}
