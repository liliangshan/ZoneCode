import type { Area } from '../../packages/chat-protocol/index.ts';

export const areas = ['main', 'parallel'] as const;
export const areaName = { main: '主工作区', parallel: '并行任务区' } as const;
export const labels = { stopped: '未启动', starting: '启动中', idle: '空闲', running: '运行中', waiting: '待回答', failed: '启动失败', missing: '待安装' } as const;
export const reasons = {
  missing: '未找到 CLI，请安装后重试。', preparation: '区域准备失败，请检查项目目录和配置。',
  spawn: '无法启动 CLI，请检查安装和执行权限。', handshake: 'CLI 初始化失败，请检查版本和上下文。',
  timeout: 'CLI 初始化超时，请重试。', directory: '工作目录不匹配，请检查项目目录。',
  exited: 'CLI 已退出，原队列已保留。', protocol: 'CLI 返回了无效数据，请检查版本。',
  unavailable: '无法读取进程状态，请重试。',
} as const;
export type Execution = Target & { generation: number; executionId: string };
export type Outcome = 'succeeded' | 'failed' | 'cancelled' | 'unknown';
export type Activity = Execution & { queueId: string; itemId: string; activitySeq: number; lastModelResponseAtMs?: number;
  elapsedMs: number; clockRevision: number; counting: boolean; waitingFor?: 'question' | 'permission' };
export type RuntimeState = Target & { activity?: Activity; generation: number; pid: number | null; cwd: string | null; status: Status; failure: keyof typeof reasons | null;
  retired?: Execution & {queueId:string;itemId:string;version:number};
  conversationId?: string | null; contextGeneration?: number; contextLost?: boolean; contextTokens?: number; contextLimit?: number; compactAt?: number; execution?: Execution; outcome?: Outcome; executionReady?: boolean; recoveryPending?: boolean; queueVersion?: number; waitingFor?: 'question' | 'permission' };
/** Review an unknown claim before restarting, unless recovery itself needs a restart. */
export function canRestartCli(runtime?: RuntimeState) {
  return !!runtime?.failure && runtime.failure !== 'missing' && (runtime.outcome !== 'unknown' || runtime.recoveryPending === true);
}
export type Status = keyof typeof labels;
export type CloseIntent = { token: string; kind: 'close' | 'archive' | 'remove' | 'exit' };
export type ClosePlan = {
  projectId: string; name: string; intent: CloseIntent;
  affected: { area: Area; kind: 'running' | 'question' | 'permission' | 'unknown' }[];
};
export type Project = Readonly<{
  closing?: CloseIntent;
  pendingConfirmation?: ClosePlan;
  pendingRelease?: 'cancel' | 'stop' | 'review';
  id: string;
  path: string;
  name: string;
  example: boolean;
  archived?: boolean;
  closed?: boolean;
  pinned?: boolean;
  status: Record<Area, Status>;
  runtimes?: Partial<Record<Area, RuntimeState>>;
}>;
export type Target = Readonly<{ projectId: string; chatArea: Area }>;

/** Browser-only fixture choices. They are never presented as directories on the user's machine. */
export const examples = [
  { path: '/workspace/first/website', main: 'running', parallel: 'waiting' },
  { path: '/workspace/second/website', main: 'idle', parallel: 'failed' },
  { path: '/workspace/design/响应式设计与无障碍交互测试项目示例', main: 'starting', parallel: 'idle' },
] as const;

/** Allocate an ephemeral identity only for an explicitly selected browser example. */
export function makeExample(sample: typeof examples[number]): Project {
  const { path, main, parallel } = sample;
  const name = path.split('/').filter(Boolean).at(-1) ?? path;
  return { id: crypto.randomUUID(), path, name, example: true, status: { main, parallel } };
}

/** The shortest end of a path that none of the other paths shares. The whole path when there is none. */
export function distinctPath(path: string, others: readonly string[], least = 1) {
  const parts = (value: string) => value.split(/[\\/]/).filter(Boolean);
  const own = parts(path), rest = others.map(parts);
  const suffix = (value: string[], count: number) => value.slice(-count).join('/');
  for (let count = least; count <= own.length; count++) {
    const label = suffix(own, count);
    if (!rest.some(other => suffix(other, count) === label)) return label;
  }
  return path;
}

/** Retain enough of the parent path to distinguish matching leaf names, even under a search filter. */
export function displayName(project: Project, all: readonly Project[]) {
  const peers = all.filter(other => other.name === project.name);
  if (peers.length < 2) return project.name;
  const label = distinctPath(project.path, peers.flatMap(p => p.id === project.id ? [] : p.path), 2);
  const leaf = project.path.split(/[\\/]/).filter(Boolean).at(-1);
  return label === project.path || project.name === leaf ? label : `${project.name} · ${label}`;
}

/** A single view selection remains independent of disclosure and filtering state. */
export function targetKey(target: Target): string {
  return `${target.projectId}:${target.chatArea}`;
}
