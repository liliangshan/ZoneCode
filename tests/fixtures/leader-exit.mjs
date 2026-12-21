// macOS-only runtime test. The leader exits on its own socket command. The
// independent holder inherits only stdout and lives until its own lease ends.
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { connect } from 'node:net';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const [role, port, session, mode] = process.argv.slice(2);
if (process.platform !== 'darwin' || !['leader', 'holder'].includes(role)) process.exit(2);
const lease = connect({host:'127.0.0.1', port:Number(port)});
lease.once('error', () => process.exit(3));
lease.once('end', () => process.exit(0));
lease.once('close', () => process.exit(0));
setTimeout(() => process.exit(4), 20000);
lease.once('connect', () => lease.write(role === 'leader' ? 'L' : 'H'));
if (role === 'holder') {
  lease.on('data', () => lease.write('!'));
} else {
  spawn(process.execPath, [fileURLToPath(import.meta.url), 'holder', port], {
    detached:true, stdio:['ignore', 'inherit', 'ignore'],
  }).unref();
  let initialized = false, pendingPing = false, executionId, interruptId;
  // One newline-terminated array per scripted batch. Acknowledge the stdout
  // write separately so the test can park the reader before ordering exit.
  let batch = '';
  lease.setEncoding('utf8');
  lease.on('data', bytes => {
    for (const cmd of bytes) {
      if (batch || cmd === '[') {
        if (cmd !== '\n') { batch += cmd; continue; }
        const frames = JSON.parse(batch);
        batch = '';
        const lines = frames.map(frame => JSON.stringify({session_id:session, executionId, ...frame}));
        process.stdout.write(lines.join('\n') + '\n', () => lease.write('B'));
      } else if (cmd === 'A' && interruptId) {
        console.log(JSON.stringify({type:'control_response', response:{request_id:interruptId, subtype:'success'}}));
      } else if (cmd === '?') {
        if (initialized) lease.write('!');
        else pendingPing = true;
      } else if (cmd === 'X') {
        process.exit(5);
      } else if (cmd === 'T' && executionId) {
        const frame = {type:'result', uuid:randomUUID(), executionId, session_id:session, subtype:'success', is_error:false};
        process.stdout.write(JSON.stringify(frame) + '\n', () => process.exit(0));
      } else process.exit(6);
    }
  });
  for await (const line of createInterface({input:process.stdin})) {
    const frame = JSON.parse(line);
    if (frame.request?.subtype === 'initialize') {
      initialized = true;
      if (mode !== 'silent') console.log(JSON.stringify({type:'control_response', response:{
        request_id:frame.request_id, subtype:'success', response:{pid:process.pid},
      }}));
      if (pendingPing) lease.write('!');
    } else if (frame.type === 'control_request' && frame.request?.subtype === 'interrupt') {
      interruptId = frame.request_id;
      lease.write('I');
    } else if (frame.type === 'user') {
      executionId = frame.uuid;
      lease.write('U');
    } else lease.write('!');
  }
}
