import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { Workspace } from './shell/Workspace';
import './shell.css';
import './settings/settings.css';

import { loadWorkspace } from './bridge/storage';
import { isTauri } from '@tauri-apps/api/core';
import { deviceLanguage, translator } from './i18n';
import mark from './mark.png?inline';

const root = createRoot(document.getElementById('root')!);
if (isTauri()) {
  const lang = deviceLanguage();
  document.documentElement.lang = lang;
  document.documentElement.dataset.theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  root.render(<main className="welcome startup" role="status">
    <img alt="" src={mark} width="52" height="52" />
    <h1>ZoneCode</h1>
    <p>{translator(lang)('启动中')}…</p>
  </main>);
}

// Load native state outside StrictMode so its development remount never duplicates IPC calls.
void loadWorkspace().then(startup => root.render(
  <StrictMode><Workspace startup={startup} /></StrictMode>,
));
