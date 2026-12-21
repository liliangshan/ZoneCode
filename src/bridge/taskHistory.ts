import { invoke } from '@tauri-apps/api/core';
import type { Message } from '../../packages/chat-protocol/index.ts';
import { validHistory } from '../../packages/chat-protocol/index.ts';
import type { AreaView } from './storage';

/** A port belongs to one mounted conversation. The renderer cannot name a project,
 * select a different area, provide a filename, or wake a queue via this route. */
export function historyPort(view: AreaView, receive: (m: Message) => void) {
  const { projectId, chatArea } = view;
  let live = true, snapshot: string | undefined;
  function cancel() {
    if (!snapshot) return;
    const queryId = snapshot;
    snapshot = undefined;
    void invoke('cancel_task_history', { projectId, queryId }).catch(() => {});
  }
  async function post(m: Message) {
    if (!live || !validHistory(m) || typeof m.queryId !== 'string') return;
    const { queryId } = m;
    if (m.type === 'taskHistory/cancel') {
      if (snapshot === queryId) cancel();
      return;
    }
    const send = (body: Record<string, unknown>) => {
      if (live) receive({ type: 'taskHistory/result', queryId, ...body });
    };
    try {
      if (m.type === 'taskHistory/list' && typeof m.snapshotId === 'string') {
        const { snapshotId, cursor } = m;
        if (cursor == null) { cancel(); snapshot = snapshotId; }
        if (snapshot !== snapshotId) return;
        const page = await invoke<Record<string,unknown>>('list_task_history', { projectId, queryId: snapshotId, cursor });
        if (snapshot !== snapshotId || page.projectId !== projectId || page.queryId !== snapshotId) return;
        const data = { state: 'page', rows: page.rows, nextCursor: page.nextCursor };
        if (!validHistory({type:'taskHistory/result',queryId,...data})) throw Error();
        send(data);
        return;
      }
      const input = m.target as Record<string,unknown>;
      if (input.kind === 'history' ? input.snapshotId !== snapshot : view.state !== 'open' || input.queueId !== view.queue.queueId) return;
      const target = input.kind === 'history' ? input : { ...input, chatArea };
      const result = await invoke<Record<string,unknown>>('read_task_detail', { projectId, queryId, target });
      const echoed = result.target as Record<string,unknown>;
      if (result.queryId !== queryId || result.projectId !== projectId || !echoed ||
          !Object.entries(target).every(([k,v]) => v === echoed[k]) || (input.kind === 'history' && input.snapshotId !== snapshot)) return;
      const data = {state:result.state,detail:result.detail};
      if (!validHistory({type:'taskHistory/result',queryId,...data}) || result.state === 'page') throw Error();
      send(data);
    } catch { send({state:'error'}); }
  }
  return { post, dispose() { live = false; cancel(); } };
}
