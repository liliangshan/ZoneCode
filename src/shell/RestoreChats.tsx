import { useContext, useEffect, useRef, useState } from 'react';
import { Channel, invoke } from '@tauri-apps/api/core';
import { DisplayLanguage, useText } from '../i18n/context';
import { areaName, type RuntimeState, type Target } from './projects';
import { storageError } from '../bridge/storage';
import type { Label } from '../i18n';

type Source = { key: string; revision: string; title: string; modified: number; imported: boolean; count: number; resume: boolean; partial: boolean };
type Preview = { row: Source; messages: {role: 'user' | 'assistant'; text: string}[] };
type Skipped = { limited: number; unrelated: number; unreadable: number; remaining: number };
type List = { rows: Source[]; skipped?: Skipped };
type Scan = { done: number; total: number; percent: number; row?: Source | null };
type Area = Target['chatArea'];
const stale = '来源记录已变化或不可用，请重新加载。';

/** Scope, preview and destination are separate decisions. Only confirmation writes. */
export function RestoreChats({target, areas, back, done, busy, setBusy}: {
  target: Target; areas: Partial<Record<Area, RuntimeState>>; back: () => void; done: (state: RuntimeState) => void;
  busy: boolean; setBusy: (busy: boolean) => void;
}) {
  const t = useText(), language = useContext(DisplayLanguage);
  const [parent, scope] = useState(false);
  const [area, choose] = useState<Area>(target.chatArea);
  const [list, setList] = useState<List>({rows: []});
  const [scan, setScan] = useState<Scan>();
  const [preview, show] = useState<Preview>();
  const [retry, reload] = useState(0);
  const [reading, read] = useState<string>();
  const [error, fail] = useState<Label>();
  const [resume, setResume] = useState(false);
  const pending = useRef(false), sequence = useRef(0);
  const [binding, bind] = useState<{queueId: string; generation: number}>();
  const current = areas[area];
  function bindArea(id: Area) {
    const destination = areas[id];
    choose(id);
    bind(destination?.conversationId ? { queueId: destination.conversationId, generation: destination.generation } : undefined);
  }
  const blocked = !current?.conversationId || current.status === 'running' || current.status === 'starting' || current.recoveryPending || current.outcome === 'unknown' || !!current.waitingFor;
  const {projectId} = target;
  useEffect(() => {
    const attempt = crypto.randomUUID();
    let active = true, started = false;
    setList({rows: []}); show(undefined); fail(undefined); read(undefined);
    setScan({done: 0, total: 0, percent: 0});
    // Skip StrictMode's discarded mount. Preview and discovery can overlap.
    queueMicrotask(async () => {
      if (!active) return;
      started = true;
      const progress = new Channel<Scan>(update => {
        if (!active) return;
        const row = update.row;
        if (row) setList(prior => ({ rows: [...prior.rows, row].sort((a,b) => b.modified - a.modified) }));
        setScan(update);
      });
      try {
        const result = await invoke<List>('list_external_chats', { projectId, parent, attempt, progress });
        if (!active) return;
        if (!Array.isArray(result?.rows)) throw Error();
        setList(result);
      } catch { if (active) fail('无法加载会话列表。'); }
      finally { if (active) setScan(undefined); active = false; }
    });
    return () => {
      sequence.current++;
      if (active && started) void invoke('cancel_external_scan', {attempt}).catch(() => {});
      active = false;
    };
  }, [projectId, parent, retry]);
  const source = (row:Source) => ({ parent, key:row.key, revision:row.revision });
  async function inspect(row:Source) {
    if (reading || busy || row.imported) return;
    const n = ++sequence.current;
    read(row.key); fail(undefined);
    try {
      const value = await invoke<Preview>('preview_external_chat', {projectId,source:source(row)});
      if (n !== sequence.current) return;
      if (value.row.key !== row.key || value.row.revision !== row.revision || value.row.imported) throw Error();
      bindArea(area); show(value); setResume(value.row.resume);
    } catch { if (n === sequence.current) fail(stale); }
    finally { if (n === sequence.current) read(undefined); }
  }
  async function save() {
    if (busy || blocked || !preview || pending.current || !current?.conversationId) return;
    if (binding?.generation !== current.generation || binding.queueId !== current.conversationId) { fail(stale); return; }
    pending.current = true; setBusy(true); fail(undefined);
    try {
      const next = await invoke<RuntimeState>('change_conversation', {
        target:{ projectId, chatArea:area, generation:current.generation, queueId:current.conversationId },
        source:source(preview.row), resume, conversationId:null,
      });
      if (next?.projectId !== projectId || next.chatArea !== area || !next.conversationId || next.conversationId === current.conversationId || !(next.generation > current.generation)) throw Error();
      done(next);
    } catch (e) { fail(e === stale ? stale : storageError(e,'会话切换失败，请重新打开会话列表。')); }
    finally { pending.current = false; setBusy(false); }
  }
  const skipped = list.skipped;
  const loading = reading ? t('正在加载预览…') : t('正在加载会话…');
  return <div className="conversation-list restore-chats" aria-busy={busy || !!reading}>
    <div className="restore-nav">
      <button disabled={busy} onClick={() => { fail(undefined); if (preview) show(undefined); else back(); }}>{t('返回')}</button>
      <strong>Claude Code</strong>
      <button disabled={busy || !!reading} onClick={() => reload(n => n+1)}>{t('重新加载')}</button>
    </div>
    {!preview && <div className="restore-scope">
      <button aria-pressed={!parent} onClick={() => scope(false)}>{t('当前项目')}</button>
      <button aria-pressed={parent} onClick={() => scope(true)}>{t('上级工作区')}</button>
    </div>}
    {!preview && (scan || reading) && <p className="restore-progress" role="status">
      <span>{loading}{!reading && scan?.total ? ` ${scan.done} / ${scan.total}` : ''}</span>
      <progress aria-label={loading} max={scan?.total || 1}
        value={!reading && scan?.total ? scan.done + scan.percent / 100 : undefined} />
    </p>}
    {error && <p role="alert">{t(error)}</p>}
    {!preview && <>
      {!!skipped?.limited && <p className="restore-skipped">{t('已跳过 {count} 份超限记录（单行 4 MiB、文字 16 MiB 或 10000 条消息）。',{count:skipped.limited})}</p>}
      {!!skipped?.unrelated && <p className="restore-skipped">{t('已跳过 {count} 份目录或会话不匹配的记录。',{count:skipped.unrelated})}</p>}
      {!!skipped?.unreadable && <p className="restore-skipped">{t('已跳过 {count} 份无法读取或没有有效提问的记录。',{count:skipped.unreadable})}</p>}
      {!!skipped?.remaining && <p className="restore-skipped">{t('只检查最近 500 份记录，另有 {count} 份未检查。',{count:skipped.remaining})}</p>}
      {!scan && !error && skipped && !list.rows.length && <p>{t('暂无会话')}</p>}
      {list.rows.map(row => <button className="conversation-item restore-source" key={row.key} disabled={!!reading || row.imported} onClick={() => void inspect(row)}>
        <strong>{row.title || t('新会话')}</strong>
        <time>{new Date(row.modified).toLocaleString(language)} · {reading === row.key ? loading : row.imported ? t('已恢复') : t('{count} 条消息',{count:row.count})}</time>
      </button>)}
    </>}
    {preview && <section className="restore-preview">
      <strong>{preview.row.title || t('新会话')}</strong>
      <small>{t(parent ? '上级工作区' : '当前项目')} · {t('{count} 条消息',{count:preview.row.count})}</small>
      <div className="restore-excerpt">{preview.messages.map((m,i) => <p key={i}><b>{m.role === 'user' ? t('你') : 'Claude'}</b>{m.text}</p>)}</div>
      <p>{t('新建独立会话，只恢复问答文字，不导入工具调用、结果或授权。')}</p>
      {preview.row.partial && <p>{t('已跳过损坏的行。')}</p>}
      {preview.row.resume && <label><input type="checkbox" checked={resume} disabled={busy} onChange={e => setResume(e.target.checked)}/>{t('继续文字上下文，发送新消息时才会带上历史。')}</label>}
      {!resume && <p>{t('仅历史，未恢复 CLI 上下文。')}</p>}
      <div className="restore-scope">{(['main','parallel'] as const).map(id => <button key={id} aria-pressed={id === area} disabled={busy || !areas[id]?.conversationId} onClick={() => bindArea(id)}>{t(areaName[id])}</button>)}</div>
      {blocked && <p>{t('当前工作区还有未结束的任务，请先处理队列。')}</p>}
      <div className="settings-actions"><button className="filled" disabled={busy || !!blocked || error === stale} onClick={() => void save()}>{t(busy ? '正在保存…' : '确认恢复')}</button></div>
    </section>}
  </div>;
}
