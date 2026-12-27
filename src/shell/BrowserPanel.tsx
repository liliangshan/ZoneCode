import { invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import type { Area } from '../../packages/chat-protocol/index.ts';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { enqueue, pageAddress, pageKey, type PageEvent } from './browserInput';
import { flushSync } from 'react-dom';
import { Dropdown } from './Dropdown';
import { Icon } from './Icon';
import './preview.css';
import './browser.css';

/** Every tab is a browser of its own. Its number is the one that the AI uses. */
type Tab = { id: string; n: number; url: string; title: string; loading: boolean; errors: number };
type Menu = { box: { x: number; y: number; width: number; height: number }; options: { label: string; selected: boolean; disabled: boolean }[] };
type Chooser = { id: string; kind: 'file' | 'files' | 'folder'; user: boolean };
type Download = { id: string; name: string; state: 'active' | 'saved' | 'failed' | 'denied'; received: number; total: number };
type Device = { name: string; landscape: boolean; width: number; height: number };
type View = { seq: number; current: string | null; page: string | null; frame: string | null; tabs: Tab[]; device?: Device | null; menu?: Menu | null; chooser?: Chooser | null; downloads?: Download[] };
const reports = [['content', '页面内容'], ['source', '页面源码'], ['console', '控制台']] as const;
type Report = typeof reports[number][0];
type Problem = { label: Label; reason?: string };
/** Names of the host, with those that people use. */
const devices = [['iPhone SE (3rd gen)', 'iPhone SE'], ['iPhone 17', 'iPhone 17'], ['iPhone 17 Pro Max', 'iPhone 17 Pro Max'], ['Galaxy S24', 'Galaxy S24'], ['iPad (gen 11)', 'iPad']] as const;
const labels: Record<string, Label> = {
  address: '只能打开完整的 http 或 https 地址。',
  environment: '内置浏览器未就绪，请在设置中检查运行环境。',
  closed: '没有打开的网页。',
  missing: '文件已不在原来的位置。',
  folder: '无法打开文件夹。',
};
const pause = (ms: number) => new Promise(done => setTimeout(done, ms));

/** Page titles, addresses and messages are data of a website. They are shown as text and never as a label. */
function problem(error: unknown): Problem {
  const text = String(error);
  return text.startsWith('page:') ? { label: '操作未完成：{reason}', reason: text.slice(5) } : { label: labels[text] ?? '浏览器已停止，请重新打开网页。' };
}

/** Shows the page that the tools of this chat area work with. The page itself lives in the browser process. */
export function BrowserPanel({ projectId, chatArea }: { projectId: string; chatArea: Area }) {
  const t = useText();
  const slot = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const keys = useRef<HTMLTextAreaElement>(null), address = useRef<HTMLInputElement>(null);
  const size = useRef({ width: 760, height: 600 });
  const queue = useRef<PageEvent[]>([]), sending = useRef(false), held = useRef(false);
  const [view, setView] = useState<Omit<View, 'frame' | 'seq'>>({ current: null, page: null, tabs: [] });
  const [typed, setTyped] = useState<string>(), [fresh, setFresh] = useState(false);
  const [busy, setBusy] = useState(false), [error, setError] = useState<Problem>();
  const [report, setReport] = useState<Report>(), [text, setText] = useState<string>();
  const [image, setImage] = useState<string>(), [copied, setCopied] = useState(false);
  const tab = view.tabs.find(row => row.id === view.current), opened = !!tab;
  const current = useRef<string | null>(null);
  current.current = view.page;
  const device = view.device, [room, setRoom] = useState(size.current);
  // A device keeps its proportions and is made smaller if the panel has no room for it.
  const scale = device ? Math.min(1, room.width / device.width, room.height / device.height) : 1;
  const page = useRef(size.current);
  page.current = device ?? size.current;

  const send = <T,>(action: object) => invoke<T>('browser_action', { projectId, chatArea, action });

  // One request after another. The browser answers with the next change, so an idle page costs nothing.
  useEffect(() => {
    let live = true, after: number | undefined, shown = '';
    async function follow() {
      while (live) {
        if (document.visibilityState !== 'visible') { await pause(300); continue; }
        const rect = slot.current?.getBoundingClientRect();
        if (rect && rect.width > 0 && rect.height > 0) size.current = { width: Math.max(200, Math.round(rect.width)), height: Math.max(150, Math.round(rect.height)) };
        try {
          const next = await invoke<View>('browser_action', { projectId, chatArea, action: { kind: 'view', after: after ?? null, ...size.current } });
          if (!live) return;
          after = next.seq;
          const { frame, seq: _, ...rest } = next, key = JSON.stringify(rest);
          if (key !== shown) { shown = key; flushSync(() => setView(rest)); } // The canvas must exist before its first picture.
          if (frame) await paint(frame);
          await pause(16);
        } catch { await pause(1000); }
      }
    }
    /** Decode first, so that the old picture stays until the new one is complete. */
    async function paint(frame: string) {
      const picture = new Image();
      picture.src = `data:image/jpeg;base64,${frame}`;
      try { await picture.decode(); } catch { return; }
      const target = canvas.current;
      if (!live || !target) return;
      if (target.width !== picture.naturalWidth || target.height !== picture.naturalHeight) { target.width = picture.naturalWidth; target.height = picture.naturalHeight; }
      target.getContext('2d')?.drawImage(picture, 0, 0);
    }
    void follow();
    return () => { live = false; };
  }, [projectId, chatArea]);

  useEffect(() => {
    if (!opened || !slot.current) return;
    const watch = new ResizeObserver(([row]) => { const { width, height } = row!.contentRect; if (width && height) setRoom({ width, height }); });
    watch.observe(slot.current);
    return () => watch.disconnect();
  }, [opened]);

  // With many browsers, the strip scrolls to the one that is shown.
  const strip = useRef<HTMLDivElement>(null);
  useEffect(() => { strip.current?.querySelector('[data-current=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }, [view.current, view.tabs.length, fresh]);

  // A click of the user on an upload button opens the window at once. A request that the AI caused waits.
  const chooser = view.chooser, asked = useRef<string>(undefined);
  useEffect(() => { if (chooser?.user) void pick(chooser); }, [chooser?.id]);
  async function pick({ id, kind }: Chooser) {
    if (asked.current === id) return;
    asked.current = id;
    setError(undefined);
    try { await invoke('browser_choose_files', { projectId, chatArea, chooser: id, kind }); }
    catch (reason) { setError(problem(reason)); }
    finally { asked.current = undefined; }
  }
  async function reveal(download: string) {
    setError(undefined);
    try { await invoke('browser_show_download', { projectId, chatArea, download }); }
    catch (reason) { setError(problem(reason)); }
  }
  async function drop(download: string) {
    try { await send({ kind: 'drop', download }); } catch (reason) { setError(problem(reason)); }
  }

  // A page scrolls, so the listener must be able to stop the panel from doing the same.
  useEffect(() => {
    const field = keys.current;
    if (!field) return;
    const wheel = (e: WheelEvent) => {
      if (e.ctrlKey) return;
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? size.current.height : 1;
      input({ kind: 'wheel', ...point(e), dx: e.deltaX * unit, dy: e.deltaY * unit });
    };
    field.addEventListener('wheel', wheel, { passive: false });
    return () => field.removeEventListener('wheel', wheel);
  }, [opened]);

  // A selection may be dragged beyond the edge of the page and end there.
  useEffect(() => {
    const move = (e: globalThis.MouseEvent) => { if (held.current) input({ kind: 'move', ...point(e), at: Date.now() }); };
    const up = (e: globalThis.MouseEvent) => {
      if (!held.current) return;
      held.current = false;
      input({ kind: 'up', ...point(e), at: Date.now(), button: buttons[e.button] ?? 'left', count: Math.max(1, e.detail) });
    };
    window.addEventListener('mousemove', move); window.addEventListener('mouseup', up);
    return () => { window.removeEventListener('mousemove', move); window.removeEventListener('mouseup', up); };
  }, []);

  // A report belongs to one document. Read again after a navigation.
  useEffect(() => {
    if (!report || !tab || tab.loading) return;
    let live = true;
    setText(undefined); setCopied(false);
    send<{ text: string }>({ kind: report }).then(row => { if (live) setText(String(row.text)); }, reason => { if (live) { setText(''); setError(problem(reason)); } });
    return () => { live = false; };
  }, [report, view.page, tab?.url, tab?.loading, report === 'console' && tab?.errors]);

  function point(e: { clientX: number; clientY: number }) {
    const rect = keys.current?.getBoundingClientRect();
    if (!rect?.width || !rect.height) return { x: 0, y: 0 };
    const at = (value: number, start: number, length: number, full: number) => Math.min(full - 1, Math.max(0, (value - start) / length * full));
    return { x: at(e.clientX, rect.left, rect.width, page.current.width), y: at(e.clientY, rect.top, rect.height, page.current.height) };
  }
  function input(event: PageEvent) {
    enqueue(queue.current, event);
    if (!sending.current) void flush();
  }
  async function flush() {
    sending.current = true;
    while (queue.current.length && current.current) {
      const events = queue.current.splice(0, 100);
      try { await sendRef.current({ kind: 'input', tab: current.current, events }); } catch { queue.current = []; }
    }
    queue.current = [];
    sending.current = false;
  }
  const sendRef = useRef(send);
  sendRef.current = send;

  /** One explicit command at a time. Watching and typing go on meanwhile. */
  async function run(action: object) {
    if (busy) return;
    setBusy(true); setError(undefined); setImage(undefined);
    try { return await send<unknown>(action); }
    catch (reason) { setError(problem(reason)); }
    finally { setBusy(false); }
  }
  async function go() {
    const url = pageAddress(typed ?? tab?.url ?? '');
    if (!url) { setError(problem('address')); return; }
    setTyped(url);
    await run({ kind: 'open', url, fresh });
    setTyped(undefined); setFresh(false);
  }
  /** The page keeps its size behind a report or a screenshot. */
  function show(next?: Report) { setFresh(false); setTyped(undefined); setImage(undefined); setReport(next); }
  async function capture() {
    const result = await run({ kind: 'capture' }) as { image?: unknown } | undefined;
    if (typeof result?.image === 'string') { setCopied(false); setReport(undefined); setImage(`data:image/jpeg;base64,${result.image}`); }
  }
  /** The text has to be promised while the gesture is still valid. */
  async function copy(kind: 'text/plain' | 'image/png', data: Promise<Blob>) {
    try { await navigator.clipboard.write([new ClipboardItem({ [kind]: data })]); setCopied(true); }
    catch { setError({ label: '无法自动复制。' }); }
  }
  const plain = (value: string) => new Blob([value], { type: 'text/plain' });
  /** The clipboard takes no JPEG. */
  async function png(source: string) {
    const picture = new Image();
    picture.src = source;
    await picture.decode();
    const sheet = document.createElement('canvas');
    sheet.width = picture.naturalWidth; sheet.height = picture.naturalHeight;
    sheet.getContext('2d')!.drawImage(picture, 0, 0);
    return new Promise<Blob>((yes, no) => sheet.toBlob(blob => blob ? yes(blob) : no(Error('png')), 'image/png'));
  }

  function mouseDown(e: MouseEvent) {
    e.preventDefault();
    keys.current?.focus({ preventScroll: true });
    held.current = true;
    input({ kind: 'down', ...point(e), at: Date.now(), button: buttons[e.button] ?? 'left', count: Math.max(1, e.detail) });
  }
  function keyDown(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'l') { e.preventDefault(); e.stopPropagation(); address.current?.select(); return; }
    const key = pageKey({ ...e, key: e.key, keyCode: e.keyCode, isComposing: e.nativeEvent.isComposing, altKey: e.altKey, ctrlKey: e.ctrlKey, metaKey: e.metaKey, shiftKey: e.shiftKey });
    if (!key) return;
    e.preventDefault(); e.stopPropagation();
    if (/^(Control|Meta)\+[cx]$/.test(key)) {
      const cut = key.endsWith('x');
      void copy('text/plain', send<{ text: string }>({ kind: 'selection' }).then(row => { if (cut) input({ kind: 'key', key }); return plain(row.text); }));
    } else input({ kind: 'key', key });
  }
  /** Text of an input method, a dead key or a paste. */
  function typedText(field: HTMLTextAreaElement) {
    const value = field.value;
    field.value = '';
    if (value) input({ kind: 'text', text: value });
  }

  const menu = !report && view.menu;
  return <section className="page-preview browser-panel" data-open={opened} aria-busy={busy || tab?.loading}>
    {opened && <div className="browser-tabs" ref={strip} role="group" aria-label={t('已打开的浏览器')}>
      {view.tabs.map(row => <span className="browser-tab" key={row.id} data-current={!fresh && row.id === view.current}>
        <button type="button" aria-pressed={!fresh && row.id === view.current} title={`${t('浏览器 {n}', { n: row.n })}\n${row.title}\n${row.url}`}
          onClick={() => { setTyped(undefined); setFresh(false); void run({ kind: 'select', tab: row.id }); }}><small>{row.n}</small><span className="truncate">{row.title || row.url}</span></button>
        <button type="button" className="icon-button" title={t('关闭浏览器')} aria-label={t('关闭浏览器')} onClick={() => run({ kind: 'close', tab: row.id })}><Icon name="close" size={12} /></button>
      </span>)}
      {fresh && <span className="browser-tab" data-current="true">
        <button type="button" aria-pressed="true" onClick={() => address.current?.focus()}><span className="truncate">{t('新建浏览器')}</span></button>
        <button type="button" className="icon-button" title={t('取消')} aria-label={t('取消')} onClick={() => { setFresh(false); setTyped(undefined); }}><Icon name="close" size={12} /></button>
      </span>}
      <button type="button" className="icon-button" disabled={fresh} title={t('新建浏览器')} aria-label={t('新建浏览器')}
        onClick={() => { show(); setFresh(true); setTyped(''); address.current?.focus(); }}><Icon name="plus" size={14} /></button>
    </div>}
    <form className="preview-address" onSubmit={e => { e.preventDefault(); void go(); }}>
      {opened && !fresh && <>
        <button type="button" className="icon-button back" disabled={busy} title={t('后退')} aria-label={t('后退')} onClick={() => run({ kind: 'move', action: 'back' })}><Icon name="chevron" size={14} /></button>
        <button type="button" className="icon-button" disabled={busy} title={t('前进')} aria-label={t('前进')} onClick={() => run({ kind: 'move', action: 'forward' })}><Icon name="chevron" size={14} /></button>
        <button type="button" className="icon-button" disabled={busy} title={t('刷新')} aria-label={t('刷新')} onClick={() => run({ kind: 'move', action: 'reload' })}><Icon name="retry" size={14} /></button>
      </>}
      <input ref={address} aria-label={t('网页地址')} placeholder="localhost:5173" autoComplete="off" autoCapitalize="off" spellCheck={false}
        value={typed ?? tab?.url ?? ''} title={tab?.url} onChange={e => setTyped(e.target.value)}
        onKeyDown={e => { if (e.key === 'Escape' && !e.nativeEvent.isComposing) { setTyped(undefined); setFresh(false); } }} />
      <button type="submit" disabled={busy || !(typed ?? tab?.url ?? '').trim()}>{t('打开网页')}</button>
    </form>
    {error && <p role="alert">{t(error.label, { reason: error.reason ?? '' })}</p>}
    {chooser && <div className="browser-row" role="status">
      <Icon name="file" size={14} /><span>{t('网页需要您选择文件。')}</span>
      <button type="button" onClick={() => pick(chooser)}>{t(chooser.kind === 'folder' ? '选择文件夹' : '选择文件')}</button>
      <button type="button" className="icon-button" title={t('取消')} aria-label={t('取消')} onClick={() => run({ kind: 'dismiss', chooser: chooser.id })}><Icon name="close" size={12} /></button>
    </div>}
    {!!view.downloads?.length && <ul className="browser-downloads" aria-label={t('下载的文件')}>
      {[...view.downloads].reverse().map(row => <li className="browser-row" key={row.id} data-state={row.state}>
        <Icon name="download" size={14} /><span className="truncate" title={row.name}>{row.name}</span>
        {row.state === 'saved' ? <button type="button" onClick={() => reveal(row.id)}>{t('在文件夹中显示')}</button>
          : <small>{t(row.state === 'active' ? '正在下载' : row.state === 'denied' ? '无法写入「下载」文件夹' : '下载未完成')}{row.state === 'active' && row.received > 0 && ` ${progress(row)}`}</small>}
        <button type="button" className="icon-button" title={t(row.state === 'active' ? '取消下载' : '从列表移除')} aria-label={t(row.state === 'active' ? '取消下载' : '从列表移除')} onClick={() => drop(row.id)}><Icon name="close" size={12} /></button>
      </li>)}
    </ul>}
    {(!opened || fresh) && <p>{t(busy ? '正在启动内置浏览器…' : 'AI 打开的网页会显示在这里，您和 AI 操作的是同一个页面。每个标签都是独立的浏览器，数据互不相通。1 号浏览器保留登录状态，其他的关闭后即清除。')}</p>}
    {opened && <>
      <div className="preview-tools" hidden={fresh}>
        <button aria-pressed={!report && !image} onClick={() => show()}>{t('网页')}</button>
        {reports.map(([id, label]) => <button key={id} aria-pressed={report === id} onClick={() => show(id)}>{t(label)}{id === 'console' && tab.errors > 0 && ` (${tab.errors})`}</button>)}
        <button disabled={busy} aria-pressed={!!image} onClick={capture}>{t('截图')}</button>
        <div className="browser-device">
          <Dropdown hideLabel label={t('模拟设备')} value={device?.name ?? 'desktop'} disabled={busy}
            options={[{ value: 'desktop', label: t('电脑'), dividerAfter: true }, ...devices.map(([value, label]) => ({ value, label }))]}
            onChange={name => { show(); void run({ kind: 'device', device: name, landscape: name !== 'desktop' && !!device?.landscape }); }} />
          {device && <>
            <button type="button" className="icon-button" disabled={busy} aria-pressed={device.landscape} title={t('横屏')} aria-label={t('横屏')}
              onClick={() => { show(); void run({ kind: 'device', device: device.name, landscape: !device.landscape }); }}><Icon name="turn" size={15} /></button>
            <span>{device.width} × {device.height}</span>
          </>}
        </div>
      </div>
      {report ? <div className="browser-report">
        <button className="browser-copy" disabled={!text} onClick={() => copy('text/plain', Promise.resolve(plain(text!)))}>{t(copied ? '已复制' : '复制')}</button>
        <pre tabIndex={0} aria-label={t(reports.find(([id]) => id === report)![1])}>{text === undefined ? t('正在读取…') : text || t('没有内容。')}</pre>
      </div> : null}
      <div className="preview-slot browser-slot" ref={slot} hidden={fresh || !!report || !!image}>
        <div className="browser-screen" data-device={!!device} style={device ? { width: device.width * scale, height: device.height * scale } : undefined}>
          <canvas ref={canvas} aria-hidden="true" />
          <textarea ref={keys} aria-label={t('网页')} autoComplete="off" autoCapitalize="off" autoCorrect="off" spellCheck={false}
            onMouseDown={mouseDown} onContextMenu={e => e.preventDefault()}
            onMouseMove={e => { if (!held.current) input({ kind: 'move', ...point(e), at: Date.now() }); }}
            onKeyDown={keyDown} onInput={e => { if (!(e.nativeEvent as InputEvent).isComposing) typedText(e.currentTarget); }}
            onCompositionEnd={e => typedText(e.currentTarget)} />
          {menu && <div className="browser-menu" role="listbox" style={place(menu.box, page.current, scale)}>
            {menu.options.map((row, index) => <button type="button" role="option" aria-selected={row.selected} disabled={row.disabled} key={index}
              onClick={() => { void run({ kind: 'choose', index }); keys.current?.focus(); }}>{row.label || '\u00a0'}</button>)}
          </div>}
        </div>
      </div>
      {image && <div className="browser-shot">
        <div className="preview-tools">
          <strong>{t('截图')}</strong>
          <button onClick={() => copy('image/png', png(image))}>{t(copied ? '已复制' : '复制')}</button>
          <button className="icon-button" title={t('关闭')} aria-label={t('关闭截图')} onClick={() => show()}><Icon name="close" size={14} /></button>
        </div>
        <img src={image} alt={t('截图')} />
      </div>}
    </>}
  </section>;
}

/** A server does not always say how much there is. */
const progress = ({ received, total }: Download) => total > 0 ? `${Math.min(100, Math.floor(received / total * 100))}%` : `${(received / 1e6).toFixed(1)} MB`;
const buttons = ['left', 'middle', 'right'] as const;

/** Below the field if there is room, otherwise above it. */
function place(at: Menu['box'], full: { width: number; height: number }, scale: number) {
  const box = { x: at.x * scale, y: at.y * scale, width: at.width * scale, height: at.height * scale };
  const page = { width: full.width * scale, height: full.height * scale };
  const left = Math.max(0, Math.min(box.x, page.width - 120)), below = page.height - box.y - box.height;
  const side = below >= 140 || below >= box.y ? { top: Math.max(0, box.y + box.height), maxHeight: Math.max(80, below) }
    : { bottom: Math.max(0, page.height - box.y), maxHeight: Math.max(80, box.y) };
  return { left, minWidth: Math.min(box.width, page.width), maxWidth: page.width - left, ...side };
}
