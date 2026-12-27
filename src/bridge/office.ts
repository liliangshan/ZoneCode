import { Channel, invoke } from '@tauri-apps/api/core';
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';
import type { Area } from '../../packages/chat-protocol/index.ts';

export type Grant = 'unknown' | 'authorized' | 'unauthorized' | 'conflict' | 'mainOnly';
export type OfficeIssue = 'offline' | 'login' | 'expired' | 'rejected' | 'invalid' | 'conflict' | 'vault' | 'stale' | 'unconfirmed' | 'localLogout' | 'disabled'
  | 'verify' | 'changed' | 'enroll' | 'unsupported' | 'name' | 'storage';
const remotes = ['disconnected', 'connecting', 'online', 'recovering', 'paused', 'inUse', 'unproven', 'unsupported', 'outdated', 'refused', 'unavailable'] as const;
/** The connection that the native process holds. The page shows it and leaves a wish, but never opens one. */
export type RemoteState = typeof remotes[number];
/** Another computer with what may be the same folder. A product name is a label, not proof. */
export type Holder = { computerId: string; computer: string; relation: 'same' | 'different' | 'undecided';
  online: boolean; canPair: boolean; managed: boolean; product: string; workspacePath: string };
/** Work another app may still be doing in the folder. Its text stays with that app. */
export type Unfinished = { computer: string; chatArea: '' | 'main' | 'parallel'; state: string };
/** A change of hands that still needs a decision, or whose last answer was lost. */
export type Takeover = { stage: 'frozen' | 'unknown'; ready: boolean; expiresAt: number; revision: string; tasks: Unfinished[] };
/** Why the controller refuses one folder, and what it would accept instead. Only the native side knows the operation behind it. */
export type Review = { projectId: string; mode: 'authorize' | 'owned' | 'pair' | 'transfer' | 'upgradeRequired' | 'needsReview';
  minimumVersion: string | null; recoveryAvailable: boolean; actions: ('authorize' | 'transfer' | 'force' | 'other')[];
  holders: Holder[]; tasks: Unfinished[]; takeover: Takeover | null };
export type Folder = { computer: string; workspacePath: string };
/** An answer about another computer, with everything it would change, waiting for the account password. While both apps
 * hold a shared folder, it cannot be given at all. */
export type Answer = { computerId: string; computer: string; same: boolean; affected: Folder[]; shared: Folder[] };
export type OtherComputer = { computerId: string; computer: string; canPair: boolean };
/** What the controller has confirmed about one area of an open folder. `unready` means that no phone can use it now. */
export type Reach = 'waiting' | 'online' | 'unready' | 'tooLarge';
/** Why a finished result has not reached the phone. The native side decides it from proof; the page only explains it. */
export type Cause = 'unverified' | 'unregistered' | 'signedOut' | 'otherAccount' | 'unproven' | 'unclear' | 'revoked' | 'moved' | 'identity' | 'target';
/** A result that waits. To another account it is a name without details. */
export type WaitingResult = { id: string; executionId?: string; status?: string; occurredAt?: number };
/** Results of one area that wait for the same reason. The list may be shorter than the count. */
export type DeliveryIssue = { chatArea: Area; cause: Cause; standing: 'temporarilyUnavailable' | 'needsReview' | 'undeliverable';
  count: number; records: WaitingResult[] };
/** `waiting` counts those which the connection sends by itself. */
export type Deliveries = { waiting: number; issues: DeliveryIssue[] };
export type OfficeSnapshot = {
  /** Native order of the projections. Replies and notices overtake each other on their way here. */
  turn: number;
  revision: string; email: string | null; route?: 'cn' | 'global' | null; expiresAt: number | null; computer: string | null;
  remote: RemoteState;
  /** The grants were read completely, and nothing has failed since. */
  checked: boolean;
  grants: Record<string, Grant>; registeredComputers?: Record<string, string>; problem: OfficeIssue | null;
  /** This computer's saved credential ended: another app recovered the record, or it was removed. */
  replaced?: boolean;
  differentComputers?: OtherComputer[]; review?: Review | null; answer?: Answer | null;
  /** Conflicting folders which another app holds by the controller's own record. A registered name alone is no such record. */
  held?: Record<string, { computer: string; product: string }>;
  /** Folders offered on the connection now. One that is missing here is not online, whatever its grant says. */
  presence?: Record<string, Record<Area, Reach>>;
  deliveries?: Record<string, Deliveries>;
  /** The page that the message answers: a folder, or '' for the computer. Only this window knows it. */
  about?: string;
};
export type OfficeStep = { kind: 'begin'; password: string } | { kind: 'confirm'; accept: string } | { kind: 'switch' | 'cancel' | 'check' };
export type OfficeAction = { kind: 'refresh' | 'logout' | 'connect' | 'disconnect' }
  | { kind: 'login'; route: 'cn' | 'global'; email: string; password: string }
  | { kind: 'authorize' | 'inspect'; projectId: string; name: string } | { kind: 'revoke'; projectId: string }
  | { kind: 'answer'; computerId: string; same: boolean } | { kind: 'relate'; password: string }
  | { kind: 'takeover'; projectId: string; step: OfficeStep }
  | { kind: 'retire'; projectId: string; chatArea: Area; cause: Cause; records: string[] };

/** The native side makes one decision about the account and its folders at a time. The connection and the saved results do not
 * wait for a network reply, so neither blocks a decision nor is blocked by one. */
type Lane = 'session' | 'link' | 'outbox';
const lanes: Partial<Record<OfficeAction['kind'], Lane>> = { connect: 'link', disconnect: 'link', retire: 'outbox' };
/** What is being done, and to which folder. It never holds what the user typed. */
export type Busy = Partial<Record<Lane, { kind: OfficeAction['kind']; project?: string }>>;

const disabled: OfficeSnapshot = { turn: 0, revision: '', email: null, expiresAt: null, computer: null,
  remote: 'disconnected', checked: false, grants: {}, problem: 'disabled' };

function readable(reply: OfficeSnapshot) {
  return !!reply?.revision && !!reply.grants && Number.isSafeInteger(reply.turn) && remotes.includes(reply.remote)
    && (!reply.review || [reply.review.holders, reply.review.actions, reply.review.tasks].every(Array.isArray))
    && (!reply.answer || [reply.answer.affected, reply.answer.shared].every(Array.isArray))
    && Object.values(reply.deliveries ?? {}).every(item => Array.isArray(item?.issues) && item.issues.every(issue => Array.isArray(issue.records)))
    && (reply.email === null || typeof reply.email === 'string' && reply.email.includes('@') && Number.isSafeInteger(reply.expiresAt));
}

/** Keep one native account projection for this window. No drafts, credentials or panel-local identity cache. */
export function useOfficeState(initial?: OfficeSnapshot) {
  const [snapshot, setSnapshot] = useState(initial ?? disabled);
  const current = useRef(snapshot);
  const flights = useRef<Partial<Record<Lane, { kind: OfficeAction['kind']; reply: Promise<OfficeSnapshot> }>>>({});
  const speaker = useRef<Lane>('session');
  const [busy, setBusy] = useState<Busy>({});

  /** The facts are always the newest ones. A message belongs to the reply it came with, so a notice never clears it, and
   * neither does a success about something else. */
  const accept = useCallback((next: OfficeSnapshot, lane?: Lane, about?: string) => {
    const seen = current.current;
    const facts = next.turn > seen.turn ? next : seen;
    const told = lane ? !!next.problem || lane === 'session' || speaker.current === lane : facts === next && !!next.problem;
    if (lane && told) speaker.current = lane;
    current.current = { ...facts, problem: told ? next.problem : seen.problem, about: told ? about : seen.about };
    setSnapshot(current.current);
    return current.current;
  }, []);

  /** One action of a kind at a time; reads are shared. Never replay a credential, grant or removal after a lost receipt. */
  const act = useCallback((action: OfficeAction, about?: string): Promise<OfficeSnapshot> => {
    const { kind } = action, previous = current.current;
    if (!previous.revision || previous.problem === 'disabled') return Promise.resolve(previous);
    const lane = lanes[kind] ?? 'session', running = flights.current[lane];
    if (running) return kind === 'refresh' ? running.reply : Promise.resolve({ ...previous, problem: 'stale' });
    setBusy(all => ({ ...all, [lane]: { kind, project: 'projectId' in action ? action.projectId : undefined } }));
    // A decision replaces the revision. What was asked for meanwhile follows it instead of being refused as outdated.
    const decision = lane === 'session' || flights.current.session?.kind === 'refresh' ? undefined : flights.current.session?.reply;
    const reply = Promise.resolve(decision).then(() => invoke<OfficeSnapshot>('office_action', { revision: current.current.revision, action })).then(reply => {
      if (!readable(reply)) throw new Error('Invalid remote office receipt');
      if (lane !== 'outbox') return accept(reply, lane, about);
      // What went wrong with a saved result is answered where it was asked. Neither the account nor the folder is in doubt,
      // and one that changed under the question needs another look.
      return { ...accept({ ...reply, problem: null }), problem: reply.problem === 'stale' ? 'changed' : reply.problem };
    }).catch((): OfficeSnapshot => {
      if (lane === 'outbox') return { ...current.current, problem: 'unconfirmed' };
      if (lane === 'session') current.current = { ...current.current, checked: false };
      return accept({ ...current.current, problem: kind === 'refresh' ? 'offline' : 'unconfirmed' }, lane, about);
    }).finally(() => { delete flights.current[lane]; setBusy(all => ({ ...all, [lane]: undefined })); });
    flights.current[lane] = { kind, reply };
    return reply;
  }, [accept]);

  /** Tell the native side that the network may be back. It decides alone whether that means anything. */
  const wake = useCallback(() => {
    const { revision, problem } = current.current;
    if (revision && problem !== 'disabled') void invoke('office_action', { revision, action: { kind: 'wake' } }).catch(() => {});
  }, []);

  const native = !!initial?.revision && initial.problem !== 'disabled';
  useEffect(() => {
    if (!native) return;
    let live = true;
    // A second mount in development would replace the first subscription, so only the one that stays asks for it.
    queueMicrotask(() => {
      if (!live) return;
      const events = new Channel<OfficeSnapshot>();
      events.onmessage = next => { if (live && readable(next)) accept(next); };
      // Without it, the regular check below still shows the connection.
      void invoke('watch_office', { events }).catch(() => {});
    });
    return () => { live = false; };
  }, [accept, native]);

  const { expiresAt } = snapshot;
  const signedIn = !!snapshot.email && snapshot.problem !== 'disabled' && !!expiresAt;
  useEffect(() => {
    if (!signedIn || busy.session) return;
    // Only restore an already authenticated session. Never log in or authorize a project during startup.
    const delay = Math.min(30000, Math.max(1000, expiresAt! - Date.now()));
    const timer = window.setTimeout(() => { void act({ kind: 'refresh' }); }, delay);
    return () => window.clearTimeout(timer);
  }, [act, busy.session, expiresAt, signedIn]);
  useEffect(() => {
    if (!signedIn) return;
    /** A browser offline event is not a logout, and a returning network is only a hint. The connection reads the folders
     * again by itself. Repeat here just the list that failed for want of a network, never a message that needs an answer. */
    function back() {
      wake();
      const { checked, problem } = current.current;
      if (!checked && (!problem || problem === 'offline')) void act({ kind: 'refresh' });
    }
    window.addEventListener('online', back);
    return () => window.removeEventListener('online', back);
  }, [act, signedIn, wake]);
  return { snapshot, busy, act, wake };
}

/** Shared by all entry points, including the settings category inside its existing dialog. */
export const OfficeContext = createContext<ReturnType<typeof useOfficeState> | null>(null);

/** Use the application-level owner rather than constructing a second connection on mount. */
export function useOffice() {
  const owner = useContext(OfficeContext);
  if (!owner) throw new Error('Missing remote office owner');
  return owner;
}
