// Read-only source and test inventory. Never traverse private folders, build outputs or runtime data.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { lstatSync, readFileSync, readdirSync } from 'node:fs';
import { join, posix } from 'node:path';
import { inspectBytes } from '../scripts/package-policy.mjs';
import { root, visitBrowser } from './check-core.mjs';

const read = file => readFileSync(join(root, file), 'utf8');
const git = (...args) => execFileSync('git', ['--no-optional-locks', ...args], {
  cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true,
});
const inputs = ['.gitattributes', '.gitignore', 'CHANGELOG.md', 'CLAUDE.md', 'CONTRIBUTING.md', 'DISTRIBUTION.md',
  'LICENSE', 'README.md', 'TEST_BUILD.txt', 'THIRD_PARTY_NOTICES.txt', 'index.html', 'package-lock.json',
  'package.json', 'playwright.config.ts', 'rust-toolchain.toml', 'tsconfig.json', 'tsconfig.chat.json', 'vite.config.ts',
  'src-tauri/Cargo.toml', 'src-tauri/Cargo.lock', 'src-tauri/build.rs', 'src-tauri/tauri.conf.json',
  'src-tauri/tauri.macos.conf.json', 'src-tauri/tauri.windows.conf.json'];
const roots = ['src', 'src-tauri/src', 'src-tauri/icons', 'src-tauri/capabilities', 'packages', 'scripts', 'tests', 'docs'];

// Explicit source paths only. Never admit a vault file just because it has a code suffix.
const credentialSources = new Set([
  'docs/verification/project-credentials.md', 'src-tauri/src/runtime/credentials.rs',
  'src-tauri/src/runtime/tests/credentials.rs', 'src-tauri/src/storage/credentials.rs',
  'src-tauri/src/workspace/credentials.rs', 'src/i18n/credentials.ts',
  'src/settings/credentials.css', 'src/settings/credentials.ts', 'tests/browser/credentials.spec.ts',
]);
export function credentialPathAllowed(file) {
  return !/credentials\./i.test(file) || credentialSources.has(file);
}

/** No repository-wide wildcard, contents, absolute paths, historical captures or signing inputs. */
export function candidates() {
  assert.match(read('.gitignore'), /^\.LLSOAI\/\r?$/m);
  const files = git('ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', ...inputs, ...roots,
    ':!**/.LLSOAI/**', ':!**/.data/**', ':!**/node_modules/**', ':!**/target/**').split('\0');
  // A file removed in the working tree stays in the index until the next commit.
  const removed = new Set(git('ls-files', '-z', '--deleted').split('\0'));
  const paths = [...new Set(files.filter(file => {
    if (inputs.includes(file)) return true;
    if (removed.has(file) || !credentialPathAllowed(file)) return false;
    if (!/^[\w@-][\w@./-]+$/.test(file) || /\/\.|\/\/|\.\./.test(file)) return false;
    if (file.startsWith('docs/')) return file.endsWith('.md'); // Media and historical logs require separate review.
    if (file.startsWith('src-tauri/icons/')) return /\.(?:icns|ico|png)$/.test(file);
    return /\.(?:[cm]?js|tsx?|css|html|md|rs|toml|m|swift|py|go|ps1)$/.test(file) ||
      /\/(?:LICENSE|tauri\.conf\.json)$/.test(file) || file.startsWith('scripts/notices/') && file.endsWith('.txt') ||
      ['src/mark.png', 'tests/fixtures/config-v0.zcbackup', 'tests/fixtures/mcp-coercion.json', 'tests/demo/drawer.txt', 'src-tauri/capabilities/main.json',
        'tests/remote-owner/remote-office-v1.json', 'tests/remote-owner/directory-key-v1.json', 'tests/remote-owner/mount-batch-v1.json', 'packages/chat-protocol/contract.json', 'packages/chat-protocol/samples.json'].includes(file);
  }))].sort();
  const probes = ['run.mjs', 'run.test.mjs', 'contract.test.mjs', 'remote-office-v1.json', 'directory-key-v1.json', 'mount-batch-v1.json',
    ...['fixture', 'ownership', 'office', 'connection', 'projects', 'reconnect', 'cross', 'task', 'replies', 'waits', 'batch', 'reports', 'hub', 'hub_native', 'backlog', 'r0'].map(name => `${name}_test.go`)];
  for (const file of [...inputs, ...probes.map(file => `tests/remote-owner/${file}`),
    'tests/fixtures/config-v0.zcbackup', 'tests/fixtures/runtime-cli.mjs',
    'packages/chat-ui/legacy/LICENSE', 'docs/verification/project-evaluation-implementation.md']) assert(paths.includes(file));
  const counts = {};
  for (const file of paths) {
    assert(lstatSync(join(root, file)).isFile());
    const group = file.includes('/') ? file.split('/')[0] : 'root';
    counts[group] = (counts[group] ?? 0) + 1;
  }
  return { paths, counts };
}

// Every entry is classified by name, not by a frozen expected total or the presence of a keyword in a reason.
const groups = {
  cli: ['installed_cli_before_first_send', 'installed_cli_images', 'installed_conversation_handoff',
    'installed_image_server', 'installed_workflow_and_compaction', 'installed_responses_cache',
    'installed_stream_and_interrupt', 'installed_read_image', 'installed_toolbar', 'mobile_drawer_follow_up',
    'question_edit_and_follow_up', 'installed_relay_failures', 'installed_write_markdown',
    'installed_cc_paid_call_never_repeats', 'installed_no_progress_budget', 'installed_three_step_projection',
    'installed_unknown_mcp_tool_continues_the_turn', 'installed_cli_offers_the_saved_tools_per_turn',
    'installed_cli_never_calls_a_lost_result_rejected', 'installed_cli_runs_a_saved_tool_in_both_access_modes',
    'installed_every_protocol_calls_once_and_continues', 'installed_faults_send_at_most_once_without_a_dialog',
    'installed_too_many_tools_are_searched_first', 'installed_many_screenshots_leave_the_conversation_usable',
    'installed_project_credential_fill', 'installed_project_credential_fetch',
    'installed_project_credential_first_api', 'installed_project_credential_restart', 'installed_project_credential_flow_review',
    'installed_project_credential_lost_fill', 'installed_project_credential_exchange', 'installed_project_credential_update',
    'installed_project_credential_isolation', 'installed_project_credential_inline_limit',
    'installed_workflow_waits_when_a_result_is_unknown', 'installed_project_credential_list', 'installed_project_credential_roles',
    'installed_cli_reads_pages_and_searches', 'installed_cli_waits_for_an_overloaded_service', 'installed_cli_is_woken_up',
    'installed_cli_stop_advances_ordinary_queue',
    'installed_full_access_does_not_ask_or_block', 'installed_cli_goes_on_after_failed_interrupted_and_lost_tasks', 'installed_cli_force_continue'],
  browser: ['installed_browser_is_driven_and_shown', 'installed_cli_uses_the_browser'],
  archives: ['full_chromium_setup_and_visible_launch', 'mirror_unpacks_to_official_binary',
    'batch_keeps_verified_siblings_and_retries_only_missing_files', 'fresh_profile_ignores_verified_tools_in_old_directory',
    'private_toolchain_rechecks_all_three_and_reuses_valid_files', 'verified_repair_only_opens_eligible_areas'],
  network: ['updated_conversation_handoff', 'live_private_update', 'live_version_metadata',
    'real_packages_that_cannot_connect_are_not_saved', 'a_saved_npx_command_runs_with_the_private_tools'],
  controller: ['isolated_workspace_controller', 'isolated_ownership_controller', 'controller_matrix', 'desktop_without_phone', 'controller_receipts',
    'controller_hub_routes', 'controller_hub_remount', 'controller_connection', 'controller_certificates'],
  platform: ['chat_before_tools_without_node', 'installed_default_tools'], // macOS + Python; Unix. Both also need CLI.
};

export function ignoredTests(paths, library) {
  const source = [];
  for (const file of paths.filter(f => f.endsWith('.rs'))) {
    const text = read(file);
    for (const [, name] of text.matchAll(/#\[ignore(?:\s*=\s*"[^"]*")?\]\s*(?:async\s+)?fn\s+(\w+)/g)) source.push(name);
  }
  assert.deepEqual(source.sort(), Object.values(groups).flat().sort());
  const result = {};
  for (const [group, names] of Object.entries(groups)) {
    result[group] = [];
    for (const name of names) {
      const hits = library.filter(n => n.endsWith(`::${name}`));
      const excluded = ['chat_before_tools_without_node', 'installed_cli_uses_the_browser'].includes(name) && process.platform !== 'darwin' ||
        name === 'installed_default_tools' && process.platform === 'win32';
      assert.equal(hits.length, excluded ? 0 : 1);
      result[group].push(...hits);
    }
  }
  return result;
}

export function rustList(output) {
  const harnesses = ['library', 'application', 'docs'];
  const rust = {};
  let start = 0;
  for (const row of output.matchAll(/^(\d+) tests?, \d+ benchmarks?$/gm)) {
    const names = [...output.slice(start, row.index).matchAll(/^(.+): test$/gm)].map(m => m[1]);
    assert.equal(names.length, Number(row[1]));
    assert.equal(new Set(names).size, names.length);
    const id = harnesses.shift();
    assert(id && (names.length || id === 'docs'));
    rust[id] = names;
    start = row.index + row[0].length;
  }
  assert.equal(harnesses.length, 0);
  // Discovery alone cannot tell if a prior regression disappeared. Keep a reviewable, named CI baseline.
  const baseline = read('docs/verification-ci.md');
  const required = new Set();
  for (const [, module, count, cells] of baseline.matchAll(/^\| `([\w:]+)` \| (\d+) \| (.+) \|\r?$/gm)) {
    const names = [...cells.matchAll(/`(\w+)`/g)].map(m => `${module}::${m[1]}`);
    assert.equal(names.length, Number(count));
    for (const name of names) {
      assert(rust.library.includes(name) && !required.has(name));
      required.add(name);
    }
  }
  assert(required.size >= 90); // Initial named regression set, not the size of any ignored or compiled suite.
  return rust;
}

export const engines = ['chromium', 'webkit'];
export const specs = () => readdirSync(join(root, 'tests/browser')).filter(f => /\.spec\.(?:ts|mjs)$/.test(f));
// Only the six required originals plus *all* specs added since the Z23 baseline. Never pass
// arbitrary discovered filenames through npm's script shell.
const fullOnly = new Set(`attachments build chat-probe closing conversations files image-cloud languages mcp model-scope
  office office-projects onboarding preview projects providers queue-batch recovery releases runtime-tools runtime settings shortcuts
  storage system task-history usability website workspace`.split(/\s+/));
export const focus = specs().filter(f => !fullOnly.has(f.split('.')[0]));
assert(focus.every(f => /^[\w-]+\.spec\.(?:ts|mjs)$/.test(f)));
for (const name of ['consistency', 'fifo', 'prepack', 'composer', 'execution', 'execution-process',
  'submission-recovery', 'submission-evidence', 'submission-width']) assert(focus.includes(`${name}.spec.ts`));
export function browserList(report) {
  const all = { chromium: [], webkit: [] };
  const targeted = { chromium: [], webkit: [] };
  const selected = { chromium: [], webkit: [] };
  const files = { chromium: new Set(), webkit: new Set() };
  assert.equal(report.errors.length, 0);
  visitBrowser(report, ({ id, title, file }, { projectName: name }) => {
    assert(engines.includes(name) && id);
    files[name].add(file);
    all[name].push(id);
    if (title.includes('Z26')) targeted[name].push(id);
    if (focus.includes(file)) selected[name].push(id);
  });
  for (const name of engines) {
    assert.deepEqual(files[name], new Set(specs()));
    assert(focus.every(f => files[name].has(f)));
    assert(targeted[name].length && selected[name].length && new Set(all[name]).size === all[name].length);
  }
  return { browser: all, 'browser-z26': targeted, 'browser-focus': selected };
}

export function verifyAnchor(content, anchor) {
  const range = /^L(\d+)(?:-L?(\d+))?$/.exec(anchor);
  if (range) {
    const start = Number(range[1]), end = Number(range[2] ?? range[1]);
    const lines = content.split('\n').length - Number(content.endsWith('\n'));
    assert(start >= 1 && start <= end && end <= lines);
    return;
  }
  const headings = [...content.matchAll(/^#+ (.+)$/gm)].map(m => m[1].toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').replaceAll(' ', '-'));
  assert(content.includes(`id="${anchor}"`) || headings.includes(decodeURIComponent(anchor)));
}

// Historical references must still resolve locally. They do not make old captures or raw test
// reports candidate source, and the stricter current evidence check never reads those reports.
export function inspectDocument(file, text) {
  const current = /^docs\/(?:verification\/)?project-evaluation-(?:implementation|recheck|Z\d+)\.md$/.test(file)
    || /^docs\/(?:verification\/)?extension-fixes-gap-implementation\.md$/.test(file)
    || file === 'docs/extension-fixes-recheck.md'
    || file === 'docs/extension-fixes-recheck-implementation.md'
    || file === 'docs/verification/extension-fixes-recheck-implementation.md'
    || file === 'docs/phase1-final-recheck.md'
    || file === 'docs/phase1-final-recheck-implementation.md'
    || file === 'docs/verification/phase1-final-recheck-implementation.md'
    || file.startsWith('docs/verification/project-evaluation-implementation/')
    || /^docs\/verification\/remote-office-r(?:0|1a|2)\.md$/.test(file)
    || file === 'docs/verification-ci.md' || file === 'docs/ARCHITECTURE.md';
  // Evidence may identify its relative scratch area; that marker is forbidden only in packaged bytes.
  if (current) inspectBytes(Buffer.from(text.replaceAll('tests/.data/project-evaluation/', 'scratch/')));
  return current;
}

export function verifyDocs(paths) {
  const documents = paths.filter(f => f.endsWith('.md'));
  const sources = new Set(paths);
  const folders = new Set(['docs/verification/chat-execution-task-flow/', 'packages/chat-ui/legacy/']);
  let links = 0;
  for (const file of documents) {
    const text = read(file);
    const current = inspectDocument(file, text);
    for (const [, href] of text.matchAll(/\]\(([^)\s]+)\)/g)) {
      if (/^https?:\/\//.test(href)) continue;
      const [path, anchor] = href.split('#');
      const target = path ? posix.join(posix.dirname(file), decodeURIComponent(path)) : file;
      assert(!target.startsWith('../') && !target.includes('\\') && !target.includes('.LLSOAI') && !target.includes('/.data/'));
      if (!current && folders.has(target)) {
        assert(!anchor && lstatSync(join(root, target)).isDirectory());
      } else {
        const media = /^docs\/[\w./-]+\.png$/.test(target);
        const historical = !current && /^docs\/verification\/[\w./-]+\.(?:json|diff|txt)$/.test(target);
        assert(sources.has(target) || (!anchor && (media || historical)));
        assert(lstatSync(join(root, target)).isFile());
        if (anchor) verifyAnchor(read(target), anchor);
      }
      links++;
    }
  }
  assert(documents.length && links);
  return { documents: documents.length, links };
}
