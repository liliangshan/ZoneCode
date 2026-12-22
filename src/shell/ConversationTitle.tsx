import { invoke } from '@tauri-apps/api/core';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { LayoutHost } from '../bridge/layoutHost';
import { storageError } from '../bridge/storage';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon } from './Icon';
import { areas, areaName, type Project, type Target } from './projects';

type Area = Target['chatArea'];
type Row = { id: string; owner: Area | null; summary: string };
const titleKey = (project: string, id: string) => `${project}:${id}`;

/** Read the two selected summaries, not the entire drawer or a new area snapshot.
 * After the first saved prompt we need no further reads for ordinary queue updates. */
export function useConversationTitles(projects: Project[], host: LayoutHost, enabled: boolean) {
  const [titles, setTitles] = useState(new Map<string, string>());
  const requests = useRef(new Map<string, { states: NonNullable<Project['runtimes']>; pending: boolean }>());
  useEffect(() => {
    if (!enabled) return;
    const live = new Set<string>();
    for (const project of projects) {
      if (project.example || project.closed || project.archived || project.closing) continue;
      const projectId = project.id;
      const states = project.runtimes;
      if (!states || !areas.some(area => states[area]?.conversationId)) continue;
      live.add(projectId);
      const last = requests.current.get(projectId);
      if (last && areas.every(area => {
        const before = last.states[area], now = states[area];
        if (before?.conversationId !== now?.conversationId || before?.generation !== now?.generation) return false;
        return !now?.conversationId || before?.queueVersion === now.queueVersion || !!titles.get(titleKey(projectId, now.conversationId));
      })) continue;
      const request = { states, pending: true };
      requests.current.set(projectId, request);
      void invoke<Row[]>('list_conversations', { projectId, selectedOnly: true }).then(rows => {
        request.pending = false;
        if (requests.current.get(projectId) !== request || !Array.isArray(rows)) return;
        setTitles(previous => {
          const next = new Map(previous);
          for (const row of rows) {
            if (!row?.owner || !areas.includes(row.owner) || typeof row.summary !== 'string'
                || project.runtimes?.[row.owner]?.conversationId !== row.id) continue;
            next.set(titleKey(projectId, row.id), row.summary);
          }
          return next;
        });
      }).catch(() => {
        // A failed display read must never block opening the chat.
        if (requests.current.get(projectId) === request) requests.current.delete(projectId);
      });
    }
    for (const id of requests.current.keys()) if (!live.has(id)) requests.current.delete(id);
  }, [projects, enabled, titles]);

  function title(project: Project, area: Area) {
    if (project.example) return host.sampleTitle({ projectId: project.id, chatArea: area });
    const id = project.runtimes?.[area]?.conversationId;
    return enabled && id ? titles.get(titleKey(project.id, id)) : undefined;
  }
  function saved(projectId: string, id: string, summary: string) {
    // Invalidate an older in-flight read, but don't re-read a committed edit.
    if (requests.current.get(projectId)?.pending) requests.current.delete(projectId);
    setTitles(previous => new Map(previous).set(titleKey(projectId, id), summary));
  }
  return { title, saved };
}

/** Both the title and pencil open the same editor, scoped to the original conversation. */
export function ConversationHeading({ area, title, edit }: { area: Area; title?: string; edit?: () => void }) {
  const t = useText();
  const label = t(areaName[area]);
  const text = title === undefined ? label : title || t('新会话');
  const content = <strong dir="auto" title={text}>{text}</strong>;
  return <span className="conversation-heading">
    <span className="area-symbol" role="img" title={label} aria-label={label} aria-hidden={title === undefined}><Icon name={area} size={15} /></span>
    {edit ? <button className="edit-conversation-title" type="button" title={t('修改会话标题')}
      aria-label={t('编辑标题')} aria-description={text} aria-haspopup="dialog" onClick={edit}>
      {content}<Icon name="edit" size={14} />
    </button> : content}
  </span>;
}

export type TitleEdit = Target & { queueId: string; generation?: number; title: string };

export function ConversationTitleDialog({ edit, host, saved, close }: {
  edit: TitleEdit; host: LayoutHost; saved: (projectId: string, id: string, summary: string) => void; close: () => void;
}) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(edit.title);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Label>();
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    input.current?.select();
    return () => node.close();
  }, []);
  async function confirm() {
    if (busy) return;
    if (value === edit.title) { close(); return; }
    if (value.length > 120 || /[\p{Cc}\p{Zl}\p{Zp}]/u.test(value)) {
      setError('名称无效。请输入不超过 120 个字符的单行名称。'); input.current?.focus(); return;
    }
    const title = value.trim();
    if (title === edit.title) { close(); return; }
    const { projectId, chatArea, queueId, generation } = edit;
    setBusy(true);
    try {
      if (generation === undefined) {
        if (host.sampleKey(edit) !== queueId) throw Error('Stale sample');
        host.area(edit).rename(title);
      } else {
        const summary = await invoke<string>('rename_conversation', { target: { projectId, chatArea, queueId, generation }, title });
        if (typeof summary !== 'string' || (title && title !== summary)) throw Error('Invalid title receipt');
        saved(projectId, queueId, summary);
      }
      close();
    } catch (reason) {
      setBusy(false);
      setError(storageError(reason, '无法保存会话标题。请核对当前会话后重试。'));
    }
  }
  return <dialog className="panel-dialog project-dialog title-dialog" ref={dialog} aria-labelledby="edit-title-label"
    onCancel={e => { e.preventDefault(); if (!busy) close(); }}>
    <form className="dialog-content provider-form" onSubmit={e => { e.preventDefault(); void confirm(); }}>
      <label><span id="edit-title-label">{t('修改会话标题')}</span>
        <input ref={input} name="conversationTitle" autoComplete="off" maxLength={120} value={value} disabled={busy}
          aria-label={t('会话标题')} aria-describedby="edit-title-hint" onChange={e => { setValue(e.target.value); setError(undefined); }}
          onKeyDown={e => { if (e.key === 'Enter' && (e.nativeEvent.isComposing || e.keyCode === 229)) e.preventDefault(); }} />
      </label>
      <p id="edit-title-hint">{t('留空可恢复默认标题。')}</p>
      {error && <p role="alert">{t(error)}</p>}
      <div className="settings-actions">
        <button type="button" onClick={close} disabled={busy}>{t('取消')}</button>
        <button type="submit" className="filled" disabled={busy}>{t('保存')}</button>
      </div>
    </form>
  </dialog>;
}
