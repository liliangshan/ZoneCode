import { readFileSync } from 'node:fs';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import { chatAssets, renderChatPage } from './packages/chat-ui/assets.js';

/** Serve the same explicitly bundled classic chat scripts in development and in Tauri. */
function chatBundle(): Plugin {
  const root = new URL('./packages/chat-ui/legacy/', import.meta.url);
  const names = [...chatAssets, 'index.html'];
  /** Only resources in the local chat manifest are exposed to the embedded document. */
  function source(name: string) {
    const text = readFileSync(new URL(name, root), 'utf8');
    return name === 'index.html' ? renderChatPage(text) : text;
  }
  return {
    name: 'zonecode-local-chat',
    /** Serve the standalone chat document without Vite's injected page module. */
    configureServer(server) {
      server.middlewares.use('/chat', (request, response, next) => {
        const name = request.url?.split('?')[0]?.slice(1);
        if (!name || !names.includes(name)) return next();
        const type = name.endsWith('.js') ? 'text/javascript' : name.endsWith('.css') ? 'text/css' :
          name.endsWith('.html') ? 'text/html' : 'text/plain';
        response.setHeader('Content-Type', `${type}; charset=utf-8`);
        response.end(source(name));
      });
    },
    /** Copy the allowlisted bundle and its MIT license, not the probes or reference screenshots. */
    generateBundle() {
      for (const name of names) this.emitFile({ type: 'asset', fileName: `chat/${name}`, source: source(name) });
    },
  };
}

export default defineConfig({
  plugins: [react(), chatBundle()],
  clearScreen: false,
  build: { target: ['chrome105', 'safari15'] },
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
});
