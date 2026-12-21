import { mockIPC } from '@tauri-apps/api/mocks';
import { extensionPage, vscodeAdapter } from '../../packages/chat-ui/adapters/vscode.js';
import template from '../../packages/chat-ui/legacy/index.html?raw';
import { tauriAdapter } from '../../src/bridge/tauri.ts';
import { failed, startProbe } from './host.js';
import { fixture } from './fixture.js';

const kind = new URL(location.href).searchParams.get('host') ?? 'vscode';
const views = new Map();
let current;
let acquired = 0;
const ports = [];
const traffic = [];
// Only the offline IPC fixture can hold and re-deliver original frames. The renderer has no test hooks.
const wire = { held: [], delayReceipts: false, answers: [], controls: [] };

/** Select the independent fake backend for the requested chat before the first ready event. */
function select(view, send) {
  if (!views.has(view)) views.set(view, fixture(view));
  current = views.get(view);
  current.connect((message, executionId) => send(structuredClone(message), executionId));
}

/** The browser shim is only the outer Webview API; nothing is installed in the chat document. */
function extension() {
  let state;
  window.acquireVsCodeApi = () => {
    if (++acquired > 1) throw new Error('Webview API acquired twice');
    return { postMessage: message => {
      traffic.push({ command: 'postMessage', type: message.type });
      current.receive(structuredClone(message));
    },
      getState: () => state, setState: value => { state = structuredClone(value); } };
  };
  const adapter = vscodeAdapter();
  return {
    /** Simulate the extension selecting its route independently of the unchanged chat payload. */
    open(view, receive) {
      select(view, message => window.dispatchEvent(new MessageEvent('message', {
        data: { type: 'from-extension', message },
      })));
      return adapter.open(view, receive);
    },
  };
}

/** Run the actual Tauri adapter and official Channel against an in-browser IPC test double. */
function desktop() {
  let route;
  mockIPC((command, args) => {
    const { events, frame } = args;
    const target = frame?.route ?? args.route;
    const { chatArea: view, subscription, projectId, version } = target;
    const message = frame?.message;
    traffic.push({ command, view, subscription, projectId, version, executionId: frame?.executionId, type: message?.type });
    if (command === 'chat_subscribe') {
      if (route) throw new Error('Previous subscription is still active');
      let index = 0;
      let initializing = true;
      const emit = payload => window.__TAURI_INTERNALS__.runCallback(events.id, payload);
      route = { subscription, view, close: () => emit({ end: true, index }) };
      // Redelivery uses the current transport index, but retains the supplied origin and body.
      wire.deliver = (message, origin = target, extra = {}) => {
        const packet = { route: origin, message, seq: index + 1, ...extra };
        emit({ index: index++, message: packet });
      };
      select(view, (message, executionId) => {
        if (wire.delayReceipts && message.type === 'queue/receipt') {
          wire.held.push({ target, message });
          return;
        }
        const extra = {};
        if (executionId) extra.executionId = executionId;
        if (initializing && !message.type.startsWith('imageGeneration/')) extra.initial = 1;
        if (message.type === 'chat/running') initializing = false;
        wire.deliver(message, target, extra);
      });
    } else if (view !== route?.view || subscription !== route.subscription) {
      throw new Error('Unexpected target');
    } else if (command === 'chat_unsubscribe') {
      route.close();
      route = null;
    } else if (command === 'chat_post') {
      if (message.type === 'askUser/answers') wire.answers.push(JSON.parse(JSON.stringify(message)));
      if (/^queue\/(edit|pause|resume|pick|preview)$/.test(message.type)) wire.controls.push(structuredClone(message));
      current.receive(message);
    } else throw new Error('Unexpected command');
  });
  return tauriAdapter('probe', failed);
}

const adapter = kind === 'vscode' ? extension() : desktop();
const page = kind === 'vscode' ? extensionPage(template, {
  cspSource: "'self'", asWebviewUri: name => new URL(name, location.href),
}, name => name, crypto.randomUUID()) : 'chat.html';
const probe = startProbe({
  /** Capture stale ports for tests without exposing any test hooks from the shipped component. */
  open(view, receive) {
    const port = adapter.open(view, receive);
    ports.push({ port, receive });
    return port;
  },
}, () => current.patch(), page);
window.probe = Object.assign(probe, { ports, traffic, wire, stop: target => current.stop(target) });
Object.defineProperties(probe, {
  trace: { get: () => current.trace },
  acquired: { get: () => acquired },
});
