import { Channel, invoke } from '@tauri-apps/api/core';
import { useLayoutEffect, useRef, useState } from 'react';
import { storageError, type Region } from '../bridge/storage';
import { deviceLanguage, languages, type Label, type Language } from '../i18n';
import { useText } from '../i18n/context';
import mark from '../mark.png?inline';
import { Dropdown } from '../shell/Dropdown';
import { Icon } from '../shell/Icon';
import type { RuntimeState } from '../shell/projects';
import { Providers } from './Providers';
import { names as runtimeNames, order, updateDisclosure } from './RuntimeTools';
import { useVaultBlocked, VaultNotice } from './VaultNotice';
import { WorkspaceModels, modelOptions, validModels, type Defaults } from './WorkspaceModels';
import { loadCatalog } from './modelSettings';
import type { ProviderProps } from './preferences';
import './onboarding.css';

const names = { ...runtimeNames, chromium: 'Chromium' } as const;
type Tool = { component: keyof typeof names; version: string; bytes: number; source: string; installed: boolean; ready: boolean };
type Plan = { token: string; region: Region; tools: Tool[]; coreVersion: string };
type Review = Plan & { chromium: Tool };
type Props = ProviderProps & {
  region?: Region | null; language: Language | 'auto'; changeLanguage: (value: Language | 'auto') => void;
  warning?: Label; onRegion: (region: Region) => void; done: (states: RuntimeState[]) => void;
};
type Transfer = { component: Tool['component']; received: number };
type Received = Partial<Record<Tool['component'], number>>;
const mb = (bytes: number) => (bytes / 1_000_000).toFixed(1);
const percent = (bytes: number, total: number) => total ? Math.floor(bytes * 100 / total) : 0;
const stages = ['语言与区域', '安装组件', '配置模型', '工作区模型'] as const;
const sourceFor = (language: Language | 'auto'): Region =>
  (language === 'auto' ? deviceLanguage() : language) === 'zh-cn' ? 'china' : 'international';
const stale = '设置已变化，请重新检测。';
const noProviders = '请至少添加一个已启用且有模型的供应商。';
const readError = '模型配置读取失败。请检查供应商和模型文件，原文件未改动。';

// Only the first three tools can be updated separately. Chromium belongs to bundled Core.
function checked(plan: Review, region: Region): Plan {
  const tools = Array.isArray(plan?.tools) ? [...plan.tools, plan.chromium] : [];
  if (!plan?.token || plan.region !== region || tools.length !== 4 ||
      !/^\d+\.\d+\.\d+$/.test(plan.coreVersion) || !/^\d+\.\d+\.\d+\.\d+$/.test(plan.chromium?.version) ||
      ![...order, 'chromium'].every((kind, i) => {
        const row = tools[i];
        return row?.component === kind && row.version && row.source && Number.isSafeInteger(row.bytes) && row.bytes > 0 &&
          typeof row.installed === 'boolean' && typeof row.ready === 'boolean' && (!row.ready || row.installed);
      })) throw new Error('Invalid tool inspection');
  return { token: plan.token, region, tools, coreVersion: plan.coreVersion };
}

/** The first three steps have separate receipts. Only the final save can unlock the workspace. */
export function Onboarding({ language, changeLanguage, warning, region: savedRegion, onRegion, providers, imported, addProvider, contextDefault, done }: Props) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const [step, go] = useState<1 | 2 | 3 | 4>(1);
  const [region, setRegion] = useState<Region>(savedRegion ?? sourceFor(language));
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [received, setReceived] = useState<Received>({});
  const [progress, setProgress] = useState<Label>();
  const [error, setError] = useState<Label>();
  const [plan, setPlan] = useState<Plan>();
  const [defaults, setDefaults] = useState<Defaults>();
  const previousNormal = useRef('');
  const [cancelling, setCancelling] = useState(false);
  const attempt = useRef<string | undefined>(undefined);
  const ready = !!plan && plan.tools.every(row => row.ready);
  const total = plan?.tools.reduce((sum, row) => sum + (row.installed ? 0 : row.bytes), 0) ?? 0;
  const downloaded = plan?.tools.reduce((sum, row) => sum + (row.installed ? 0 : received[row.component] ?? 0), 0) ?? 0;
  const verifying = !!attempt.current && total > 0 && downloaded === total;
  const models = modelOptions(providers ?? []);
  const source = t(region === 'china' ? '中国大陆镜像 · npmmirror' : '海外官方节点');
  const vaultBlocked = useVaultBlocked();
  const nextDisabled = busy || vaultBlocked || (step === 2 && !plan) || (step === 3 && (!models.length || editing)) ||
    (step === 4 && (!defaults || !validModels(defaults, models)));

  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.scrollTop = 0;
    node.querySelector<HTMLElement>('#setup-title')?.focus({ preventScroll: true });
  }, [step]);
  useLayoutEffect(() => {
    if (error) dialog.current?.querySelector('.setup-feedback')?.scrollIntoView({ block: 'nearest' });
  }, [error]);

  function chooseLanguage(value: Language | 'auto') {
    changeLanguage(value);
    setRegion(sourceFor(value));
  }
  async function review() {
    const next = checked(await invoke<Review>('inspect_environment', { region }), region);
    onRegion(region); setPlan(next);
  }
  async function inspect() {
    if (busy) return;
    go(2); setBusy(true); setPlan(undefined); setError(undefined); setProgress(step === 1 ? undefined : '正在检测组件…');
    try { await review(); }
    catch (reason) { setError(storageError(reason, '组件检测失败，请重新检测或下载。')); }
    finally { setBusy(false); setProgress(undefined); }
  }
  async function cancel() {
    const id = attempt.current;
    if (!id || cancelling) return;
    setCancelling(true); setProgress('正在取消下载…');
    try { if (await invoke<boolean>('cancel_setup_download', { attempt: id })) return; }
    catch { /* Only the original transfer can confirm cancellation. */ }
    if (attempt.current === id) { setCancelling(false); setProgress('未确认取消。配置已保留，请等待下载结果。'); }
  }
  async function download() {
    if (busy || attempt.current || ready || !plan) return;
    const id = crypto.randomUUID();
    attempt.current = id;
    setReceived({}); setBusy(true); setError(undefined); setProgress('正在下载并校验…');
    try {
      const events = new Channel<Transfer>(({ component, received: bytes }) => {
        if (attempt.current !== id || !Number.isSafeInteger(bytes) || bytes <= 0) return;
        const tool = plan.tools.find(row => row.component === component && !row.installed);
        if (!tool || bytes > tool.bytes) return;
        setReceived(prev => (prev[component] ?? 0) >= bytes ? prev : { ...prev, [component]: bytes });
      });
      const updated = checked(await invoke<Review>('download_setup', { token: plan.token, region, attempt: id, progress: events }), region);
      if (updated.token === plan.token || !updated.tools.every(r => r.ready)) throw stale;
      setPlan(updated); setProgress(undefined);
    } catch (reason) {
      // A failed batch may have published valid siblings. Reinspect locally, never automatically retry.
      attempt.current = undefined; setPlan(undefined); setProgress('正在检测组件…');
      try { await review(); } catch { /* Keep the single original error and offer Check again. */ }
      if (reason === 'SETUP_CANCELLED') setProgress('下载已取消。已保留配置和已安装的组件，请重试。');
      else { setProgress(undefined); setError(storageError(reason, '下载失败。请检查网络后重试，已选配置已保留。')); }
    } finally { attempt.current = undefined; setBusy(false); setCancelling(false); }
  }
  async function openProviders() {
    if (!ready || busy) return;
    setBusy(true); setError(undefined); setProgress(undefined);
    try {
      const list = await loadCatalog();
      imported(list); setEditing(false); go(3);
    } catch (reason) { setError(storageError(reason, readError)); }
    finally { setBusy(false); }
  }
  async function openDefaults() {
    if (!plan || !ready || !models.length || editing || busy) return;
    setBusy(true); setError(undefined);
    try {
      const saved = await invoke<Defaults>('workspace_defaults', { token: plan.token });
      if (!saved?.revision || !saved.choices || !saved.policy || saved.revision !== providers?.[0]?.revision) throw '供应商配置已变化，请重新加载后重试。';
      const normal = saved.choices.normal;
      const stored = normal ? JSON.stringify([normal.providerId, normal.modelId]) : '';
      if (saved.revision !== defaults?.revision) {
        if (!normal) saved.choices.normal = models.find(m => m.preferred)?.key ?? models[0]!.key;
        setDefaults(saved);
      } else if (normal && stored !== previousNormal.current) {
        // Provider details can change the workspace default without editing the catalog.
        setDefaults({ ...defaults, choices: { ...defaults.choices, normal } });
      }
      previousNormal.current = stored;
      go(4);
    } catch (reason) { setError(storageError(reason, readError)); }
    finally { setBusy(false); }
  }
  async function finish() {
    if (nextDisabled || !plan || !defaults || !ready) return;
    setBusy(true); setError(undefined); setProgress('正在检测组件…');
    try {
      const states = await invoke<RuntimeState[]>('finish_setup', { decision: 'start', token: plan.token, defaults });
      if (!Array.isArray(states)) throw new Error('Invalid setup receipt');
      const normal = defaults.choices.normal!;
      // Inheriting the template can reassign compression models and advance the catalog.
      const fresh = await loadCatalog().catch(() => null);
      imported(fresh && fresh.revision !== defaults.revision ? fresh : (providers ?? []).map(row => ({ ...row, defaultModel: row.id === normal.providerId ? normal.modelId : null })));
      done(states);
    } catch (reason) {
      if (reason === stale || reason === '请先完成 CLI、Node.js、npx 和 Chromium 的下载与检测。') {
        setPlan(undefined); go(2);
      }
      setError(storageError(reason, '无法保存引导设置。请检查本机权限后重试。'));
    } finally { setBusy(false); setProgress(undefined); }
  }
  function back() {
    if (busy || editing) return;
    setError(undefined); setProgress(undefined);
    if (step === 4) { void openProviders(); return; }
    if (step === 3) go(2);
    else { setPlan(undefined); go(1); }
  }
  const next = step === 1 ? inspect : step === 2 ? (ready ? openProviders : download) : step === 3 ? openDefaults : finish;
  return <dialog ref={dialog} className="onboarding" data-step={step} aria-labelledby="setup-title" onCancel={event => event.preventDefault()}>
    <div className="setup-shell">
      <header className="setup-header"><img src={mark} alt="" width="34" height="34" /><strong>ZoneCode</strong>
        <span className="small-status">{step} / 4</span></header>
      <ol className="setup-steps">{stages.map((label, i) => <li key={label} aria-current={i + 1 === step ? 'step' : undefined} data-complete={i + 1 < step}>
        <span aria-hidden="true">{i + 1 < step ? <Icon name="check" size={14}/> : i + 1}</span><b>{t(label)}</b>
      </li>)}</ol>
      <section className="setup-body" aria-busy={busy}>
        <h2 id="setup-title" tabIndex={-1}>{t(step === 4 ? '全局工作区模型' : step === 2 ? '准备本地环境' : stages[step-1]!)}</h2>
        {step === 1 && <>
          <p className="setup-intro">{t('区域决定组件下载节点，可手动更改。')}</p>
          <div className="setup-grid">
            <Dropdown<Language | 'auto'> id="setup-language" label={t('界面语言')} value={language} onChange={chooseLanguage}
              options={[
                { value: 'auto', label: `${t('跟随系统')} · ${languages[deviceLanguage()]}`, dividerAfter: true },
                ...Object.entries(languages).map(([value, label]) => ({ value: value as Language, label })),
              ]} />
            <Dropdown<Region> id="setup-region" label={t('区域')} value={region} onChange={setRegion}
              options={[{ value: 'china', label: t('中国大陆') }, { value: 'international', label: t('非中国大陆') }]} />
          </div>
          <p className="setup-note" data-source={region}>{t('下载节点')}：{source}</p>
          <p className="setup-note">{t('下一步将安装 CLI、Node.js、npx 和 Chromium，不使用系统已有的安装。')}</p>
        </>}
        {step === 2 && <>
          <p className="setup-intro" data-source={region}>{source}{plan && !ready && ` · ${t('预计下载 {size} MB', { size: (total / 1000000).toFixed(1) })}`}</p>
          {plan && <>
            <div className="settings-card setup-components">{plan.tools.map(row => {
              const bytes = received[row.component] ?? 0;
              const downloading = !!attempt.current && !row.installed;
              return <div className="preference-row" key={row.component} data-component={row.component} data-ready={row.ready}>
                <div><strong>{names[row.component]} · {row.version}</strong>
                  {!row.installed && <p>{downloading && `${mb(bytes)} / `}{mb(row.bytes)} MB · {row.source}</p>}
                </div>
                <span className="tool-status">{row.ready && <Icon name="check" size={15}/>}
                  {downloading ? (bytes === row.bytes ? t('下载完成') : `${percent(bytes, row.bytes)}%`)
                    : t(row.ready ? '已就绪' : row.installed ? '等待验证' : '待安装')}
                </span>
              </div>;
            })}</div>
            <p className="setup-note">{t('已内置 Playwright Core {version}。配套的 Chromium 支持显示浏览器窗口和后台运行。', {version: plan.coreVersion})}</p>
            <p className="setup-note">{t(ready ? '已检测到兼容版本，无需下载。' : '仅安装到应用目录，校验 SHA-256，不修改系统 PATH。')}</p>
            <p className="setup-note">{t(updateDisclosure)}</p>
          </>}
        </>}
        {step === 3 && <>
          {!editing && <p className="setup-intro">{t(models.length ? '可继续添加供应商。保存不会发送模型请求。' : noProviders)}</p>}
          <Providers providers={providers} contextDefault={contextDefault} addProvider={addProvider} imported={imported} onEditing={setEditing}/>
        </>}
        {step !== 3 && vaultBlocked && <VaultNotice />}
        {step === 4 && defaults && <WorkspaceModels value={defaults} options={models} change={setDefaults} disabled={busy}/>}
        {progress && <p className="setup-feedback" role="status">{t(verifying && progress === '正在下载并校验…' ? '正在校验并安装…' : progress)}</p>}
        {(error || warning) && <p className="setup-feedback" role="alert">{t((error || warning)!)}</p>}
        {!editing && <footer className="settings-actions setup-actions">
          {attempt.current && total > 0 ? <>
            <div className="setup-download">
              <div><span>{t('下载进度')} · {mb(downloaded)} / {mb(total)} MB</span><strong>{percent(downloaded, total)}%</strong></div>
              <progress aria-label={t('下载进度')} value={downloaded} max={total}
                aria-valuetext={`${percent(downloaded, total)}% · ${mb(downloaded)} / ${mb(total)} MB`}/>
            </div>
            <button disabled={cancelling} onClick={cancel}>{t('取消下载')}</button>
          </> : <>
            {step > 1 && <button disabled={busy} onClick={back}>{t('返回')}</button>}
            {step === 2 && <button className="recheck" disabled={busy || vaultBlocked} onClick={inspect}><Icon name="retry" size={14}/>{t('重新检测')}</button>}
            <button className="filled" disabled={nextDisabled} onClick={next}>{t(step === 4 ? '完成配置' : step === 2 && plan && !ready ? '下载安装' : '下一步')}</button>
          </>}
        </footer>}
      </section>
    </div>
  </dialog>;
}
