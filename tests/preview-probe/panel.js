'use strict';

const statusLine = document.querySelector('output');
const controls = document.querySelectorAll('[data-action]');

/** Request a fixed native operation, without accepting script text or a target URL. */
function step(action) {
  return window.__TAURI_INTERNALS__.invoke('preview_step', { action });
}

/** Wait for the native view and its CSS viewport to agree after a resize. */
async function observe(action) {
  if (action === 'open') return step('open');
  const expected = action === 'read' ? undefined : await step(action);
  const deadline = performance.now() + 5000;
  do {
    const state = await step('read');
    if (expected === undefined || state.width === expected) return state;
    await new Promise(requestAnimationFrame);
  } while (performance.now() < deadline);
  throw new Error(`Preview did not resize to ${expected} px`);
}

/** Render only values read by Rust from the live sibling WebView. */
async function run(action) {
  controls.forEach(button => { button.disabled = true; });
  statusLine.textContent = 'Reading…';
  try {
    const state = await observe(action);
    for (const key of ['page', 'heading', 'note']) {
      document.getElementById(key).textContent = state[key] || '—';
    }
    document.getElementById('errors').textContent = state.errors.join(' · ') || '—';
    document.getElementById('clicks').textContent = state.clicks.map(click =>
      `${click.name} (${click.trusted ? 'native' : 'script'})`).join(' → ') || '—';
    const mode = state.drawer ? 'drawer open' : state.navigation ? 'desktop' : 'drawer closed';
    statusLine.textContent = `${state.width} px · ${mode}`;
    delete statusLine.dataset.error;
  } catch (error) {
    statusLine.dataset.error = '';
    statusLine.textContent = String(error);
  } finally {
    controls.forEach(button => { button.disabled = false; });
  }
}

for (const button of controls) button.addEventListener('click', () => run(button.dataset.action));
