import { build } from 'vite';
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { chatAssets, renderChatPage } from '../../packages/chat-ui/assets.js';

// Bundle the outer host only. Both adapters load the very same original classic script files.
const native = process.argv.includes('--native');
const output = new URL(`../.data/${native ? 'chat-native' : 'chat-probe'}/`, import.meta.url);
const source = new URL('../../packages/chat-ui/legacy/', import.meta.url);
await mkdir(output, { recursive: true });
await build({
  configFile: false, publicDir: false,
  build: {
    outDir: fileURLToPath(output), emptyOutDir: true, minify: false,
    lib: { entry: fileURLToPath(new URL(native ? 'native.js' : 'browser.js', import.meta.url)),
      formats: ['es'], fileName: () => 'host.js' },
  },
});
for (const name of chatAssets) await copyFile(new URL(name, source), new URL(name, output));
for (const name of ['index.html', 'host.css']) await copyFile(new URL(name, import.meta.url), new URL(name, output));
await copyFile(new URL('../../node_modules/@tauri-apps/api/LICENSE-MIT', import.meta.url), new URL('TAURI-LICENSE.txt', output));
const template = await readFile(new URL('index.html', source), 'utf8');
const chat = renderChatPage(template);
if (chat.includes('{{') || /session-list-panel|class="chat-header"|data-top-ad/.test(chat)) {
  throw new Error('Unexpected extension chrome or unresolved chat resources');
}
await writeFile(new URL('chat.html', output), chat);
