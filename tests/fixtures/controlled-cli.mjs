import { appendFileSync, readFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';

/** Emit one complete fixture frame, never a log or an unframed progress message. */
function emit(frame) {
  process.stdout.write(`${JSON.stringify(frame)}\n`);
}

/** Play local JSON instructions. Only a receive step consumes an input frame. */
async function run(script) {
  const steps = JSON.parse(readFileSync(script, 'utf8'));
  const trace = join(dirname(script), 'inputs.jsonl');
  const identity = { pid: process.pid, cwd: process.cwd() };
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  let sequence = 0;
  // Capture on arrival, not on consumption: early sends during a delay must be observable.
  lines.on('line', input => {
    appendFileSync(trace, JSON.stringify({ ...identity, sequence: ++sequence, input }) + '\n');
  });
  const input = lines[Symbol.asyncIterator]();
  let terminal;
  try {
    emit({ type: 'ready', ...identity, home: homedir(), temp: tmpdir() });
    for (const step of steps) {
      switch (step.op) {
        case 'receive': {
          const line = await input.next();
          if (line.done) throw new Error(`EOF waiting for ${step.type}`);
          const frame = JSON.parse(line.value);
          if (frame.type !== step.type || (step.id !== undefined && frame.id !== step.id)) {
            throw new Error(`Unexpected input; expected ${step.type} ${step.id ?? ''}`);
          }
          if (frame.type === 'user') terminal = undefined;
          break;
        }
        case 'delta':
        case 'question':
        case 'permission':
          emit({ type: step.op, id: step.id, text: step.text });
          break;
        case 'delay':
          if (!Number.isSafeInteger(step.ms) || step.ms < 0) throw new Error('Invalid delay');
          await delay(step.ms);
          break;
        case 'result':
          terminal = { type: 'result', id: step.id, status: step.status };
          emit(terminal);
          break;
        case 'repeat':
          if (!terminal) throw new Error('No result to repeat');
          emit(terminal);
          break;
        case 'exit':
          process.exitCode = step.code;
          return;
        default:
          throw new Error(`Unknown step: ${step.op}`);
      }
    }
  } finally {
    lines.close();
    process.stdin.destroy();
  }
}

run(process.argv[2]).catch(error => {
  console.error(error.message);
  process.exitCode = 2;
});
