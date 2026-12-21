/** Install bounded, document-local inspection before project scripts run. This API has no host bridge. */
(() => {
  if (window.top !== window) return;
  const page = Array.from(crypto.getRandomValues(new Uint32Array(4)), n => n.toString(16).padStart(8, '0')).join('');
  const errors = [];
  /** Report text only, not objects, stacks, headers, URL parameters or input values. */
  function remember(values) {
    const line = values.map(v => typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '[object]').join(' ').slice(0, 400);
    errors.push(line.replace(/(https?:\/\/[^\s?#]+)[?#]\S+/gi, '$1').replace(/(bearer|token|password|api[_-]?key)\s*[:= ]\s*\S+/gi, '$1 …'));
    if (errors.length > 24) errors.shift();
  }
  const report = console.error.bind(console);
  console.error = (...args) => { remember(args); report(...args); };
  addEventListener('error', e => remember([e.message || 'Resource error']), true);
  addEventListener('unhandledrejection', e => remember([e.reason?.message || 'Unhandled rejection']));
  const targets = new Map();
  /** Only click controls whose center is actually visible, not covered by another layer. */
  function visible(el) {
    if (!el.isConnected || el.matches(':disabled,[aria-disabled=true]') || el.closest('[inert],[hidden]')) return false;
    const box = el.getBoundingClientRect();
    const x = box.x + box.width / 2, y = box.y + box.height / 2;
    if (!box.width || !box.height || x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return false;
    for (let node = el; node; node = node.parentElement) {
      const css = getComputedStyle(node);
      if (css.visibility !== 'visible' || Number(css.opacity) === 0) return false;
    }
    return el.contains(document.elementFromPoint(x, y));
  }
  /** Never let stale indices point at a newly rendered button with the same label. */
  function label(el) {
    return (el.getAttribute('aria-label') || el.innerText || el.title || '').trim().slice(0, 120);
  }
  /** Operate on this one document. Inspection is explicit and never includes form element values. */
  function inspect(request) {
    if (document.visibilityState !== 'visible' || document.readyState === 'loading' || !document.body) return null;
    if (request) {
      const target = targets.get(request.target);
      if (request.page !== page || !target || !visible(target.el) || target.name !== label(target.el)) return null;
      targets.clear();
      target.el.click();
      return { clicked: true, page };
    }
    targets.clear();
    const controls = [];
    for (const el of document.querySelectorAll('button,a[href],[role=button],summary')) {
      if (!(el instanceof HTMLElement) || !visible(el)) continue;
      const name = label(el);
      if (!name) continue;
      const target = Array.from(crypto.getRandomValues(new Uint32Array(3)), n => n.toString(16).padStart(8, '0')).join('');
      targets.set(target, { el, name });
      controls.push({ name, target });
      if (controls.length === 40) break;
    }
    return { page, width: innerWidth, path: location.pathname.slice(0, 1024), title: document.title.slice(0, 180),
      text: document.body.innerText.slice(0, 16000), controls, errors: errors.slice() };
  }
  Object.defineProperty(window, '__zonePreview', { value: inspect });
})();
