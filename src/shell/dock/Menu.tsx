import { useLayoutEffect, useRef, type KeyboardEvent } from 'react';
import { Icon } from '../Icon';

export type MenuItem = { label: string; icon?: Parameters<typeof Icon>[0]['name']; checked?: boolean; disabled?: boolean; run: () => void };
export type Anchor = { trigger: HTMLElement; x?: number; y?: number };

/** Actions of a tree row or a tab, and the list of all tabs. Same look and keys as the project menu. */
export function Menu({ label, items, anchor, dismiss }: { label: string; items: readonly MenuItem[]; anchor: Anchor; dismiss: () => void }) {
  const menu = useRef<HTMLDivElement>(null);
  const latest = useRef(dismiss);
  useLayoutEffect(() => { latest.current = dismiss; });
  useLayoutEffect(() => {
    const node = menu.current!;
    const box = anchor.trigger.getBoundingClientRect();
    node.style.left = `${Math.max(8, Math.min(anchor.x ?? box.right - node.offsetWidth, innerWidth - node.offsetWidth - 8))}px`;
    node.style.top = `${Math.max(8, Math.min(anchor.y ?? box.bottom, innerHeight - node.offsetHeight - 8))}px`;
    (node.querySelector<HTMLElement>('[aria-checked=true]') ?? node.querySelector<HTMLElement>('button:not(:disabled)'))?.focus({ preventScroll: true });
    /** Dismiss on outside input, including focus entering the chat frame. */
    function outside(event: Event) {
      if (!(event.target instanceof Node && node.contains(event.target))) latest.current();
    }
    const events = ['pointerdown', 'resize', 'blur'] as const;
    for (const name of events) window.addEventListener(name, outside, name === 'pointerdown');
    return () => { for (const name of events) window.removeEventListener(name, outside, name === 'pointerdown'); };
  }, [anchor]);
  function close() {
    anchor.trigger.focus({ preventScroll: true });
    dismiss();
  }
  /** Escape closes the menu and not the drawer under it. */
  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    const { key } = event;
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End', 'Escape', 'Tab'].includes(key)) return;
    event.preventDefault(); event.stopPropagation(); event.nativeEvent.stopImmediatePropagation();
    if (key === 'Escape' || key === 'Tab') return close();
    const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    const index = buttons.indexOf(event.target as HTMLButtonElement);
    buttons[key === 'Home' ? 0 : key === 'End' ? buttons.length - 1 : (index + (key === 'ArrowUp' ? -1 : 1) + buttons.length) % buttons.length]?.focus();
  }
  return <div className="quick-menu dock-menu" role="menu" aria-label={label} ref={menu} onKeyDown={navigate} onContextMenu={event => event.preventDefault()}>
    {items.map((item, i) => <button type="button" key={i} tabIndex={-1} disabled={item.disabled} title={item.label}
      role={item.checked === undefined ? 'menuitem' : 'menuitemradio'} aria-checked={item.checked}
      onClick={() => { close(); item.run(); }}>{item.icon && <Icon name={item.icon} size={15} />}<span className="truncate">{item.label}</span></button>)}
  </div>;
}
