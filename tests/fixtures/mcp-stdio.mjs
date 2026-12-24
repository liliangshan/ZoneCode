/** Isolated JS MCP entry. Core modules only; a second call exposes any unintended dispatch on denial. */
import { appendFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { randomBytes } from 'node:crypto';
import { crc32, deflateSync } from 'node:zlib';

/** A screenshot that does not compress: about three bytes per pixel. */
function png(side) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]), out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length); body.copy(out, 4); out.writeUInt32BE(crc32(body), body.length + 4);
    return out;
  };
  const head = Buffer.alloc(13); head.writeUInt32BE(side); head.writeUInt32BE(side, 4); head.set([8, 2], 8);
  const rows = randomBytes(side * (side * 3 + 1));
  for (let y = 0; y < side; y++) rows[y * (side * 3 + 1)] = 0;
  return Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', head), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))]);
}

// The start log counts processes, the call log counts requests.
if (process.argv[2]) appendFileSync(`${process.argv[2]}.starts`, `${process.pid}\n`);
let calls = 0;
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  if (method === 'notifications/initialized') continue;
  let result;
  if (method === 'initialize') {
    result = { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'fixture-js', version: '1' } };
  } else if (method === 'tools/list') {
    result = { tools: [{ name: 'read_note', description: 'Read the sample title', annotations: { readOnlyHint: true },
      inputSchema: { type: 'object', required: ['key'], properties: { key: { type: 'string' }, limit: { type: 'integer' } } } }] };
    // Enough neighbours to exceed what one request may carry.
    for (let n = 0; n < Number(process.argv[3] ?? 0); n++) result.tools.push({ name: `extra_${n}`, inputSchema: { type: 'object' } });
  } else if (method === 'tools/call' && process.argv[2] && appendFileSync(process.argv[2], JSON.stringify(params) + '\n')) {
    // appendFileSync returns nothing: every call is recorded before it is answered.
  } else if (method === 'tools/call' && params.arguments.key === 'hold') {
    continue; // Never answered.
  } else if (method === 'tools/call' && params.arguments.key === 'shot') {
    result = { content: [{ type: 'text', text: `shot ${++calls}` }, { type: 'image', mimeType: 'image/png', data: png(560).toString('base64') }] };
  } else if (method === 'tools/call' && params.arguments.key === 'crash') {
    process.exit(4);
  } else if (method === 'tools/call' && /^(read_note|extra_\d+)$/.test(params.name) && params.arguments.key === 'site') {
    result = { content: [{ type: 'text', text: `JS call ${++calls}: River walks` }] };
  } else { process.exit(3); }
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result }) + '\n');
}
