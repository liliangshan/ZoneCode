import { mountChat } from '../../packages/chat-ui/index.js';

/** Display a transport failure rather than falling back to a different host. */
export function failed(error) {
  document.querySelector('output').textContent = `Chat probe error: ${String(error)}`;
  console.error(error);
}

/** Mount the actual component, sharing the same controls across browser and native fixtures. */
export function startProbe(adapter, patch, page = 'chat.html') {
  const root = document.querySelector('main');
  const output = document.querySelector('output');
  const button = document.querySelector('#patch');
  let chat;
  const preview = document.querySelector('#preview');
  const site = document.querySelector('#site');
  const theme = document.querySelector('#theme');
  const settings = document.querySelector('#settings');
  const preferences = document.querySelector('#preferences');
  /** Toggle only the sibling pane: never detach the chat or store its queue. */
  preview.addEventListener('click', () => {
    site.hidden = !site.hidden;
    preview.setAttribute('aria-expanded', String(!site.hidden));
  });
  /** Switch only the active renderer's palette. */
  theme.addEventListener('click', () => {
    const light = theme.getAttribute('aria-pressed') !== 'true';
    theme.setAttribute('aria-pressed', String(light));
    chat.updateTheme(light ? 'light' : 'dark');
  });
  settings.addEventListener('click', () => preferences.showModal());
  preferences.addEventListener('close', () => settings.focus({ preventScroll: true }));
  /** A remount discards the old renderer but not its host's synthetic history. */
  function mount() {
    output.textContent = 'Loading…';
    button.disabled = true;
    chat = mountChat(root, { adapter, page, view: 'main',
      theme: theme.getAttribute('aria-pressed') === 'true' ? 'light' : 'dark' });
    chat.ready.catch(failed);
  }
  document.querySelector('#remount').addEventListener('click', mount);
  button.addEventListener('click', patch);
  window.addEventListener('pagehide', () => chat.unmount(), { once: true });
  mount();
  return { get chat() { return chat; } };
}
