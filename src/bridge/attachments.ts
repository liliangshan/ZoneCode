import type { Message } from '../../packages/chat-protocol/index.ts';
import { invoke } from '@tauri-apps/api/core';
import type { AreaView } from './storage';

type Queue = Extract<AreaView, { state: 'open' }>['queue'];
type Target = Pick<AreaView, 'projectId' | 'chatArea'> & { generation: number; queueId: string };
export const invalidFile = '附件不可用，原稿已保留。请重新选择附件。';
const maxBytes = 4 * 1024 * 1024;

/** Read only a user-supplied File. Do not dereference text, filesystem paths or pasted remote URLs. */
function encode(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = reader.onabort = () => reject(invalidFile);
    reader.onload = () => {
      const bytes = typeof reader.result === 'string' ? reader.result.split(',')[1] : undefined;
      if (bytes) resolve(bytes); else reject(invalidFile);
    };
    reader.readAsDataURL(file);
  });
}

/** File handles belong to one window-local destination. Native references are trusted only after Rust resolves ownership. */
export function attachmentPort(files: Map<string, File>, pick: (done: (files: File[]) => void) => void,
  receive: (message: Message) => void, owner: () => Target | undefined, current: () => Queue,
  editable: (id: string) => boolean, pastedName: () => string) {
  const editFiles = new Map<string, Set<string>>();
  /** Give the shared composer a name and opaque handle, never an absolute path or base64 data. */
  function remember(file: File) {
    const path = `local:${crypto.randomUUID()}`;
    files.set(path, file);
    return { path, name: file.name };
  }
  /** Reject late events when the native view is no longer writable. */
  function addFiles(batch: File[]) {
    if (owner() && batch.length) receive({ type: 'composer/addAttachments', attachments: batch.map(remember), focus: true });
  }
  /** Resolve inline raster clipboard entries synchronously so the renderer can remove failed placeholders. */
  function paste(m: Message) {
    if (!Array.isArray(m.images)) return;
    const results = m.images.map(({ clientId, src }, index) => {
      if (!owner() || index >= 5 || typeof src !== 'string' || src.length > maxBytes * 1.34 + 64) return { clientId };
      const match = /^data:image\/(png|jpeg|gif|webp);base64,([\w+/=]+)$/i.exec(src);
      if (!match) return { clientId };
      try {
        const bytes = Uint8Array.from(atob(match[2]!), ch => ch.charCodeAt(0));
        const ext = match[1]!.toLowerCase();
        return { clientId, attachment: remember(new File([bytes], `${pastedName()}.${ext}`, { type: `image/${ext}` })) };
      } catch { return { clientId }; }
    });
    receive({ type: 'composer/clipboardImagesResult', results });
  }
  /** Resolve the entire ordered batch before calling a mutation. Reject unavailable handles rather than filtering them. */
  async function inputs(value: unknown) {
    if (!Array.isArray(value) || value.length > 5) throw invalidFile;
    let size = 0;
    const entries = value.map(entry => {
      const key = entry?.resourceId ?? entry?.path;
      if (typeof key !== 'string') throw invalidFile;
      if (!key.startsWith('local:')) {
        if (!/^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i.test(key)) throw invalidFile;
        return { resourceId: key };
      }
      const file = files.get(key);
      if (!file?.size || (size += file.size) > maxBytes) throw invalidFile;
      return { file };
    });
    return Promise.all(entries.map(async entry => entry.file
      ? { name: entry.file.name, base64: await encode(entry.file) } : { resourceId: entry.resourceId }));
  }
  /** A picker or preview must still match the exact original row, revision and process generation. */
  function addressed(m: Message, target: Target) {
    return owner()?.generation === target.generation && target.queueId === m.queueId && current().items.find(row =>
      row.itemId === m.itemId && row.revision === m.revision);
  }
  /** Queue image data is read by the native owner, never by a renderer-supplied URL. */
  async function preview(m: Message, target: Target) {
    const item = addressed(m, target);
    const file = item && item.attachments.find(a => a.image && a.resourceId === m.resourceId);
    if (!item || !file) return;
    const imageUrl = await invoke<string>('preview_attachment', { target, itemId: item.itemId, revision: item.revision,
      resourceId: file.resourceId }).catch(() => null);
    if (addressed(m, target)) receive({ ...m, type: 'queue/previewResult', image: imageUrl ? { imageUrl, alt: file.name } : null });
  }
  /** Route explicit attachment actions without turning any of them into a user submission. */
  function post(m: Message) {
    const target = owner();
    if (m.type === 'file/importClipboardImages') { paste(m); return; }
    if (!target) return;
    if (m.type === 'file/pick') pick(batch => { if (owner()?.generation === target.generation) addFiles(batch); });
    if (m.type === 'queue/preview') void preview(m, target);
    if (m.type === 'queue/pick' && addressed(m, target) && editable(String(m.itemId))) pick(batch => {
      const row = addressed(m, target);
      if (!row || row.state !== 'editing' || !editable(row.itemId)) return;
      const attachments = batch.map(remember);
      const paths = editFiles.get(row.itemId) ?? new Set<string>();
      for (const file of attachments) paths.add(file.path);
      editFiles.set(row.itemId, paths);
      receive({ ...m, type: 'queue/picked', attachments });
    });
  }
  /** Release only editor-owned blobs; an unsent composer may still be restored after navigation. */
  function release(id: string) {
    for (const path of editFiles.get(id) ?? []) files.delete(path);
    editFiles.delete(id);
  }
  return { addFiles, inputs, post, release };
}
