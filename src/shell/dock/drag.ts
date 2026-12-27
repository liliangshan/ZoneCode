/** @file A drag from the right panel carries a one-time ID. The path stays here until the chat asks for it,
 * so a page shown inside the application cannot make up a path and drop it into the chat. */
import { invoke, isTauri } from '@tauri-apps/api/core';

export const PATH_TYPE = 'application/x-zonecode-path';
let held: { id: string; projectId: string; path: string } | undefined;

export function hold(transfer: Pick<DataTransfer, 'setData' | 'effectAllowed'>, projectId: string, path: string) {
  held = { id: crypto.randomUUID(), projectId, path };
  transfer.effectAllowed = 'copy';
  transfer.setData(PATH_TYPE, held.id);
}
/** Valid once, during the drag, and only for a chat of the same project. */
export function take(id: string, projectId: string) {
  const now = held;
  held = undefined;
  return now?.id === id && now.projectId === projectId ? now.path : undefined;
}
export function release() { held = undefined; }

type Site = { postMessageWithAdditionalObjects?(message: string, objects: File[]): void };
/** Paths of files dropped from Finder or Explorer. Nothing is read. Undefined when the system does not know them,
 * for example for an image dragged out of a web page; the caller then attaches the files. */
export async function dropped(files: File[], projectId: string): Promise<string[] | undefined> {
  if (!isTauri()) return;
  const dropId = crypto.randomUUID();
  try {
    // Windows gives the path only together with the file object. This has no effect elsewhere.
    (window as { chrome?: { webview?: Site } }).chrome?.webview?.postMessageWithAdditionalObjects?.(`zonecode-drop:${dropId}`, files);
    const found = await invoke<{ name: string; path: string }[]>('dropped_files', { projectId, dropId });
    // An answer about another drag must not be used.
    const names = (list: { name: string }[]) => list.map(file => file.name.normalize()).sort().join('/');
    return names(found) === names(files) ? found.map(file => file.path) : undefined;
  } catch { return; }
}
