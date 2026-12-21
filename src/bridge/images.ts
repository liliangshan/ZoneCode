import { invoke } from '@tauri-apps/api/core';
import type { Label } from '../i18n';
import type { Target } from '../shell/projects';

// Use fixed local messages, never display provider content or signed download links.
export function imageFailure(code: unknown): Label | undefined {
  switch (code) {
    case 'IMAGE_DOWNLOAD_BLOCKED': return '已拦截不安全的图片链接或重定向。请先核对上游结果。';
    case 'IMAGE_DOWNLOAD_FAILED': return '上游已返回图片链接，但下载失败。请先核对上游结果，避免重复计费。';
    case 'IMAGE_BASE64_INVALID': return '上游返回的图片编码无效。';
    case 'IMAGE_RESPONSE_INVALID': return '上游响应中没有可读取的图片结果。';
    case 'IMAGE_RESULT_INVALID': return '返回的文件不是有效的受支持图片。';
    case 'IMAGE_FORMAT_MISMATCH': return '实际图片格式与请求不符。';
    case 'IMAGE_RESPONSE_TOO_LARGE': return '图片结果超出大小或数量限制。';
    case 'IMAGE_FORMAT_UNSUPPORTED': return '未能读取图片结果，请先核对上游记录。';
    case 'IMAGE_STORAGE_FAILED': return '图片未能保存，请检查项目目录和可用空间。';
    case 'IMAGE_HTTP_FAILED': return '图片服务返回了 HTTP 错误。';
    case 'IMAGE_RESULT_UNKNOWN': return '结果不明，请核对。未自动重发。';
  }
}
import '../../packages/chat-ui/legacy/imageGeneration.js';

declare global { interface Window { imageGenerationLabel: (language: string, key: string) => string } }
export const imageText = window.imageGenerationLabel;
export const formats = { supportsPng: 'png', supportsJpg: 'jpg', supportsGif: 'gif', supportsSvg: 'svg' } as const;
export type FormatKey = keyof typeof formats;
export type ImageConfig = Record<FormatKey, boolean> & {
  enabled: boolean; source: 'provider' | 'custom'; modelId: string; providerId: string | null;
  baseUrl: string; authMode: 'bearer' | 'none';
};
export type ImageView = { revision: string; config: ImageConfig; customModel: string; hasApiKey: boolean; needsKey?: boolean };
export type ImageScope = Target & { queueId: string; contextGeneration: number };
export type ImageNotice = { type: 'image'; scope: ImageScope; id: string };
export type ImageFile = { id: string; relativePath: string; bytes: number; format: string };
export type ImageTask = { scope: ImageScope; taskId: string; createdAt: number; model: string; size: string;
  status: 'running' | 'succeeded' | 'partially_failed' | 'failed' | 'interrupted'; prompt: string;
  error?: string; images: ImageFile[] };
export type ImageRef = { taskId: string; imageId: string };
export type Preview = { url: string } | { source: string };
export function sameScope(a: ImageScope, b: ImageScope) {
  return a?.projectId === b.projectId && a.chatArea === b.chatArea && a.queueId === b.queueId && a.contextGeneration === b.contextGeneration;
}
export async function imageTasks(scope: ImageScope) {
  const tasks = await invoke<ImageTask[]>('image_tasks', { scope });
  if (!Array.isArray(tasks) || tasks.some(task => !sameScope(task.scope, scope) || !Array.isArray(task.images))) throw Error('Wrong image scope');
  return tasks;
}
export async function previewImage(scope: ImageScope, image: ImageRef) {
  const result = await invoke<Preview>('image_open', { scope, taskId: image.taskId, imageId: image.imageId });
  if (!result || !('source' in result ? typeof result.source === 'string' : /^data:image\/(png|jpeg|webp|gif);base64,[a-zA-Z0-9+/]+=*$/.test(result.url))) throw Error('Invalid preview');
  return result;
}

// A task notification invalidates an open task list only. Chat rendering and
// model delivery never depend on this listener or on a replay of old notices.
const listeners = new Set<(notice: ImageNotice) => void>();
export function imageNotice(notice: ImageNotice) {
  listeners.forEach(fn => fn(notice));
}
export function watchImages(scope: ImageScope, fn: (notice: ImageNotice) => void) {
  const listener = (notice: ImageNotice) => { if (sameScope(notice.scope, scope)) fn(notice); };
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
