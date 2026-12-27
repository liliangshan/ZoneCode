import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react';
import { flushSync } from 'react-dom';
import { useText } from '../../i18n/context';
import { Icon } from '../Icon';
import { hold } from './drag';
import { Menu, type Anchor } from './Menu';
import { closing, keeps, tabName, tabPath, type Bulk, type Dock, type Tab } from './model';

const fixed = { browser: ['浏览器', 'browser'], preview: ['浏览器预览', 'preview'] } as const;
export const panelId = (id: string) => `tool-${encodeURIComponent(id)}`;

/** Files stay pinned first and cannot be closed. A click with the mouse leaves the keyboard in the chat. */
export function TabStrip({ projectId, dock, show, remove, removeMany, collapse, addPath, dragging, covered }: {
  projectId: string; dock: Dock; show: (id: string | null) => void; remove: (id: string) => void; removeMany: (id: string, bulk: Bulk) => void; collapse: () => void;
  addPath?: (path: string) => void; dragging: (on: boolean) => void; covered: (on: boolean) => void;
}) {
  const t = useText();
  const { tabs, active } = dock;
  const strip = useRef<HTMLDivElement>(null);
  const [menu, setMenu] = useState<{ tab?: Tab; anchor: Anchor }>();
  useEffect(() => {
    strip.current?.querySelector('[aria-selected=true]')?.parentElement?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }, [active]);
  // A native page preview lies above the document. Take it away while a menu is open over it.
  useEffect(() => { covered(!!menu); return () => covered(false); }, [menu, covered]);

  const label = (tab: Tab) => tab.id in fixed ? t(fixed[tab.id as keyof typeof fixed][0]) : tabName(tab, tabs)!;
  const icon = (tab: Tab) => 'file' in tab ? 'file' : 'change' in tab ? 'changes' : fixed[tab.id as keyof typeof fixed][1];
  function openMenu(tab: Tab, trigger: HTMLElement, event?: MouseEvent) {
    if (keeps(tab)) return;
    const box = trigger.getBoundingClientRect();
    setMenu({ tab, anchor: { trigger, x: event?.clientX || box.left, y: event?.clientY || box.bottom } });
  }
  function navigate(event: KeyboardEvent<HTMLElement>, tab?: Tab) {
    const { key, currentTarget } = event;
    if (tab && (key === 'ContextMenu' || (key === 'F10' && event.shiftKey))) { event.preventDefault(); openMenu(tab, currentTarget); return; }
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const ids = [null, ...tabs.map(row => row.id)], index = ids.indexOf(tab?.id ?? null);
    let next: string | null | undefined;
    if (key === 'ArrowRight') next = ids[(index + 1) % ids.length];
    else if (key === 'ArrowLeft') next = ids[(index - 1 + ids.length) % ids.length];
    else if (key === 'Home') next = null;
    else if (key === 'End') next = ids.at(-1);
    else if (key === 'Enter' || key === ' ') next = ids[index];
    else if (key !== 'Delete' || !tab) return;
    event.preventDefault();
    // The focus moves at once, so that the next key does not get lost.
    flushSync(() => { if (key === 'Delete') remove(tab!.id); else show(next ?? null); });
    strip.current?.querySelector<HTMLElement>('[aria-selected=true]')?.focus();
  }
  /** Keep the focus where it is: usually in the message being written. */
  const quiet = (event: MouseEvent) => { if (event.button === 1) event.preventDefault(); };
  const menuTab = menu?.tab, menuPath = menuTab && tabPath(menuTab);
  return <div className="dock-strip">
    <div className="dock-tabs" role="tablist" aria-label={t('项目工具')} ref={strip}>
      <div className="dock-tab dock-tab-pinned" role="none" data-active={active === null}
        onMouseDown={quiet} onContextMenu={event => event.preventDefault()}>
        <div role="tab" aria-selected={active === null} aria-controls="tool-files" tabIndex={active === null ? 0 : -1}
          onClick={() => show(null)} onKeyDown={event => navigate(event)}><Icon name="folder" size={13} /><span>{t('文件目录')}</span></div>
      </div>
      <div className="dock-scroll" role="none">
        {tabs.map(tab => {
          const path = tabPath(tab), name = label(tab), selected = active === tab.id;
          return <div key={tab.id} className="dock-tab" role="none" data-active={selected} data-keep={keeps(tab)} title={path ?? name} draggable={path !== undefined}
            onMouseDown={quiet} onAuxClick={event => { if (event.button === 1) remove(tab.id); }}
            onContextMenu={event => { event.preventDefault(); openMenu(tab, event.currentTarget.querySelector<HTMLElement>('[role=tab]')!, event); }}
            onDragStart={event => { if (path !== undefined) { hold(event.dataTransfer, projectId, path); dragging(true); } }} onDragEnd={() => dragging(false)}>
            <div role="tab" aria-selected={selected} aria-controls={panelId(tab.id)} tabIndex={selected ? 0 : -1}
              onClick={() => show(tab.id)} onKeyDown={event => navigate(event, tab)}><Icon name={icon(tab)} size={13} /><span className="truncate">{name}</span></div>
            <button className="icon-button" tabIndex={-1} title={t('关闭标签')} aria-label={`${t('关闭标签')} · ${name}`} onClick={() => remove(tab.id)}><Icon name="close" size={12} /></button>
          </div>;
        })}
      </div>
    </div>
    {tabs.length > 0 && <button className="icon-button" aria-haspopup="menu" aria-expanded={!!menu && !menu.tab} title={t('全部标签')} aria-label={t('全部标签')}
      onClick={event => setMenu({ anchor: { trigger: event.currentTarget } })}><Icon name="chevron" size={13} /></button>}
    <button className="icon-button" title={t('收起右栏')} aria-label={t('收起右栏')} onClick={collapse}><Icon name="right" size={15} /></button>
    {menu && (menuTab ? <Menu label={menuPath ?? label(menuTab)} anchor={menu.anchor} dismiss={() => setMenu(undefined)} items={[
      ...menuPath === undefined ? [] : [
        { label: t('添加到聊天'), icon: 'attach', disabled: !addPath, run: () => addPath?.(menuPath) },
        { label: t('复制相对路径'), icon: 'copy', run: () => void navigator.clipboard.writeText(menuPath).catch(() => {}) },
      ] as const,
      { label: t('关闭标签'), icon: 'close', run: () => remove(menuTab.id) },
      ...([['others', '关闭其他标签'], ['right', '关闭右侧标签'], ['all', '关闭全部标签']] as const).map(([bulk, text]) => (
        { label: t(text), icon: 'close', disabled: !closing(dock, menuTab.id, bulk).length, run: () => removeMany(menuTab.id, bulk) } as const)),
    ]} /> : <Menu label={t('全部标签')} anchor={menu.anchor} dismiss={() => setMenu(undefined)} items={[
      { label: t('文件目录'), icon: 'folder', checked: active === null, run: () => show(null) },
      ...tabs.map(tab => ({ label: label(tab), icon: icon(tab), checked: active === tab.id, run: () => show(tab.id) }) as const),
    ]} />)}
  </div>;
}
