import { invoke } from '@tauri-apps/api/core';
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { useText } from '../../i18n/context';
import type { Label } from '../../i18n';
import { Icon } from '../Icon';
import { issue } from './Changes';
import { hold } from './drag';
import { Menu, type Anchor } from './Menu';
import { PrivateNote } from './PrivateNote';

type Entry = { name: string; directory: boolean };
type Row = Entry & { path: string; depth: number };
type Listing = Entry[] | { error: Label };
const mac = /mac/i.test(navigator.platform);

/** Project folders. A folder is read when it opens, and a file opens in its own tab. */
export function FileTree({ projectId, active, version, openFile, addPath, dragging }: {
  projectId: string; active: boolean; version: string;
  openFile: (path: string) => void; addPath?: (path: string) => void; dragging: (on: boolean) => void;
}) {
  const t = useText();
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const [lists, setLists] = useState<ReadonlyMap<string, Listing>>(new Map());
  const [selected, select] = useState<string>();
  const [menu, setMenu] = useState<{ row: Row; anchor: Anchor }>();
  const [failure, fail] = useState<{ path: string; label: Label }>();
  const tree = useRef<HTMLDivElement>(null);
  const alive = useRef(true), latest = useRef(new Map<string, number>()), open = useRef(expanded);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => { open.current = expanded; }, [expanded]);

  /** Only the newest answer for a folder counts. */
  async function load(path: string) {
    const turn = (latest.current.get(path) ?? 0) + 1;
    latest.current.set(path, turn);
    const listing = await invoke<Entry[]>('list_files', { projectId, path }).catch((reason): Listing => ({ error: issue(reason) }));
    if (alive.current && latest.current.get(path) === turn) setLists(previous => new Map(previous).set(path, listing));
  }
  /** Read the open folders again, at most four at a time. What is shown stays until the answers arrive. */
  useEffect(() => {
    if (!active) return;
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      const waiting = ['', ...open.current].filter(path => !path || path.split('/').every((_, i, all) => open.current.has(all.slice(0, i + 1).join('/'))));
      const next = async () => { for (let path; live && (path = waiting.shift()) !== undefined;) await load(path); };
      for (let i = 0; i < 4; i++) void next();
    });
    return () => { live = false; };
  }, [active, version, projectId]);

  const rows: Row[] = [];
  const notes = new Map<string, Label>();
  (function visit(folder: string, depth: number) {
    const list = lists.get(folder);
    if (!list) { notes.set(folder, '正在读取…'); return; }
    if ('error' in list) { notes.set(folder, list.error); return; }
    if (!list.length) notes.set(folder, '没有可显示的文件');
    for (const entry of list) {
      const path = folder ? `${folder}/${entry.name}` : entry.name;
      rows.push({ ...entry, path, depth });
      if (entry.directory && expanded.has(path)) visit(path, depth + 1);
    }
  })('', 0);
  const current = rows.find(row => row.path === selected) ?? rows[0];

  function toggle(row: Row, on = !expanded.has(row.path)) {
    setExpanded(previous => {
      const next = new Set(previous);
      if (on) next.add(row.path); else next.delete(row.path);
      return next;
    });
    if (on) void load(row.path);
  }
  function activate(row: Row) {
    select(row.path);
    if (row.directory) toggle(row); else openFile(row.path);
  }
  async function reveal({ path }: Row) {
    await invoke('reveal_file', { projectId, path }).catch(reason => { if (alive.current) fail({ path, label: issue(reason) }); });
  }
  function focus(row?: Row) {
    if (!row) return;
    select(row.path);
    tree.current?.querySelector<HTMLElement>(`[data-path="${CSS.escape(row.path)}"]`)?.focus();
  }
  function showMenu(row: Row, trigger: HTMLElement, event?: MouseEvent) {
    select(row.path); fail(undefined);
    const box = trigger.getBoundingClientRect();
    // A key has no pointer position. Open under the row then.
    setMenu({ row, anchor: { trigger, x: event?.clientX || box.left + 24, y: event?.clientY || box.bottom } });
  }
  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (!current || !(event.target instanceof HTMLElement) || event.target.dataset.path === undefined) return;
    const index = rows.indexOf(current), { key } = event;
    if (key === 'ContextMenu' || (key === 'F10' && event.shiftKey)) showMenu(current, event.target);
    else if (event.metaKey || event.ctrlKey || event.altKey) return;
    else if (key === 'ArrowDown') focus(rows[index + 1]);
    else if (key === 'ArrowUp') focus(rows[index - 1]);
    else if (key === 'Home') focus(rows[0]);
    else if (key === 'End') focus(rows.at(-1));
    else if (key === 'ArrowRight') {
      if (!current.directory) return;
      if (!expanded.has(current.path)) toggle(current, true);
      else if (rows[index + 1]?.depth === current.depth + 1) focus(rows[index + 1]);
    } else if (key === 'ArrowLeft') {
      if (current.directory && expanded.has(current.path)) toggle(current, false);
      else focus(rows.slice(0, index).filter(row => row.depth < current.depth).at(-1));
    } else if (key === 'Enter' || key === ' ') activate(current);
    else return;
    event.preventDefault();
  }
  const chatPath = (row: Row) => row.directory ? `${row.path}/` : row.path;
  const note = (folder: string, depth: number) => notes.has(folder) && <p className="tree-note" style={{ paddingLeft: 8 + depth * 14 }}
    role={Array.isArray(lists.get(folder)) || !lists.has(folder) ? 'status' : 'alert'}>{t(notes.get(folder)!)}</p>;
  return <section className="file-tree">
    <div role="tree" aria-label={t('文件目录')} ref={tree} onKeyDown={navigate}>
      {note('', 0)}
      {rows.map(row => <div key={row.path} role="none">
        <div className="tree-row" role="treeitem" data-path={row.path} title={row.path} style={{ paddingLeft: 6 + row.depth * 14 }}
          aria-level={row.depth + 1} aria-expanded={row.directory ? expanded.has(row.path) : undefined} aria-selected={selected === row.path}
          tabIndex={row === current ? 0 : -1} draggable
          onClick={() => activate(row)} onContextMenu={event => { event.preventDefault(); showMenu(row, event.currentTarget, event); }}
          onDragStart={event => { hold(event.dataTransfer, projectId, chatPath(row)); dragging(true); }} onDragEnd={() => dragging(false)}>
          <span className="tree-arrow">{row.directory && <Icon name="chevron" size={12} />}</span>
          <Icon name={row.directory ? 'folder' : 'file'} size={14} /><span className="truncate">{row.name}</span>
        </div>
        {failure?.path === row.path && <p className="tree-note" role="alert" style={{ paddingLeft: 8 + (row.depth + 1) * 14 }}>{t(failure.label)}</p>}
        {row.directory && row.path === '.LLSOAI' && <PrivateNote projectId={projectId} active={active} version={version} open={expanded.has(row.path)} />}
        {row.directory && expanded.has(row.path) && note(row.path, row.depth + 1)}
      </div>)}
    </div>
    {menu && <Menu label={menu.row.path} anchor={menu.anchor} dismiss={() => setMenu(undefined)} items={[
      { label: t('打开'), icon: menu.row.directory ? 'folder' : 'file', run: () => activate(menu.row) },
      { label: t(mac ? '在访达中打开' : '在资源管理器中打开'), icon: 'external', run: () => void reveal(menu.row) },
      { label: t('添加到聊天'), icon: 'attach', disabled: !addPath, run: () => addPath?.(chatPath(menu.row)) },
      { label: t('复制相对路径'), icon: 'copy', run: () => void navigator.clipboard.writeText(menu.row.path).catch(() => {}) },
    ]} />}
  </section>;
}
