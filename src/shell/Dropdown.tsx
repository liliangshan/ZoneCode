import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Icon } from './Icon';
import './dropdown.css';

type Option<K extends string> = { value: K; label: string; disabled?: boolean; dividerAfter?: boolean };
type Props<K extends string> = {
  id?: string; name?: string; label: string; value: K; options: readonly Option<K>[];
  disabled?: boolean; hideLabel?: boolean; onChange: (value: K) => void;
};

/** Single-choice field. Keep DOM focus on the trigger so Escape never closes a parent dialog. */
export function Dropdown<K extends string>({ id, name, label, options, value, onChange, disabled, hideLabel }: Props<K>) {
  const uid = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState<number | null>(null);
  const search = useRef({ text: '', time: 0 });
  const hovering = useRef(false);
  const selected = options.findIndex(o => o.value === value);
  const first = options.findIndex(o => !o.disabled);
  const open = active !== null && !disabled && first !== -1;
  const current = options[selected]?.label;
  const listId = `${uid}-list`;

  function close() {
    hovering.current = false;
    search.current.text = '';
    setActive(null);
  }
  function show() {
    trigger.current?.focus({ preventScroll: true });
    setActive(selected >= 0 && !options[selected]?.disabled ? selected : first);
  }
  function commit(index: number) {
    const option = options[index];
    if (!option || option.disabled || disabled) return;
    close();
    trigger.current?.focus({ preventScroll: true });
    if (option.value !== value) onChange(option.value);
  }

  useLayoutEffect(() => {
    if (!open) { close(); return; }
    const button = trigger.current!;
    const menu = list.current!;
    // Fixed, but still inside the modal's top layer. Avoid both viewport edges and scroll the list, not the page.
    function place() {
      const box = button.getBoundingClientRect();
      const edge = 10, gap = 6;
      const width = Math.min(box.width, window.innerWidth - 2 * edge);
      menu.style.width = `${width}px`;
      menu.style.left = `${Math.max(edge, Math.min(box.left, window.innerWidth - width - edge))}px`;
      const below = window.innerHeight - box.bottom - gap - edge;
      const above = box.top - gap - edge;
      const up = below < Math.min(312, menu.scrollHeight + 2) && above > below;
      menu.style.maxHeight = `${Math.min(312, up ? above : below)}px`;
      menu.style.top = `${up ? box.top - gap - menu.offsetHeight : box.bottom + gap}px`;
      menu.dataset.side = up ? 'above' : 'below';
    }
    function outside(e: Event) {
      if (e.target instanceof Node && (button.contains(e.target) || menu.contains(e.target))) return;
      close();
    }
    function reposition(e: Event) {
      // Ignore list scrolling and late horizontal scroll events from other inputs on blur.
      if (!(e.target instanceof Node) || !e.target.contains(button)) return;
      const rect = button.getBoundingClientRect();
      const bounds = e.target instanceof Element ? e.target.getBoundingClientRect() : { top: 0, bottom: window.innerHeight };
      if (rect.bottom <= bounds.top || rect.top >= bounds.bottom) close();
      else place();
    }
    place();
    const observer = new ResizeObserver(place);
    observer.observe(button);
    window.addEventListener('resize', place);
    window.addEventListener('blur', close);
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('focusin', outside, true);
    document.addEventListener('scroll', reposition, true);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', place);
      window.removeEventListener('blur', close);
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('focusin', outside, true);
      document.removeEventListener('scroll', reposition, true);
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open || active === null || hovering.current) return;
    const menu = list.current!;
    const item = menu.children[active] as HTMLElement | undefined;
    if (!item) return;
    const top = item.offsetTop - 5, bottom = item.offsetTop + item.offsetHeight + 5;
    if (top < menu.scrollTop) menu.scrollTop = top;
    else if (bottom > menu.scrollTop + menu.clientHeight) menu.scrollTop = bottom - menu.clientHeight;
  }, [active, open]);

  function navigate(e: KeyboardEvent<HTMLButtonElement>) {
    if (e.nativeEvent.isComposing || e.ctrlKey || e.metaKey || disabled) return;
    hovering.current = false;
    const key = e.key;
    if (key === 'Tab') { close(); return; }
    if (key === 'Escape' && !open) return;
    if (!['ArrowDown','ArrowUp','Home','End','Enter',' ','Escape'].includes(key) && key.length !== 1) return;
    e.preventDefault(); e.stopPropagation();
    if (key === 'Escape') return close();
    if (key === 'Enter' || key === ' ') {
      if (!e.repeat) open ? commit(active) : show();
      return;
    }
    if (key === 'Home') return setActive(first);
    if (key === 'End') return setActive(options.length - 1 - [...options].reverse().findIndex(o => !o.disabled));
    if (key === 'ArrowDown' || key === 'ArrowUp') {
      if (!open) return show();
      const delta = key === 'ArrowDown' ? 1 : -1;
      for (let i = active + delta; i >= 0 && i < options.length; i += delta) {
        if (!options[i]!.disabled) return setActive(i);
      }
      return;
    }
    const now = Date.now();
    const prefix = (now - search.current.time < 700 ? search.current.text : '') + key.toLocaleLowerCase();
    search.current = { text: prefix, time: now };
    const match = options.findIndex(o => !o.disabled && o.label.toLocaleLowerCase().startsWith(prefix));
    if (match >= 0) setActive(match);
  }

  return <div className="dropdown">
    {!hideLabel && <label htmlFor={id ?? uid}>{label}</label>}
    <button ref={trigger} id={id ?? uid} type="button" tabIndex={0} role="combobox" className="dropdown-trigger"
      aria-label={label} aria-haspopup="listbox" aria-expanded={open} aria-controls={open ? listId : undefined}
      aria-activedescendant={open ? `${uid}-${active}` : undefined} disabled={disabled || first < 0}
      name={name} value={value} title={open ? undefined : current} onKeyDown={navigate} onClick={open ? close : show}>
      <span className="truncate">{current}</span><Icon name="chevron" size={16} />
    </button>
    {open && <div ref={list} id={listId} role="listbox" aria-label={label} className="dropdown-list"
      onMouseDown={e => e.preventDefault()}>
      {options.map((option, i) => <div key={option.value} id={`${uid}-${i}`} role="option"
        aria-selected={i === selected} aria-disabled={option.disabled || undefined} data-active={i === active || undefined}
        data-divider={option.dividerAfter || undefined} data-value={option.value}
        onPointerMove={e => {
          if (e.pointerType !== 'mouse' || option.disabled || i === active) return;
          hovering.current = true;
          setActive(i);
        }}
        onClick={() => commit(i)}>
        <span>{option.label}</span>{i === selected && <Icon name="check" size={16} />}
      </div>)}
    </div>}
  </div>;
}
