import { invoke } from '@tauri-apps/api/core';
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';

export type Grant = 'unknown' | 'authorized' | 'unauthorized' | 'conflict' | 'mainOnly';
export type OfficeIssue = 'offline' | 'login' | 'expired' | 'rejected' | 'invalid' | 'conflict' | 'vault' | 'stale' | 'unconfirmed' | 'localLogout' | 'disabled';
export type OfficeSnapshot = {
  revision: string; email: string | null; expiresAt: number | null; computer: string | null;
  connection: 'disconnected' | 'online' | 'offline' | 'unavailable';
  grants: Record<string, Grant>; registeredComputers?: Record<string, string>; problem: OfficeIssue | null;
};
export type OfficeAction = { kind: 'refresh' | 'logout' }
  | { kind: 'login'; route: 'cn' | 'global'; email: string; password: string }
  | { kind: 'authorize'; projectId: string; name: string } | { kind: 'revoke'; projectId: string };

const disabled: OfficeSnapshot = { revision: '', email: null, expiresAt: null, computer: null,
  connection: 'disconnected', grants: {}, problem: 'disabled' };

/** Keep one native account projection for this window. No drafts, credentials or panel-local identity cache. */
export function useOfficeState(initial?: OfficeSnapshot) {
  const [snapshot, setSnapshot] = useState(initial ?? disabled);
  const current = useRef(snapshot);
  const flight = useRef<Promise<OfficeSnapshot> | null>(null);
  const [busy, setBusy] = useState<OfficeAction['kind'] | null>(null);

  /** Serialize mutations with polling and coalesce reads. Never replay a credential or grant after a lost receipt. */
  const act = useCallback((action: OfficeAction): Promise<OfficeSnapshot> => {
    const previous = current.current;
    if (!previous.revision || previous.problem === 'disabled') return Promise.resolve(previous);
    if (flight.current) return action.kind === 'refresh' ? flight.current : Promise.resolve({ ...previous, problem: 'stale' });
    setBusy(action.kind);
    const request = invoke<OfficeSnapshot>('office_action', { revision: previous.revision, action }).then(reply => {
      if (!reply?.revision || !reply.grants || !['online','offline','disconnected','unavailable'].includes(reply.connection)
          || (reply.email !== null && (typeof reply.email !== 'string' || !reply.email.includes('@') || !Number.isSafeInteger(reply.expiresAt)))) {
        throw new Error('Invalid remote office receipt');
      }
      return reply;
    }).catch((): OfficeSnapshot => ({ ...previous, connection: 'unavailable',
      problem: action.kind === 'refresh' ? 'offline' : 'unconfirmed' })).then(next => {
      current.current = next;
      setSnapshot(next);
      return next;
    }).finally(() => { flight.current = null; setBusy(null); });
    flight.current = request;
    return request;
  }, []);

  useEffect(() => {
    if (!snapshot.email || snapshot.problem === 'disabled' || !snapshot.expiresAt) return;
    // Only restore an already authenticated session. Never log in or authorize a project during startup.
    const delay = Math.min(30000, Math.max(1000, snapshot.expiresAt - Date.now()));
    const timer = window.setTimeout(() => { void act({ kind: 'refresh' }); }, delay);
    /** A browser offline event is not a logout. Check the same native session after connectivity returns. */
    function refresh() { void act({ kind: 'refresh' }); }
    window.addEventListener('online', refresh);
    return () => { window.clearTimeout(timer); window.removeEventListener('online', refresh); };
  }, [act, snapshot]);
  return { snapshot, busy, act };
}

/** Shared by all entry points, including the settings category inside its existing dialog. */
export const OfficeContext = createContext<ReturnType<typeof useOfficeState> | null>(null);

/** Use the application-level owner rather than constructing a second connection on mount. */
export function useOffice() {
  const owner = useContext(OfficeContext);
  if (!owner) throw new Error('Missing remote office owner');
  return owner;
}
