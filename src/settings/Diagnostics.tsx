import { invoke, isTauri } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { areas, areaName, displayName, labels, type Project } from '../shell/projects';

const kinds = { ready: '空闲', cliError: 'CLI 异常', question: '等待回答', authorization: '等待授权',
  succeeded: '任务已完成', failed: '任务失败', cancelled: '任务已取消', unknown: '待核对', notificationError: '提醒未送达',
  todoSaveError: '待办保存未确认' } as const;
type Entry = { at: number; chatArea: typeof areas[number]; kind: keyof typeof kinds };
const issues = { read: '日志读取失败。原记录已保留，请刷新重试。', export: '日志导出失败。原日志已保留，请选择新的 .txt 文件重试。',
  clear: '日志清理结果未确认。聊天记录已保留，请刷新核对。' } as const;

/** Never render the native error object or write log contents supplied by the renderer. */
export function Diagnostics({ projects }: { projects: readonly Project[] }) {
  const t = useText();
  const [rows, setRows] = useState<Entry[]>([]);
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ text: Label; failed?: boolean }>();
  const pending = useRef(false);
  async function run(operation: keyof typeof issues) {
    if (pending.current) return;
    pending.current = true; setBusy(true); setResult(undefined); setConfirm(false);
    try {
      const data = await invoke<Entry[] | null>('diagnostics', { operation });
      if (data === null && operation === 'export') return;
      if (!Array.isArray(data) || data.some(e => !Object.hasOwn(kinds, e.kind) || !areas.includes(e.chatArea) || !Number.isSafeInteger(e.at))) throw new Error();
      setRows(data);
      if (operation !== 'read') setResult({ text: operation === 'clear' ? '日志已清理，聊天记录已保留。' : '日志已导出。' });
    } catch { setResult({ text: issues[operation], failed: true }); }
    finally { pending.current = false; setBusy(false); }
  }
  useEffect(() => { if (isTauri()) void run('read'); }, []);
  if (!isTauri()) return <div className="settings-card settings-copy">{t('浏览器预览 · 未连接桌面端')}</div>;
  return <>
    <h3>{t('CLI 状态')}</h3>
    <section className="settings-card">
      {!projects.length && <div className="settings-copy">{t('暂无项目')}</div>}
      {projects.map(p => <div className="preference-row" key={p.id}><div><strong>{displayName(p, projects)}</strong>
        {areas.map(area => {
          const state = p.runtimes?.[area];
          const status = p.closed ? '已关闭' : p.archived ? '只读' : p.closing || state?.outcome === 'unknown' ? '待核对'
            : state?.waitingFor === 'permission' ? '等待授权' : state?.waitingFor === 'question' ? '等待回答' : labels[p.status[area]];
          return <p key={area}>{t(areaName[area])} · {t(status)}{state?.pid && !p.closed && !p.archived ? ` · PID ${state.pid}` : ''}</p>;
        })}</div></div>)}
    </section>
    <h3>{t('运行与错误日志')}</h3>
    <section className="settings-card settings-copy">
      <p>{t('仅保留本次运行最近 256 条时间、区域和状态。清理日志不会删除聊天记录。')}</p>
      <div className="settings-actions">{confirm ? <>
        <button onClick={() => setConfirm(false)}>{t('取消')}</button>
        <button onClick={() => run('clear')}>{t('确认清理')}</button>
      </> : <>
        <button disabled={busy} onClick={() => run('read')}>{t('刷新')}</button>
        <button disabled={busy || !rows.length} onClick={() => run('export')}>{t('脱敏导出')}</button>
        <button disabled={busy || !rows.length} onClick={() => setConfirm(true)}>{t('清理日志')}</button>
      </>}</div>
      {result && <output role={result.failed ? 'alert' : 'status'}>{t(result.text)}</output>}
      {!busy && !rows.length && !result && <p>{t('暂无日志')}</p>}
      {rows.length > 0 && <div className="system-log" tabIndex={0}>{rows.map((row, i) => <p key={i}>
        <time>{new Date(row.at * 1000).toLocaleTimeString(document.documentElement.lang)}</time> · {t(areaName[row.chatArea])} · {t(kinds[row.kind])}
      </p>)}</div>}
    </section>
  </>;
}
