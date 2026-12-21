// @ts-check
/** Local resources, in the order expected by the original classic scripts. */
const files = {
  styleUri: 'style.css', chatPolishStyleUri: 'chatPolish.css', imageStyleUri: 'imageGeneration.css',
  permissionStyleUri: 'permissionPicker.css', remoteOfficeStyleUri: 'remoteOffice.css',
  themeUri: 'theme.css', cacheSolutionScriptUri: 'cacheSolution.js', clipboardUri: 'clipboard.js',
  imageScriptUri: 'imageGeneration.js', thinkingScriptUri: 'thinking.js',
  remoteOfficeScriptUri: 'remoteOffice.js', markdownLinksUri: 'markdownLinks.js',
  permissionScriptUri: 'permissionPicker.js', taskHistoryScriptUri: 'taskHistory.js', taskQueueScriptUri: 'taskQueue.js', scriptUri: 'main.js',
};
export const chatAssets = Object.freeze([...Object.values(files), 'LICENSE']);

/** Encode a host-created URI for a double-quoted HTML attribute.
 * @param {string} value */
function attribute(value) {
  return String(value).replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;');
}

/** Render the packaged template; never interpolate conversation or user data.
 * @type {typeof import('./assets.js').renderChatPage} */
export function renderChatPage(template, { uri = (/** @type {string} */ name) => name, nonce, cspSource = "'self'" } = {}) {
  if (nonce && !/^[a-zA-Z0-9+/_=-]+$/.test(nonce)) throw new Error('Invalid script nonce');
  const source = nonce ? `'nonce-${nonce}'` : "'self'";
  /** @type {Record<string, string | undefined>} */
  const values = { csp: `default-src 'none'; script-src ${source}; style-src ${cspSource}; img-src ${cspSource} data:; base-uri 'none'`, nonce };
  for (const [key, name] of Object.entries(files)) values[key] = uri(name);
  if (!nonce) template = template.replaceAll(' nonce="{{nonce}}"', '');
  return template.replace(/\{\{(\w+)\}\}/g, (_, key) => {
    if (!Object.hasOwn(values, key) || !values[key]) throw new Error(`Missing resource: ${key}`);
    return attribute(values[key]);
  });
}
