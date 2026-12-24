/** Offline stream-json child for the Rust runtime suite. Logs only synthetic inputs inside the test profile. */
import { appendFileSync, existsSync, writeFileSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { randomUUID } from 'node:crypto';
import { spawn } from 'node:child_process';
import { connect } from 'node:net';
import { fileURLToPath } from 'node:url';

const [profile, session, area] = process.argv.slice(2);
const port = process.argv.at(-1) === 'lifetime-probe' ? Number(process.env.Z29_FIXTURE_PORT) : 0;
// Lifecycle tests only: a private, disposable loopback socket is the lifetime
// witness. Closing the test end (even on panic) also stops an orphaned fixture.
if (port) {
  const helper = profile === 'pipe-holder' || profile === 'control';
  const wire = connect({ host: '127.0.0.1', port });
  wire.once('connect', () => wire.write(helper ? 'H' : 'L'));
  wire.on('data', () => wire.write('!'));
  wire.on('error', () => process.exit(1));
  wire.on('end', () => process.exit(0));
  wire.on('close', () => process.exit(0));
  setTimeout(() => process.exit(2), 20000).unref();
  if (helper) {
    // Intentionally hold stdout open without writing any protocol frames.
    await new Promise(() => {});
  }
  // Only the macOS boundary test opts in. This holder outlives the original
  // group, but not its independent test socket or the hard deadline above.
  const detached = process.platform === 'darwin' && process.env.Z29_SEPARATE_HOLDER === '1';
  spawn(process.execPath, [fileURLToPath(import.meta.url), 'pipe-holder', 'lifetime-probe'], {
    cwd: process.cwd(), stdio: ['ignore', 'inherit', 'ignore'], windowsHide: true, detached,
  }).unref();
  // Test-only idle flush barrier: report actual stdin EOF, then wait for
  // the independent lease to end (or for the owning group to be retired).
  process.stdin.once('end', () => {
    if (process.env.Z40_IDLE_LEASE === '1') wire.write('E');
    else process.exit(0);
  });
}
/** Write one frame in two pieces to exercise independent stream decoders. */
function emit(frame) {
  const text = JSON.stringify(frame);
  process.stdout.write(text.slice(0, 8));
  process.stdout.write(text.slice(8) + '\n');
}
/** Send a duplicate request to exercise native idempotence, not just the renderer's modal queue. */
function ask(turn) {
  const step = turn.steps[turn.index];
  const frame = { type: 'control_request', session_id: session, executionId: turn.id, request_id: step.id,
    request: { subtype: 'can_use_tool', tool_name: step.name, input: step.input } };
  emit(frame); emit(frame);
}

/** Each step uses the same process, execution and queue head until the final explicit result. */
function steps(text) {
  const read = { id: 'access', name: 'Read', input: { file_path: 'test-only.html' } };
  if (text === 'reuse-control') return [read];
  const theme = { question: '选择主题', options: [{ label: '浅色' }, { label: '深色' }] };
  const pages = { question: '页面', multiSelect: true, options: [{ label: '首页, 导航' }, { label: '帮助' }] };
  return [
    { id: 'one', name: 'AskUserQuestion', input: { questions: [theme] } },
    { id: 'many', name: 'AskUserQuestion', input: { questions: [pages] } },
    { id: 'other', name: 'AskUserQuestion', input: { questions: [theme] } },
    { id: 'mix', name: 'AskUserQuestion', input: { questions: [theme, pages] } },
    { id: 'cancel', name: 'AskUserQuestion', input: { questions: [theme] } },
    { ...read, id: 'deny' }, read,
  ];
}
let held;
for await (const line of createInterface({ input: process.stdin })) {
  const message = JSON.parse(line);
  if (message.type === 'control_request' && message.request.subtype === 'initialize') {
    if (existsSync(join(profile, 'silent'))) continue;
    if (existsSync(join(profile, 'invalid'))) { process.stdout.write('invalid\n'); continue; }
    const bad = existsSync(join(profile, 'fail'));
    emit({ type: 'control_response', response: { request_id: bad ? 'stale' : message.request_id,
      subtype: 'success', response: { pid: process.pid } } });
    continue;
  }
  if (message.type === 'control_request' && message.request.subtype === 'interrupt' && held) {
    emit({ type: 'control_response', response: { request_id: message.request_id, subtype: 'success' } });
    if (held.text === 'ack-only') continue;
    if (held.text === 'disconnect') process.exit(1);
    emit({ type: 'result', uuid: randomUUID(), executionId: held.id, session_id: session,
      is_error: held.text !== 'finish', subtype: held.text === 'finish' ? 'success' : held.text === 'error' ? 'error_during_execution' : 'cancelled' });
    held = undefined;
    continue;
  }
  // Dedicated SDK fixture: only acknowledge receipt of a control answer. Never log arguments.
  if (held?.text === 'scope:image-mcp' && message.type === 'control_response') {
    const rpc = message.response.response?.mcp_response;
    if (rpc) appendFileSync(join(profile, 'sdk-results.jsonl'), JSON.stringify({ id: rpc.id, denied: rpc.result?.isError === true }) + '\n');
    else appendFileSync(join(profile, 'sdk-permissions.jsonl'), JSON.stringify({ id: message.response.request_id, behavior: message.response.response?.behavior }) + '\n');
    continue;
  }
  // Touch only a fixed test filename in a disposable directory explicitly opted in by the Rust test.
  if (message.type === 'control_response' && held?.fileCall) {
    if (message.response.request_id !== 'file-grant' || !existsSync(join(profile, 'file-test-enabled'))) process.exit(7);
    if (message.response.response.behavior === 'allow') {
      if (held.text === 'file-delete') unlinkSync('fixture.txt');
      else writeFileSync('fixture.txt', 'new file', { flag: 'wx' });
    }
    const identity = { session_id: session, executionId: held.id };
    const result = { type: 'tool_result', tool_use_id: held.text === 'file-foreign' ? 'other' : 'file-id',
      is_error: held.text === 'file-failed', content: 'fixture' };
    const frame = { ...identity, type: 'user', message: { role: 'user', content: [result] } };
    emit(frame); emit(frame);
    emit({ ...identity, type: 'result', uuid: randomUUID(), subtype: 'success', is_error: false });
    held = undefined; continue;
  }
  if (message.type === 'control_response' && held?.steps) {
    const step = held.steps[held.index];
    const response = message.response;
    if (response.request_id !== step.id || response.subtype !== 'success') process.exit(6);
    appendFileSync(join(profile, 'controls.jsonl'), JSON.stringify({ owner: held.id, ...response }) + '\n');
    held.index++;
    if (held.index < held.steps.length) { ask(held); continue; }
    emit({ type: 'result', session_id: session, executionId: held.id, uuid: randomUUID(), is_error: false, subtype: 'success', result: '继续原任务' });
    held = undefined;
    continue;
  }
  if (message.type === 'control_response' && held?.text === 'A') {
    if (message.response.request_id !== 'answer-A' || message.response.response.behavior !== 'allow') process.exit(5);
    const result = { type:'result', uuid:randomUUID(), executionId:held.id, session_id:session, subtype:'success', is_error:false };
    emit(result); emit(result); held = undefined; continue;
  }
  if (message.type === 'control_response' && held?.text === 'stream-controls') {
    const {request_id: request, response} = message.response;
    const frame = {session_id:session, executionId:held.id};
    if (request === 'question-1' && response.behavior === 'allow' && response.updatedInput.answers['选择'] === '蓝色') {
      emit({...frame, type:'control_request', request_id:'access-1', request:{subtype:'can_use_tool',tool_name:'Read',input:{path:'sample'}}});
      continue;
    }
    if (request !== 'access-1' || response.behavior !== 'deny') process.exit(4);
    emit({...frame, type:'system',subtype:'status',status:'compacting'});
    emit({...frame, type:'system',subtype:'compact_boundary',compact_metadata:{pre_tokens:90,post_tokens:30}});
    const result={...frame,type:'result',uuid:randomUUID(),is_error:false,subtype:'success',result:'一二三',usage:{input_tokens:11,output_tokens:4,cache_read_input_tokens:2}};
    emit(result); emit(result); held=undefined; continue;
  }
  if (message.type !== 'user') process.exit(2);
  const content = message.message.content;
  const text = content.filter(part => part.type === 'text').map(part => part.text).join('\n');
  // Capture ordered blocks only in this synthetic, disposable fixture. Never log production stdin.
  if (!port) appendFileSync(join(profile, 'received.jsonl'), JSON.stringify({ area, text, content, executionId: message.uuid, pid: process.pid, cwd: process.cwd(), session }) + '\n');
  emit({ type:'system', subtype:'init', cwd:process.cwd(), session_id:session });
  if (['file-create', 'file-delete', 'file-failed', 'file-foreign', 'file-denied'].includes(text)) {
    const identity = { session_id: session, executionId: message.uuid };
    const name = text === 'file-delete' ? 'Delete' : 'Write';
    const input = { file_path: 'fixture.txt', ...(name === 'Write' ? { content: 'new file' } : {}) };
    held = { id: message.uuid, text, fileCall: true };
    emit({ ...identity, type: 'assistant', message: { id: 'm', role: 'assistant',
      content: [{ type: 'tool_use', name, id: 'file-id', input }] } });
    emit({ ...identity, type: 'control_request', request_id: 'file-grant',
      request: { subtype: 'can_use_tool', tool_use_id: 'file-id', tool_name: name, input } });
    continue;
  }
  if (['control-series', 'reuse-control', 'withdraw-control'].includes(text)) {
    held = { id: message.uuid, text, steps: steps(text), index: 0 };
    ask(held);
    if (text === 'withdraw-control') {
      emit({ type: 'control_cancel_request', session_id: session, executionId: message.uuid, request_id: 'one' });
      ask(held);
      held.index++;
      ask(held);
    }
    continue;
  }
  // The batch race fixture explicitly opens a second gate at C. Use the same
  // control ID in a different execution to verify that ownership is not shared.
  if (text === 'A' || (text === 'C' && existsSync(join(profile, 'gate-C')))) {
    held = { id: message.uuid, text: 'A' };
    emit({type:'control_request', session_id:session, executionId:message.uuid, request_id:'answer-A',
      request:{subtype:'can_use_tool',tool_name:'AskUserQuestion',input:{questions:[{question:'继续？',options:[{label:'是'}]}]}}});
    continue;
  }
  if (text === 'B′' && existsSync(join(profile, 'fail-second'))) {
    const result = {type:'result', uuid:randomUUID(), executionId:message.uuid, session_id:session, subtype:'error_during_execution', is_error:true};
    emit(result); emit(result); continue;
  }
  // Mirror the installed CLI's explicit error followed by a nominally successful result.
  if (text === '/compact fixture-error' || text === 'quote compaction diagnostic') {
    emit({ type: 'assistant', executionId: message.uuid, session_id: session,
      message: { id: 'fixture-error', content: [{ type: 'text', text: 'Error: Error during compaction: API Error: 400 offline fixture' }] } });
  }
  // Only the latest message represents the context; turn totals deliberately exceed that estimate.
  if (text === 'high-usage') {
    emit({ type: 'assistant', executionId: message.uuid, session_id: session,
      message: { id: 'high', usage: { input_tokens: 126000, cache_read_input_tokens: 1999, output_tokens: 1 }, content: [{ type: 'text', text: 'ready' }] } });
    emit({ type: 'result', executionId: message.uuid, session_id: session, uuid: randomUUID(), is_error: false, subtype: 'success', usage: { input_tokens: 250000 } });
    continue;
  }
  if (text === '/compact keep the key details' || (text === '/compact' && existsSync(join(profile, 'auto-boundary')))) {
    emit({ type: 'system', subtype: 'compact_boundary', executionId: message.uuid, session_id: session,
      compact_metadata: { pre_tokens: 128000, post_tokens: 1200 } });
  }
  if (text === '/compact' && existsSync(join(profile,'hold-compact'))) {
    held = { id:message.uuid, text };
    emit({ type: 'system', subtype: 'status', status: 'compacting', executionId: message.uuid, session_id: session });
    continue;
  }
  if (text === 'step-two' && existsSync(join(profile, 'interrupt-step'))) {
    held = { id: message.uuid, text }; continue;
  }
  if (text === 'exit') process.exit(3);
  if (text === 'stream-controls' || text === 'tool-exit') {
    const frame = { session_id: session, executionId: message.uuid };
    /** Exercise the CLI's actual wrapped stream shape with fragmented visible and tool blocks. */
    const partial = event => emit({ ...frame, type: 'stream_event', event });
    partial({ type: 'message_start', message: { id: 'msg-1', usage: { input_tokens: 11 } } });
    partial({ type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '' } });
    partial({ type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: '分析' } });
    partial({ type: 'content_block_stop', index: 0 });
    partial({ type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } });
    for (const chunk of ['一', '二']) partial({ type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: chunk } });
    emit({ ...frame, type: 'assistant', message: { id: 'msg-1', content: [{ type: 'text', text: '一二' }] } });
    partial({ type: 'content_block_stop', index: 1 });
    partial({ type: 'content_block_start', index: 2, content_block: { type: 'tool_use', id: 't1', name: 'Read', input: {} } });
    for (const partial_json of ['{"path":"sam', 'ple"}']) partial({ type: 'content_block_delta', index: 2, delta: { type: 'input_json_delta', partial_json } });
    partial({ type: 'content_block_stop', index: 2 });
    partial({ type: 'message_stop' });
    emit({ ...frame, type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't1', content: 'fixture' }] } });
    // Finish the last frame before closing stdout. Leaving readline alone keeps its input pipe alive.
    if (text === 'tool-exit') { process.stdout.end(() => process.exit(0)); break; }
    held = { id: message.uuid, text };
    emit({ ...frame, type: 'control_request', request_id: 'question-1', request: { subtype: 'can_use_tool', tool_name: 'AskUserQuestion', input: { questions: [{ question: '选择', options: [{ label: '蓝色' }] }] } } });
    continue;
  }
  // Controlled CC tests inject SDK calls at the native grant boundary, then
  // explicitly release the matching terminal. Never auto-answer a later step.
  if (text.includes('@llsccai-task fixture-gated')) { held = {id:message.uuid,text}; continue; }
  // Keep distinct scope-test prompts in flight until the original area receives its interrupt.
  if (text.startsWith('scope:') || ['hold','question','permission','ack-only','disconnect','finish','error'].includes(text)) {
    held = { id:message.uuid, text };
    if (text === 'question' || text === 'permission') {
      emit({ type:'control_request', session_id:session, executionId:message.uuid, request_id:randomUUID(),
        request:{subtype:'can_use_tool',tool_name:text === 'question' ? 'AskUserQuestion' : 'Read',
          input:text === 'question' ? {questions:[{question:'继续？',options:[{label:'是'}]}]} : {file_path:'sample.txt'}} });
    }
    continue;
  }
  const result = { type:'result', uuid:randomUUID(), executionId:message.uuid, session_id:session, subtype:'success', is_error:false };
  emit(result);
  emit(result);
}
