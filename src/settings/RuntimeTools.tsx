import { useEffect, useRef, useSyncExternalStore } from 'react';
import { Channel, invoke } from '@tauri-apps/api/core';
import { storageError } from '../bridge/storage';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import './runtimeTools.css';

const names = { cli: 'Claude Code CLI', node: 'Node.js', npx: 'npx' } as const;
const order = ['cli', 'node', 'npx'] as const;
type Versions = {
  components: (string | null)[];
  browser: { name: 'WebKit' | 'WebKitGTK' | 'WebView2'; version: string } | null;
  updated: boolean;
};
type Progress = { phase: 'checking' | 'verifying' | 'reading' }
  | { phase: 'downloading'; component: keyof typeof names; received: number };
type View = { versions?: Versions; progress?: Progress; error?: Label; result?: Label };

// A download belongs to the window, not a settings tab. Reopening only subscribes
// to the existing operation; it must never authorize another install.
let view: View = {};
const listeners = new Set<() => void>();
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
function publish(next: View) {
  view = next;
  for (const listener of listeners) listener();
}
function snapshot() { return view; }
function valid(value: Versions) {
  return Array.isArray(value?.components) && value.components.length === 3
    && value.components.every(v => v === null || (typeof v === 'string' && /^\d+\.\d+\.\d+$/.test(v)))
    && typeof value.updated === 'boolean' && (value.browser === null || (['WebKit', 'WebKitGTK', 'WebView2'].includes(value.browser?.name)
      && typeof value.browser.version === 'string' && !!value.browser.version.trim()));
}
async function readVersions() {
  if (view.progress) return;
  publish({ versions: view.versions, progress: { phase: 'reading' } });
  try {
    const versions = await invoke<Versions>('runtime_versions');
    if (!valid(versions)) throw new Error();
    publish({ versions });
  } catch { publish({ error: '无法读取版本，请重试。' }); }
}
async function update() {
  const before = view.versions;
  if (view.progress || !before || before.components.includes(null)) return;
  publish({ versions: before, progress: { phase: 'checking' } });
  let live = true;
  try {
    const progress = new Channel<Progress>(event => {
      if (!live || !event) return;
      if (event.phase === 'downloading' && Object.hasOwn(names, event.component) && Number.isSafeInteger(event.received) && event.received > 0)
        publish({ versions: before, progress: event });
      if (event.phase === 'verifying') publish({ versions: before, progress: event });
    });
    const versions = await invoke<Versions>('update_environment', { progress });
    if (!valid(versions) || versions.components.includes(null)
      || versions.updated !== versions.components.some((v, i) => v !== before.components[i])) throw new Error();
    publish({ versions, result: versions.updated ? '组件已更新。正在运行的会话不受影响，重启应用后全部生效。' : '已是最新兼容版本。' });
  } catch (reason) {
    publish({ versions: before, error: storageError(reason, '未能确认组件更新，请重新检查。') });
  } finally { live = false; }
}

export function RuntimeTools({ prepare }: { prepare: () => void }) {
  const t = useText();
  const { versions, progress, result, error } = useSyncExternalStore(subscribe, snapshot);
  const card = useRef<HTMLElement>(null);
  useEffect(() => {
    // Do not start three version probes when someone opens settings just to change a font.
    // The click may have completed between tab mount and the first visibility event.
    // A late read must not replace that operation's result or failure notice.
    if (view.progress) return;
    const initial = view;
    const element = card.current!;
    let live = true;
    const observer = new IntersectionObserver(entries => {
      if (!live || !entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      if (view === initial) void readVersions();
    }, { root: element.closest('.settings-content') });
    observer.observe(element);
    return () => { live = false; observer.disconnect(); };
  }, []);
  const busy = !!progress;
  const status = progress?.phase === 'downloading'
    ? t('正在下载 {name} · {size} MB', { name: names[progress.component], size: (progress.received / 1_000_000).toFixed(1) })
    : progress ? t(progress.phase === 'checking' ? '正在检查更新…' : progress.phase === 'verifying' ? '正在校验并安装…' : '正在检测组件…')
    : result ? t(result) : undefined;
  return <>
    <h3 id="runtime-heading">{t('本地运行环境')}</h3>
    <section ref={card} aria-labelledby="runtime-heading" className="settings-card runtime-tools">
      {order.map((key, i) => <div key={key} className="preference-row" data-runtime={key}>
        <strong>{names[key]}</strong><span>{versions ? versions.components[i] ?? t('待安装') : '—'}</span>
      </div>)}
      {versions?.browser && <div className="preference-row" data-runtime="browser">
        <strong>{t('浏览器内核')} · {versions.browser.name}</strong><span>{versions.browser.version}</span>
      </div>}
      <div className="settings-copy runtime-actions">
        <div className="settings-actions">
          <button disabled={busy} onClick={prepare}><Icon name="tools" size={15} />{t('准备本地环境')}</button>
          {!versions && error ? <button onClick={readVersions}><Icon name="retry" size={15}/>{t('重新检测')}</button>
            : <button disabled={busy || !versions || versions.components.includes(null)} aria-describedby="runtime-note" onClick={update}>
              <Icon name="retry" size={15} />{t('检查更新')}</button>}
        </div>
        <p id="runtime-note">{t(versions?.components.includes(null) ? '请先完成 CLI、Node.js 和 npx 的下载与检测。' : versions?.browser
          ? '检查后自动安装兼容更新。浏览器内核由系统更新。' : '检查后自动安装兼容更新。')}</p>
        {error ? <p role="alert">{t(error)}</p> : status && <p role="status">{status}</p>}
      </div>
    </section>
  </>;
}
