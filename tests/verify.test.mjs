import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const scripts = JSON.parse(readFileSync(join(root, 'package.json'))).scripts;
const load = () => import('./verify.mjs');
const run = (...args) => spawnSync(process.execPath, ['tests/verify.mjs', ...args], {
  cwd: root, encoding: 'utf8', env: { ...process.env, npm_config_offline: 'true', CARGO_NET_OFFLINE: 'true' },
});

test('Z27 local exclusions cover nested private folders without hiding repository inputs', async () => {
  const { candidates, credentialPathAllowed } = await import('./verify-inventory.mjs');
  assert.match(readFileSync(join(root, '.gitignore'), 'utf8'), /^\.LLSOAI\/\r?$/m);
  const probe = spawnSync('git', ['--no-optional-locks', 'check-ignore', '--no-index', '--stdin'], {
    cwd: root, encoding: 'utf8', input: ['tests/fixtures/.LLSOAI/synthetic.md', 'package-lock.json',
      'src-tauri/Cargo.lock', 'tests/fixtures/config-v0.zcbackup', 'LICENSE', 'THIRD_PARTY_NOTICES.txt',
      'packages/chat-ui/legacy/LICENSE', 'docs/verification/project-evaluation-implementation.md', ''].join('\n'),
  });
  assert.equal(probe.status, 0);
  assert.equal(probe.stdout.trim(), 'tests/fixtures/.LLSOAI/synthetic.md');
  const { paths, counts } = candidates();
  assert.ok(paths.includes('src/mark.png'));
  assert.ok(paths.includes('docs/verification-ci.md'));
  assert.equal(paths.length, Object.values(counts).reduce((a, b) => a + b, 0));
  for (const file of ['package-lock.json', 'src-tauri/Cargo.lock', 'tests/fixtures/config-v0.zcbackup',
    'tests/fixtures/runtime-cli.mjs', 'packages/chat-ui/legacy/LICENSE', 'LICENSE', 'THIRD_PARTY_NOTICES.txt',
    'docs/verification/project-evaluation-implementation.md']) assert.ok(paths.includes(file));
  assert.ok(paths.every(p => !/(?:^\/|\.\.|:|\\|\.LLSOAI|\.env|\.data\/|target\/|dist\/|node_modules|\.sha256)/.test(p)));
  assert.deepEqual(paths.filter(p => /credentials\./i.test(p)), [
    'docs/verification/project-credentials.md', 'src-tauri/src/runtime/credentials.rs',
    'src-tauri/src/runtime/tests/credentials.rs', 'src-tauri/src/storage/credentials.rs',
    'src-tauri/src/workspace/credentials.rs', 'src/i18n/credentials.ts',
    'src/settings/credentials.css', 'src/settings/credentials.ts', 'tests/browser/credentials.spec.ts',
  ]);
  for (const file of ['src/credentials.enc', 'tests/credentials.owner', 'docs/credentials.bak.md',
    'src/settings/credentials.enc.ts', 'src/settings/credentials.ts.old', 'tests/fixtures/CREDENTIALS.rs',
    'docs/local/project-credentials.md', 'src/private/credentials.ts']) assert.equal(credentialPathAllowed(file), false);
});

test('Z27 verify is separate from the unmodified release entry and its plan executes no suites', async () => {
  assert.equal(scripts.check, 'node tests/check.mjs');
  assert.equal(scripts.verify, 'node tests/verify.mjs');
  assert.match(scripts['test:protocol'], /--locked --offline/);
  assert.equal(scripts['test:usability'].match(/\.spec\./g).length, 18);
  const result = run('--plan');
  assert.equal(result.status, 0);
  const plan = JSON.parse(result.stdout);
  assert.equal(plan.complete, false);
  assert.deepEqual([...new Set(plan.steps.map(s => s.gate))], [1, 2, 3, 4, 5, 6]);
  assert.ok(plan.steps.every(s => s.status === 'not-run'));
  assert.ok(!result.stdout.includes(root));
  const { steps } = await load();
  const commands = steps().map(s => s.command).filter(Boolean);
  assert.ok(commands.every(c => !/desktop:|package:|--ignored|--include-ignored|test:(?:chat|office|dual|remote|demo|usability)|tauri build|npm run check/.test(c)));
  assert.ok(commands.filter(c => c.startsWith('cargo ')).every(c => c.includes('--locked') && c.includes('--offline')));
  assert.equal(commands.filter(c => /clippy .*--all-targets.* -D warnings$/.test(c)).length, 2);
  assert.ok(commands.includes('npm run test:protocol'));
  assert.ok(commands.includes('python3 -I scripts/notices.py --check'));
  assert.ok(commands.some(c => c.includes('submission-recovery.spec.ts') && c.includes('--workers=2')));
  assert.ok(commands.some(c => c.startsWith('npm run test:e2e -- --workers=3')));
});

test('Z33 verify runs the scoped chat checker and includes its browser regression', async () => {
  const { steps } = await load();
  const { candidates, focus } = await import('./verify-inventory.mjs');
  assert.equal(scripts['typecheck:chat'], 'tsc -p tsconfig.chat.json');
  assert.ok(steps().some(s => s.gate === 2 && s.command === 'npm run typecheck:chat'));
  assert.ok(focus.includes('chat-adapter.spec.mjs'));
  const { paths } = candidates();
  for (const file of ['tsconfig.chat.json', 'tests/types/chat-ui.ts', 'tests/browser/chat-adapter.spec.mjs']) {
    assert.ok(paths.includes(file), file);
  }
});

test('Z33 strict chat checking diagnoses a bad assignment in each real JS source, not its declaration', async () => {
  const { default: ts } = await import('typescript');
  const config = ts.readConfigFile(join(root, 'tsconfig.chat.json'), ts.sys.readFile);
  assert.ok(!config.error);
  const { options, fileNames, errors } = ts.parseJsonConfigFileContent(config.config, ts.sys, root);
  assert.equal(errors.length, 0);
  assert.ok(options.strict && options.noUncheckedIndexedAccess && options.noEmit && options.allowJs);
  const sources = ['packages/chat-ui/index.js', 'packages/chat-ui/adapters/vscode.js', 'packages/chat-ui/assets.js',
    'packages/chat-ui/layout.js', 'packages/chat-ui/taskEvidence.js', 'tests/chat-probe/fixture.js'].map(file => join(root, file));
  const host = ts.createCompilerHost(options);
  const read = host.readFile;
  // Only in the compiler's memory: no modified working tree, no test-only code in the bundle.
  host.readFile = file => {
    const text = read(file);
    if (!sources.includes(resolve(file))) return text;
    if (file.endsWith('fixture.js')) return text.replace("accepted, kind: 'saved'", "accepted, kind: 'claimed'");
    // Exercise the real parameter types, not merely a typed variable appended to a JS file.
    if (file.endsWith('layout.js')) return text + '\n/** @type {Parameters<typeof observeLayout>[0]} */ export const invalid = 42;\n';
    if (file.endsWith('taskEvidence.js')) return text + '\n/** @type {Parameters<typeof alignedClear>[0]} */ export const invalid = [42];\n';
    return text + '\n/** @type {number} */ export const invalid = "bad";\n';
  };
  const program = ts.createProgram(fileNames, options, host);
  for (const file of ['packages/chat-protocol/index.ts', 'src/bridge/tauri.ts', 'src/bridge/submissionEvidence.ts', 'tests/types/chat-ui.ts']) {
    assert.ok(program.getSourceFile(join(root, file)), file);
  }
  const roots = new Set(fileNames.map(file => resolve(file)));
  for (const file of sources) {
    const source = program.getSourceFile(file);
    assert.ok(roots.has(file) && source && !source.isDeclarationFile, `Missing JS root: ${basename(file)}`);
    const diagnostics = program.getSemanticDiagnostics(source);
    assert.deepEqual(diagnostics.map(d => d.code), [2322], basename(file));
    if (file.endsWith('layout.js') || file.endsWith('taskEvidence.js')) {
      assert.ok(diagnostics[0].start >= source.text.lastIndexOf('export const invalid'), basename(file));
    }
  }
});

test('Z33 extension forwards raw and wrapped receipts unchanged and retires both directions', async () => {
  const { vscodeAdapter } = await import('../packages/chat-ui/adapters/vscode.js');
  const { messages } = JSON.parse(readFileSync(join(root, 'packages/chat-protocol/samples.json')));
  const scope = new EventTarget();
  const writes = [], received = [];
  let reads = 0, acquisitions = 0, state = { view: 'first' };
  scope.acquireVsCodeApi = () => {
    acquisitions++;
    return {
      postMessage: m => writes.push(m),
      getState() { reads++; return state; },
      setState(value) { state = value; writes.push(value); },
    };
  };
  const adapter = vscodeAdapter(scope);
  const port = adapter.open('main', m => received.push(m));
  const read = port.getState;
  assert.equal(read(), state);
  const saved = { view: 'second' };
  port.setState(saved);
  assert.equal(port.getState(), saved);
  assert.equal(reads, 2);
  const deliver = data => scope.dispatchEvent(new MessageEvent('message', { data }));
  const wrapped = { type: 'from-extension', message: messages.receipt };
  port.postMessage(messages.submit);
  deliver(messages.receipt);
  deliver(wrapped);
  deliver({ type: 'from-extension', message: { type: 1 } });
  deliver(null);
  port.dispose();
  deliver(wrapped);
  port.postMessage(messages.submit);
  port.setState({});
  assert.deepEqual(received, [messages.receipt, messages.receipt]);
  assert.deepEqual(writes, [saved, messages.submit]);
  const afterDispose = read();
  assert.equal(reads, 2, 'retired reader accessed host');
  assert.equal(afterDispose, undefined);
  const reopened = adapter.open('parallel', m => received.push(m));
  port.dispose();
  assert.equal(port.getState(), undefined);
  assert.equal(reopened.getState(), saved);
  assert.equal(reads, 3);
  assert.equal(acquisitions, 1);
  deliver(wrapped);
  assert.deepEqual(received, [messages.receipt, messages.receipt, messages.receipt]);
  reopened.dispose();
  assert.equal(reopened.getState(), undefined);
  assert.equal(reads, 3);
});

test('Z27 local evidence links must name a real heading or a nonempty line range in the target', async () => {
  const { candidates, verifyDocs, verifyAnchor } = await import('./verify-inventory.mjs');
  assert.ok(verifyDocs(candidates().paths).links > 0);
  const source = '# Heading\nnext\n';
  for (const anchor of ['heading', 'L1', 'L1-L2', 'L2-2']) verifyAnchor(source, anchor);
  for (const anchor of ['missing', 'L0', 'L3', 'L2-L1', 'L1-L3', 'L1-L0']) {
    assert.throws(() => verifyAnchor(source, anchor));
  }
});

test('Z36 link checks include historical Markdown, not just the current evidence', async () => {
  const { candidates, verifyDocs } = await import('./verify-inventory.mjs');
  const { paths } = candidates();
  const result = verifyDocs(paths);
  assert.equal(result.documents, paths.filter(file => file.endsWith('.md')).length);
  assert.throws(() => verifyDocs(paths.filter(file => file !== 'docs/verification/provider-entry.md')));
});

test('Z69 inspect the recheck report, plan and evidence, not nearby historical names', async () => {
  const { candidates, inspectDocument } = await import('./verify-inventory.mjs');
  const { paths } = candidates();
  const marker = 'ZONECODE_PROBE_MISSING_CLI';
  for (const file of ['docs/extension-fixes-recheck.md', 'docs/extension-fixes-recheck-implementation.md',
    'docs/verification/extension-fixes-recheck-implementation.md']) {
    assert.ok(paths.includes(file));
    assert.equal(inspectDocument(file, readFileSync(join(root, file), 'utf8')), true);
    assert.throws(() => inspectDocument(file, marker), /Disallowed local or test marker/);
    assert.equal(inspectDocument(file.replace('.md', '-old.md'), marker), false);
  }
  assert.equal(inspectDocument('docs/verification/provider-entry.md', marker), false);
  assert.throws(() => inspectDocument('docs/ARCHITECTURE.md', marker), /Disallowed local or test marker/);
});

test('Z77 only the three current phase-one documents join the evidence check', async () => {
  const { candidates, inspectDocument } = await import('./verify-inventory.mjs');
  const { paths } = candidates();
  const marker = 'ZONECODE_PROBE_MISSING_CLI';
  const files = ['docs/phase1-final-recheck.md', 'docs/phase1-final-recheck-implementation.md',
    'docs/verification/phase1-final-recheck-implementation.md'];
  for (const file of files) {
    assert.ok(paths.includes(file));
    const text = readFileSync(join(root, file), 'utf8');
    assert.equal(inspectDocument(file, text), true, file);
    assert.throws(() => inspectDocument(file, `${text}\n${marker}`), /Disallowed local or test marker/);
    assert.equal(inspectDocument(file.replace('.md', '-old.md'), marker), false);
  }
  for (const other of ['docs/verification/phase1-final-recheck.md', 'docs/phase1-final-recheck-notes.md',
    'docs/history/phase1-final-recheck-implementation.md', 'docs/phase2-roadmap.md']) {
    assert.equal(inspectDocument(other, marker), false);
  }
});

test('Z27 unknown, opt-in and mixed arguments exit 2 without echoing input', () => {
  for (const args of [['--cli'], ['--native-chat'], ['--controller'], ['--package'], ['--plan', '--cli'],
    ['--plan', '--plan'], ['--', '--cli'], ['--unexpected-value']]) {
    const result = run(...args);
    assert.equal(result.status, 2);
    assert.equal(result.stdout, '');
    assert.ok(!result.stderr.includes(root) && !result.stderr.includes(args.at(-1)));
  }
});

const node = '# pass 1\n# fail 0\n# skipped 0\n# cancelled 0\n# todo 0\n';
const rust = (passed, ignored = 0) => `test result: ok. ${passed} passed; 0 failed; ${ignored} ignored; 0 measured; 0 filtered out;\n`;
function browser(status = 'expected', engines = ['chromium', 'webkit']) {
  const stats = { expected: 0, unexpected: 0, skipped: 0, flaky: 0 };
  const specs = engines.map(projectName => {
    const outcome = projectName === 'webkit' ? status : 'expected';
    stats[outcome]++;
    const results = outcome === 'flaky' ? ['failed', 'passed'] : [{ expected: 'passed', unexpected: 'failed', skipped: 'skipped' }[outcome]];
    return { file: 'case.spec.ts', id: projectName, title: 'Z26', tests: [{ projectName, status: outcome, expectedStatus: 'passed', results: results.map(status => ({ status })) }] };
  });
  return { config: {}, stats, suites: [{ specs }], errors: [] };
}

// Use the production evaluator, never a shell or the release entry. The mock deliberately emits private-looking noise.
async function simulate(kind, output, status = 0, change = false) {
  const { evaluate, finish } = await load();
  const inventory = { rust: { library: ['z24_a', 'opt'], application: ['app'], docs: [] },
    ignored: { cli: ['opt'] }, browser: { chromium: ['chromium'], webkit: ['webkit'] } };
  const result = { stdout: output, stderr: 'unretained-synthetic-value', status };
  const step = evaluate({ id: 'probe', gate: 1, kind }, result, inventory);
  const report = finish({ steps: [step], locks: { npm: 'a', rust: 'b' } }, { npm: 'a', rust: change ? 'c' : 'b' });
  assert.ok(!JSON.stringify(report).includes('unretained-synthetic-value'));
  return report;
}

test('Z27 exit codes distinguish nonzero, missing counts, zero matches, ignored only and lock drift', async () => {
  assert.equal((await simulate('node', node)).exitCode, 0);
  assert.equal((await simulate('node', node, 17)).exitCode, 1);
  assert.equal((await simulate('node', '')).exitCode, 1);
  assert.equal((await simulate('node', node.replace('pass 1', 'pass 0'))).steps[0].reason, 'zero-match');
  assert.equal((await simulate('node', node.replace('fail 0', 'fail 1'))).exitCode, 1);
  assert.equal((await simulate('node', node.replace('skipped 0', 'skipped 1'))).exitCode, 1);
  assert.equal((await simulate('rust', rust(0, 1))).exitCode, 1);
  const changed = await simulate('node', node, 0, true);
  assert.equal(changed.locksUnchanged, false);
  assert.equal(changed.exitCode, 1);
});

test('Z27 process exits propagate failures, missing engines, empty selections, unfinished steps and lock changes', () => {
  // Spawn only the numeric reducer, without access to a plan executor or the original release entry.
  const fixture = `import { evaluate, finish } from './tests/verify.mjs';
    const failure = process.argv[1];
    const descriptor = { gate: 1, id: 'probe', kind: failure === 'engine' ? 'browser' : 'node' };
    const stdout = failure === 'engine' ? JSON.stringify(${JSON.stringify(browser('expected', ['chromium']))}) :
      ${JSON.stringify(node)}.replace('pass 1', failure === 'zero' ? 'pass 0' : 'pass 1');
    const step = evaluate(descriptor, {stdout, status: failure === 'child' ? 17 : 0}, {});
    const steps = [step]; if (failure === 'unfinished') steps.push({status:'not-run'});
    const report = finish({steps, locks: {npm:'a', rust:'b'}}, {npm: failure === 'lock' ? 'c' : 'a', rust:'b'});
    process.exitCode = report.exitCode;`;
  for (const scenario of ['ok', 'zero', 'child', 'engine', 'unfinished', 'lock']) {
    const result = spawnSync(process.execPath, ['--input-type=module', '-e', fixture, scenario], { cwd: root, encoding: 'utf8' });
    assert.equal(result.status, scenario === 'ok' ? 0 : 1);
    assert.equal(result.stdout.length + result.stderr.length, 0);
  }
});

test('Z27 offline CI contract requires exact legacy names and rejects one missing ID even at constant totals', async () => {
  const { rustList } = await import('./verify-inventory.mjs');
  const names = [];
  for (const line of readFileSync(join(root, 'docs/verification-ci.md'), 'utf8').split(/\r?\n/)) {
    const cells = line.split('|').map(cell => cell.trim());
    if (!/^`[\w:]+`$/.test(cells[1] ?? '')) continue;
    for (const name of cells[3].split(' ')) names.push(`${cells[1].slice(1, -1)}::${name.slice(1, -1)}: test`);
  }
  const raw = names.join('\n') + `\n${names.length} tests, 0 benchmarks\napp: test\n1 test, 0 benchmarks\n0 tests, 0 benchmarks\n`;
  assert.equal(rustList(raw).library.length, names.length);
  assert.throws(() => rustList(raw.replace('z23_submit_claim_failure_recovers', 'other')));
});

test('Z27 protocol requires both suites; full Rust matches distinct names, harnesses and ignored identities', async () => {
  assert.equal((await simulate('protocol', node + rust(1))).exitCode, 0);
  assert.equal((await simulate('protocol', node + rust(0))).exitCode, 1);
  assert.equal((await simulate('protocol', rust(1))).exitCode, 1);
  const fixture = 'test z24_a ... ok\ntest opt ... ignored, local only\n' + rust(1, 1) + 'test app ... ok\n' + rust(1) + rust(0);
  const ok = await simulate('full-rust', fixture);
  assert.equal(ok.exitCode, 0);
  assert.equal(ok.steps[0].tests.harnesses.library.ignored, 1);
  assert.equal(ok.steps[0].tests.harnesses.docs.passed, 0);
  for (const bad of [fixture.replace('z24_a', 'other'), fixture.replace('opt', 'wrong'), fixture.slice(0, -rust(0).length)]) {
    assert.equal((await simulate('full-rust', bad)).exitCode, 1);
  }
});

test('Z69 failed native runs identify only validated inventory positions, even when Cargo stops early', async () => {
  const { evaluate } = await load();
  const inventory = {rust: {library: ['fixture::first', 'fixture::trial', 'fixture::skipped'], application: ['app'], docs: []}};
  const failure = 'test fixture::first ... ok\ntest fixture::trial ... FAILED\ntest fixture::skipped ... ignored, test-only\n'
    + 'unretained-synthetic-value\ntest result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out;\n';
  function check(stdout) {
    const step = evaluate({id:'native', gate:4, kind:'full-rust'}, {stdout, stderr:'', status:101}, inventory);
    assert.equal(step.status, 'failed');
    assert.equal(step.exitCode, 101);
    assert.equal(step.reason, 'command-failed');
    assert.equal(step.tests.failed, 1);
    assert.doesNotMatch(JSON.stringify(step), /fixture|unretained|unknown|test-only/);
    return step.tests.failures;
  }
  assert.deepEqual(check(failure), [{harness:'library', ordinal:2}]);
  const app = 'test app ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out;\n';
  assert.deepEqual(check('test fixture::first ... ok\n' + rust(1) + app), [{harness:'application', ordinal:1}]);
  for (const name of ['unknown', '/private/unknown', 'app']) {
    assert.equal(check(failure.replace('fixture::trial', name)), undefined);
  }
  assert.equal(check('test fixture::first ... FAILED\n' + failure), undefined);
});

test('Z27 browser failures identify only source, line and engine for a focused recheck', async () => {
  const data = browser('unexpected');
  const spec = data.suites[0].specs[1];
  Object.assign(spec, { line: 20, title: 'unretained-synthetic-value' });
  spec.tests[0].results[0].error = { message: 'unretained-synthetic-value', location: { file: root, line: 87 } };
  const result = await simulate('browser', JSON.stringify(data));
  assert.equal(result.exitCode, 1);
  assert.deepEqual(result.steps[0].tests.failures, [{engine:'webkit', file:'case.spec.ts', line:20, status:'failed'}]);
  spec.file = root + 'unretained-synthetic-value';
  const bad = await simulate('browser', JSON.stringify(data));
  assert.equal(bad.exitCode, 1);
  assert.ok(!JSON.stringify(bad).includes(root));
});

test('Layout failures retain the first attempt’s cell and source without retaining free text', async () => {
  const data = browser('unexpected');
  const spec = data.suites[0].specs[1];
  Object.assign(spec, {file:'chat-content.spec.ts', line:964, title:'Z68 desktop tick layout zh-tw'});
  const attempt = spec.tests[0].results[0];
  attempt.annotations = [{type:'chat-layout',description:'underline:320:dark:tool:target'}];
  attempt.error = {message:'unretained-synthetic-value', location:{file:join(root,'tests/browser/tickLinks.ts'),line:208}};
  attempt.stdout = [{text:'unretained-synthetic-value'}];
  attempt.attachments = [{body:'unretained-synthetic-value'}];
  const check = async () => {
    const report = await simulate('browser', JSON.stringify(data), 1);
    assert.equal(report.exitCode, 1);
    assert.ok(!JSON.stringify(report).includes(root));
    return report.steps[0].tests.failures[0];
  };
  const base = {engine:'webkit',file:spec.file,line:964,status:'failed'};
  const expected = {...base,layout:{language:'zh-tw',stage:'underline',width:320,theme:'dark',region:'tool',link:'target',
    source:'tickLinks.ts',sourceLine:208}};
  assert.deepEqual(await check(),expected);
  spec.tests[0].results.push({status:'passed',annotations:[{type:'chat-layout',description:'selection'}]});
  assert.deepEqual(await check(),expected);
  attempt.annotations[0].description='hover:320:light:body:unretained-synthetic-value';
  attempt.error.location.file='/unretained-synthetic-value/tickLinks.ts';
  assert.deepEqual(await check(),{...base,layout:{language:'zh-tw'}});
  attempt.annotations[0].description='history';
  attempt.errorLocation={file:join(root,'tests/browser/chat-content.spec.ts'),line:74};
  assert.deepEqual(await check(),{...base,layout:{language:'zh-tw',stage:'history',source:spec.file,sourceLine:74}});
  spec.title+=' unretained-synthetic-value';
  assert.deepEqual(await check(),base);
});

test('Z27 both engines must execute the listed identities; failures, skips and flaky retries are separate', async () => {
  const check = report => simulate('browser', 'prelude\n' + JSON.stringify(report));
  assert.equal((await check(browser())).exitCode, 0);
  const missing = await check(browser('expected', ['chromium']));
  assert.equal(missing.exitCode, 1);
  assert.equal(missing.steps[0].reason, 'missing-engine');
  for (const outcome of ['unexpected', 'skipped', 'flaky']) assert.equal((await check(browser(outcome))).exitCode, 1);
  const retry = (await check(browser('flaky'))).steps[0].tests.projects.webkit;
  assert.deepEqual([retry.firstFailed, retry.retries, retry.flaky], [1, 1, 1]);
  const changed = browser();
  changed.suites[0].specs[0].id = 'other';
  assert.equal((await check(changed)).exitCode, 1);
  assert.equal((await simulate('browser', '{')).exitCode, 1);
});
