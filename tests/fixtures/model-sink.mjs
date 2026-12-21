import { createServer } from 'node:http';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';

/** Write one deterministic streaming event to a real CLI, never to an upstream provider. */
function event(response, type, fields = {}) {
  response.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...fields })}\n\n`);
}

/**
 * Give each area its own loopback sink. Record model and synthetic dialogue only.
 * Each request stays open until the test releases it or the CLI aborts it.
 */
export async function openModelSink() {
  const requests = [];
  const modelChecks = [];
  const server = createServer(async (req, res) => {
    if (req.method !== 'POST' || req.url.split('?')[0] !== '/v1/messages') {
      res.writeHead(404).end();
      return;
    }
    try {
      let input = '';
      req.setEncoding('utf8');
      for await (const chunk of req) input += chunk;
      const { model, messages, stream, max_tokens: maxTokens } = JSON.parse(input);
      if (!Array.isArray(messages)) throw new Error('Expected messages');
      // Some CLI versions validate set_model with a single-token, non-streaming Hi.
      // Only answer that specific shape; it is never a user turn or a history record.
      if (!stream && maxTokens === 1 && messages.length === 1 && messages[0].role === 'user'
          && messages[0].content?.length === 1 && messages[0].content[0].text === 'Hi') {
        modelChecks.push(model);
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
          id: `msg_${randomUUID()}`, type: 'message', role: 'assistant', model,
          content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn', stop_sequence: null,
          usage: { input_tokens: 1, output_tokens: 1 },
        }));
        return;
      }
      if (!stream) throw new Error('Expected streaming messages');
      const dialogue = messages.map(({ role, content }) => ({
        role, text: typeof content === 'string' ? content : content.map(block => block.text ?? '').join(''),
      }));
      const closed = new Promise(resolve => res.once('close', resolve));
      res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache' });
      event(res, 'message_start', { message: {
        id: `msg_${randomUUID()}`, type: 'message', role: 'assistant', model, content: [],
        usage: { input_tokens: 12, output_tokens: 0 }, stop_reason: null, stop_sequence: null,
      } });
      event(res, 'content_block_start', { index: 0, content_block: { type: 'text', text: '' } });
      const entry = {
        model, dialogue, closed,
        /** Finish this exact pending request with a synthetic reply. */
        reply(text) {
          if (res.destroyed || res.writableEnded) throw new Error('Stream already closed');
          event(res, 'content_block_delta', { index: 0, delta: { type: 'text_delta', text } });
          event(res, 'content_block_stop', { index: 0 });
          event(res, 'message_delta', { delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: 4 } });
          event(res, 'message_stop');
          res.end();
        },
      };
      requests.push(entry);
      server.emit('turn', entry);
    } catch {
      if (!res.headersSent) res.writeHead(400);
      res.end();
    }
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    requests,
    modelChecks,
    /** Listen before submitting input so even a fast loopback request cannot be missed. */
    async next() {
      const [request] = await once(server, 'turn', { signal: AbortSignal.timeout(15000) });
      return request;
    },
    /** Release open streams even when an assertion failed while a reply was held. */
    async close() {
      const done = once(server, 'close');
      server.close();
      server.closeAllConnections();
      await done;
    },
  };
}
