// @ts-check
import { renderChatPage } from '../assets.js';

/** @import { ChatOptions, ChatPort } from '../index.js' */
/** @import { Message } from '../../chat-protocol/index.ts' */
/** @typedef {Required<Pick<ChatPort, 'postMessage'|'setState'|'getState'>>} WebviewApi */
/** @typedef {Window & typeof globalThis & {acquireVsCodeApi(): WebviewApi}} WebviewWindow */

/** Only recognize the original message discriminator. The host owns routing and receipt checks.
 * @param {unknown} value @returns {value is Message} */
function isMessage(value) {
  return !!value && typeof value === 'object' && 'type' in value && typeof value.type === 'string';
}

/** Resolve packaged files in the extension host, not from a script URL inside the chat.
 * @template Resource
 * @param {string} template
 * @param {{ cspSource: string, asWebviewUri(resource: Resource): { toString(): string } }} webview
 * @param {(name: string) => Resource} localResource
 * @param {string} nonce */
export function extensionPage(template, webview, localResource, nonce) {
  if (!nonce) throw new Error('Webview nonce required');
  return { html: renderChatPage(template, {
    nonce, cspSource: webview.cspSource,
    uri: name => webview.asWebviewUri(localResource(name)).toString(),
  }) };
}

/** Acquire once per outer Webview, not once per inner mount.
 * @param {WebviewWindow} [scope]
 * @returns {ChatOptions<unknown>['adapter']} */
export function vscodeAdapter(scope = /** @type {WebviewWindow} */ (window)) {
  const api = scope.acquireVsCodeApi();
  return {
    /** The extension owns the route. Its original message body must not be rewritten. */
    open(_view, receive) {
      let live = true;
      /** Older hosts sent raw messages; current hosts use the from-extension envelope.
       * @param {MessageEvent<unknown>} event */
      function handle(event) {
        if (!live || (event.source && event.source !== scope.parent)) return;
        const data = event.data;
        if (!isMessage(data)) return;
        const message = data.type === 'from-extension' ? data.message : data;
        if (isMessage(message)) receive(message);
      }
      scope.addEventListener('message', handle);
      return {
        toolFileLinks: true,
        postMessage: message => { if (live) api.postMessage(message); },
        getState: () => live ? api.getState() : undefined,
        setState: state => { if (live) api.setState(state); },
        /** Retire this view without invalidating the outer Webview API. */
        dispose() {
          live = false;
          scope.removeEventListener('message', handle);
        },
      };
    },
  };
}
