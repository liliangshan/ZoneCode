import { invoke } from '@tauri-apps/api/core';
import { tauriAdapter } from '../../src/bridge/tauri.ts';
import { failed, startProbe } from './host.js';

const output = document.querySelector('output');
const patch = document.querySelector('#patch');
const adapter = tauriAdapter('probe', failed);
let generation = 0;
let running = false;
let sent = 0;
let fragments = 0;

/** Drive the probe's status bar only from the actual Rust channel, not from button clicks. */
function observe(message) {
  let label;
  if (message.type === 'session/init' && !message.historyOnly) {
    sent = message.messages.filter(m => m.role === 'user').length;
    const body = message.messages.at(-1)?.segments?.[0]?.text ?? '';
    fragments = body.includes('Second fragment.') ? 2 : Number(body.includes('First fragment.'));
  }
  if (message.type === 'queue/snapshot') {
    const previous = running;
    running = message.snapshot.items.some(item => item.state === 'running');
    if (running) sent = message.snapshot.items[0].sequence;
    label = running ? `Running run-${sent}` : previous ? `Stopped run-${sent}` : 'Ready';
  }
  if (message.type === 'message/append' && message.message.role === 'user') fragments = 0;
  if (message.type === 'message/patch') label = `Patch ${++fragments}/2`;
  if (label) output.textContent = `View ${generation} · ${sent} sent · ${label}`;
  patch.disabled = !running || fragments >= 2;
}

const probe = startProbe({
  /** Observe a successful delivery without intercepting the original payload. */
  open(view, receive) {
    generation++;
    running = false;
    return adapter.open(view, message => { receive(message); observe(message); });
  },
}, () => invoke('probe_patch').catch(failed));

/** Wait on actual WKWebView/WebView2 DOM changes, including when animation frames are throttled. */
async function waitFor(name, condition) {
  const end = Date.now() + 6000;
  while (!condition()) {
    if (output.textContent.startsWith('Chat probe error:')) throw new Error(output.textContent);
    if (Date.now() > end) throw new Error(`Timeout: ${name} (${output.textContent})`);
    await new Promise(resolve => setTimeout(resolve, 40));
  }
}

/** Exercise the native document and both directions of the real IPC without requiring OS input. */
async function verify() {
  const { chat } = probe;
  const doc = () => document.querySelector('iframe')?.contentDocument;
  const find = selector => doc()?.querySelector(selector);
  const body = () => find('[data-id="reply-1"] [data-segment-id="body"]')?.textContent;
  await chat.ready;
  await waitFor('initial history', () => find('[data-id=initial]') && output.textContent.endsWith('Ready'));
  if (doc().styleSheets.length !== 6 || doc().scripts.length !== 10 || !find('script[src$="taskHistory.js"]')) throw new Error('Missing local assets');
  const input = find('[data-role=composer]');
  input.value = 'Check the mobile navigation.';
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.setSelectionRange(5, 19, 'backward');
  const initialWidth = find('[data-chat-view]').clientWidth;
  document.querySelector('#theme').click();
  chat.updateLanguage('de');
  document.querySelector('#preview').click();
  await waitFor('preview open', () => find('[data-chat-view]').clientWidth < initialWidth);
  document.querySelector('#settings').click();
  const field = document.querySelector('#display-name');
  field.value = 'Only in preferences';
  const paste = new Event('paste', { bubbles: true, cancelable: true });
  if (!field.dispatchEvent(paste)) throw new Error('Settings paste intercepted');
  document.querySelector('#preferences button').click();
  await waitFor('settings closed', () => !document.querySelector('#preferences').open);
  document.querySelector('#preview').click();
  await waitFor('preview closed', () => find('[data-chat-view]').clientWidth === initialWidth);
  if (doc().documentElement.lang !== 'de' || doc().documentElement.dataset.theme !== 'light' ||
      input !== find('[data-role=composer]') || input.value !== 'Check the mobile navigation.' ||
      input.selectionStart !== 5 || input.selectionEnd !== 19 || generation !== 1) {
    throw new Error('Presentation update replaced the view, draft or selection');
  }
  document.querySelector('#theme').click();
  chat.updateLanguage('en');
  find('[data-role=send]').click();
  await waitFor('receipt', () => !input.value && find('[data-id=user-1]') && !patch.disabled);
  patch.click();
  await waitFor('fragment one', () => body() === 'First fragment.');
  await chat.switchView('parallel');
  await waitFor('parallel history', () => find('[data-id=initial]')?.textContent.includes('Parallel chat fixture.'));
  if (find('[data-id=user-1]')) throw new Error('Wrong transcript');
  await chat.switchView('main');
  await waitFor('main restored', () => !patch.disabled && body() === 'First fragment.');
  patch.click();
  await waitFor('fragment two', () => body() === 'First fragment. Second fragment.');
  find('[data-queue-action=stop]').click();
  await waitFor('stop', () => output.textContent.endsWith('Stopped run-1') && !find('[data-queue-action=stop]'));
  chat.unmount();
  if (document.querySelector('iframe')) throw new Error('Chat still mounted');
  await adapter.idle();
}

invoke('probe_verify').then(async enabled => {
  if (!enabled) return;
  let result = 'ok';
  try { await verify(); } catch (error) { result = String(error); }
  await invoke('probe_finish', { result });
}).catch(failed);
