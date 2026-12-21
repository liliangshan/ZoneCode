import { invoke } from '@tauri-apps/api/core';
import { useEffect, useMemo, useState, type ReactNode } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from './Icon';
import { areaName, type Project } from './projects';
import './files.css';

type Entry = { name: string; directory: boolean };
const kinds = { added: '新增', modified: '修改', deleted: '删除' } as const;
type Change = { id: string; path: string; kind: keyof typeof kinds; chatArea: keyof typeof areaName | null; undone: boolean };
type Detail = { id: string; before: string | null; after: string | null; canUndo: boolean; undone: boolean };
const conflict = '文件已变化或无法核实，不能撤销。';

/** Never render a native error verbatim: it might contain an OS path or part of a file. */
function issue(reason: unknown): Label {
  switch (reason) {
    case 'text': return '只支持不超过 1 MiB 的 UTF-8 文本。';
    case 'limit': return '目录超过 4096 项，无法完整列出。';
    case 'conflict': return conflict;
    case 'recovery': return '撤销结果待核对，请检查文件及同目录的 .zonecode-undo- 临时文件。';
    default: return '项目或文件不可用，请检查目录权限后刷新。';
  }
}

/** Run only mounted, read-only queries. Retire the old response before showing another path or project. */
function Read<T>({ command, projectId, path, changeId, version, children }: {
  command: 'list_files' | 'read_file' | 'file_changes' | 'file_change'; projectId: string; path?: string; changeId?: string;
  version: string; children: (value: T) => ReactNode;
}) {
  const t = useText();
  const [result, setResult] = useState<{ data: T } | { error: Label }>();
  useEffect(() => {
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      const args = { projectId, ...(path !== undefined ? { path } : {}), ...(changeId ? { changeId } : {}) };
      void invoke<T>(command, args).then(data => { if (live) setResult({ data }); }, reason => { if (live) setResult({ error: issue(reason) }); });
    });
    return () => { live = false; };
  }, [command, projectId, path, changeId, version]);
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

/** One list and at most one expanded change. Refresh summaries when either area finishes an execution. */
function Changes({ project, revision }: { project: Project; revision: string }) {
  const t = useText();
  const [expanded, setExpanded] = useState<string>();
  const [undone, setUndone] = useState<ReadonlySet<string>>(new Set());
  return <Read<Change[]> command="file_changes" projectId={project.id} version={revision}>{rows => <>
    {!rows.length && <p>{t('暂无修改记录')}</p>}
    {rows.map(row => <div key={row.id}>
      <button className="file-row change-row" aria-expanded={expanded === row.id} title={row.path}
        onClick={() => setExpanded(expanded === row.id ? undefined : row.id)}>
        <Icon name="chevron" size={13} /><span>{row.path}<small data-kind={row.kind}>{t(kinds[row.kind])} · {t(row.chatArea ? areaName[row.chatArea] : '查看后变化 · 只读')}
          {(row.undone || undone.has(row.id)) && ` · ${t('已撤销')}`}</small></span>
      </button>
      {expanded === row.id && <Read<Detail> key={revision} command="file_change" projectId={project.id} changeId={row.id} version={revision}>
        {detail => <Versions projectId={project.id} change={row} detail={detail} updated={() => setUndone(previous => new Set(previous).add(row.id))} />}
      </Read>}
    </div>)}
    <p className="change-note">{t('仅显示本次运行中可核实的修改。')}</p>
  </>}</Read>;
}

/** Mount only on demand. A path is a native-validated relative name, never an absolute host location. */
export function FileInspector({ project, changes }: { project: Project; changes: boolean }) {
  const t = useText();
  const [folder, setFolder] = useState<string[]>([]), [selected, select] = useState<string>();
  const [refresh, reload] = useState(0);
  const path = folder.join('/');
  const revision = `${refresh}:${project.runtimes?.main?.queueVersion}:${project.runtimes?.parallel?.queueVersion}`;
  return <section className="file-inspector source-preview">
    <div className="file-controls">
      {!changes && folder.length > 0 && <button className="icon-button" aria-label={t('上一级')} title={t('上一级')}
        onClick={() => { setFolder(folder.slice(0,-1)); select(undefined); }}><Icon name="chevron" size={14} /></button>}
      <span>{changes ? t('本次修改') : path || t('文件目录')}</span>
      <button className="icon-button" title={t('刷新')} aria-label={t('刷新')} onClick={() => reload(n => n + 1)}><Icon name="retry" size={14} /></button>
    </div>
    {changes ? <Changes key={refresh} project={project} revision={revision} /> :
      <Read<Entry[]> key={`${refresh}:${path}`} command="list_files" projectId={project.id} path={path} version={String(refresh)}>{entries => <>
        {!entries.length && <p>{t('没有可显示的文件')}</p>}
        {entries.map(entry => <div key={entry.name}>
          <button className="file-row" title={entry.name} aria-expanded={entry.directory ? undefined : selected === entry.name}
            onClick={() => {
              if (entry.directory) { setFolder([...folder, entry.name]); select(undefined); }
              else select(selected === entry.name ? undefined : entry.name);
            }}>
            <Icon name={entry.directory ? 'folder' : 'file'} size={14} /><span>{entry.name}</span>
            {entry.directory && <Icon name="chevron" size={12} />}
          </button>
          {!entry.directory && selected === entry.name && <Read<string> command="read_file" projectId={project.id}
            path={[...folder,entry.name].join('/')} version={String(refresh)}>{text => <div className="file-source">
            <small>{t('只读')}</small>{text ? <pre tabIndex={0}>{text}</pre> : <p>{t('空文件')}</p>}
          </div>}</Read>}
        </div>)}
      </>}</Read>}
  </section>;
}
