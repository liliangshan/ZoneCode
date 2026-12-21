import { mountChat, type ChatPort } from '../../packages/chat-ui/index.js';

declare const root: HTMLElement;
const base = {
  view: 'main', page: '/chat/index.html',
  adapter: { open(): ChatPort { return { postMessage() {}, dispose() {} }; } },
};
const local = new Map<string, string>();
const previews = new Map<string, { url: string; open(): void }>();
mountChat(root, base);
mountChat(root, { ...base, resolveImage: file => local.get(file) });
mountChat(root, { ...base, resolveChatImage: async token => previews.get(token) });
mountChat(root, { ...base, resolveImage: () => undefined, resolveChatImage: async () => undefined });

// @ts-expect-error A scan asset is a filename, not an uploaded file.
mountChat(root, { ...base, resolveImage: (file: File) => file.name });
// @ts-expect-error A scan asset is resolved synchronously.
mountChat(root, { ...base, resolveImage: async (file: string) => local.get(file) });
// @ts-expect-error A scan asset is not a preview object.
mountChat(root, { ...base, resolveImage: (file: string) => previews.get(file) });
// @ts-expect-error A preview lookup takes an opaque string token.
mountChat(root, { ...base, resolveChatImage: async (token: number) => previews.get(String(token)) });
// @ts-expect-error Preview resolution is asynchronous.
mountChat(root, { ...base, resolveChatImage: token => previews.get(token) });
// @ts-expect-error A preview must supply the explicit activation callback.
mountChat(root, { ...base, resolveChatImage: async () => ({ url: 'sample' }) });
// @ts-expect-error The renderer invokes open without arguments.
mountChat(root, { ...base, resolveChatImage: async () => ({ url: 'sample', open(_path: string) {} }) });
// @ts-expect-error A filename resolver cannot serve as a preview resolver.
mountChat(root, { ...base, resolveChatImage: async token => local.get(token) });
