import { useText } from '../i18n/context';
import { useLayoutEffect, useRef, useState } from 'react';
import type { LayoutHost } from '../bridge/layoutHost';
import type { ConversationActions } from './ConversationControls';
import { areaName, canRestartCli, type RuntimeState, type Target } from './projects';
import { invoke } from '@tauri-apps/api/core';
import { storageError } from '../bridge/storage';
import { Icon } from './Icon';

type Find = (query: string, index: number) => { position: number; count: number };

/** Local chat actions operate on the selected area's transcript, never the shell's project list. */
export function HistoryActions({ notice, host, target, find, snapshot, runtime, restarting, onRestartCli, conversations, onInspector }: {
  runtime?: RuntimeState; restarting?: boolean; onRestartCli?: () => Promise<import('../i18n').Label | undefined>; conversations?: ConversationActions;
  snapshot?: import('../bridge/storage').AreaView;
  onInspector?: () => void; notice: string; host: LayoutHost; target: Target; find: Find;
}) {
  const t = useText();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState<string | null>(null);
  const [result, setResult] = useState({ position: 0, count: 0 });
  const [statusKey, setStatus] = useState<import('../i18n').Label | ''>('');
  const status = statusKey ? t(statusKey) : '';
  // The example has no runtime. Its host checks for unfinished tasks on creation.
  const unavailable = !!snapshot && !runtime?.conversationId;
  const running = runtime?.status === 'starting' || runtime?.status === 'running';
  const restartAllowed = !restarting && !!runtime && (
    canRestartCli(runtime) ||
    (runtime.status === 'idle' && !runtime.failure && runtime.outcome !== 'unknown' && !runtime.recoveryPending)
  );
  const restartHint = restarting || runtime?.status === 'starting'
    ? t('CLI 正在启动中。')
    : runtime?.status === 'running'
      ? t('当前工作区还有未结束的任务，请先处理队列。')
      : runtime?.outcome === 'unknown' && !runtime.recoveryPending
        ? t('操作尚未完成。记录已保留，请核对任务结果。')
        : t('重启当前工作区的 CLI，保留会话和记录');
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
      <div className="layout-notice-status">
        <span className="truncate" role="status" title={status || notice}>{status || notice}</span>
        {onRestartCli && <button type="button" className="layout-notice-link" disabled={!restartAllowed} title={restartHint}
          onClick={() => {
            setStatus('');
            void onRestartCli().then(issue => { if (issue) setStatus(issue); });
          }}>{t(restarting ? '重启中…' : '重启 CLI')}</button>}
      </div>
      <div className="history-actions" onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}
        onKeyDown={e => { if (e.key === 'Escape') dismissMenu(); }}>
        <button className="icon-button" ref={trigger} title={t('聊天菜单')} aria-label={t('聊天菜单')} aria-expanded={open}
          onClick={e => { e.currentTarget.focus(); setStatus(''); setOpen(!open); }}>•••</button>
        {open && <div className="history-menu" onMouseDown={e => e.preventDefault()}>
          <button className="nav-button" onClick={() => search('')}><Icon name="search" />{t('搜索记录')}</button>
          {onInspector && <button className="nav-button" onClick={() => { setOpen(false); onInspector(); }}><Icon name="tools" />{t('项目工具')}</button>}
          <button className="nav-button" disabled={busy} onClick={download}><Icon name="changes" />{t('导出 Markdown')}</button>
          {conversations && <>
            <button className="nav-button" disabled={unavailable || running} title={running ? t('当前工作区还有未结束的任务，请先处理队列。') : undefined}
              onClick={() => { dismissMenu(); conversations.create(); }}><Icon name="newChat" />{t('创建新会话')}</button>
            <button className="nav-button" disabled={unavailable} aria-haspopup="dialog" onClick={() => { dismissMenu(); conversations.list(trigger.current); }}><Icon name="conversations" />{t('会话列表')}</button>
          </>}
        </div>}
      </div>
    </>}
  </div>;
}
