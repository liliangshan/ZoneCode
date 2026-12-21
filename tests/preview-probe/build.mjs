import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises';

// Use an isolated copy of the M0.2 baseline. Never change the editable sample project.
const destination = new URL('../.data/preview-probe/', import.meta.url);
const source = await readFile(new URL('../fixtures/website/index.html', import.meta.url), 'utf8');
const style = source.match(/<style>([\s\S]*?)<\/style>/)?.[1];
const script = source.match(/<script>([\s\S]*?)<\/script>/)?.[1];
if (!style || !script || !source.includes('id="navigation"') || !source.includes('id="note"')) {
  throw new Error('The website fixture no longer matches the preview test.');
}
await mkdir(destination, { recursive: true });
const site = source
  .replace(/<meta http-equiv="Content-Security-Policy"[^>]*>/, '') // packaged assets use Tauri's CSP
  .replace(/<style>[\s\S]*?<\/style>/, '<link rel="stylesheet" href="site.css"><link rel="stylesheet" href="drawer.css">')
  .replace(/<script>[\s\S]*?<\/script>/, '<script src="site.js"></script>')
  .replace('<a href="#trails">', '<button id="dismiss" type="button">Close drawer</button><a href="#trails">');
await writeFile(new URL('preview.html', destination), site);
await writeFile(new URL('site.css', destination), style);
await writeFile(new URL('site.js', destination), `${script}\nconsole.error('preview-check:' + window.probePage.id);\n`);
for (const name of ['index.html', 'panel.css', 'panel.js', 'drawer.css']) {
  await copyFile(new URL(name, import.meta.url), new URL(name, destination));
}
