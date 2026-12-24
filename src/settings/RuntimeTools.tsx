import { useEffect, useSyncExternalStore } from 'react';
import { Channel, invoke } from '@tauri-apps/api/core';
import { storageError } from '../bridge/storage';
import { useText } from '../i18n/context';
import type { Label, translator } from '../i18n';
import { Icon } from '../shell/Icon';
import { clearUpdates, useRuntimeUpdates } from './runtimeUpdates';
import './runtimeTools.css';

export const names = { cli: 'Claude Code CLI', node: 'Node.js', npx: 'npx' } as const;
export const order = ['cli', 'node', 'npx'] as const;
/** Shown both where tools are first installed and where they are managed. */
export const updateDisclosure: Label = '应用启动后及每 24 小时会联网查询一次组件新版本。仅获取版本信息，不发送账号或项目内容。更新由你手动开始。';
type Versions = {
  components: (string | null)[];
  coreVersion: string; chromium: string | null;
  browser: { name: 'WebKit' | 'WebKitGTK' | 'WebView2'; version: string } | null;
  updated: boolean;
};
type Progress = { phase: 'checking' | 'verifying' | 'reading' | 'browser' }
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
    && /^\d+\.\d+\.\d+$/.test(value.coreVersion) && (value.chromium === null || /^\d+\.\d+\.\d+\.\d+$/.test(value.chromium))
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
async function testBrowser() {
  const versions = view.versions;
  if (view.progress || !versions?.chromium || versions.components.includes(null)) return;
  publish({versions, progress: {phase: 'browser'}});
  try {
    await invoke('test_chromium_window');
    publish({versions, result: 'Chromium 窗口测试通过。'});
  } catch (reason) {
    publish({versions, error: storageError(reason, 'Chromium 启动检测失败，请检查系统兼容性后重试。')});
  }
}
async function update() {
  const before = view.versions;
  if (view.progress || !before || !before.chromium || before.components.includes(null)) return;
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
    if (!valid(versions) || versions.coreVersion !== before.coreVersion || versions.chromium !== before.chromium || versions.components.includes(null)
      || versions.updated !== versions.components.some((v, i) => v !== before.components[i])) throw new Error();
    clearUpdates();
    publish({ versions, result: versions.updated ? '组件已更新。正在运行的会话不受影响，重启应用后全部生效。' : '已是最新兼容版本。' });
  } catch (reason) {
    publish({ versions: before, error: storageError(reason, '未能确认组件更新，请重新检查。') });
  } finally { live = false; }
}

/** Ignore local reads: only a check or install the user started is worth showing outside settings. */
export function useRuntimeProgress() {
  const { progress } = useSyncExternalStore(subscribe, snapshot);
  return progress?.phase === 'reading' || progress?.phase === 'browser' ? undefined : progress;
}
export function progressText(t: ReturnType<typeof translator>, progress: Progress) {
  if (progress.phase === 'browser') return t('正在打开测试窗口，5 秒后自动关闭。');
  return progress.phase === 'downloading'
    ? t('正在下载 {name} · {size} MB', { name: names[progress.component], size: (progress.received / 1_000_000).toFixed(1) })
    : t(progress.phase === 'checking' ? '正在检查更新…' : progress.phase === 'verifying' ? '正在校验并安装…' : '正在检测组件…');
}

export function RuntimeTools({ prepare }: { prepare: () => void }) {
  const t = useText();
  const { versions, progress, result, error } = useSyncExternalStore(subscribe, snapshot);
  const { available } = useRuntimeUpdates();
  // Only this category probes the tools. An operation already in progress keeps its own report.
  useEffect(() => { void readVersions(); }, []);
  const busy = !!progress;
  const missing = !!versions && (!versions.chromium || versions.components.includes(null));
  const status = progress ? progressText(t, progress) : result ? t(result) : undefined;
  return <>
    <h3 id="runtime-heading">{t('本地运行环境')}</h3>
    <section aria-labelledby="runtime-heading" className="settings-card runtime-tools">
      {order.map((key, i) => {
        const installed = versions?.components[i], next = available?.[i];
        return <div key={key} className="preference-row" data-runtime={key}>
          <strong>{names[key]}</strong><span>{versions ? installed ?? t('待安装') : '—'}{installed && next && next !== installed && ` → ${next}`}</span>
        </div>;
      })}
      <div className="preference-row" data-runtime="core">
        <strong>Playwright Core</strong><span>{versions?.coreVersion ?? '—'}</span>
      </div>
      <div className="preference-row" data-runtime="chromium">
        <strong>Chromium</strong><span>{versions ? versions.chromium ?? t('待安装') : '—'}</span>
      </div>
      {versions?.browser && <div className="preference-row" data-runtime="browser">
        <strong>{t('浏览器内核')} · {versions.browser.name}</strong><span>{versions.browser.version}</span>
      </div>}
      <div className="settings-copy runtime-actions">
        <div className="settings-actions">
          <button disabled={busy} onClick={prepare}><Icon name="tools" size={15} />{t('准备本地环境')}</button>
          {!versions && error ? <button onClick={readVersions}><Icon name="retry" size={15}/>{t('重新检测')}</button>
            : <button disabled={busy || !versions || missing} aria-describedby="runtime-note" onClick={update}>
              <Icon name="retry" size={15} />{t('检查更新')}</button>}
          <button disabled={busy || !versions || missing} onClick={testBrowser}>
            <Icon name="preview" size={15}/>{t('测试浏览器窗口')}</button>
        </div>
        <p id="runtime-note">{t(missing ? '请先完成 CLI、Node.js、npx 和 Chromium 的下载与检测。'
          : '检查更新只更新 CLI、Node.js 和 npx。Playwright Core 和 Chromium 版本随应用更新。')}</p>
        {error ? <p role="alert">{t(error)}</p> : status && <p role="status">{status}</p>}
      </div>
    </section>
    <p className="settings-note">{t(updateDisclosure)}</p>
  </>;
}
