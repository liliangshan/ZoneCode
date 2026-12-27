import { invoke } from '@tauri-apps/api/core';

export type Scope = { projectId: string; sessionId: string };
export type Bounds = { x: number; y: number; width: number; height: number };
export type Action = { kind: 'open'; bounds: Bounds; path: string } | { kind: 'layout'; bounds: Bounds }
  | { kind: 'hide' | 'close' | 'read' | 'capture' | 'reload' | 'back' | 'forward' }
  | { kind: 'navigate'; path: string } | { kind: 'click'; page: string; target: string };
let pending: Promise<unknown> = Promise.resolve();

/** Serialize the single native surface across React unmounts, including close during a slow open. */
export function send(scope: Scope, action: Action) {
  const result = pending.then(() => invoke<unknown>('preview_action', { scope, action }));
  pending = result.catch(() => undefined);
  return result;
}

/** Extra native surfaces cannot sit above a shell modal, a tab menu or a collapsed panel. Measure in logical pixels. */
function measure(slot: HTMLElement): Bounds | undefined {
  if (document.querySelector('dialog[open], .dock-menu') || document.visibilityState !== 'visible') return;
  const rect = slot.getBoundingClientRect();
  // A slot centred on half a pixel keeps its full width.
  const x = Math.round(rect.left), y = Math.ceil(rect.top);
  const width = Math.round(rect.right) - x, height = Math.floor(rect.bottom) - y;
  if (x < 0 || y < 48 || width < 100 || height < 64 || x + width > innerWidth || y + height > innerHeight) return;
  return { x, y, width, height };
}

/** Report the place of a slot, only when it changes. There is none while the slot is covered or not shown. */
export function follow(node: HTMLElement, active: boolean, change: (bounds: Bounds | undefined) => void) {
  let live = true, frame = 0, last = '';
  function sync() {
    if (!live) return;
    const bounds = active ? measure(node) : undefined;
    const key = JSON.stringify(bounds ?? null);
    if (last === key) return;
    last = key;
    change(bounds);
  }
  /** Coalesce layout, window and dialog mutations, including opening the project settings. */
  function schedule() { cancelAnimationFrame(frame); frame = requestAnimationFrame(sync); }
  const resize = new ResizeObserver(schedule); resize.observe(node); resize.observe(document.body);
  const dialogs = new MutationObserver(schedule);
  dialogs.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['open', 'data-left', 'data-right'] });
  window.addEventListener('resize', schedule); document.addEventListener('visibilitychange', sync);
  sync();
  return () => {
    live = false; cancelAnimationFrame(frame); resize.disconnect(); dialogs.disconnect();
    window.removeEventListener('resize', schedule); document.removeEventListener('visibilitychange', sync);
  };
}
