import { useContext, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type Ref } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { DisplayLanguage, useText } from '../i18n/context';
import type { Label } from '../i18n';
import { storageError } from '../bridge/storage';
import type { LayoutHost } from '../bridge/layoutHost';
import { areaName, type RuntimeState, type Target } from './projects';
import { Icon } from './Icon';
import { RestoreChats } from './RestoreChats';
import './conversations.css';

type Conversation = { id: string; summary: string; owner: Target['chatArea'] | null; lastModified: number; restoredContext?: boolean };

/** The refusal that no queue can settle. Why the results still wait is explained on the remote page of the folder. */
const undelivered = '此会话还有结果未送达手机，暂不能切换。';

/** The chat menu shares this drawer and its guards instead of keeping a second list. */
export type ConversationActions = { create: () => void; list: (opener: HTMLElement | null) => void };

/** Compare local calendar dates, not elapsed hours across daylight-saving changes. */
function grouped(rows: Conversation[], t: ReturnType<typeof useText>, language: string) {
  const day = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
  const today = day(new Date());
  const groups = new Map<string, Conversation[]>();
  for (const row of [...rows].sort((a, b) => b.lastModified - a.lastModified)) {
    const date = new Date(row.lastModified);
    const age = (today - day(date)) / 86400000;
    const name = age <= 0 ? t('今天') : age === 1 ? t('昨天') : age < 7 ? t('本周') : age < 30 ? t('本月')
      : date.toLocaleDateString(language, { year: 'numeric', month: 'short' });
    const entries = groups.get(name) ?? [];
    entries.push(row); groups.set(name, entries);
  }
  return [...groups];
}

/** A read never switches the CLI. Both actions below are scoped to the original project/area. */
export function ConversationControls({ target, runtime, areas, sample, host, changed, actions, onRemote }: {
  areas?: Partial<Record<Target['chatArea'], RuntimeState>>;
  actions: Ref<ConversationActions>; onRemote: () => void;
  target: Target | null; runtime?: RuntimeState; sample: boolean; host: LayoutHost;
  changed: (state?: RuntimeState) => void;
}) {
  const t = useText(), language = useContext(DisplayLanguage);
  const dialog = useRef<HTMLDialogElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const [open, setOpen] = useState(false);
  const [external, setExternal] = useState(false);
  const [rows, setRows] = useState<Conversation[]>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Label>();
  const pending = useRef(false);
  const enabled = !!target && (sample || !!runtime?.conversationId);
  const blocked = !sample && (runtime?.status === 'starting' || runtime?.status === 'running');
  const projectId = target?.projectId, chatArea = target?.chatArea;
  useLayoutEffect(() => {
    if (!open) return;
    const el = dialog.current!;
    el.showModal();
    return () => {
      el.close();
      opener.current?.focus();
    };
  }, [open]);
  useEffect(() => {
    if (!open || !projectId || !chatArea) return;
    let live = true;
    queueMicrotask(async () => {
      if (!live) return;
      try {
        const result = sample ? host.sampleList({ projectId, chatArea }) : await invoke<Conversation[]>('list_conversations', { projectId });
        if (!Array.isArray(result) || result.some(row => !row.id || typeof row.summary !== 'string' || !Number.isFinite(row.lastModified)
          || (row.owner !== null && row.owner !== 'main' && row.owner !== 'parallel'))) throw Error('Invalid list');
        if (live) setRows(result);
      } catch (reason) {
        if (live) setError(storageError(reason, '无法加载会话列表。'));
      }
    });
    return () => { live = false; };
  }, [open, projectId, chatArea, sample, host]);
  useEffect(() => {
    if (!error || open || error === undelivered) return; // An error with a way out stays until it is used or closed.
    const timer = window.setTimeout(() => setError(undefined), 5000);
    return () => window.clearTimeout(timer);
  }, [error, open]);

  function show(from: HTMLElement | null) {
    if (!enabled || busy) return;
    opener.current = from;
    setError(undefined); setRows(undefined); setExternal(false); setOpen(true);
  }
  useImperativeHandle(actions, () => ({ create: () => void change(), list: show }));

  async function change(row?: Conversation) {
    if (!target || !enabled || pending.current || blocked || row?.owner) return;
    pending.current = true; setBusy(true); setError(undefined);
    try {
      if (sample) {
        host.changeSample(target, row?.id);
        changed();
      } else if (runtime?.conversationId) {
        const state = await invoke<RuntimeState>('change_conversation', {
          target: { ...target, generation: runtime.generation, queueId: runtime.conversationId }, conversationId: row?.id ?? null,
        });
        if (state?.projectId !== target.projectId || state.chatArea !== target.chatArea || !Number.isSafeInteger(state.generation)
          || state.generation <= runtime.generation || !state.conversationId || state.conversationId === runtime.conversationId
          || (row && state.conversationId !== row.id)) throw Error('Stale conversation');
        changed(state);
      }
      // The chat pane is replaced in this commit, along with its menu button.
      opener.current = trigger.current;
      setOpen(false);
    } catch (reason) {
      setError(storageError(reason, '会话切换失败，请重新打开会话列表。'));
    } finally { pending.current = false; setBusy(false); }
  }

  /** Leave the focus on the control bar first. A closing drawer does the same, and the panel returns it there. */
  function dismiss() { trigger.current?.focus(); setError(undefined); setOpen(false); }
  const why = error === undelivered && <button className="conversation-why" onClick={() => { dismiss(); onRemote(); }}>{t('查看原因')}</button>;

  return <>
    <button ref={trigger} className="icon-button" title={t('切换会话')} aria-label={t('切换会话')} aria-haspopup="dialog" aria-expanded={open}
      disabled={!enabled || busy} onClick={() => show(trigger.current)}><Icon name="conversations" /></button>
    <button className="icon-button" title={t(blocked ? '当前工作区还有未结束的任务，请先处理队列。' : '新建会话')} aria-label={t('新建会话')}
      disabled={!enabled || busy || blocked} onClick={() => void change()}><Icon name="newChat" /></button>
    {!open && error && <div className="conversation-error" role="alert"><span>{t(error)} {why}</span>
      {why && <button className="icon-button" aria-label={t('关闭')} title={t('关闭')} onClick={dismiss}><Icon name="close" size={13} /></button>}
    </div>}
    {open && <dialog className="conversation-drawer" ref={dialog} aria-labelledby="conversation-title" onCancel={e => { e.preventDefault(); if (!busy) setOpen(false); }}
      onClick={e => { if (!busy && e.target === e.currentTarget && e.clientX < e.currentTarget.getBoundingClientRect().left) setOpen(false); }}
      onClose={() => setError(undefined)}>
      <header className="dialog-top"><h2 id="conversation-title">{t('会话列表')}</h2>
        <button className="icon-button" disabled={busy} aria-label={t('关闭')} title={t('关闭')} onClick={() => setOpen(false)}><Icon name="close" size={15}/></button>
      </header>
      {external && target && areas ? <RestoreChats target={target} areas={areas} busy={busy} setBusy={setBusy}
        back={() => setExternal(false)} done={state => { changed(state); opener.current = trigger.current; setOpen(false); }} /> : <>
      {!sample && target && areas && <button className="restore-entry" disabled={busy} onClick={() => setExternal(true)}>{t('从 Claude Code 恢复')}</button>}
      <div className="conversation-list" aria-live="polite" aria-busy={busy}>
        {error ? <p role="alert">{t(error)} {why}</p> : blocked && <p>{t('当前工作区还有未结束的任务，请先处理队列。')}</p>}
        {!rows && !error && <p>{t('正在加载会话…')}</p>}
        {rows?.length === 0 && <p>{t('暂无会话')}</p>}
        {rows && grouped(rows, t, language).map(([name, entries]) => <section key={name}>
          <h3>{name}</h3>
          {entries.map(item => {
            const current = item.owner === chatArea;
            const label = item.summary || t('新会话');
            const time = new Date(item.lastModified);
            const owner = item.owner && t(areaName[item.owner]);
            return <button key={item.id} className="conversation-item" disabled={busy || blocked || !!item.owner}
              aria-current={current ? 'true' : undefined} title={[label, owner, time.toLocaleString(language)].filter(Boolean).join(' · ')}
              onClick={() => void change(item)}>
              <span className="conversation-dot"/><span className="truncate">{label}{item.restoredContext !== undefined && <small className="restore-mark">Claude Code{!item.restoredContext && ` · ${t('仅历史，未恢复 CLI 上下文。')}`}</small>}</span>
              {owner && <span className="conversation-owner">{current && <Icon name="check" size={12}/>}{owner}</span>}
              <time dateTime={time.toISOString()}>{time.toLocaleTimeString(language, { hour: '2-digit', minute: '2-digit' })}</time>
            </button>;
          })}
        </section>)}
      </div></>}
    </dialog>}
  </>;
}
