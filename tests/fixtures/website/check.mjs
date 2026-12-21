import { readFileSync } from 'node:fs';

// Intentional deterministic command for exercising success and failure reporting.
const mode = process.argv[2];
if (mode !== 'pass' && mode !== 'fail') {
  console.error('Usage: node check.mjs pass|fail');
  process.exitCode = 2;
} else if (mode === 'fail' || !readFileSync(new URL('index.html', import.meta.url), 'utf8').includes('<nav ')) {
  console.error('FAIL: navigation assertion');
  process.exitCode = 1;
} else {
  console.log('PASS: navigation present');
}
