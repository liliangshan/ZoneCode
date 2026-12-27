// Runs in the private Node.js with the bundled Playwright Core and the downloaded Chromium.
// ZoneCode is the only client: one JSON-RPC message per line on stdin and stdout.
const [core, executablePath, home, downloads] = process.argv.slice(1);
const { chromium, devices } = require(core);
const { constants, copyFile, mkdir, rm, writeFile } = require('node:fs/promises');
const { execFile } = require('node:child_process');
const { dirname, extname, join } = require('node:path');

const SCALE = 2, SIZE = { width: 1280, height: 800 };
const STEP = 15000, LOAD = 30000, PART = 40000, IMAGE = 1536 * 1024, TABS = 12;
const ACTIVE = 5, ROWS = 20; // downloads of one project at a time, and those that an area still lists
const STUCK = 90000, STOPPED = 'The page did not answer for 90 seconds and was closed.';
const LOOK = { viewport: SIZE, deviceScaleFactor: SCALE, acceptDownloads: true };
const LAUNCH = {
  executablePath, headless: true, chromiumSandbox: true, timeout: LOAD, handleSIGINT: false, handleSIGTERM: false, handleSIGHUP: false,
  // The browser reaches what the user can reach, except for addresses that hand out cloud credentials.
  args: [`--force-device-scale-factor=${SCALE}`, '--disable-component-update',
    '--host-resolver-rules=MAP 169.254.* ~NOTFOUND, MAP 100.100.100.200 ~NOTFOUND, MAP metadata.google.internal ~NOTFOUND, MAP instance-data ~NOTFOUND, MAP [fd00:ec2::254] ~NOTFOUND'],
};
// "project/area" -> its browsers. No browser shares cookies, storage or cache with another one. The pages of one
// browser (`tabs`) are a page and the windows that it has opened, which need its sign-in. The last one is shown.
const areas = new Map();
const endings = new Map(); // folder of a profile -> the end of its last process. Two at a time would damage it.
let guests = null; // the process of all browsers that keep nothing: { opening, count }
let next = 0;

const fail = text => { throw Error(text); };
const line = text => String(text ?? '').replace(/\s+/g, ' ').trim();
const deadline = (work, ms, text) => {
  let timer;
  return Promise.race([work, new Promise((_, no) => { timer = setTimeout(() => no(Error(text)), ms); })])
    .finally(() => clearTimeout(timer));
};

function areaOf({ project, area }) {
  const key = `${project}/${area}`;
  if (!areas.has(key)) areas.set(key, { key, project, folder: join(home, project, area), browsers: [], current: null, first: null, last: 1, size: SIZE, seq: 0, waiters: new Set(), chain: Promise.resolve(),
    files: [], news: [], by: 'model' });
  return areas.get(key);
}

/** Something that the panel shows has changed. */
function bump(area) {
  area.seq += 1;
  for (const wake of area.waiters) wake();
  area.waiters.clear();
}

/** Browser 1 of an area keeps its sign-ins. Every other one starts empty and leaves nothing behind. */
async function launch(area, n) {
  if (n === 1) {
    await endings.get(area.folder);
    return chromium.launchPersistentContext(area.folder, { ...LAUNCH, ...LOOK });
  }
  const own = guests ??= { count: 0, opening: chromium.launch(LAUNCH) };
  own.count += 1;
  const leave = () => {
    own.count -= 1;
    if (own.count) return;
    if (guests === own) guests = null;
    own.opening.then(process => process.close()).catch(() => {});
  };
  try {
    const process = await own.opening;
    process.once('disconnected', () => { if (guests === own) guests = null; });
    const context = await process.newContext(LOOK);
    context.once('close', leave);
    return context;
  } catch (e) { leave(); throw e; }
}

async function start(area, n) {
  const context = await launch(area, n);
  // The project was closed meanwhile.
  if (areas.get(area.key) !== area) { await context.close().catch(() => {}); fail('The project is closed.'); }
  context.setDefaultTimeout(STEP);
  context.setDefaultNavigationTimeout(LOAD);
  const browser = { id: `b${++next}`, n, area, context, device: null, tabs: [], blank: context.pages()[0] };
  if (n === 1) area.first = browser;
  context.once('close', () => { browser.context = null; browser.tabs = []; if (area.first === browser) area.first = null; gone(browser); });
  return browser;
}

/** The browser has no page any more, so the panel shows its neighbour. */
function gone(browser) {
  const { area } = browser, at = area.browsers.indexOf(browser);
  if (at < 0) return;
  area.browsers.splice(at, 1);
  if (area.current === browser) area.current = area.browsers[Math.min(at, area.browsers.length - 1)] ?? null;
  if (!area.browsers.length) area.last = 1;
  bump(area);
}

const shown = area => area.current?.tabs.at(-1) ?? null;
const pages = area => area.browsers.flatMap(browser => browser.tabs);

function note(tab, kind, text) {
  tab.log.push(`[${kind}] ${line(text).slice(0, 1000)}`);
  if (tab.log.length > 200) tab.log.shift();
}

function adopt(browser, page) {
  const { area } = browser;
  const tab = { id: `t${++next}`, browser, area, page, log: [], errors: 0, title: '', loading: false, response: null, chooser: null, cdp: null, casting: null, frame: null, acks: [] };
  browser.tabs.push(tab);
  const settle = async () => { await titled(tab); bump(area); };
  page.on('console', m => { if (m.type() === 'error') tab.errors += 1; note(tab, m.type(), m.text()); });
  page.on('pageerror', e => { tab.errors += 1; note(tab, 'uncaught', e.message); });
  page.on('requestfailed', r => note(tab, 'request failed', `${r.method()} ${r.url().slice(0, 300)} ${r.failure()?.errorText ?? ''}`));
  // Nobody could answer a dialog in time. Leaving a page is always allowed.
  page.on('dialog', d => { note(tab, `dialog dismissed: ${d.type()}`, d.message()); (d.type() === 'beforeunload' ? d.accept() : d.dismiss()).catch(() => {}); });
  page.on('download', d => void receive(tab, d));
  page.on('filechooser', c => void asked(tab, c));
  page.on('popup', p => { if (pages(area).length < TABS) { adopt(browser, p); show(area).catch(() => {}); } else p.close().catch(() => {}); });
  page.on('request', r => { if (r.isNavigationRequest() && r.frame() === page.mainFrame()) { tab.loading = true; bump(area); } });
  page.on('response', r => { if (r.request().isNavigationRequest() && r.frame() === page.mainFrame()) tab.response = r; });
  page.on('framenavigated', f => { if (f === page.mainFrame()) { tab.chooser = null; void settle(); } });
  page.on('domcontentloaded', settle);
  page.on('load', () => { tab.loading = false; void settle(); });
  page.on('requestfailed', r => { if (r.isNavigationRequest() && r.frame() === page.mainFrame()) { tab.loading = false; bump(area); } });
  page.on('crash', () => { note(tab, 'crash', 'The page crashed.'); page.close().catch(() => {}); });
  page.on('close', () => {
    const at = browser.tabs.indexOf(tab);
    if (at < 0) return;
    browser.tabs.splice(at, 1);
    if (!browser.tabs.length) gone(browser);
    bump(area);
    void idle(browser);
  });
  bump(area);
  return tab;
}

/** A browser without a page ends as soon as its downloads have. */
async function idle(browser, force = false) {
  const { area, context } = browser;
  if (!context || (!force && (browser.tabs.length || active(area).some(row => row.browser === browser)))) return;
  browser.context = null;
  if (area.first === browser) area.first = null;
  const ended = context.close().catch(() => {});
  if (browser.n === 1) endings.set(area.folder, ended);
  await ended;
}

const active = area => area.files.filter(row => row.state === 'active');
const size = bytes => bytes < 1e6 ? `${Math.ceil(bytes / 1e3)} KB` : `${(bytes / 1e6).toFixed(1)} MB`;

/** Files from the web carry the mark of the system, so that it checks them when the user opens them. */
async function mark(path) {
  if (process.platform === 'win32') await writeFile(`${path}:Zone.Identifier`, '[ZoneTransfer]\r\nZoneId=3\r\n');
  if (process.platform !== 'darwin') return;
  const value = `0081;${Math.floor(Date.now() / 1000).toString(16)};ZoneCode;`;
  await new Promise((done, no) => execFile('/usr/bin/xattr', ['-w', 'com.apple.quarantine', value, path], e => e ? no(e) : done()));
}

/** Only kept, never opened. A file that is already there stays. */
async function receive(tab, download) {
  const { area, browser } = tab;
  const name = Array.from(download.suggestedFilename().replace(/[/\\:\x00-\x1f]/g, '_').replace(/^\.+/, '_')).slice(-120).join('') || 'download';
  const row = { id: `d${++next}`, name, url: download.url(), state: 'active', path: null, received: 0, total: 0, download, browser };
  const busy = [...areas.values()].filter(a => a.project === area.project).flatMap(active).length;
  area.files.push(row);
  while (area.files.length > ROWS && area.files[0].state !== 'active') area.files.shift();
  bump(area);
  row.done = (async () => {
    if (busy >= ACTIVE) { await download.cancel(); fail(`${ACTIVE} downloads are running already`); }
    const from = await download.path(), end = extname(name);
    await mkdir(downloads, { recursive: true });
    for (let n = 0; ; n += 1) {
      const to = join(downloads, n ? `${name.slice(0, name.length - end.length)} (${n})${end}` : name);
      try { await copyFile(from, to, constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE); }
      catch (e) { if (e.code !== 'EEXIST' || n > 999) throw e; continue; }
      try { await mark(to); } catch (e) { await rm(to, { force: true }); throw e; }
      row.path = to;
      break;
    }
    await download.delete().catch(() => {});
    row.state = 'saved';
    note(tab, 'download saved', name);
    area.news.push(`Downloaded: ${row.path}`);
  })().catch(e => {
    const denied = ['EPERM', 'EACCES'].includes(e.code);
    row.state = denied ? 'denied' : 'failed';
    note(tab, 'download failed', `${name} ${reason(e)}`);
    area.news.push(`Download not completed: ${name}${denied ? '. ZoneCode may not write to the Downloads folder. The user can allow it in the system settings.' : ''}`);
  }).finally(() => { bump(area); void idle(browser); });
}

/** The page wants files. The user picks them in a window of the system, the model calls browser_upload. */
async function asked(tab, files) {
  if (tab.giving) return;
  const row = { id: `c${++next}`, files, user: tab.area.by === 'user', kind: files.isMultiple() ? 'files' : 'file' };
  if (await deadline(files.element().evaluate(e => e.webkitdirectory), 2000, 'timeout').catch(() => false)) row.kind = 'folder';
  tab.chooser = row;
  bump(tab.area);
}

async function open(area, n) {
  if (pages(area).length >= TABS) fail(`${TABS} pages are open. Close one first.`);
  // Browser 1 may still be there for a download.
  const browser = (n === 1 && area.first) || await start(area, n);
  let tab;
  try { tab = adopt(browser, browser.blank ?? await browser.context.newPage()); }
  catch (e) { await idle(browser); throw e; }
  browser.blank = null;
  area.browsers.push(browser);
  area.browsers.sort((a, b) => a.n - b.n);
  area.current = browser;
  bump(area);
  await show(area);
  return tab;
}

/** Later calls without a number mean the same browser. */
function pick(area, n) {
  const browser = area.browsers.find(b => b.n === n);
  if (!browser) fail(`Browser ${n} is not open. ${area.browsers.length ? `Open: ${area.browsers.map(b => b.n).join(', ')}.` : 'Call browser_open first.'}`);
  if (area.current !== browser) { area.current = browser; bump(area); }
}

/** The page has the size of the panel that shows it, or that of the device it is tested for. */
const extent = browser => browser.device?.viewport ?? browser.area.size;

async function show(area) {
  const tab = shown(area);
  if (!tab) return;
  const size = extent(tab.browser);
  const now = tab.page.viewportSize();
  if (now?.width !== size.width || now?.height !== size.height) await tab.page.setViewportSize(size);
  // Chrome gives a page its window's size when another one in front of it closes. Playwright does not send a size twice.
  if (!tab.casting) {
    const { delegate } = tab.page._connection.toImpl(tab.page);
    delegate._mainFrameSession._metricsOverride = undefined;
    await delegate.updateEmulatedViewportSize();
  }
}

/** Makes a running browser look like a phone, or like a computer again, and keeps its sign-ins. Playwright takes these
 * options only for a new context. Its own copy of them also covers embedded pages and windows that open later. */
async function emulate(browser, device) {
  const { context } = browser, own = context._connection.toImpl(context);
  browser.device = device;
  const viewport = { ...extent(browser) }, screen = { ...device?.screen ?? viewport }, enabled = !!device;
  // The descriptors name the screen of an upright device only.
  if (device && (screen.width > screen.height) !== (viewport.width > viewport.height)) [screen.width, screen.height] = [screen.height, screen.width];
  Object.assign(own._options, { viewport, screen, isMobile: enabled, hasTouch: enabled, deviceScaleFactor: device?.deviceScaleFactor ?? SCALE });
  await own.setUserAgent(device?.userAgent);
  await Promise.all(own.pages().map(async page => {
    page._setEmulatedSize({ viewport, screen });
    await page.delegate.updateEmulatedViewportSize();
    await page.delegate._forAllFrameSessions(frame => frame._client.send('Emulation.setTouchEmulationEnabled', { enabled }));
  }));
}

/** Servers and scripts look at the device while a page loads, so it loads again. Turning a device needs no reload. */
async function become(area, { device: name, landscape }) {
  const tab = need(area), { browser } = tab, before = browser.device;
  const found = name === 'desktop' ? null : devices[`${name}${landscape ? ' landscape' : ''}`] ?? fail('Unknown device.');
  await emulate(browser, found && { ...found, name, landscape: !!landscape });
  bump(area);
  if (before?.name === browser.device?.name) return '';
  // Loading the answer to a form again would send the form again.
  if (tab.response && tab.response.request().method() !== 'GET') return '\nThe page was not reloaded, because that would send its form again. Open it again to see it as the server sends it to this device.';
  await tab.page.reload({ waitUntil: 'domcontentloaded' });
  return '';
}

async function go(tab, url) {
  let warning = '';
  tab.loading = true;
  bump(tab.area);
  try { await tab.page.goto(url, { waitUntil: 'domcontentloaded' }); }
  catch (e) {
    const reason = line(e.message.split('\n')[0]);
    if (!/Timeout|Download is starting/.test(reason)) fail(reason);
    warning = /Download/.test(reason) ? '\nThis address is a file. The page has not changed.' : `\nThe page has not finished loading: ${reason}`;
  } finally { if (warning || tab.page.url() !== url) bump(tab.area); }
  // Most pages render after their scripts have run. Do not wait for those that never stop loading.
  await tab.page.waitForLoadState('load', { timeout: 4000 }).catch(() => {});
  tab.loading = false;
  bump(tab.area);
  return warning;
}

const need = area => shown(area) ?? fail('No page is open. Call browser_open first.');
const text = value => ({ content: [{ type: 'text', text: value }] });
/** A page that is stuck in a script does not answer. Its last known title has to do. */
async function titled(tab) {
  const title = line(await deadline(tab.page.title(), 2000, 'timeout').catch(() => tab.title)).slice(0, 200);
  if (title !== tab.title) { tab.title = title; bump(tab.area); }
  return title;
}
async function where(tab) {
  const { area, browser: { n, device } } = tab, others = area.browsers.map(b => b.n).filter(other => other !== n);
  return `Browser: ${n}${others.length ? ` (also open: ${others.join(', ')})` : ''}\nURL: ${tab.page.url()}\nTitle: ${await titled(tab)}${device ? `\nDevice: ${device.name} (${device.viewport.width}x${device.viewport.height})` : ''}`;
}

function part(value, offset = 0) {
  if (offset && offset >= value.length) fail(`offset is past the end (${value.length} characters).`);
  const end = Math.min(value.length, offset + PART);
  const range = offset || end < value.length ? `\n[Characters ${offset}-${end} of ${value.length}.${end < value.length ? ` Continue with offset ${end}.` : ''}]` : '';
  return value.slice(offset, end) + range;
}

function target(page, { ref, selector }) {
  if (ref) return page.locator(/^(f\d+)?e\d+$/.test(ref) ? `aria-ref=${ref}` : fail('ref must be one from browser_get_content, such as e12.'));
  return selector ? page.locator(selector).first() : null;
}

async function picture(tab, args = {}) {
  const at = target(tab.page, args);
  for (const quality of [80, 55, 30]) {
    const options = { type: 'jpeg', quality, scale: 'css', timeout: STEP };
    const image = at ? await at.screenshot(options) : await tab.page.screenshot({ ...options, fullPage: args.fullPage === true });
    if (image.length <= IMAGE) return image.toString('base64');
  }
  return fail('The image is too large. Capture the visible part or one element.');
}

async function source(tab, args) {
  if (args.original) {
    if (!tab.response) fail('There is no original document for this page.');
    return await deadline(tab.response.text(), STEP, 'timeout').catch(() => fail('The original document is no longer available. Reload the page, or read the current DOM.'));
  }
  const at = target(tab.page, args);
  return at ? await at.evaluate(node => node.outerHTML) : await tab.page.content();
}

async function act(area, args) {
  const tab = need(area), { page, browser } = tab, before = browser.tabs.length;
  const at = target(page, args), on = () => at ?? fail(`${args.action} needs ref or selector.`);
  const press = element => browser.device ? element.tap() : element.click();
  const has = name => typeof args[name] === 'string' ? args[name] : fail(`${args.action} needs ${name}.`);
  switch (args.action) {
    case 'click': await press(on()); break;
    case 'double_click': await on().dblclick(); break;
    case 'hover': await on().hover(); break;
    case 'fill': await on().fill(has('text')); break;
    case 'type': has('text'); if (at) await press(at); await page.keyboard.type(args.text); break;
    case 'press': if (at) await at.press(has('key')); else await page.keyboard.press(has('key')); break;
    case 'select': await on().selectOption(Array.isArray(args.values) ? args.values : fail('select needs values.')); break;
    case 'check': await on().check(); break;
    case 'uncheck': await on().uncheck(); break;
    case 'scroll':
      if (at) await at.scrollIntoViewIfNeeded();
      if (!at || args.deltaY) {
        if (at) await at.hover(); else await page.mouse.move(extent(browser).width / 2, extent(browser).height / 2);
        await page.mouse.wheel(0, args.deltaY ?? Math.round(extent(browser).height * 0.8));
      }
      break;
    case 'wait':
      if (at) await at.waitFor();
      else if (args.text) await page.getByText(args.text).first().waitFor();
      else await page.waitForTimeout(Math.min(10000, Math.max(0, args.milliseconds ?? 1000)));
      break;
    case 'close': await page.close(); return text(shown(area) ? `Closed. Current page:\n${await where(shown(area))}` : 'Closed. No page is open.');
    default: fail('Unknown action.');
  }
  // Give a click time to start a navigation, then let the new page appear.
  await new Promise(done => setTimeout(done, 150));
  const current = need(area);
  await current.page.waitForLoadState('domcontentloaded', { timeout: 5000 }).catch(() => {});
  return text(`Done: ${args.action}.${browser.tabs.length > before ? ' A new page opened in this browser and is now its current page. Going back returns to the previous one.' : ''}\n${await where(current)}`);
}

const tools = {
  async browser_open(area, args) {
    let tab;
    if (args.forceNew) tab = await open(area, ++area.last);
    else if (args.browser === 1 && !area.browsers.some(b => b.n === 1)) tab = await open(area, 1);
    else { if (args.browser) pick(area, args.browser); tab = shown(area) ?? await open(area, 1); }
    const warning = await go(tab, args.url);
    return text(`${await where(tab)}${warning}`);
  },
  async browser_navigate(area, args) {
    const tab = need(area);
    let warning = '';
    if (args.url) warning = await go(tab, args.url);
    else await move(tab, args.action);
    return text(`${await where(need(area))}${warning}`);
  },
  async browser_get_content(area, args) {
    const tab = need(area), at = target(tab.page, args);
    const body = args.format === 'text' ? await (at ?? tab.page.locator('body')).innerText()
      : await (at ?? tab.page).ariaSnapshot({ mode: 'ai' });
    return text(`${await where(tab)}\n\n${part(body, args.offset)}`);
  },
  async browser_get_source(area, args) {
    const tab = need(area);
    return text(`${await where(tab)}\n\n${part(await source(tab, args), args.offset)}`);
  },
  browser_act: act,
  async browser_device(area, args) {
    const warning = await become(area, args);
    return text(`${await where(need(area))}${warning}`);
  },
  /** The paths have been checked and approved by ZoneCode. */
  async browser_upload(area, args) {
    const tab = need(area), at = target(tab.page, args);
    tab.giving = true;
    try {
    if (at && await at.evaluate(e => e.tagName === 'INPUT' && e.type === 'file')) await at.setInputFiles(args.paths);
    else {
      if (at) { tab.chooser = null; await Promise.all([tab.page.waitForEvent('filechooser', { timeout: 5000 }).catch(() => fail('This element does not ask for a file.')).then(c => c.setFiles(args.paths)), at.click()]); }
      else if (tab.chooser) await tab.chooser.files.setFiles(args.paths);
      else {
        const fields = tab.page.locator('input[type=file]'), count = await fields.count();
        if (count !== 1) fail(count ? 'The page has several file fields. Give ref or selector.' : 'The page does not ask for a file. Give the ref or selector of the upload button.');
        await fields.setInputFiles(args.paths);
      }
    }
    await new Promise(done => setTimeout(done, 150));
    tab.chooser = null;
    bump(area);
    } finally { tab.giving = false; }
    return text(`Selected ${args.paths.length} file${args.paths.length > 1 ? 's' : ''}. The page may still need a click to send.\n${await where(tab)}`);
  },
  async browser_screenshot(area, args) {
    const tab = need(area);
    return { content: [{ type: 'text', text: await where(tab) }, { type: 'image', mimeType: 'image/jpeg', data: await picture(tab, args) }] };
  },
  async browser_console(area) {
    const tab = need(area);
    return text(`${await where(tab)}\n\n${part(tab.log.join('\n') || 'No messages.')}`);
  },
  async browser_eval(area, args) {
    const tab = need(area);
    const run = script => tab.page.evaluate(script);
    // A script with a top-level return or await is the body of a function.
    const value = await deadline(run(args.script).catch(e => /Illegal return|await is only valid|Unexpected (identifier|reserved)/.test(e.message)
      ? run(`(async () => {${args.script}\n})()`) : Promise.reject(e)), LOAD, 'The script did not finish within 30 seconds.');
    return text(part(value === undefined ? 'undefined' : JSON.stringify(value, null, 1)));
  },
};

/** Going back from the first page of a window means going back to the page that has opened it. */
async function first(tab) {
  const cdp = await tab.page.context().newCDPSession(tab.page);
  try { return (await cdp.send('Page.getNavigationHistory')).currentIndex === 0; } finally { cdp.detach().catch(() => {}); }
}

async function move(tab, action) {
  if (action === 'reload') await tab.page.reload({ waitUntil: 'domcontentloaded' });
  else if (action === 'back' && tab.browser.tabs.length > 1 && await first(tab)) await tab.page.close();
  else if (action === 'back') await tab.page.goBack({ waitUntil: 'domcontentloaded' });
  else if (action === 'forward') await tab.page.goForward({ waitUntil: 'domcontentloaded' });
  else fail('Give a url or one of back, forward and reload.');
}

/** What happened besides the answer: files that have arrived and a page that waits for one. */
async function report(area, name, answer) {
  if (['browser_open', 'browser_navigate', 'browser_act', 'browser_device'].includes(name) && active(area).length)
    await deadline(Promise.all(active(area).map(row => row.done)), 10000, 'timeout').catch(() => {});
  const rows = [...area.news.splice(0), ...active(area).map(row => `Still downloading: ${row.name}${row.received ? ` (${size(row.received)})` : ''}. browser_act with action=wait waits for it.`)];
  if (shown(area)?.chooser && name === 'browser_act') rows.push('The page asks for a file. Call browser_upload with its path.');
  if (rows.length) answer.content[0].text += `\n\n${rows.join('\n')}`;
  return answer;
}

/** Frames are produced only as fast as the panel collects them, because each one waits for its acknowledgement. */
async function cast(tab) {
  const { width, height } = extent(tab.browser), want = `${tab.browser.device?.name} ${width} ${height}`;
  if (tab.casting === want) return;
  tab.casting = want;
  tab.cdp ??= tab.page.context().newCDPSession(tab.page).then(cdp => {
    cdp.on('Page.screencastFrame', e => { tab.frame = e.data; tab.acks.push(e.sessionId); bump(tab.area); });
    const known = new Map();
    cdp.on('Page.downloadWillBegin', e => known.set(e.guid, e));
    cdp.on('Page.downloadProgress', e => {
      const from = known.get(e.guid), row = from && active(tab.area).find(r => r.url === from.url && (r.guid ??= e.guid) === e.guid);
      if (row) { row.received = e.receivedBytes; row.total = e.totalBytes; bump(tab.area); }
    });
    cdp.send('Page.enable').catch(() => {});
    return cdp;
  });
  try {
    const cdp = await tab.cdp;
    await cdp.send('Page.stopScreencast');
    tab.acks = [];
    await cdp.send('Page.startScreencast', { format: 'jpeg', quality: 80, maxWidth: width * SCALE, maxHeight: height * SCALE });
  } catch { tab.casting = null; tab.cdp = null; }
}

function rest(tab) {
  if (!tab.casting) return;
  tab.casting = null;
  tab.frame = null;
  tab.cdp?.then(cdp => cdp.send('Page.stopScreencast')).catch(() => {});
}

/** The panel asks again and again. An answer comes with the next change, or after a second. */
async function view(area, args) {
  if (args.width && args.height) area.size = { width: args.width, height: args.height };
  clearTimeout(area.away);
  area.away = setTimeout(() => { for (const tab of pages(area)) rest(tab); }, 3000);
  for (const tab of pages(area)) if (tab !== shown(area)) rest(tab);
  // A panel that has just opened holds no picture yet, and an idle page would send none.
  const now = shown(area);
  if (now) {
    if (args.after == null) now.casting = null;
    await deadline(show(area).then(() => cast(now)), 2000, 'timeout').catch(() => {});
    // Scripts change titles at any time without an event.
    if (Date.now() - (now.named ?? 0) > 1000) { now.named = Date.now(); void titled(now); }
  }
  if (area.seq === args.after) await new Promise(done => { area.waiters.add(done); setTimeout(() => { area.waiters.delete(done); done(); }, 1000); });
  const tab = shown(area), frame = tab?.frame ?? null;
  if (tab) {
    const acks = tab.acks;
    tab.frame = null; tab.acks = [];
    tab.cdp?.then(cdp => { for (const sessionId of acks) cdp.send('Page.screencastFrameAck', { sessionId }).catch(() => {}); }).catch(() => {});
  }
  if (area.menu && area.menu.tab !== tab) area.menu = null;
  const chooser = tab?.chooser, device = tab?.browser.device;
  return { seq: area.seq, current: area.current?.id ?? null, page: tab?.id ?? null, frame, device: device ? { name: device.name, landscape: device.landscape, ...device.viewport } : null, chooser: chooser ? { id: chooser.id, kind: chooser.kind, user: chooser.user } : null,
    downloads: area.files.map(({ id, name, state, received, total }) => ({ id, name, state, received, total })), menu: area.menu ? { box: area.menu.box, options: area.menu.options } : null,
    tabs: area.browsers.map(b => [b, b.tabs.at(-1)]).map(([b, t]) => ({ id: b.id, n: b.n, url: t.page.url(), title: t.title, loading: t.loading, errors: t.errors })) };
}

function menu(area, value) {
  if (!area.menu && !value) return;
  area.menu = value;
  bump(area);
}

/** The options of a select element open in a window of the system that no frame contains. The panel shows them. */
async function listAt(frame, x, y) {
  const found = await frame.evaluateHandle(([x, y]) => {
    let e = document.elementFromPoint(x, y);
    while (e?.shadowRoot?.elementFromPoint(x, y) && e.shadowRoot.elementFromPoint(x, y) !== e) e = e.shadowRoot.elementFromPoint(x, y);
    return e?.tagName === 'IFRAME' || (e?.tagName === 'SELECT' && !e.multiple && e.size < 2 && !e.disabled) ? e : null;
  }, [x, y]);
  const element = found.asElement();
  if (!element) return null;
  const inner = await element.contentFrame();
  if (inner) {
    const at = await element.evaluate(e => { const r = e.getBoundingClientRect(); return [r.left + e.clientLeft, r.top + e.clientTop]; });
    return listAt(inner, x - at[0], y - at[1]);
  }
  await element.focus();
  const { x: left, y: top, width, height } = await element.boundingBox();
  const options = await element.evaluate(e => [...e.options].slice(0, 1000).map(o => ({ label: o.label.slice(0, 200), selected: o.selected, disabled: o.disabled || !!o.closest('optgroup')?.disabled })));
  return { element, box: { x: left, y: top, width, height }, options };
}

/** A phone shows a page that is not made for it at a smaller scale. Input and elements use the units of the page. */
const visible = page => deadline(page.evaluate(() => ({ scale: visualViewport.scale, left: visualViewport.offsetLeft, top: visualViewport.offsetTop })), 2000, 'timeout')
  .catch(() => ({ scale: 1, left: 0, top: 0 }));

/** Input of the user in the panel. It goes to the same page that the tools work with. */
async function input(area, { tab: id, events }) {
  const tab = shown(area);
  if (tab?.id !== id) return null;
  area.by = 'user';
  const { mouse, keyboard } = tab.page;
  // On a phone the mouse is a finger: it taps, swipes and never hovers.
  const finger = tab.browser.device && await tab.cdp;
  const { scale, left, top } = finger ? await visible(tab.page) : { scale: 1, left: 0, top: 0 };
  const touch = (type, at, ...touchPoints) => finger.send('Input.dispatchTouchEvent', { type, touchPoints, timestamp: at / 1000 });
  for (const row of events) {
    const e = 'x' in row ? { ...row, x: row.x / scale, y: row.y / scale } : row;
    if (e.kind === 'down' || e.kind === 'wheel' || e.kind === 'key') menu(area, null);
    if (e.kind === 'down' && e.button === 'left') {
      const list = await listAt(tab.page.mainFrame(), e.x + left, e.y + top).catch(() => null);
      if (list) { const { x, y, width, height } = list.box;
        list.box = { x: (x - left) * scale, y: (y - top) * scale, width: width * scale, height: height * scale };
        menu(area, { tab, ...list }); area.skip = true; continue; }
    }
    if (e.kind === 'up' && area.skip) { area.skip = false; continue; }
    if (finger && ['down', 'move', 'up'].includes(e.kind)) {
      if (e.kind === 'down' && e.button === 'left') { tab.touched = true; await touch('touchStart', e.at, { x: e.x, y: e.y }); }
      else if (e.kind === 'move' && tab.touched) await touch('touchMove', e.at, { x: e.x, y: e.y });
      else if (e.kind === 'up' && tab.touched) { tab.touched = false; await touch('touchEnd', e.at); }
      continue;
    }
    if (e.kind === 'move') await mouse.move(e.x, e.y);
    else if (e.kind === 'down') { await mouse.move(e.x, e.y); await mouse.down({ button: e.button, clickCount: e.count }); }
    else if (e.kind === 'up') { await mouse.move(e.x, e.y); await mouse.up({ button: e.button, clickCount: e.count }); }
    else if (e.kind === 'wheel') { await mouse.move(e.x, e.y); await mouse.wheel(e.dx, e.dy); }
    else if (e.kind === 'key') await keyboard.press(e.key).catch(() => {}); // a key that this layout does not know
    else if (e.kind === 'text') await keyboard.insertText(e.text);
  }
  return null;
}

const panel = {
  async attach(area, args) {
    const tab = need(area);
    if (tab.chooser?.id !== args.chooser) fail('The page no longer asks for this file.');
    const { files } = tab.chooser;
    tab.chooser = null;
    bump(area);
    await files.setFiles(args.paths);
    return null;
  },
  async dismiss(area, args) { for (const tab of pages(area)) if (tab.chooser?.id === args.chooser) { tab.chooser = null; bump(area); } return null; },
  async choose(area, args) { const open = area.menu; menu(area, null); if (open?.options[args.index]) await open.element.selectOption({ index: args.index }); return null; },
  async open(area, args) { const tab = args.fresh || !area.current ? await open(area, area.browsers.some(b => b.n === 1) ? ++area.last : 1) : shown(area); await go(tab, args.url); return null; },
  async move(area, args) { await move(need(area), args.action); return null; },
  async device(area, args) { await become(area, args); return null; },
  async select(area, args) { const browser = area.browsers.find(b => b.id === args.tab); if (browser) { area.current = browser; bump(area); } return null; },
  async close(area, args) { await Promise.all(area.browsers.find(b => b.id === args.tab)?.tabs.map(tab => tab.page.close()) ?? []); return null; },
  async content(area) { return { text: (await need(area).page.locator('body').innerText()).slice(0, 400000) }; },
  async source(area) { return { text: (await source(need(area), {})).slice(0, 400000) }; },
  async console(area) { return { text: need(area).log.join('\n') }; },
  async capture(area) { return { image: await picture(need(area)) }; },
  async selection(area) {
    const read = () => { const e = document.activeElement; return e && 'selectionStart' in e && e.selectionStart !== null ? e.value.slice(e.selectionStart, e.selectionEnd) : String(getSelection()); };
    return { text: await need(area).page.evaluate(read) };
  },
};

async function finish(area) {
  const all = new Set([...area.browsers, ...area.files.map(row => row.browser), area.first].filter(Boolean));
  await Promise.all([...all].map(browser => { gone(browser); return idle(browser, true); }));
}

async function handle(method, params) {
  if (method === 'release') {
    const closed = [...areas.values()].filter(area => area.project === params.project);
    for (const area of closed) areas.delete(area.key);
    await Promise.all(closed.map(finish));
    return null;
  }
  const area = areaOf(params);
  if (method === 'view') return view(area, params);
  if (method === 'saved') return { path: area.files.find(row => row.id === params.download)?.path ?? null };
  // The model may be waiting for this very download.
  if (method === 'drop') {
    const row = area.files.find(r => r.id === params.download);
    area.files = area.files.filter(r => r !== row);
    if (row?.state === 'active') await row.download.cancel().catch(() => {});
    bump(area);
    return null;
  }
  // One after another, whoever asks: a click must not overtake the typing before it.
  const run = () => method === 'input' ? input(area, params)
    : method === 'tool' ? (Object.hasOwn(tools, params.name) ? (area.by = 'model', params.args.browser && params.name !== 'browser_open' && pick(area, params.args.browser), tools[params.name](area, params.args).then(answer => report(area, params.name, answer))) : fail('Unknown tool.'))
    : Object.hasOwn(panel, method) ? panel[method](area, params) : fail('Unknown method.');
  const work = area.chain.then(() => deadline(run(), STUCK, STOPPED).catch(e => {
    // An endless script would block every later call as well.
    if (e.message === STOPPED) { shown(area)?.page.close().catch(() => {}); }
    throw e;
  }));
  area.chain = work.catch(() => {});
  return work;
}

const send = value => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...value })}\n`);
/** Playwright adds a call log and colours to its messages. The model needs the reason and the last lines. */
const reason = e => {
  let text = String(e?.message ?? e).replace(/\x1b\[[0-9;]*m/g, '').split('\n').filter(row => !/^\s+at /.test(row)).join('\n');
  // Folders of this computer are of no use to anybody who reads the message.
  for (const path of [executablePath, home, dirname(core)]) text = text.replaceAll(path, '...');
  return line(text).slice(0, 1500);
};

require('node:readline').createInterface({ input: process.stdin }).on('line', row => {
  let call;
  try { call = JSON.parse(row); } catch { return; }
  if (typeof call?.method !== 'string') return;
  if (!call.id) return void handle(call.method, call.params ?? {}).catch(() => {});
  handle(call.method, call.params ?? {}).then(result => send({ id: call.id, result: result ?? {} }),
    e => send({ id: call.id, error: { code: 1, message: reason(e) } }));
}).on('close', async () => {
  setTimeout(() => process.exit(0), 3000).unref();
  await Promise.all([...areas.values()].map(finish));
  process.exit(0);
});
process.on('unhandledRejection', () => {});
