/** Isolated JS MCP entry. Core modules only; a second call exposes any unintended dispatch on denial. */
import { createInterface } from 'node:readline';

let calls = 0;
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params } = JSON.parse(line);
  if (method === 'notifications/initialized') continue;
  let result;
  if (method === 'initialize') {
    result = { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'fixture-js', version: '1' } };
  } else if (method === 'tools/list') {
    result = { tools: [{ name: 'read_note', description: 'Read the sample title', annotations: { readOnlyHint: true },
      inputSchema: { type: 'object', required: ['key'], properties: { key: { type: 'string' } } } }] };
  } else if (method === 'tools/call' && params.name === 'read_note' && params.arguments.key === 'site') {
    result = { content: [{ type: 'text', text: `JS call ${++calls}: River walks` }] };
  } else { process.exit(3); }
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result }) + '\n');
}
