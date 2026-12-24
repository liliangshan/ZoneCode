import { useText } from '../i18n/context';
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Icon, type IconName } from './Icon';
import { languages, themes, type PreferenceProps, type Preferences } from '../settings/preferences';

type Submenu = 'theme' | 'language';
export type QuickAction = 'settings' | 'remote' | 'feedback';
const entries: { key: Submenu | QuickAction; label: import('../i18n').Label; icon: IconName }[] = [
  { key: 'settings', label: '设置', icon: 'gear' },
  { key: 'theme', label: '外观', icon: 'palette' },
  { key: 'language', label: '语言', icon: 'language' },
  { key: 'remote', label: '远程办公', icon: 'office' },
  { key: 'feedback', label: '反馈', icon: 'feedback' },
];

/** A single gear owns the menu, keyboard navigation and return focus for dialog launchers. */
export function QuickMenu({ prefs, change, updates, onAction }: PreferenceProps & { updates?: boolean; onAction: (action: QuickAction) => void }) {
  const t = useText();
  const [open, setOpen] = useState(false);
  const [sub, setSub] = useState<Submenu | null>(null);
  const gear = useRef<HTMLButtonElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const choices = useRef<HTMLDivElement>(null);
  const enterSub = useRef(false);
  const [stacked, setStacked] = useState(false);

  /** Return to the persistent trigger before replacing transient menu items with a modal. */
  function close() {
    setSub(null);
    setOpen(false);
    gear.current?.focus({ preventScroll: true });
  }
  /** Return one level without propagating Escape to the narrow-screen project drawer. */
  function back() {
    setSub(null);
    const parent = menu.current?.querySelector<HTMLButtonElement>(`[data-menu=${sub}]`);
    queueMicrotask(() => parent?.focus());
  }
  /** Hover previews a side menu; touch, click and keyboard also move focus into it. */
  function expand(key: Submenu, focus: boolean) {
    if (sub === key && focus) {
      choices.current?.querySelector<HTMLButtonElement>('[aria-checked=true]')?.focus();
      return;
    }
    enterSub.current = focus;
    setSub(key);
  }
  useLayoutEffect(() => {
    if (!open) return;
    const main = menu.current!;
    /** Anchor to the actual row, clamping against both viewport edges even after a font change. */
    function place() {
      const box = main.getBoundingClientRect();
      const child = choices.current;
      const width = child?.offsetWidth ?? 180;
      const right = box.right + width + 8 <= window.innerWidth;
      const left = box.left >= width + 8;
      const stack = !right && !left;
      setStacked(stack);
      if (!child) return;
      const row = main.querySelector(`[data-menu=${sub}]`)!.getBoundingClientRect();
      const x = stack ? box.left : right ? box.right : box.left - width;
      child.style.left = `${Math.max(8, Math.min(x, window.innerWidth - width - 8))}px`;
      child.style.top = `${Math.max(8, Math.min(stack ? box.bottom - child.offsetHeight : row.top - 5, window.innerHeight - child.offsetHeight - 8))}px`;
    }
    place();
    if (sub && enterSub.current) {
      choices.current?.querySelector<HTMLButtonElement>('[aria-checked=true]')?.focus();
      enterSub.current = false;
    }
    window.addEventListener('resize', place);
    main.addEventListener('scroll', place);
    return () => { window.removeEventListener('resize', place); main.removeEventListener('scroll', place); };
  }, [open, sub, stacked, prefs.size]);
  useLayoutEffect(() => {
    if (open) menu.current?.querySelector('button')?.focus({ preventScroll: true });
  }, [open]);
  useEffect(() => {
    if (!open) return;
    /** Clicking outside (including entering a chat document) dismisses without stealing focus. */
    function dismiss(event: Event) {
      if (event.target instanceof Node && root.current?.contains(event.target)) return;
      setSub(null); setOpen(false);
    }
    document.addEventListener('pointerdown', dismiss, true);
    window.addEventListener('blur', dismiss);
    return () => { document.removeEventListener('pointerdown', dismiss, true); window.removeEventListener('blur', dismiss); };
  }, [open]);

  /** Move within the active list, never into hidden or unrelated navigation rows. */
  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (!open) return;
    const { key } = event;
    if (key === 'Tab') { close(); return; }
    if (!['ArrowRight', 'ArrowLeft', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'Escape'].includes(key)) return;
    event.preventDefault(); event.stopPropagation();
    const item = event.target as HTMLElement;
    if (key === 'Escape' || key === 'ArrowLeft') { if (sub) back(); else close(); return; }
    const parent = item.dataset.menu;
    if (key === 'ArrowRight') {
      if (parent === 'theme' || parent === 'language') expand(parent, true);
      return;
    }
    const inside = choices.current?.contains(item);
    const buttons = Array.from((inside ? choices : menu).current!.querySelectorAll('button'));
    const index = buttons.findIndex(button => button === item);
    const next = key === 'Home' ? 0 : key === 'End' ? buttons.length - 1 : (index + (key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length;
    if (!inside) setSub(null);
    buttons[next]?.focus();
  }
  const gearLabel = updates ? `${t('设置')} · ${t('组件有新版本')}` : t('设置');
  return <div className="gear-anchor" ref={root} onKeyDown={navigate}>
    <button ref={gear} className="icon-button" aria-label={gearLabel} title={gearLabel} aria-haspopup="menu" aria-expanded={open}
      onClick={() => open ? close() : setOpen(true)}><Icon name="gear" />{updates && <span className="update-dot" />}</button>
    {open && <div className="quick-menu" role="menu" aria-label={t('快捷菜单')} ref={menu} inert={stacked && !!sub}>
      {entries.map(({ key, icon, label }) => {
        const child = key === 'theme' || key === 'language';
        return <button role="menuitem" key={key} data-menu={key} aria-label={t(label)} tabIndex={-1}
          aria-haspopup={child ? 'menu' : undefined} aria-expanded={child ? sub === key : undefined}
          onPointerEnter={e => {
            if (e.pointerType !== 'mouse' || stacked) return;
            if (child) expand(key, false); else setSub(null);
          }} onClick={() => {
            if (child) expand(key, true);
            else { close(); onAction(key); }
          }}>
          <Icon name={icon} size={15} />{t(label)}
          {child && <><span className="quick-value truncate">{key === 'theme' ? t(themes[prefs.theme]) : languages[prefs.language]}</span><Icon name="chevron" size={13} /></>}
        </button>;
      })}
    </div>}
    {sub && <div className="quick-menu quick-sub" role="menu" aria-label={sub === 'theme' ? t('外观') : t('语言')} ref={choices}>
      {stacked && <button role="menuitem" className="quick-back" tabIndex={-1} onClick={back}><Icon name="chevron" />{t('返回')}</button>}
      {Object.entries(sub === 'theme' ? themes : languages).map(([value, label]) => <button key={value} role="menuitemradio"
        aria-checked={prefs[sub] === value} tabIndex={-1} onClick={() => {
          if (sub === 'theme') change({ theme: value as Preferences['theme'] });
          else change({ language: value as Preferences['language'] });
          close();
        }}>{sub === 'theme' ? t(themes[value as Preferences['theme']]) : label}{prefs[sub] === value && <Icon name="check" size={15} />}</button>)}
    </div>}
  </div>;
}
