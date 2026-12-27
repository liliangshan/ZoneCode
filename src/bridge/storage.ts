import type { OfficeSnapshot } from './office';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { messages, deviceLanguage, type Label } from '../i18n';
import type { NativePreferences } from '../settings/preferences';
import { areas, type Project, type RuntimeState, type Target } from '../shell/projects';

/** A display resource has no byte payload, source path or usable dispatch capability. */
type Resource = { resourceId: string; name: string; image?: boolean };
export type ReplyUsage = { input: number | null; output: number | null; cached: number | null; cacheWrite: number | null };
export type RequestView = {
  executionId: string; modelRequestId: string; ordinal: number;
  origin: 'main' | 'child' | 'compaction'; parentCallId?: string;
  state: 'open' | 'completed' | 'failed' | 'incomplete'; completedAtMs?: number; elapsedMs?: number;
  usageRevision: number; usage?: ReplyUsage;
};
export type TaskPhase = 'running' | 'betweenSteps' | 'paused' | 'review' | 'succeeded' | 'failed' | 'cancelled' | 'cleared';
export type HttpReport = { stage: 'notSent' | 'received' | 'withheld' | 'unknown' | 'undelivered'; status?: number };
export type TaskDelta = {
  itemId: string; queueId: string; anchorId: string; phase: TaskPhase; viewRevision: number;
  elapsedMs?: number; truncated?: boolean; compaction?: boolean;
  thinking?: { segment: number; modelRequestId?: string | null; text: string }[];
  tools: { segment: number; modelRequestId?: string | null; name: string; callId: string; status: 'pending' | 'success' | 'failed' | 'notRun' | 'unknown'; boundary: number;
    httpReport?: HttpReport; external?: { service: string; tool: string } }[];
};
export type RequestTrace = {
  task?: TaskDelta;
  format: 1; executionId: string; requests: RequestView[];
  spans: { segment: number; modelRequestId?: string | null; text: string }[];
  finalSegments: number[]; diagnostic?: 'terminalConflict';
};
export type ClearGaps = {format:1;start:number;entries:{ordinal:number;executionId:string}[]};
export type PhaseLink = {format:1;executionId:string;generation:number;turn:number};
type HistoryRow = {
  requestTrace?: RequestTrace; committedItem?: string; reviewedAttempt?: boolean;
  clearTail?: string[];
  clearGaps?: ClearGaps;
  reviewSuccessor?: PhaseLink;
  id: string; role: 'user' | 'assistant' | 'tool' | 'system'; createdAt: number;
  segments: { id: string; kind: 'text'; text: string }[];
  imageResult?: Omit<import('./images').ImageTask, 'createdAt' | 'prompt'>;
  usage?: ReplyUsage;
  outcome?: 'succeeded' | 'failed' | 'cancelled' | 'unknown';
};
export type ModelKey = { providerId: string; modelId: string };
export type ModelChoices = { normal: ModelKey | null; taskFlow: ModelKey | null; compaction: ModelKey | null };
export type AreaPolicy = {
  reasoningEffort: 'auto' | 'low' | 'medium' | 'high' | 'xhigh';
  permissionMode: 'acceptEdits' | 'bypassPermissions';
  autoCompact: boolean; subagents?: boolean;
};
export type BatchView = {
  format: 1; atVersion: number; id: string; phase: 'active' | 'paused' | 'review' | 'succeeded' | 'ended';
  completed: number; total: number; currentItemId?: string;
  rows: { itemId: string; number: number; title: string; attachmentCount: number; canReadDetail: boolean;
    state: 'waiting' | 'editing' | 'dispatching' | 'running' | 'unknown' | 'succeeded' | 'failed' | 'cancelled' | 'skipped';
    terminalExecutionId?: string; resultPreview?: string; previewTruncated?: boolean }[];
};
export type ReviewDecision = Target & {format:1;queueId:string;action:'retryStep'|'review'|'stop';version:number;generation:number;itemId:string;executionId:string;
  submissionId?:string;anchorId?:string;turn?:number;flowDone?:number|null;stepId?:string|null};
export type AreaView = Target & { messages: HistoryRow[] } & ({ state: 'archived' } | {
  queuePending?:boolean; reviewDecision?:ReviewDecision; reviewDecisions?:ReviewDecision[];
  state: 'open'; policy?: AreaPolicy | null; selection?: ModelChoices | null; imageModel?: ModelKey | null;
  nativeTodos?: import('../../packages/chat-protocol/index.ts').NativeTodos;
  lostCalls?: number; receiptsUnavailable?: boolean;
  imageTools?: import('./images').ImageView | null; imageContext?: number; draft: { text: string; attachments: Resource[] };
  queue: { queueId: string; version: number; paused: string | null; batch?: BatchView; activity?: RuntimeState['activity']; items: {
    itemId: string; executionId?: string; imageTaskId?: string; revision: number; sequence: number; state: 'waiting' | 'editing' | 'dispatching' | 'running' | 'failed' | 'cancelled' | 'unknown';
    displayAnchor?: string; displayTurn?: number; submittedAtMs?: number; editableHere?: boolean; claimGeneration?:number;
    taskFlow?: boolean; directOnly?: boolean;
    flowStatus?: { stepId: string | null; reason: 'ready' | 'retry' | 'advance' | 'exhausted' | 'hold' | 'review' | 'maintenance' | 'creationFailed';
      retriesUsed: number; requiresReview: boolean; remainingMs?: number };
    plan?: { title: string; summary: string; tasks: { id: string; title: string; description: string; status: 'pending' | 'in_progress' | 'completed' }[] };
    flowDone?: number; autoCompacting?: boolean; text: string; attachments: Resource[]; failureReason?: 'attachment'|'autoContinue';
  }[] };
});

/** Reject stale lifecycle or destination replies instead of displaying them in a different document. */
export async function loadArea(target: Target, archived: boolean, retry: boolean, editorId?:string): Promise<AreaView> {
  const view = await invoke<AreaView>('load_area', { projectId: target.projectId, chatArea: target.chatArea,
    ...(editorId ? {editorId}:{}),
    ...(retry && !archived ? { retry: true } : {}) });
  if (view?.projectId !== target.projectId || view.chatArea !== target.chatArea || !Array.isArray(view.messages)
      || view.state !== (archived ? 'archived' : 'open')
      || (view.state === 'open' && (!Array.isArray(view.queue?.items) || !Array.isArray(view.draft?.attachments)
        || (view.queuePending !== undefined && typeof view.queuePending !== 'boolean')
        || (view.reviewDecisions !== undefined && !Array.isArray(view.reviewDecisions))))) {
    throw new Error('Invalid area view');
  }
  return view;
}

/** Only the native owner allocates desktop project IDs and resolves folder aliases. */
export type StoredProject = {
  projectId: string; displayName: string; path: string; state: 'open' | 'closed' | 'archived'; runtimes?: RuntimeState[];
  pinned?: boolean; removed?: boolean; closing?: Project['closing']; pendingConfirmation?: Project['pendingConfirmation'];
  pendingRelease?: Project['pendingRelease']; detachedCredentials?: boolean;
};

/** Reading a config does not start a CLI or imply that either area is running. */
export function desktopProject(row: StoredProject): Project {
  const project: Project = { id: row.projectId, name: row.displayName, path: row.path, example: false, archived: row.state === 'archived',
    closing: row.closing, pendingConfirmation: row.pendingConfirmation, pendingRelease: row.pendingRelease,
    closed: row.state === 'closed', pinned: !!row.pinned, status: { main: 'stopped', parallel: 'stopped' } };
  return mergeRuntimes(project, row.runtimes ?? []);
}

/** Merge only known native destinations. Older generations and a late starting reply cannot undo readiness. */
export function mergeRuntimes(project: Project, updates: RuntimeState[]): Project {
  if (project.example || project.archived || project.closed || project.closing) return project;
  let next = project;
  for (const update of updates) {
    if (update.projectId !== project.id || !areas.includes(update.chatArea)) continue;
    const area = update.chatArea;
    const prev = next.runtimes?.[area];
    if (prev && prev.generation > update.generation) continue;
    if (prev?.generation === update.generation) {
      if (prev.status !== 'starting' && update.status === 'starting') continue;
      if (prev.status === update.status && prev.failure === update.failure && prev.pid === update.pid && prev.cwd === update.cwd
          && prev.conversationId === update.conversationId && prev.contextGeneration === update.contextGeneration && prev.contextLost === update.contextLost && prev.contextTokens === update.contextTokens && prev.contextLimit === update.contextLimit && prev.compactAt === update.compactAt
          && prev.activity?.activitySeq === update.activity?.activitySeq && prev.activity?.clockRevision === update.activity?.clockRevision
          && prev.activity?.queueId === update.activity?.queueId && prev.activity?.itemId === update.activity?.itemId
          && prev.activity?.executionId === update.activity?.executionId && prev.activity?.lastModelResponseAtMs === update.activity?.lastModelResponseAtMs
          && prev.recoveryPending === update.recoveryPending && prev.waitingFor === update.waitingFor && prev.queueVersion === update.queueVersion && prev.execution?.executionId === update.execution?.executionId && prev.outcome === update.outcome && prev.executionReady === update.executionReady) continue;
    }
    next = { ...next, runtimes: { ...next.runtimes, [area]: update }, status: { ...next.status, [area]: update.status } };
  }
  return next;
}

/** Render only known storage errors; never interpolate paths, serialized payloads or IPC diagnostics. */
export function storageError(reason: unknown, fallback: Label): Label {
  return typeof reason === 'string' && Object.hasOwn(messages, reason) ? reason as Label : fallback;
}

export type Region = 'china' | 'international';
export type Setup = { projectId?: string | null; region?: Region | null; mode?: 'local' | 'import' | null; finished: boolean; repair?: boolean };
type ProjectIndex = { vault?: Startup['vault']; projects: StoredProject[]; setup: Setup; office?: OfficeSnapshot; systemEvents?: boolean; conversationTitles?: boolean; lastWorkspace?: Target | null };
export type Startup = {
  /** Null means no eligible selection; absent means the host has no navigation store. */
  lastWorkspace?: Target | null;
  conversationTitles?: boolean;
  vault?: 'ready' | 'locked' | 'recoveryRequired';
  systemEvents?: boolean;
  office?: OfficeSnapshot;
  setup?: Setup;
  projects: Project[]; projectError?: Label;
  preferences: NativePreferences | null; preferenceError?: Label;
};

/** Read once before mounting the shell. Catalog and area files are not part of sidebar discovery. */
export async function loadWorkspace(): Promise<Startup> {
  if (!isTauri()) return { projects: [], preferences: null };
  const [index, settings] = await Promise.allSettled([
    invoke<ProjectIndex | StoredProject[]>('list_projects'),
    invoke<NativePreferences | null>('load_preferences', { systemLanguage: deviceLanguage() }),
  ]);
  const indexValue = index.status === 'fulfilled' ? index.value : [];
  const rows = Array.isArray(indexValue) ? indexValue : indexValue.projects;
  const projects = rows.filter(row => !row.removed && ['open', 'closed', 'archived'].includes(row.state)).map(desktopProject);
  const last = Array.isArray(indexValue) ? undefined : indexValue.lastWorkspace;
  const eligible = last && areas.includes(last.chatArea) && projects.some(p =>
    p.id === last.projectId && !p.closed && !p.archived && !p.closing && !p.pendingRelease && !p.pendingConfirmation);
  return {
    lastWorkspace: last === undefined ? undefined : eligible ? {projectId: last.projectId, chatArea: last.chatArea} : null,
    vault: Array.isArray(indexValue) ? undefined : indexValue.vault,
    systemEvents: !Array.isArray(indexValue) && indexValue.systemEvents === true,
    conversationTitles: !Array.isArray(indexValue) && indexValue.conversationTitles === true,
    setup: Array.isArray(indexValue) ? undefined : indexValue.setup,
    office: Array.isArray(indexValue) ? undefined : indexValue.office,
    projects,
    projectError: index.status === 'rejected' ? storageError(index.reason, '项目列表读取失败。请检查项目配置和版本，原文件未改动。') : undefined,
    preferences: settings.status === 'fulfilled' ? settings.value : null,
    preferenceError: settings.status === 'rejected' ? storageError(settings.reason, '无法读取系统偏好，原设置未改动。本次更改仅在当前窗口生效。') : undefined,
  };
}
