// Document-start instrumentation, only in the local fixture's preview WebView.
(() => {
  const id = [...crypto.getRandomValues(new Uint32Array(3))].map(n => n.toString(16).padStart(8, '0')).join('');
  const errors = [];
  const original = console.error.bind(console);
  /** Preserve the real console call and retain bounded test evidence in this document only. */
  console.error = (...args) => {
    original(...args);
    errors.push(args.map(String).join(' ').slice(0, 240));
    if (errors.length > 8) errors.shift();
  };
  window.probePage = { id, errors, clicks: [] };
  document.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button) window.probePage.clicks.push({ name: button.textContent, trusted: event.isTrusted });
  });
})();
