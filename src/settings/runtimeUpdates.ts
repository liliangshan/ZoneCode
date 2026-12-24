import { useEffect, useSyncExternalStore } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useVaultBlocked } from './VaultNotice';

/** Newer compatible versions in CLI, Node.js, npx order. Null means that component is current. */
export type Available = readonly (string | null)[];
type State = { available?: Available; dismissed?: string };
const key = 'zonecode.runtimeUpdates.dismissed';
const day = 24 * 60 * 60 * 1000;
const settle = 10_000; // Leave startup and the first conversation restore alone.

function savedDismissal() {
  try { return localStorage.getItem(key) ?? undefined; } catch { return undefined; }
}
let state: State = { dismissed: savedDismissal() };
let epoch = 0;
const listeners = new Set<() => void>();
function publish(next: State) {
  state = next;
  for (const listener of listeners) listener();
}
function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
const signature = (rows: Available) => rows.map(v => v ?? '').join('/');

/** An install supersedes any check that is still in flight. */
export function clearUpdates() {
  epoch++;
  publish({ dismissed: state.dismissed });
}
/** Hide the prompt for these versions only. The settings dots stay until they are installed. */
export function dismissUpdates() {
  if (!state.available) return;
  const dismissed = signature(state.available);
  try { localStorage.setItem(key, dismissed); } catch { /* Still hidden in this window. */ }
  publish({ ...state, dismissed });
}
/** Metadata only. An offline or rejected check is silent and keeps the previous result. */
async function check() {
  const started = ++epoch;
  try {
    const rows = await invoke<Available | null>('check_environment_updates');
    if (started !== epoch || !Array.isArray(rows) || rows.length !== 3
      || !rows.every(v => v === null || (typeof v === 'string' && /^\d+\.\d+\.\d+$/.test(v)))) return;
    publish({ dismissed: state.dismissed, available: rows.some(Boolean) ? rows : undefined });
  } catch { /* Checking again tomorrow is enough; the manual button reports failures. */ }
}

export function useRuntimeUpdates() {
  const { available, dismissed } = useSyncExternalStore(subscribe, () => state);
  return { available, prompt: !!available && signature(available) !== dismissed };
}

/** Mounted once per window. Setup discloses this check, so it never runs before setup completes. */
export function RuntimeWatch({ enabled }: { enabled: boolean }) {
  const active = !useVaultBlocked() && enabled;
  useEffect(() => {
    if (!active) return;
    const first = window.setTimeout(check, settle);
    const daily = window.setInterval(check, day);
    return () => { window.clearTimeout(first); window.clearInterval(daily); };
  }, [active]);
  return null;
}
