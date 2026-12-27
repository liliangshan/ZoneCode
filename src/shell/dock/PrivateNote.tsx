import { invoke } from '@tauri-apps/api/core';
import { useEffect, useState } from 'react';
import { useText } from '../../i18n/context';
import type { Label } from '../../i18n';
import { issue } from './Changes';

/** What `.LLSOAI` is for. It stays in view until `.gitignore` covers the folder, and then shows only while the folder is open. */
export function PrivateNote({ projectId, active, version, open }: { projectId: string; active: boolean; version: string; open: boolean }) {
  const t = useText();
  const [ignored, setIgnored] = useState<boolean>();
  const [error, setError] = useState<Label>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!active) return;
    let live = true;
    // An unreadable .gitignore counts as missing the rule. Adding it then says why it failed.
    void invoke<boolean>('ignore_private', { projectId, add: false }).catch(() => false).then(on => { if (live) { setIgnored(on); setError(undefined); } });
    return () => { live = false; };
  }, [projectId, active, version]);

  async function add() {
    setBusy(true); setError(undefined);
    try { setIgnored(await invoke<boolean>('ignore_private', { projectId, add: true })); }
    catch (reason) { setError(reason === 'conflict' ? '.gitignore 刚被其他程序修改，请重试。' : issue(reason)); }
    finally { setBusy(false); }
  }
  if (ignored === undefined || (ignored && !open)) return null;
  return <div className="tree-note private-note">
    <p>{t('敏感数据请保存在 .LLSOAI 目录中。')}{' '}{t(ignored ? '.gitignore 已屏蔽此目录，新文件不会上传到仓库。' : '.gitignore 还没有屏蔽此目录，提交代码时可能一起上传。')}</p>
    {error && <p role="alert">{t(error)}</p>}
    {!ignored && <button disabled={busy} onClick={() => void add()}>{t('加入 .gitignore')}</button>}
  </div>;
}
