import { useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { storageError } from '../bridge/storage';
import type { Provider, ProviderProps } from './preferences';

const failedCheck = '检查更新失败。当前版本未变，请稍后重试或查看发行页。';
const failedOpen = '无法打开发行页。未安装更新，请检查默认浏览器。';

/** Checks run on explicit request only. Neither returned tags nor page content can supply a URL. */
export function Releases() {
  const t = useText();
  const [busy, setBusy] = useState(false);
  const [update, setUpdate] = useState<{ version: string; newer: boolean }>();
  const [error, setError] = useState<Label>();
  const pending = useRef(false);
  async function request(open: boolean) {
    if (pending.current) return;
    pending.current = true; setBusy(true); setError(undefined);
    try {
      if (open) await invoke('open_releases');
      else {
        setUpdate(undefined);
        const next = await invoke<{ version: string; newer: boolean }>('check_update');
        if (!next?.version || typeof next.version !== 'string' || typeof next.newer !== 'boolean') throw new Error();
        setUpdate(next);
      }
    } catch { setError(open ? failedOpen : failedCheck); }
    finally { pending.current = false; setBusy(false); }
  }
  return <>
    <details className="release-notes"><summary>{t('版本说明')}</summary>
      <p>{t('按 VS Code、Cursor 和 .mcp.json 分页多选导入 MCP 工具，每次只导入当前来源。')} {t('内置 Playwright Core。首次设置必须安装完整版 Chromium，支持显示浏览器窗口和后台运行。')} {t('可以为每个工作区添加并测试 MCP 工具，内置 SSH、MySQL、SQL Server 和 Redis 模板，配置在本机加密保存。工具可按区域启用，也可复制到其他工作区，启用后可在聊天中直接使用。远程任务派发尚未开放。')}</p>
    </details>
    <div className="settings-actions">
      <button disabled={busy || !isTauri()} onClick={() => request(false)}>{t('检查更新')}</button>
      <button disabled={busy || !isTauri()} onClick={() => request(true)}>{t('下载安装')}</button>
    </div>
    {error ? <p role="alert">{t(error)}</p> : update && <p role="status">{update.newer ? t('发现新版本 {version}。', { version: update.version }) : t('未发现更新的稳定版。')}</p>}
    <p>{isTauri() ? t('前往 GitHub 发行页，核对版本、签名和校验值后手动安装。') : t('浏览器预览 · 未连接桌面端')}</p>
  </>;
}

type Plan = { token: string; sourceVersion: number; rows: Provider[] };
const errors = {
  backup_config: '备份失败。原配置未变，请另选新文件。',
  preview_restore: '无法读取备份。原配置未变，请选择兼容的 ZoneCode 备份。',
  restore_config: '恢复未确认。请核对原配置和自动备份后重试。',
} as const;

/** Preview is native-owned. The confirmation contains a one-use token, never a file path or catalog. */
export function BackupSettings({ imported }: Pick<ProviderProps, 'imported'>) {
  const t = useText();
  const [plan, setPlan] = useState<Plan>();
  const [status, setStatus] = useState<Label>();
  const [error, setError] = useState<Label>();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  async function run(action: keyof typeof errors) {
    if (pending.current || (action === 'restore_config' && !plan)) return;
    pending.current = true; setBusy(true); setStatus(undefined); setError(undefined);
    try {
      if (action === 'backup_config') {
        if (await invoke<boolean>(action) === true) setStatus('备份已保存。');
      } else if (action === 'preview_restore') {
        const next = await invoke<Plan | null>(action);
        if (next === null) return;
        if (!next?.token || ![0, 1].includes(next.sourceVersion) || !Array.isArray(next.rows)) throw new Error();
        setPlan(next);
      } else {
        const rows = await invoke<Provider[]>(action, { token: plan!.token });
        if (!Array.isArray(rows)) throw new Error();
        imported(rows); setPlan(undefined); setStatus('已恢复模型配置。未测试连接，缺少的密钥需重新填写。');
      }
    } catch (reason) { setPlan(undefined); setError(storageError(reason, errors[action])); }
    finally { pending.current = false; setBusy(false); }
  }
  return <>
    <h3>{t('模型配置备份')}</h3>
    <section className="settings-card settings-copy import-review" aria-busy={busy} data-backup>
      <p>{t('仅含供应商、服务地址、模型和默认选择。不含密钥、项目、聊天或任务。')}</p>
      {plan && <>
        <strong>{t('恢复预览 · 格式 {version}', {version: plan.sourceVersion})}</strong>
        <p>{t('确认前请核对下方合并结果。恢复前自动备份，保留本机新增项，不测试连接。')}</p>
        {plan.rows.map(row => <section className="import-entry" key={row.id}>
          <strong>{row.name} · {row.protocol}</strong>
          <p>{row.baseUrl}</p><p>{row.models.join(' · ') || t('{count} 个模型', {count:0})}</p>
          {row.enabled === false && <p>{t('已停用')}</p>}
          {row.defaultModel && <p>{t('默认模型：{model}', {model:row.defaultModel})}</p>}
        </section>)}
        {!plan.rows.some(p => p.defaultModel) && <p>{t('未设置默认模型')}</p>}
      </>}
      {error && <p role="alert">{t(error)}</p>}
      {status && <p role="status">{t(status)}</p>}
      <div className="settings-actions">{plan ? <>
        <button disabled={busy} onClick={() => setPlan(undefined)}>{t('取消')}</button>
        <button className="filled" disabled={busy} onClick={() => run('restore_config')}>{t('确认恢复')}</button>
      </> : <>
        <button disabled={busy || !isTauri()} onClick={() => run('backup_config')}>{t('备份配置')}</button>
        <button disabled={busy || !isTauri()} onClick={() => run('preview_restore')}>{t('恢复配置')}</button>
      </>}</div>
    </section>
  </>;
}
