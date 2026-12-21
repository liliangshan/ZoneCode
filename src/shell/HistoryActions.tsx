import { useText } from '../i18n/context';
import { useLayoutEffect, useRef, useState } from 'react';
import type { LayoutHost } from '../bridge/layoutHost';
import { areaName, type RuntimeState, type Target } from './projects';
import { invoke } from '@tauri-apps/api/core';
import { storageError } from '../bridge/storage';
import { Icon } from './Icon';

type Find = (query: string, index: number) => { position: number; count: number };
const committed = '上下文已重置，新实例尚未就绪。请重试启动。';
const uncertain = '上下文保存结果待核对，请重新读取本区记录。';
const resetDone = '已重置当前区域的上下文，历史记录仍可查看。';

/** Only these rejections belong to reset_context, not every translated IPC error. */
function resetNotice(reason: unknown) {
  switch (reason) {
    case committed:
    case uncertain:
    case '上下文未重置，请刷新本区状态。':
    case '当前区域仍有未结束的任务，上下文未重置。': return reason;
    default: return '上下文重置未确认，请核对本区状态。' as const;
  }
}

/** Local chat actions operate on the selected area's transcript, never the shell's project list. */
export function HistoryActions({ notice, host, target, find, snapshot, runtime, onReset, onRetired, onInspector }: {
  runtime?: RuntimeState; onReset: (state: RuntimeState) => void; onRetired: (generation: number) => void;
  snapshot?: import('../bridge/storage').AreaView;
  onInspector?: () => void; notice: string; host: LayoutHost; target: Target; find: Find;
}) {
  const t = useText();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState<string | null>(null);
  const [result, setResult] = useState({ position: 0, count: 0 });
  const [statusKey, setStatus] = useState<import('../i18n').Label | ''>('');
  const current = useRef(runtime);
  useLayoutEffect(() => {
    current.current = runtime;
    return () => { current.current = undefined; };
  }, [runtime]);
  const [confirmed, setConfirmed] = useState<{ from: number; context?: number }>();
  // A failure may follow the starting receipt. Stop suggesting retry when
  // the replacement is ready. Readiness never proves an uncertain write.
  const replacement = confirmed && runtime && runtime.generation > confirmed.from
    && (confirmed.context === undefined || runtime.contextGeneration === confirmed.context);
  const status = replacement && (statusKey === committed || statusKey === resetDone)
    ? t(runtime.failure ? committed : runtime.executionReady ? resetDone : statusKey)
    : statusKey ? t(statusKey) : '';
  const trigger = useRef<HTMLButtonElement>(null);
  const closingSearch = useRef(false);
  useLayoutEffect(() => {
    // Search replaces the entire menu, including the original keyboard opener.
    if (closingSearch.current && document.activeElement === document.body) trigger.current?.focus({ preventScroll: true });
    closingSearch.current = false;
  }, [query]);

  /** Wrap in both directions and resolve hits against the current, possibly streaming document. */
  function search(text: string | null, index = 0) {
    setOpen(false);
    setStatus('');
    closingSearch.current = text === null;
    setQuery(text);
    setResult(find(text ?? '', index));
  }
  const [busy, setBusy] = useState(false);
  // Return focus before handing off to a picker or IPC. A late result must never move it.
  function dismissMenu() {
    setOpen(false);
    const button = trigger.current;
    if (button?.parentElement?.contains(document.activeElement)) button.focus({ preventScroll: true });
  }
  /** Reset only an idle generation. The native queue version protects against a racing submission. */
  async function reset() {
    dismissMenu();
    if (!snapshot) {
      setStatus(host.area(target).reset() ? '已重置当前区域的上下文，历史记录仍可查看。' : '当前区域仍有未结束的任务，上下文未重置。');
      return;
    }
    if (snapshot.state !== 'open' || !runtime?.executionReady || busy || runtime.failure
      || (runtime.conversationId && runtime.conversationId !== snapshot.queue.queueId)) return;
    const prior = runtime.contextGeneration ?? snapshot.imageContext;
    setBusy(true);
    const version = runtime.queueVersion ?? snapshot.queue.version;
    try {
      const state = await invoke<RuntimeState>('reset_context', {
        target: { ...target, generation: runtime.generation, queueId: snapshot.queue.queueId }, version,
      });
      const latest = current.current;
      if (!latest || latest.generation > state?.generation) return;
      if (state?.projectId !== target.projectId || state.chatArea !== target.chatArea || !Number.isSafeInteger(state.generation)
        || state.generation <= runtime.generation || state.failure !== null || state.conversationId !== snapshot.queue.queueId
        || prior === undefined || !Number.isSafeInteger(prior) || prior < 0
        || !Number.isSafeInteger(state.contextGeneration) || state.contextGeneration !== prior + 1
        || !Number.isSafeInteger(state.queueVersion) || state.queueVersion! < version
        || !(state.status === 'starting' && state.executionReady === false || state.status === 'idle' && state.executionReady === true)) {
        throw new Error('Invalid reset receipt');
      }
      // A poll may have published the same generation and completed its handshake already.
      if (latest.generation < state.generation) onReset(state);
      setConfirmed({from: runtime.generation, context: state.contextGeneration});
      setStatus(resetDone);
    } catch (reason) {
      const latest = current.current;
      if (!latest) return;
      const key = resetNotice(reason);
      if (key === committed || key === uncertain) {
        if (latest.generation === runtime.generation) onRetired(runtime.generation);
        if (key === committed) setConfirmed({from: runtime.generation});
      } else if (latest.generation !== runtime.generation) return;
      setStatus(key);
    } finally { setBusy(false); }
  }
  /** Use the native save picker for committed history, and a local download only for the offline example. */
  async function download() {
    dismissMenu();
    if (snapshot) {
      if (busy) return;
      setBusy(true);
      try {
        const saved = await invoke<boolean>('export_history', { ...target, labels: [t('用户'), t('助手'), t('任务已完成'), t('任务失败'), t('任务已取消'), t('待核对')] });
        if (saved === true) setStatus('Markdown 已导出。');
      } catch (reason) { setStatus(storageError(reason, '无法导出记录。请检查保存位置。')); }
      finally { setBusy(false); }
      return;
    }
    const text = host.area(target).markdown();
    if (!text) { setStatus('当前区域还没有消息可导出。'); return; }
    const link = document.createElement('a');
    link.href = URL.createObjectURL(new Blob([text], { type: 'text/markdown;charset=utf-8' }));
    link.download = `ZoneCode-${t(areaName[target.chatArea])}.md`;
    document.body.append(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(link.href), 0);
  }
  return <div className="layout-notice">
    {query !== null ? <div className="search history-search">
      <Icon name="search" size={14} />
      <input autoFocus aria-label={t('搜索记录')} placeholder={t('搜索记录')} value={query} onChange={e => search(e.target.value)}
        onKeyDown={e => {
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          if (e.key === 'Escape') search(null);
          if (e.key === 'Enter') search(query, result.position - 1 + (e.shiftKey ? -1 : 1));
        }} />
      <output>{result.position}/{result.count}</output>
      <button aria-label={t('上一条')} disabled={!result.count} onClick={() => search(query, result.position - 2)}>↑</button>
      <button aria-label={t('下一条')} disabled={!result.count} onClick={() => search(query, result.position)}>↓</button>
      <button aria-label={t('关闭搜索')} onClick={() => search(null)}><Icon name="close" size={14} /></button>
    </div> : <>
      <span className="truncate" role="status" title={status || notice}>{status || notice}</span>
      <div className="history-actions" onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}
        onKeyDown={e => { if (e.key === 'Escape') dismissMenu(); }}>
        <button className="icon-button" ref={trigger} title={t('聊天菜单')} aria-label={t('聊天菜单')} aria-expanded={open}
          onClick={e => { e.currentTarget.focus(); setStatus(''); setOpen(!open); }}>•••</button>
        {open && <div className="history-menu" onMouseDown={e => e.preventDefault()}>
          <button className="nav-button" onClick={() => search('')}><Icon name="search" />{t('搜索记录')}</button>
          {onInspector && <button className="nav-button" onClick={() => { setOpen(false); onInspector(); }}><Icon name="tools" />{t('项目工具')}</button>}
          <button className="nav-button" disabled={busy} onClick={download}><Icon name="changes" />{t('导出 Markdown')}</button>
          {(!snapshot || (snapshot.state === 'open' && runtime?.executionReady)) && <button className="nav-button" disabled={busy} onClick={reset}><Icon name="retry" />{t('重置上下文')}</button>}
        </div>}
      </div>
    </>}
  </div>;
}
