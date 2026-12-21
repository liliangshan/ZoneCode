import { useContext, useLayoutEffect, useRef } from 'react';
import type { AreaPolicy } from '../bridge/storage';
import { DisplayLanguage } from '../i18n/context';
import '../../packages/chat-ui/legacy/permissionPicker.js';
import '../../packages/chat-ui/legacy/permissionPicker.css';

type Mode = AreaPolicy['permissionMode'];
declare global {
  interface Window {
    llsAccessPicker: {
      labels: (language: string) => string[];
      bind: (trigger: HTMLButtonElement, language: string, mode: Mode, choose: (mode: Mode) => void, layer: HTMLElement) => void;
      close: (restore: boolean) => void;
    };
  }
}
const picker = window.llsAccessPicker;

/** Reuse the chat toolbar's localized titles, explanations, checkmarks and keyboard controls. */
export function AccessChoice({ mode, change, disabled }: { mode: Mode; change: (mode: Mode) => void; disabled: boolean }) {
  const language = useContext(DisplayLanguage);
  const button = useRef<HTMLButtonElement>(null);
  const choose = useRef(change);
  useLayoutEffect(() => { choose.current = change; }, [change]);
  useLayoutEffect(() => {
    const trigger = button.current!;
    const layer = trigger.closest('dialog') ?? document.body;
    picker.bind(trigger, language, mode, value => choose.current(value), layer);
    // The outer setup dialog blocks cancellation. Dismiss just the nested picker first.
    function dismiss(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.isComposing || trigger.getAttribute('aria-expanded') !== 'true') return;
      event.preventDefault();
      event.stopPropagation();
      picker.close(true);
    }
    layer.addEventListener('keydown', dismiss);
    return () => {
      layer.removeEventListener('keydown', dismiss);
      picker.close(false); trigger.onclick = null; trigger.onkeydown = null;
    };
  }, [language, mode, disabled]);
  return <div className="dropdown setup-access">
    <label htmlFor="setup-access">{picker.labels(language)[0]}</label>
    <button id="setup-access" ref={button} name="permissionMode" value={mode} type="button"
      className="dropdown-trigger lls-access-trigger" disabled={disabled} />
  </div>;
}
