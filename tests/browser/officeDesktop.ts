import { expect, type Page } from '@playwright/test';
import type { Area } from '../../packages/chat-protocol/index.ts';
import type { Deliveries, Folder, OfficeAction, OfficeSnapshot, Reach, Review } from '../../src/bridge/office';

/** What the controller explains about one folder. The project and an open takeover are filled in by the fixture. */
export type Facts = Omit<Review, 'projectId' | 'takeover' | 'tasks'> & Partial<Pick<Review, 'tasks'>>;
/** One project of the disposable catalog. Other applications only ever hold the first one. */
export type Site = { name: string; path: string; state?: 'open' | 'closed' | 'archived'; closing?: boolean; granted?: boolean };
/** What the native side reports about one folder besides its grant. */
export type Report = { presence?: Record<Area, Reach>; deliveries?: Deliveries };
export const address = 'desk.preview.long.account.for.keyboard.and.pointer@workspace.example.invalid';
export const pair: Site[] = [{ name: 'site', path: '/demo/local/site' }, { name: 'site', path: '/demo/other/site' }];

/** Mount the real shell and composer with a disposable IPC boundary. Record operation names only. */
export async function openOffice(page: Page, restored = false, look: { language?: string; theme?: string } = {}, sites = pair) {
  const errors: string[] = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(({ address, restored, look, sites }) => {
    if (window !== window.top) return;
    const projects = sites.map(({ name, path, state = 'open', closing }) => {
      const projectId = crypto.randomUUID(), runtimes = state !== 'open' ? [] : ['main', 'parallel'].map(chatArea => ({ projectId, chatArea,
        generation: 1, failure: null, status: chatArea === 'main' ? 'idle' : 'running', pid: 21, cwd: '/demo' }));
      return { projectId, path, displayName: name, state, runtimes, ...closing && { closing: { kind: 'close', token: crypto.randomUUID() } } };
    });
    const ids: string[] = projects.map(item => item.projectId), first = ids[0]!, allowed = new Set(ids.filter((_, index) => sites[index]!.granted));
    const office: OfficeSnapshot = { turn: 1, revision: crypto.randomUUID(), email: restored ? address : null, route: restored ? 'global' : null,
      expiresAt: restored ? Date.now() + 3600000 : null, computer: allowed.size ? '工作电脑' : null, remote: allowed.size ? 'online' : 'disconnected', checked: false, grants: {}, problem: null };
    const calls: string[] = [];
    const network: { mode: string; refusal?: OfficeSnapshot['problem']; hold?: string; release?: () => void; review?: Review; affected?: Folder[]; shared?: Folder[];
      holder?: { computer: string; product: string }; wakes: number; watchers: number } = { mode: 'normal', wakes: 0, watchers: 0 };
    const reports: Record<string, Report> = {};
    let watcher: { onmessage: (next: OfficeSnapshot) => void } | undefined;
    /** Every projection has a later place in the native order than the one before it. Only granted folders are offered on a
     * connection, and at most twenty results that wait for the same reason are listed. */
    function projection(problem = office.problem) {
      const served = ids.filter(id => office.remote === 'online' && ['authorized', 'mainOnly'].includes(office.grants[id]!));
      office.turn++;
      office.presence = Object.fromEntries(served.map(id => [id, reports[id]?.presence ?? { main: 'online', parallel: office.grants[id] === 'mainOnly' ? 'waiting' : 'online' }]));
      office.deliveries = Object.fromEntries(ids.filter(id => reports[id]?.deliveries).map(id => {
        const { waiting, issues } = reports[id]!.deliveries!;
        return [id, { waiting, issues: issues.map(issue => ({ ...issue, records: issue.records.slice(0, 20) })) }];
      }));
      return structuredClone({ ...office, problem });
    }
    /** The native side changed by itself. A notice carries the facts and only the end of a login as a message. */
    const notice = (change: Partial<OfficeSnapshot>) => { Object.assign(office, { problem: null }, change); watcher?.onmessage(projection()); };
    const report = (site: number, facts: Report) => { reports[ids[site]!] = { ...reports[ids[site]!], ...facts }; notice({}); };
    const grant = (id: string, value: boolean) => { allowed[value ? 'add' : 'delete'](id); office.grants[id] = value ? 'authorized' : 'unauthorized'; };
    /** Answer about folder owners like the native side: facts first, then one confirmed answer or takeover step. */
    function ownership(action: OfficeAction) {
      const review = office.review;
      if (action.kind === 'inspect') {
        if (office.grants[action.projectId] !== 'conflict' || !network.review) throw 'invalid';
        office.computer = action.name; office.remote = 'online'; office.answer = null;
        office.review = { ...structuredClone(network.review), projectId: action.projectId };
      } else if (action.kind === 'answer') {
        const known = review?.holders.find(item => item.computerId === action.computerId) ?? office.differentComputers?.find(item => item.computerId === action.computerId);
        if (!known || action.same && !known.canPair) throw 'invalid';
        office.answer = { computerId: known.computerId, computer: known.computer, same: action.same, affected: network.affected ?? [], shared: action.same ? network.shared ?? [] : [] };
      } else if (action.kind === 'relate') {
        const answer = office.answer!;
        if (action.password !== 'fixture-only') { office.problem = 'verify'; return; }
        const holder = review?.holders.find(item => item.computerId === answer.computerId);
        office.answer = null;
        office.differentComputers = office.differentComputers?.filter(item => item.computerId !== answer.computerId) ?? [];
        if (answer.same) { if (holder) holder.relation = 'same'; if (review) { review.mode = 'transfer'; review.actions = ['transfer']; } return; }
        office.differentComputers.push({ computerId: answer.computerId, computer: answer.computer, canPair: holder?.canPair ?? true });
        if (review) review.holders = review.holders.filter(item => item !== holder);
        if (!review?.holders.length) { network.mode = 'normal'; office.review = null; grant(first, false); }
      } else if (action.kind === 'takeover' && review) {
        const step = action.step, held = review.takeover, may = (name: Review['actions'][number]) => review.actions.includes(name);
        const computer = review.holders[0]?.computer ?? '', busy: Review['tasks'] = [{ computer, chatArea: 'main', state: 'running' }, { computer, chatArea: 'parallel', state: 'unverified' }];
        const taken = () => { network.mode = 'normal'; office.review = null; grant(first, true); };
        const lost = () => { review.takeover = { stage: 'unknown', ready: false, expiresAt: 0, tasks: [], revision: '' }; office.problem = 'unconfirmed'; office.checked = false; };
        if (step.kind === 'switch') {
          if (held || !may('transfer')) throw 'invalid';
          if (network.mode === 'busy') { review.actions = ['force']; review.tasks = busy; office.problem = 'changed'; }
          else if (network.mode === 'silent') lost();
          else taken();
        } else if (step.kind === 'begin') {
          if (held || !review.recoveryAvailable && !may('force')) throw 'invalid';
          if (step.password !== 'fixture-only') { office.problem = 'verify'; return; }
          review.takeover = { stage: 'frozen', ready: true, expiresAt: new Date(2026, 11, 24, 18, 5).getTime(), revision: 'one', tasks: network.mode === 'idle' ? [] : busy };
        } else if (step.kind === 'cancel') review.takeover = null;
        else if (step.kind === 'confirm' && network.mode === 'upgraded') {
          review.mode = 'pair'; review.recoveryAvailable = false; held!.ready = false; office.problem = 'changed';
        } else if (step.kind === 'confirm' && network.mode === 'silent') {
          if (step.accept !== held?.revision) throw 'invalid';
          lost();
        } else {
          if (step.kind === 'confirm' ? step.accept !== held?.revision : held?.stage !== 'unknown') throw 'invalid';
          taken();
        }
      }
    }
    /** End exactly the listed results, or none of them. It needs neither an account nor a connection. */
    function retire({ projectId, chatArea, cause, records }: OfficeAction & { kind: 'retire' }): OfficeSnapshot['problem'] {
      const rows = reports[projectId]?.deliveries?.issues ?? [], issue = rows.find(item => item.chatArea === chatArea && item.cause === cause);
      if (network.mode === 'full') return 'storage';
      if (!issue || !records.every(id => issue.records.some(record => record.id === id))) return 'stale';
      issue.records = issue.records.filter(record => !records.includes(record.id));
      issue.count = issue.records.length;
      if (!issue.count) rows.splice(rows.indexOf(issue), 1);
      return null;
    }
    /** Simulate independent presence, grants and account lifetime. Never make actual login requests from a browser. */
    function decide(action: OfficeAction) {
      if (network.mode === 'lost') throw 'unavailable';
      if (action.kind === 'retire') return projection(retire(action));
      if (action.kind === 'connect' || action.kind === 'disconnect') {
        if (!office.computer) throw 'invalid';
        if (network.mode === 'full') return projection('storage');
        office.remote = action.kind === 'connect' ? 'connecting' : 'paused'; office.problem = null;
        return projection();
      }
      if (action.kind !== 'refresh') office.revision = crypto.randomUUID(); // Only a decision outdates what the page has seen.
      office.problem = network.refusal ?? null;
      if (network.refusal) { network.refusal = null; office.checked = false; return projection(); }
      if (action.kind === 'login') {
        if (action.route !== 'global' || action.email !== address || !action.password) throw 'invalid';
        Object.assign(office, { email: action.email, route: action.route, expiresAt: Date.now() + 3600000, checked: false });
      } else if (action.kind === 'logout') {
        Object.assign(office, { email: null, route: null, expiresAt: null, computer: null, checked: false, grants: {}, held: {}, remote: 'disconnected' });
      } else if (action.kind === 'refresh') {
        office.checked = network.mode !== 'offline';
        if (network.mode === 'offline') { office.problem = 'offline'; office.revision = crypto.randomUUID(); }
        else if (network.mode === 'replaced' && office.computer) {
          Object.assign(office, { computer: null, replaced: true, problem: 'changed', remote: 'disconnected', revision: crypto.randomUUID() });
          ids.forEach(id => grant(id, false));
        } else if (office.email) {
          const occupied = ['occupied', 'silent', 'upgraded', 'busy', 'idle'].includes(network.mode);
          office.grants = Object.fromEntries(projects.filter(item => item.state === 'open' && !item.closing).map(({ projectId: id }) => [id,
            id === first && occupied ? 'conflict' : id === first && network.mode === 'partial' ? 'mainOnly' : allowed.has(id) ? 'authorized' : 'unauthorized']));
          office.registeredComputers = occupied ? { [first]: 'Studio-原登记电脑-01234567890123456789' } : {};
          office.held = occupied && network.holder ? { [first]: network.holder } : {};
          if (network.mode === 'partial' && !office.computer) { office.computer = '工作电脑'; office.remote = 'online'; }
        }
      } else if (action.kind === 'authorize' || action.kind === 'revoke') {
        if (!office.email || !(action.projectId in office.grants)) throw 'invalid';
        if (action.kind === 'authorize' && office.replaced && action.name === '工作电脑') { office.problem = 'name'; return projection(); }
        office.replaced = false;
        if (action.kind === 'authorize') { if (!office.computer) office.remote = 'online'; office.computer = action.name; }
        if (network.mode === 'partial') network.mode = 'normal';
        grant(action.projectId, action.kind === 'authorize');
      } else ownership(action);
      return projection();
    }
    Object.assign(window, { isTauri: true, officeCalls: calls, officeNetwork: network, officeNotice: notice, officeReport: report, __TAURI_INTERNALS__: {
      transformCallback: () => 1, unregisterCallback: () => {},
      async invoke(command: string, args: any) {
        if (command === 'list_projects') return { projects, setup: {finished: true}, office: projection() };
        if (command === 'load_preferences') return {language: 'zh-cn',theme: 'light',size: 'normal',chatFont: 'inherit',uiFont: 'system',...look};
        if (command === 'list_providers') return [];
        if (command === 'runtime_states') return projects.flatMap(item => item.runtimes);
        if (command === 'load_area') return { ...args, messages: [], state: projects.find(item => item.projectId === args.projectId)!.state, draft: { text: '', attachments: [] }, queue: {queueId: crypto.randomUUID(),version:1,paused:null,items:[]} };
        if (command === 'watch_office') { network.watchers++; watcher = args.events; watcher!.onmessage(projection()); return; }
        if (command !== 'office_action') throw 'unexpected';
        const action: OfficeAction | { kind: 'wake' } = args.action;
        if (action.kind === 'wake') { network.wakes++; return projection(); }
        if (args.revision !== office.revision) return projection('stale');
        calls.push(action.kind === 'takeover' ? `takeover ${action.step.kind}` : action.kind);
        const reply = decide(action);
        // The answer is made now, and anything may happen before it gets to the page.
        if (network.hold === action.kind) { network.hold = undefined; await new Promise<void>(done => { network.release = done; }); }
        return reply;
      },
    } });
  }, { address, restored, look, sites });
  await page.setViewportSize({width:1280, height:800});
  await page.goto('/');
  await page.locator('[data-area=main]').first().click();
  const chat = page.frameLocator('iframe');
  const input = chat.locator('[data-role=composer]');
  await input.fill('保留这条本地草稿');
  const panel = page.locator('.remote-office');
  const account = page.locator('.office-account');
  const top = page.locator('.remote-button');
  const shortcut = chat.locator('[data-role=remote-office-open]');
  const gear = page.locator('.gear-anchor > button');
  /** Read operation names without retaining sensitive IPC arguments. The automatic checks are left out. */
  const calls = () => page.evaluate(() => (Reflect.get(window,'officeCalls') as string[]).filter(name => name !== 'refresh'));
  /** Switch the fixture's transport without changing the account or runtime owner. */
  const network = (mode: string, more: { holder?: { computer: string; product: string }; refusal?: OfficeSnapshot['problem'] } = {}) =>
    page.evaluate(value => { Object.assign(Reflect.get(window,'officeNetwork'), value); }, { mode, ...more });
  /** Keep the answer to the next action of this kind until it is released. */
  const hold = (kind: OfficeAction['kind']) => page.evaluate(kind => { Reflect.get(window,'officeNetwork').hold = kind; }, kind);
  const release = () => page.evaluate(() => Reflect.get(window,'officeNetwork').release());
  /** Let the native side change by itself, as a whole or in one folder. */
  const notice = (change: Partial<OfficeSnapshot>) => page.evaluate(value => { Reflect.get(window,'officeNotice')(value); }, change);
  const report = (site: number, facts: Report) => page.evaluate(([site, facts]) => { Reflect.get(window,'officeReport')(site, facts); }, [site, facts] as const);
  /** Decide what the controller will explain about the conflicting folder next. */
  const facts = (review: Facts, folders: { affected?: Folder[]; shared?: Folder[] } = {}) => page.evaluate(([review, folders]) => {
    Object.assign(Reflect.get(window,'officeNetwork'), { review: { tasks: [], ...review as object, takeover: null }, affected: [], shared: [], ...folders as object });
  }, [review, folders] as const);
  /** Match action names exactly so that sign-in cannot accidentally match sign-out. */
  const button = (name: string) => panel.getByRole('button',{name,exact:true});
  /** One project of the overview, by its path: two of them may have the same name. */
  const row = (path: string) => panel.locator('.office-list > li').filter({ has: page.getByText(path, { exact: true }) });
  /** All modal exits must return to the same composer. A question and a page opened from the list each take one step. */
  async function dismiss(steps = 1) {
    await expect(page.locator('dialog')).toHaveCount(1);
    for (let step = 0; step < steps; step++) await page.keyboard.press('Escape');
    await expect(page.locator('dialog')).toHaveCount(0);
    await expect(input).toHaveValue('保留这条本地草稿');
  }
  /** Go through the real application settings menu rather than invoking a direct React setter. */
  async function settings() { await gear.click(); await page.locator('[data-menu=settings]').click(); await page.locator('[data-category=remote]').click(); }
  return { input, panel, account, top, shortcut, gear, calls, network, hold, release, notice, report, facts, button, row, dismiss, settings, errors };
}

/** Wide text and long names may wrap, but no state may scroll sideways or push a decision out of reach. */
export async function fits(page: Page) {
  expect(await page.locator(`.panel-dialog, .settings-content, .remote-office, .office-title, .office-local, .office-local > div, .remote-office .settings-actions,
    .office-summary dd, .office-projects, .office-tools, .office-tools > button, .office-list, .office-list > li, .office-item, .provider-count`).evaluateAll(elements =>
    elements.filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className))).toEqual([]);
}
