import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

export const SERVER = 'zonecodeMcp';
export const PREFIX = `mcp__${SERVER}__`;
export const text = value => ({ content: [{ type: 'text', text: value }] });
export const call = (name, input = {}, id = `toolu_${randomUUID().replaceAll('-', '')}`) => ({ id, name: PREFIX + name, input });
const parts = (body, type) => body.messages.flatMap(m => Array.isArray(m.content) ? m.content.filter(p => p.type === type) : []);
export const results = body => parts(body, 'tool_result');
export const uses = body => parts(body, 'tool_use');
export const textOf = part => typeof part.content === 'string' ? part.content : part.content.map(p => p.text ?? '').join('');

/** Fail with a name instead of hanging. The timer never outlives the exchange it guards. */
async function within(promise, description, ms = 20000) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(`Timed out: ${description}`)), ms);
    })]);
  } finally { clearTimeout(timer); }
}

/** Anthropic-shaped scripted answers. Only streamed requests belong to the conversation. */
async function openModel(reply, inspect) {
  const requests = [];
  const server = createServer(async (req, res) => {
    let input = '';
    req.setEncoding('utf8');
    for await (const chunk of req) input += chunk;
    inspect?.('model', JSON.stringify([req.url, req.headers, input]));
    if (req.method !== 'POST' || req.url.split('?')[0] !== '/v1/messages') { res.writeHead(404).end(); return; }
    const body = JSON.parse(input);
    const message = { id: `msg_${randomUUID()}`, type: 'message', role: 'assistant', model: body.model, stop_sequence: null };
    if (!body.stream) {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ...message, content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn', usage: { input_tokens: 1, output_tokens: 1 } }));
      return;
    }
    const blocks = reply(requests.push(body) - 1, body);
    const event = (type, fields = {}) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...fields })}\n\n`);
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    event('message_start', { message: { ...message, content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 0 } } });
    blocks.forEach((block, index) => {
      const tool = block.name !== undefined;
      event('content_block_start', { index, content_block: tool ? { type: 'tool_use', id: block.id, name: block.name, input: {} } : { type: 'text', text: '' } });
      event('content_block_delta', { index, delta: tool ? { type: 'input_json_delta', partial_json: JSON.stringify(block.input) } : { type: 'text_delta', text: block.text } });
      event('content_block_stop', { index });
    });
    event('message_delta', { delta: { stop_reason: blocks.some(b => b.name) ? 'tool_use' : 'end_turn', stop_sequence: null }, usage: { output_tokens: 5 } });
    event('message_stop');
    res.end();
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  return { requests, url: `http://127.0.0.1:${server.address().port}`, close() { server.closeAllConnections(); server.close(); } };
}

/**
 * One real CLI with a disposable profile, a loopback model and an in-process SDK MCP server.
 * `resume` takes the `saved` value of a crashed one and continues its conversation.
 * No user settings or credentials are inherited. macOS also denies every non-loopback connection.
 */
export async function openCli(t, { tools, reply, onCall, fullAccess = true, resume,
  serverName = SERVER, turnTimeout = 20000, onPermission, inspect }) {
  const root = resume?.root ?? await realpath(await mkdtemp(join(tmpdir(), 'zonecode-mcp-cli-')));
  const session = resume?.session ?? randomUUID();
  const [home, cwd] = [join(root, 'home'), join(root, 'project')];
  if (!resume) await Promise.all([mkdir(home), mkdir(cwd)]);
  const model = await openModel(reply, inspect);
  const access = fullAccess ? ['--dangerously-skip-permissions'] : ['--permission-mode', 'acceptEdits'];
  const args = ['--settings', '{"disableAllHooks":true}', '--print', '--verbose', '--include-partial-messages',
    '--permission-prompt-tool', 'stdio', '--input-format', 'stream-json', '--output-format', 'stream-json',
    '--setting-sources', '', '--strict-mcp-config', ...access, resume ? '--resume' : '--session-id', session,
    '--mcp-config', JSON.stringify({ mcpServers: { [serverName]: { type: 'sdk', name: serverName } } })];
  const env = {
    HOME: home, USERPROFILE: home, CLAUDE_CONFIG_DIR: home, TMPDIR: root, TMP: root, TEMP: root, LANG: 'en_US.UTF-8',
    PATH: process.platform === 'win32' ? process.env.PATH : '/usr/bin:/bin',
    ...(process.platform === 'win32' ? { SystemRoot: process.env.SystemRoot } : {}),
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1', CLAUDE_CODE_ATTRIBUTION_HEADER: '0', DISABLE_AUTOUPDATER: '1',
    DISABLE_AUTO_COMPACT: '1', CLAUDE_CODE_DISABLE_BACKGROUND_TASKS: '1', ANTHROPIC_MAX_RETRIES: '0',
    CLAUDE_CODE_MAX_RETRIES: '0', ENABLE_TOOL_SEARCH: 'false', NO_PROXY: '127.0.0.1',
    ANTHROPIC_BASE_URL: model.url, ANTHROPIC_API_KEY: 'offline-test-placeholder',
  };
  const cli = process.env.ZONECODE_TEST_CLI;
  const offline = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))';
  const [program, argv] = process.platform === 'darwin' ? ['/usr/bin/sandbox-exec', ['-p', offline, cli, ...args]] : [cli, args];
  const child = spawn(program, argv, { cwd, env, stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true });
  const exited = new Promise(resolve => child.once('close', resolve));
  child.stdin.on('error', () => {});
  const crash = () => { child.kill('SIGKILL'); return exited; };
  const finish = () => { child.stdin.end(); return within(exited, 'CLI exit'); };
  t.after(async () => {
    await crash();
    model.close();
    await rm(root, { recursive: true, force: true, maxRetries: 3 });
  });

  const state = { tools };
  const log = [];
  const finished = [];
  const replies = new Map();
  const watchers = new Set();
  const changed = () => { for (const check of watchers) check(); };
  const until = (ready, description, timeout) => within(new Promise(resolve => {
    const check = () => { if (ready()) { watchers.delete(check); resolve(); } };
    watchers.add(check);
    check();
  }), description, timeout);
  const send = frame => {
    const line = JSON.stringify(frame);
    inspect?.('stdin', line);
    return child.stdin.write(`${line}\n`);
  };
  const respond = (id, response) => send({ type: 'control_response', response: { subtype: 'success', request_id: id, response } });

  async function receive(frame) {
    if (frame.type === 'control_response') replies.get(frame.response.request_id)?.(frame.response);
    if (frame.type === 'result') finished.push(frame);
    if (frame.type !== 'control_request') return;
    const { request, request_id: id } = frame;
    if (request.subtype === 'can_use_tool') {
      const entry = { kind: 'permission', name: request.tool_name, toolUseId: request.tool_use_id, input: request.input };
      log.push(entry);
      const allow = !onPermission || await onPermission(entry);
      respond(id, allow ? { behavior: 'allow', updatedInput: request.input } : { behavior: 'deny', message: 'Declined' });
      return;
    }
    if (request.subtype !== 'mcp_message') return;
    const message = request.message;
    const answer = result => respond(id, { mcp_response: { jsonrpc: '2.0', id: message.id, result } });
    if (message.method === 'initialize') {
      answer({ protocolVersion: message.params.protocolVersion, capabilities: { tools: { listChanged: true } }, serverInfo: { name: serverName, version: '1' } });
    } else if (message.method === 'tools/list') {
      log.push({ kind: 'list' });
      answer({ tools: state.tools });
    } else if (message.method === 'tools/call') {
      const entry = { kind: 'call', rpcId: message.id, name: message.params.name, input: message.params.arguments, toolUseId: message.params._meta?.['claudecode/toolUseId'] };
      log.push(entry);
      changed();
      const result = await onCall(entry);
      log.push({ kind: 'returned', name: entry.name });
      answer(result);
    } else {
      log.push({ kind: message.method, params: message.params });
      respond(id, {});
    }
  }
  createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', line => {
    inspect?.('stdout', line);
    let frame;
    try { frame = JSON.parse(line); } catch { return; }
    void receive(frame);
    changed();
  });

  /** Match the control response by ID; ordinary output cannot acknowledge a request. */
  function control(request) {
    const id = randomUUID();
    const response = new Promise(resolve => replies.set(id, resolve));
    send({ type: 'control_request', request_id: id, request });
    return within(response, `control ${request.subtype}`).finally(() => replies.delete(id));
  }
  async function turn(value) {
    const count = finished.length;
    send({ type: 'user', uuid: randomUUID(), message: { role: 'user', content: [{ type: 'text', text: value }] } });
    await until(() => finished.length > count, `turn ${value}`, turnTimeout);
    return finished[count];
  }
  const notify = method => control({ subtype: 'mcp_message', server_name: serverName, message: { jsonrpc: '2.0', method } });
  await control({ subtype: 'initialize', sdkMcpServers: [serverName] });
  return { state, log, requests: model.requests, control, turn, notify, until, crash, finish, saved: { root, session } };
}
