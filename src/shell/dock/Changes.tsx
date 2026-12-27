import { invoke } from '@tauri-apps/api/core';
import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { useText } from '../../i18n/context';
import type { Label } from '../../i18n';
import { Icon } from '../Icon';
import { areaName } from '../projects';

const kinds = { added: '新增', modified: '修改', deleted: '删除' } as const;
export type Change = { id: string; path: string; kind: keyof typeof kinds; chatArea: keyof typeof areaName | null; undone: boolean };
type Detail = { id: string; before: string | null; after: string | null; canUndo: boolean; undone: boolean };
const conflict = '文件已变化或无法核实，不能撤销。';

/** Never render a native error verbatim: it might contain an OS path or part of a file. */
export function issue(reason: unknown): Label {
  switch (reason) {
    case 'text': return '只支持不超过 100 MiB 的 UTF-8 文本。';
    case 'limit': return '目录超过 4096 项，无法完整列出。';
    case 'conflict': return conflict;
    case 'recovery': return '撤销结果待核对，请检查文件及同目录的 .zonecode-undo- 临时文件。';
    default: return '项目或文件不可用，请检查目录权限后刷新。';
  }
}

/** Run only the read-only query of the tab on screen, again each time it returns there. Keep what is shown until
 * the answer arrives. Another path or project needs another key. */
export function Read<T>({ command, projectId, path, changeId, version, active, children }: {
  command: 'read_file' | 'media_version' | 'file_changes' | 'file_change'; projectId: string; path?: string; changeId?: string;
  version: string; active: boolean; children: (value: T) => ReactNode;
}) {
  const t = useText();
  const [result, setResult] = useState<{ data: T } | { error: Label }>();
  useEffect(() => {
    if (!active) return;
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      const args = { projectId, ...(path !== undefined ? { path } : {}), ...(changeId ? { changeId } : {}) };
      void invoke<T>(command, args).then(data => { if (live) setResult({ data }); }, reason => { if (live) setResult({ error: issue(reason) }); });
    });
    return () => { live = false; };
  }, [command, projectId, path, changeId, version, active]);
  if (!result) return <p role="status">{t('正在读取…')}</p>;
  if ('error' in result) return <p role="alert">{t(result.error)}</p>;
  return children(result.data);
}

/** Use two exact line ranges around the common prefix/suffix. Retain line endings and avoid quadratic
 * work for large files. The highlight is a replacement span, not an editable patch. */
function compare(before: string | null, after: string | null) {
  const a = before ?? '', b = after ?? '';
  let first = 0, end = 0;
  while (first < a.length && first < b.length && a[first] === b[first]) first++;
  if (first && a[first - 1] !== '\n') first = a.lastIndexOf('\n', first - 1) + 1;
  while (end < Math.min(a.length, b.length) - first && a[a.length - end - 1] === b[b.length - end - 1]) end++;
  while (end && ((a.length > end && a[a.length - end - 1] !== '\n') || (b.length > end && b[b.length - end - 1] !== '\n'))) end--;
  /** Render a whole immutable version, marking only the changed span. */
  function ranges(text: string) {
    return [text.slice(0, first), text.slice(first, text.length - end), text.slice(text.length - end)] as const;
  }
  return [ranges(a), ranges(b)] as const;
}

/** Confirmation names the action and keeps both historical versions visible, including after a conflict. */
function Versions({ projectId, change, detail, updated }: { projectId: string; change: Change; detail: Detail; updated: () => void }) {
  const t = useText();
  const [confirm, setConfirm] = useState(false), [busy, setBusy] = useState(false);
  const [error, setError] = useState<Label>();
  const parts = useMemo(() => compare(detail.before, detail.after), [detail.before, detail.after]);
  const [done, setDone] = useState(false);
  /** Send identities only; native code compares real bytes again at the point of reversal. */
  async function undo() {
    if (!change.chatArea || !confirm || busy || done || !detail.canUndo || detail.undone || change.undone || error) return;
    setBusy(true);
    try {
      await invoke('undo_change', { projectId, changeId: change.id });
      setDone(true); updated();
    } catch (reason) { setError(issue(reason)); }
    finally { setBusy(false); setConfirm(false); }
  }
  if (detail.id !== change.id) return <p role="alert">{t(conflict)}</p>;
  return <section className="file-diff" aria-label={change.path}>
    {(['修改前', '修改后'] as const).map((label, i) => {
      const text = i ? detail.after : detail.before;
      const [start, changed, end] = parts[i]!;
      return <div key={label} data-version={i ? 'after' : 'before'}>
        <strong>{t(label)}</strong>
        {text ? <pre tabIndex={0}>{start}{changed && <mark>{changed}</mark>}{end}</pre> : <p>{t(text === null ? '文件不存在' : '空文件')}</p>}
      </div>;
    })}
    {error ? <p role="alert">{t(error)}</p> : done || detail.undone || change.undone ? <p role="status">{t('已撤销')}</p>
      : !change.chatArea ? null : !detail.canUndo ? <p>{t(conflict)}</p> : confirm ? <>
        <p>{t(change.kind === 'added' ? '将移除本次新增的文件。' : '将恢复修改前的文件内容。')}</p>
        <div className="settings-actions"><button disabled={busy} onClick={() => setConfirm(false)}>{t('取消')}</button>
          <button className="filled" disabled={busy} onClick={undo}>{t('确认撤销')}</button></div>
      </> : <div className="settings-actions"><button onClick={() => setConfirm(true)}>{t('撤销修改')}</button></div>}
  </section>;
}

/** Both versions of one file. The tab outlives the list it was opened from. */
export function DiffView({ projectId, change, active, version, updated }: {
  projectId: string; change: Change; active: boolean; version: string; updated: () => void;
}) {
  return <Read<Detail> command="file_change" projectId={projectId} changeId={change.id} version={version} active={active}>
    {detail => <Versions projectId={projectId} change={change} detail={detail} updated={updated} />}
  </Read>;
}

/** Refresh the summaries when either area finishes an execution, and after an undo. */
export function Changes({ projectId, version, active, open }: {
  projectId: string; version: string; active: boolean; open: (change: Change) => void;
}) {
  const t = useText();
  return <Read<Change[]> command="file_changes" projectId={projectId} version={version} active={active}>{rows => <>
    {!rows.length && <p>{t('暂无修改记录')}</p>}
    {rows.map(row => <button key={row.id} className="file-row change-row" title={row.path} onClick={() => open(row)}>
      <Icon name="file" size={14} /><span>{row.path}<small data-kind={row.kind}>{t(kinds[row.kind])} · {t(row.chatArea ? areaName[row.chatArea] : '查看后变化 · 只读')}
        {row.undone && ` · ${t('已撤销')}`}</small></span>
    </button>)}
    <p className="change-note">{t('仅显示本次运行中可核实的修改。')}</p>
  </>}</Read>;
}
