import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Channel, invoke } from '@tauri-apps/api/core';
import type { Label } from '../i18n';
import { imageNotice, type ImageNotice } from '../bridge/images';
import { targetKey, type Project, type Target } from './projects';

export type Notice = Target & { executionId: string; kind: string };
type Signal = { type: 'open'; notice: Notice } | { type: 'unavailable' | 'imageDeliveryFailed' } | ImageNotice;
export const modifier = /mac/i.test(navigator.platform) ? '⌘' : 'Ctrl';
type Scope = {
  projects: readonly Project[]; current?: Project; target: Target | null;
  blocked: boolean; select: (p: Project, area: Target['chatArea']) => void;
  settings: () => void; reveal: (p: Project) => void;
};

/** Bind the document, not a cached project. The existing stop control carries the exact execution ID. */
export function useSystemControls(enabled: boolean, scope: Scope) {
  const latest = useRef(scope);
  useLayoutEffect(() => { latest.current = scope; });
  const [warning, warn] = useState<Label>();
  const [requests, setRequests] = useState<Notice[]>([]);
  const [destination, setDestination] = useState<Notice>();
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    const failure = () => { if (live) warn('系统通知不可用。任务和记录不受影响，请检查系统通知权限并重新打开应用。'); };
    queueMicrotask(() => {
      if (!live) return;
      const events = new Channel<Signal>();
      events.onmessage = event => {
        if (!live) return;
        if (event.type === 'image') imageNotice(event);
        else if (event.type === 'imageDeliveryFailed') warn('图片结果未能确认送达模型，请查看原会话的图片任务。未自动重发。');
        else if (event.type === 'open') setRequests(list => [...list, event.notice]);
        else failure();
      };
      void invoke('watch_system', { events }).catch(failure);
    });
    return () => { live = false; };
  }, [enabled]);
  // Do not discard a settings edit, an approval or a close confirmation when a notification arrives.
  useLayoutEffect(() => {
    const next = requests[0];
    if (!next || scope.blocked) return;
    const project = scope.projects.find(p => p.id === next.projectId);
    if (!project || project.closed || project.closing || !['main','parallel'].includes(next.chatArea)) {
      warn('无法定位原记录。未执行任务，请在原项目中搜索记录。');
    } else {
      scope.select(project, next.chatArea);
      if (project.archived) scope.reveal(project);
      setDestination(next);
    }
    setRequests(list => list.slice(1));
  }, [requests, scope]);
  useLayoutEffect(() => {
    function key(event: KeyboardEvent) {
      if (event.defaultPrevented || event.repeat || event.isComposing || event.keyCode === 229 || event.altKey || event.shiftKey || event.metaKey === event.ctrlKey) return;
      const { current, target, projects, blocked, select, settings } = latest.current;
      if (blocked || document.querySelector('dialog[open],[role=menu]')) return;
      const frame = document.querySelector<HTMLIFrameElement>('.chat-mount iframe');
      const doc = event.currentTarget as Document;
      if (doc !== document && (frame?.contentDocument !== doc || document.activeElement !== frame)) return;
      const focused = doc.activeElement;
      if (focused?.matches('input,textarea,select,[contenteditable=true]') && !focused.matches('[data-role=composer]')) return;
      const shortcut = event.code;
      if (!['Comma','BracketLeft','BracketRight','Period'].includes(shortcut)) return;
      event.preventDefault();
      if (shortcut === 'Comma') { settings(); return; }
      if (shortcut === 'BracketRight') {
        const opened = projects.filter(p => !p.closed && !p.archived && !p.closing);
        const project = opened[(opened.findIndex(p => p.id === target?.projectId) + 1) % opened.length];
        if (project && project.id !== current?.id) select(project, 'main');
        return;
      }
      if (!current || !target || current.closed || current.closing || current.archived || frame?.parentElement?.dataset.target !== targetKey(target)) return;
      if (shortcut === 'BracketLeft') { select(current, target.chatArea === 'main' ? 'parallel' : 'main'); return; }
      const stop = frame.contentDocument?.querySelector<HTMLButtonElement>('[data-queue-action=stop]');
      if (stop && !stop.disabled && stop.getClientRects().length) stop.click();
    }
    document.addEventListener('keydown', key, true);
    // Keyboard events in the local chat document do not bubble to the parent window.
    function loaded(event: Event) {
      if (event.target instanceof HTMLIFrameElement && event.target.matches('.chat-mount iframe')) {
        event.target.contentDocument?.addEventListener('keydown', key, true);
      }
    }
    document.addEventListener('load', loaded, true);
    return () => {
      document.removeEventListener('load', loaded, true);
      document.removeEventListener('keydown', key, true);
      document.querySelector<HTMLIFrameElement>('.chat-mount iframe')?.contentDocument?.removeEventListener('keydown', key, true);
    };
  }, []);
  useLayoutEffect(() => {
    if (!destination) return;
    if (!scope.target || targetKey(destination) !== targetKey(scope.target)) { setDestination(undefined); return; }
    let timer = 0;
    const deadline = Date.now() + 5000;
    function locate() {
      const frame = document.querySelector<HTMLIFrameElement>('.chat-mount iframe');
      const doc = frame?.parentElement?.dataset.target === targetKey(destination!) ? frame?.contentDocument : null;
      const id = destination!.executionId;
      const rows = Array.from(doc?.querySelectorAll<HTMLElement>('[data-role=messages] [data-id]') ?? []);
      const row = rows.find(el => el.dataset.executionAliases?.split(' ').includes(id)) ??
        [`cli-reply-${id}`, `recovered:${id}`, `cli-user-${id}`].map(name => rows.find(el => el.dataset.id === name)).find(Boolean);
      if (row) {
        doc?.querySelector('[data-history-match]')?.removeAttribute('data-history-match');
        row.dataset.historyMatch = 'true';
        // A notification must never leave Enter on the archive's restore button.
        if (!doc?.querySelector('.ask-modal')) {
          row.tabIndex = -1;
          row.focus({ preventScroll: true });
        }
        row.scrollIntoView({ block: 'center' });
        setDestination(undefined);
      } else if (Date.now() < deadline) timer = window.setTimeout(locate, 75);
      else { warn('无法定位原记录。未执行任务，请在原项目中搜索记录。'); setDestination(undefined); }
    }
    timer = window.setTimeout(locate, 0);
    return () => window.clearTimeout(timer);
  }, [destination, scope.target]);
  useEffect(() => {
    if (!warning) return;
    const timer = window.setTimeout(() => warn(undefined), 9000);
    return () => window.clearTimeout(timer);
  }, [warning]);
  return warning;
}

/** Tells which chat area the model has just opened a web page for. */
export function useBrowserOpened(enabled: boolean, opened: (target: Target) => void) {
  const latest = useRef(opened);
  useLayoutEffect(() => { latest.current = opened; });
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      const channel = new Channel<Target>();
      channel.onmessage = target => { if (live) latest.current(target); };
      void invoke('watch_browser', { channel }).catch(() => {});
    });
    return () => { live = false; };
  }, [enabled]);
}
