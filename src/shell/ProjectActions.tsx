import { useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon, type IconName } from './Icon';
import type { Project } from './projects';

const commands = {
  pin: ['置顶', 'pin'], unpin: ['取消置顶', 'pin'], rename: ['修改显示名称', 'edit'],
  close: ['关闭项目', 'close'], reopen: ['重新打开', 'folder'], archive: ['归档项目', 'archive'],
  restore: ['恢复并打开', 'retry'], remove: ['从列表移除', 'remove'],
} as const satisfies Record<string, readonly [Label, IconName]>;
export type ProjectCommand = keyof typeof commands;
export type ProjectPrompt = { kind: 'create' } | { kind: 'rename' | 'remove'; project: Project };
export type MenuAnchor = { id: string; trigger: HTMLButtonElement; x?: number; y?: number };

/** Use the gear menu's presentation, but bind actions to the row that opened the menu, not the active chat. */
export function ProjectMenu({ project, anchor, dismiss, run }: {
  project: Project; anchor: MenuAnchor; dismiss: () => void; run: (kind: ProjectCommand) => void;
}) {
  const t = useText();
  const menu = useRef<HTMLDivElement>(null);
  const items: ProjectCommand[] = project.archived ? ['rename', 'remove'] :
    [project.pinned ? 'unpin' : 'pin', 'rename', project.closed ? 'reopen' : 'close', 'archive', 'remove'];
  useLayoutEffect(() => {
    const node = menu.current!;
    const box = anchor.trigger.getBoundingClientRect();
    node.style.left = `${Math.max(8, Math.min(anchor.x ?? box.right - node.offsetWidth, innerWidth - node.offsetWidth - 8))}px`;
    node.style.top = `${Math.max(8, Math.min(anchor.y ?? box.bottom, innerHeight - node.offsetHeight - 8))}px`;
    node.querySelector('button')?.focus({ preventScroll: true });
    /** Dismiss on outside input or a moving anchor, including focus entering the chat frame. */
    function outside(event: Event) {
      if (event.target instanceof Node && (node.contains(event.target) || anchor.trigger.contains(event.target))) return;
      dismiss();
    }
    window.addEventListener('pointerdown', outside, true);
    /** Focusing the row can scroll the list just before the menu opens. That late event moves nothing. */
    function scrolled(event: Event) {
      const now = anchor.trigger.getBoundingClientRect();
      if (Math.abs(now.top - box.top) > 1 || Math.abs(now.left - box.left) > 1) outside(event);
    }
    window.addEventListener('scroll', scrolled, true);
    window.addEventListener('resize', outside);
    window.addEventListener('blur', outside);
    return () => {
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('scroll', scrolled, true);
      window.removeEventListener('resize', outside);
      window.removeEventListener('blur', outside);
    };
  }, [anchor, dismiss]);
  /** Restore keyboard focus before a dialog opens or the originating row changes state. */
  function close() {
    anchor.trigger.focus({ preventScroll: true });
    dismiss();
  }
  /** Cycle within the actual visible actions and keep Escape inside the sidebar drawer. */
  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    const key = event.key;
    if (key === 'Tab') { close(); return; }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End', 'Escape'].includes(key)) return;
    event.preventDefault(); event.stopPropagation();
    if (key === 'Escape') { close(); return; }
    const buttons = Array.from(event.currentTarget.querySelectorAll('button'));
    const index = buttons.indexOf(event.target as HTMLButtonElement);
    const next = key === 'Home' ? 0 : key === 'End' ? buttons.length - 1 : (index + (key === 'ArrowUp' ? -1 : 1) + buttons.length) % buttons.length;
    buttons[next]?.focus();
  }
  return <div className="quick-menu project-menu" role="menu" aria-label={t('项目操作')} ref={menu} onKeyDown={navigate}>
    {items.map(kind => <button type="button" role="menuitem" tabIndex={-1} key={kind} data-command={kind}
      onClick={() => { close(); run(kind); }}><Icon name={commands[kind][1]} size={15} />{t(commands[kind][0])}</button>)}
  </div>;
}

/** Validate the label locally, retaining the original text when the native picker is cancelled or saving fails. */
export function ProjectDialog({ prompt, busy, error, cancel, submit }: {
  prompt: ProjectPrompt; busy: boolean; error?: Label; cancel: () => void; submit: (name: string) => void;
}) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(prompt.kind === 'rename' ? prompt.project.name : '');
  const [invalid, setInvalid] = useState<Label>();
  const { kind } = prompt;
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    input.current?.select();
    return () => node.close();
  }, []);
  /** File creation permits only one leaf component. Display labels never participate in path resolution. */
  function confirm() {
    const name = value.trim();
    if (busy) return;
    if (kind !== 'remove' && (!name || [...name].length > 120 || /[\u0000-\u001f\u007f]/.test(name))) {
      setInvalid('名称无效。请输入不超过 120 个字符的单行名称。'); input.current?.focus(); return;
    }
    if (kind === 'create' && (/[\\/:]/.test(name) || name.endsWith('.'))) {
      setInvalid('请输入文件夹名称，不要输入路径。'); input.current?.focus(); return;
    }
    setInvalid(undefined); submit(name);
  }
  const problem = invalid ?? error;
  return <dialog className="panel-dialog project-dialog" ref={dialog} aria-labelledby="project-title"
    onCancel={event => { event.preventDefault(); if (!busy) cancel(); }}>
    <form className="dialog-content provider-form" onSubmit={event => { event.preventDefault(); confirm(); }}>
      <div className="dialog-top"><h2 id="project-title">{t(kind === 'create' ? '新建文件夹' : commands[kind][0])}</h2>
        <button type="button" className="icon-button" aria-label={t('关闭')} disabled={busy} onClick={cancel}><Icon name="close" /></button>
      </div>
      {prompt.kind !== 'create' && <p className="path">{prompt.project.path}</p>}
      {kind !== 'remove' && <label>{t(kind === 'create' ? '文件夹名称' : '显示名称')}
        <input name="projectName" ref={input} value={value} disabled={busy} autoComplete="off"
          onChange={event => { setValue(event.target.value); setInvalid(undefined); }} />
      </label>}
      <p>{t(kind === 'create' ? '选择父目录后，将在其中新建并打开此文件夹。' : kind === 'remove' ? '仅从列表移除，保留项目文件和两区记录。' : '只修改项目显示名称，不会重命名文件夹。')}</p>
      {problem && <p role="alert">{t(problem)}</p>}
      <div className="settings-actions">
        <button type="button" disabled={busy} onClick={cancel}>{t('取消')}</button>
        <button type="submit" disabled={busy} className="filled">{t(kind === 'create' ? '选择父目录' : kind === 'remove' ? '从列表移除' : '保存')}</button>
      </div>
    </form>
  </dialog>;
}
