import { Channel, invoke } from '@tauri-apps/api/core';
import type { Label } from '../i18n';

export type Fields = { id: string; name: string; description: string; urlPrefix: string; inject: 'header' | 'body'; key?: string };
type Revocation = 'sourceDisabled' | 'sourceRemoved' | 'authorityChanged' | 'cookieEnded';
export type Row = Fields & { bodyFormat?: 'json' | 'text'; domain: string; revision: string; source: 'user' | 'automatic'; enabled: boolean; sourceRevoked: boolean; revocation?: Revocation };
const revocations: Record<Revocation, Label> = {
  sourceDisabled: '来源凭据已停用', sourceRemoved: '来源凭据已删除',
  authorityChanged: '原授权已失效', cookieEnded: 'Cookie 已过期或撤销',
};
export function reason(row: Row): Label {
  return row.revocation && Object.hasOwn(revocations, row.revocation) ? revocations[row.revocation] : '来源已失效';
}
type Scope = { projectId: string; view: string };
export type Ready = { state: 'ready'; scope: Scope; revision: string; rows: Row[]; affected: number };
export type Recovery = { state: 'recovery'; scope: Scope; revision: string; count: number | null; reason: 'restoreRequired' | 'newer' | 'foreign' | 'damaged' };
export type View = Ready | Recovery;
type Input = { text: string } | { json: string };
export type Save = { kind: 'create'; fields: Fields; value: Input } | { kind: 'keep'; id: string; fields: Fields } |
  { kind: 'replace'; id: string; fields: Fields; value: Input };
export type Change = { command: 'credential_save'; action: Save } | { command: 'credential_switch'; action: { id: string; enabled: boolean } } |
  { command: 'credential_remove'; action: { id: string } } | { command: 'credential_clear'; action: { confirmedCount: number } } |
  { command: 'credential_restore'; action: 'restore' | 'clear' | 'setAside' };

/** Never use a response for a different view, nor treat an unrecognized reply as an empty project. */
export async function fetchCredentials(projectId: string): Promise<View> {
  const view = await invoke<View>('credential_list', { projectId });
  if (view?.scope?.projectId !== projectId || !view.scope.view || !view.revision) throw 'scopeMismatch';
  if (view.state === 'ready' && Array.isArray(view.rows)) return view;
  if (view.state === 'recovery' && ['restoreRequired','damaged','newer','foreign'].includes(view.reason)) return view;
  throw 'unavailable';
}

export async function commit(view: View, change: Change): Promise<Ready> {
  const { scope, revision } = view;
  const next = await invoke<Ready>(change.command, { scope, revision, action: change.action });
  if (next?.state !== 'ready' || next.scope?.projectId !== scope.projectId || next.scope.view !== scope.view ||
      !next.revision || !Array.isArray(next.rows)) throw 'durabilityUncertain';
  return next;
}

/** Subscribe before reading. The desktop keeps one channel for this document, across both entry points. */
type Notice = { type: 'credentials/changed'; projectId: string; revision: string } | { type: 'credentials/reload' } | { type:'credentials/request'; requestId:string };
const listeners = new Set<(event: Notice) => void>();
let subscription: Promise<void> | undefined;
export function watchCredentials(listener: (event: Notice) => void) {
  listeners.add(listener);
  if (!subscription) {
    const events = new Channel<Notice>(event => { for (const notify of listeners) notify(event); });
    subscription = invoke<void>('watch_credentials', { events }).catch(() => { subscription = undefined; });
  }
  return { ready: subscription, stop: () => { listeners.delete(listener); } };
}

export type JsonPosition = { line: number; column: number };

/** Never display parser messages or unvalidated data from a failed command. */
export function jsonPosition(error: unknown): JsonPosition | undefined {
  if (!error || typeof error !== 'object' || !('invalidJson' in error)) return;
  const at = error.invalidJson;
  if (!at || typeof at !== 'object' || !('line' in at) || !('column' in at)) return;
  const { line, column } = at;
  if (typeof line === 'number' && typeof column === 'number' && Number.isSafeInteger(line) && Number.isSafeInteger(column) &&
      line > 0 && column > 0 && line <= 65537 && column <= 65537) return { line, column };
}

const failures: Record<string, Label> = {
  duplicate: '凭据标志已存在。', invalidId: '标志只能使用字母、数字、短横线和下划线。', invalidLabel: '请检查名称和说明。',
  invalidUrl: '请填写不含账号、查询串和片段的 HTTP(S) 地址。', invalidHeader: '请检查字段名和单行字段值。',
  invalidBody: '请填写有效的 JSON 对象，不能有重复字段。', invalidValue: '请填写凭据值。',
  replacementRequired: '扩大范围或更改注入字段时，请重新填写凭据值。',
  staleRevision: '凭据已更改，请重新加载后再编辑。', scopeMismatch: '当前项目已切换，请重新打开凭据。',
  missing: '凭据已更改，请重新加载后再编辑。', locked: '凭据库已锁定', sourceRevoked: '来源已失效',
  recoveryConflict: '凭据文件冲突，原文件未改动。', damaged: '凭据文件已损坏。', newer: '请使用较新版本打开凭据文件。',
  foreign: '凭据文件属于其他项目或凭据库。', limit: '凭据数量或大小超出限制。', storageFull: '磁盘空间不足，未保存。',
  durabilityUncertain: '保存结果未确认，请重新加载并核对。', unsafePath: '凭据文件路径不安全，无法读写。',
};
export function problem(error: unknown): Label {
  return typeof error === 'string' && Object.hasOwn(failures, error) ? failures[error]! : '无法读写项目凭据，请重试。';
}

/** Preview only. Rust always validates the original input, not this browser-normalized URL. */
export function destination(raw: string) {
  if (!/^https?:\/\/[^/?#@%]+(?:\/[^?#]*)?$/i.test(raw) || /[\\\s\x00-\x1f]/.test(raw)) return;
  try {
    const url = new URL(raw);
    if (url.username || url.password || url.port === '0' || url.hostname.endsWith('.')) return;
    const path = raw.slice(raw.indexOf('://') + 3).split('/').slice(1);
    if (path.some((part, i) => {
      const decoded = decodeURIComponent(part);
      return (!part && i < path.length - 1) || /[%/\\?#;\x00-\x1f]|[. ]$/.test(decoded) || decoded !== decoded.normalize('NFKC');
    })) return;
    return `${url.protocol}//${url.hostname}:${url.port || (url.protocol === 'https:' ? '443' : '80')}${url.pathname}`;
  } catch { return; }
}
