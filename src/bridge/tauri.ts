import { Channel, invoke } from '@tauri-apps/api/core';
import { protocol, VERSION, UPDATE, type Area, type Message, type Route } from '../../packages/chat-protocol/index.ts';

/** Bind both areas to the supplied project. Only presentation state survives a view change. */
export function tauriAdapter(projectId: string, onError: (error: unknown) => void) {
  const states = new Map<Area, unknown>();
  let tail = Promise.resolve();
  /** Serialize subscription changes with user actions. Never retry a failed mutation. */
  function enqueue(action: () => Promise<void>, report: (error: unknown) => void) {
    tail = tail.then(action).catch(report);
  }
  return {
    /** Wait for all operations already queued, including final unsubscribe. */
    idle: () => tail,
    /** Allocate a new Channel and subscription even when returning to a previously used area. */
    open(chatArea: Area, receive: (message: Message) => void) {
      const route: Route = Object.freeze({ version: VERSION, projectId, chatArea, subscription: crypto.randomUUID() });
      const session = protocol(route, receive);
      let live = true;
      let subscribed = false;
      let incompatible = false;
      /** Never surface stale errors in a new view. An incompatible channel stays read-only. */
      function report(error: unknown) {
        const code = error instanceof Error ? error.message : String(error);
        if (!live || incompatible || code === 'STALE_VIEW') return;
        if (code === 'UPDATE_REQUIRED') {
          incompatible = true;
          onError(UPDATE);
        } else onError(error);
      }
      enqueue(async () => {
        if (!live) return;
        const events = new Channel<unknown>(raw => {
          if (!live || incompatible) return;
          try { session.receive(raw); } catch (error) { report(error); }
        });
        await invoke('chat_subscribe', { route, events });
        subscribed = true;
      }, report);
      return {
        desktop: true,
        /** Capture route and execution before crossing any async boundary. */
        postMessage(message: Message) {
          if (!live || incompatible) return;
          try {
            const frame = session.request(message);
            enqueue(async () => {
              if (!subscribed || incompatible) return;
              try { await invoke('chat_post', { frame }); }
              catch (error) {
                if (String(error) !== 'QUEUE_CONFLICT' || !live || frame.message.type === 'queue/read') throw error;
                // A confirmed conflict is not an ambiguous timeout. Release only the original pending
                // submit, leaving its text in the renderer. A transport failure must never fake this.
                if (frame.message.type === 'queue/submit') session.rejectSubmission(frame.message);
                // Refresh authoritative state only. Do not repeat or overwrite the failed mutation.
                await invoke('chat_post', { frame: session.request({ type: 'queue/read' }) });
              }
            }, report);
          } catch (error) { report(error); }
        },
        getState: () => states.get(chatArea),
        setState: (value: unknown) => { if (live) states.set(chatArea, structuredClone(value)); },
        /** Ignore late callbacks immediately; Rust drops the channel on unsubscribe. */
        dispose() {
          if (!live) return;
          live = false;
          enqueue(async () => {
            if (subscribed) await invoke('chat_unsubscribe', { route });
          }, onError);
        },
      };
    },
  };
}
