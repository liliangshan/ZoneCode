import { invoke, isTauri } from '@tauri-apps/api/core';
import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { DisplayLanguage, useText } from '../i18n/context';
import { changeCatalog, details, modelLabel, type CatalogAction } from './modelSettings';
import { ModelEditor, type Editor } from './ModelEditor';
import type { Label } from '../i18n';
import { storageError } from '../bridge/storage';
import type { Provider, ProviderProps } from './preferences';
import { Dropdown } from '../shell/Dropdown';
import { Icon } from '../shell/Icon';
import './providerDetails.css';

type Usage = { input: number | null; output: number | null };
const failure = '连接测试失败。请检查服务地址、协议和模型后重试。';

/** A saved provider is the sole source of the test destination. A test never reads an unsaved form. */
export function ProviderDetails({ row, providers, deleted, edit, toggle, publish, contextLength }: {
  contextLength: number;
  row: Provider; providers: readonly Provider[]; deleted: () => void; edit: () => void; toggle: () => Promise<void>; publish: ProviderProps['imported'];
}) {
  const t = useText();
  const language = useContext(DisplayLanguage);
  const [expanded, expand] = useState(true);
  const [editor, setEditor] = useState<Editor>();
  const [added, setAdded] = useState<number>();
  const [query, filter] = useState('');
  const all = details(row);
  const collator = new Intl.Collator(language, { numeric: true, sensitivity: 'base' });
  const list = all.filter(m => all.length <= 8 || `${m.modelId} ${m.settings.displayName}`.toLowerCase().includes(query.trim().toLowerCase()))
    .sort((a, b) => collator.compare(a.modelId, b.modelId));
  const [model, setModel] = useState(row.defaultModel ?? row.models[0] ?? '');
  const [busy, setBusy] = useState<'save' | 'test' | 'fetch' | null>(null);
  const [error, setError] = useState<Label>();
  const [testError, setTestError] = useState<Label>();
  const [usage, setUsage] = useState<Usage>();
  const [cancelled, setCancelled] = useState(false);
  const active = useRef<string | null>(null);
  const testButton = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef<HTMLButtonElement | null>(null);
  const addModel = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (busy || editor || !restoreFocus.current) return;
    const button = restoreFocus.current;
    restoreFocus.current = null;
    // Saving disables the opener before dialog.close(); removing a model also removes its row.
    const target = button.isConnected ? button : addModel.current;
    // WebKit can leave focus on the containing dialog instead of the body.
    const focused = document.activeElement;
    if (focused === document.body || focused === target?.closest('dialog')) target?.focus({ preventScroll: true });
  }, [busy, editor]);
  const lastBusy = useRef(busy);
  /** Keep Escape and keyboard retry inside this detail when test and cancel controls swap. */
  useLayoutEffect(() => {
    if (busy === 'test' || lastBusy.current === 'test') testButton.current?.focus({ preventScroll: true });
    lastBusy.current = busy;
  }, [busy]);
  const enabled = row.enabled !== false;
  const native = isTauri() && !!row.revision;
  useEffect(() => () => {
    const requestId = active.current;
    active.current = null;
    if (requestId) void invoke('cancel_provider_test', { requestId }).catch(() => {});
  }, []);

  /** A new model needs its own receipt. Never carry the prior model's success to the next choice. */
  function changeModel(next: string) {
    setModel(next); setUsage(undefined); setCancelled(false); setError(undefined); setTestError(undefined);
  }
  /** Enabling a provider never chooses a model or sends a test request. */
  async function toggleProvider() {
    if (busy) return;
    setBusy('save'); setError(undefined);
    try { await toggle(); }
    catch (reason) { setError(storageError(reason, '供应商保存失败。输入已保留，请检查模型配置和写入权限。')); }
    finally { setBusy(null); }
  }
  /** Only an explicit click can generate a request; disregard late callbacks after navigation. */
  async function check() {
    if (!native || !enabled || !model || !row.baseUrl || busy || active.current) return;
    const requestId = crypto.randomUUID();
    active.current = requestId;
    setBusy('test'); changeModel(model);
    try {
      const result = await invoke<Usage>('test_provider', { providerId: row.id, model, revision: row.revision, requestId });
      if (active.current !== requestId) return;
      if (!result || ![result.input, result.output].every(v => v === null || (Number.isSafeInteger(v) && v >= 0))) throw new Error('Invalid test receipt');
      setUsage(result);
    } catch (reason) {
      if (active.current !== requestId) return;
      const label = storageError(reason, failure);
      if (label === '已取消测试。') setCancelled(true);
      else setTestError(label === '认证失败，请检查密钥和模型权限。' || label === '供应商配置已变化，请重新加载后重试。'
        || label === '请检查已保存的服务地址和模型。' || label === '已有连接测试正在进行。' ? label : failure);
    } finally {
      if (active.current === requestId) { active.current = null; setBusy(null); setError(undefined); }
    }
  }
  /** Wait for the original request's terminal response; a cancellation click is not proof of cancellation. */
  async function cancel() {
    const requestId = active.current;
    if (!requestId) return;
    if (busy === 'fetch') {
      active.current = null;
      setBusy(null);
      void invoke('cancel_provider_test', { requestId }).catch(() => {});
      return;
    }
    try { await invoke('cancel_provider_test', { requestId }); }
    catch { if (active.current === requestId) setError(failure); }
  }
  function rememberLauncher(trigger: HTMLButtonElement) {
    // WebKit may not focus a clicked button before showModal() or a busy save.
    trigger.focus({ preventScroll: true });
    restoreFocus.current = trigger;
  }
  function openEditor(value?: Editor, trigger?: HTMLButtonElement) {
    if (trigger) rememberLauncher(trigger);
    setError(undefined); setAdded(undefined); setEditor(value);
  }
  async function commit(action: CatalogAction) {
    if (busy && busy !== 'fetch') return;
    setBusy('save'); setError(undefined);
    try {
      const rows = await changeCatalog(providers, row, action, contextLength);
      const next = rows.find(p => p.id === row.id);
      publish(rows);
      if (!next) { deleted(); return; }
      changeModel(next.models.includes(model) ? model : next.defaultModel ?? next.models[0] ?? '');
      if (action.kind === 'add' || action.kind === 'create') { expand(true); filter(''); }
      setAdded(action.kind === 'add' ? action.modelIds.length : undefined);
      setEditor(undefined);
    } catch (reason) { setError(storageError(reason, '供应商保存失败。输入已保留，请检查模型配置和写入权限。')); }
    finally { setBusy(null); }
  }
  async function fetchModels() {
    if (row.needsKey || busy || !native || !row.baseUrl) return;
    const requestId = crypto.randomUUID();
    active.current = requestId;
    setBusy('fetch'); setAdded(undefined); setError(undefined);
    try {
      const ids = await invoke<string[]>('fetch_provider_models', { requestId, source: {
        protocol: row.protocol, baseUrl: row.baseUrl, ...(row.hasKey ? { saved: { providerId: row.id, revision: row.revision } } : {}),
      } });
      if (active.current !== requestId) return;
      if (!Array.isArray(ids) || ids.length > 4096 || ids.some(id => typeof id !== 'string' || !id.trim())) throw new Error();
      const current = new Set(all.map(m => m.modelId));
      const modelIds = [...new Set(ids.map(id => id.trim()))].filter(id => !current.has(id));
      if (modelIds.length) await commit({ kind: 'add', modelIds });
      else setAdded(0);
    } catch (reason) {
      if (active.current === requestId) setError(storageError(reason, '无法拉取模型，请检查服务地址或手动添加。'));
    } finally {
      if (active.current === requestId) { active.current = null; setBusy(null); }
    }
  }
  return <div className="provider-details">
    <section className="settings-card catalog-card">
      <div className="catalog-head">
        <div className="catalog-identity"><div><strong>{row.name}</strong>
          <button type="button" role="switch" disabled={!!busy} className="settings-switch" aria-checked={enabled} aria-label={t('启用供应商')}
            title={t(enabled ? '停用' : '启用')} onClick={event => { rememberLauncher(event.currentTarget); changeModel(model); void toggleProvider(); }} /></div>
          <p>{row.baseUrl && `${row.baseUrl} · `}{row.protocol}{native && ` · ${t(row.needsKey ? '请重新填写并保存密钥。' : row.hasKey ? '已保存密钥' : '未保存密钥')}`}</p>
        </div>
        <div className="settings-actions">
          <button className="edit-provider" disabled={!!busy} onClick={edit} aria-label={t('编辑供应商')}>{t('编辑')}</button>
          <button aria-expanded={expanded} onClick={event => {
            // WebKit doesn't focus a clicked button; keep Escape inside the detail pane.
            event.currentTarget.focus({ preventScroll: true });
            expand(!expanded);
          }}>{t(expanded ? '隐藏模型' : '查看模型')}</button>
          {native && row.baseUrl && <button disabled={row.needsKey || (!!busy && busy !== 'fetch')} onClick={() => busy === 'fetch' ? cancel() : fetchModels()}>{t(busy === 'fetch' ? '取消拉取' : '拉取模型')}</button>}
          <button disabled={!!busy} className="catalog-danger" onClick={e => openEditor({ kind: 'deleteProvider' }, e.currentTarget)}>{t('删除')}</button>
        </div>
      </div>
      {added !== undefined && <p role="status">{added ? t('已添加 {count} 个模型。', { count: added }) : t('未发现新模型。')}</p>}
      {!editor && error && <p role="alert">{t(error)}</p>}
      {expanded && <>
        {all.length > 8 && <div className="search"><Icon name="search" size={14} /><input type="search" aria-label={t('搜索模型')} placeholder={t('搜索模型')} value={query} onChange={e => filter(e.target.value)} /></div>}
        <table className="catalog-table" aria-label={t('模型列表')}>
          <thead><tr><th>{t('模型 ID')}</th><th>{t('启用模型')}</th><th>{t('操作')}</th></tr></thead>
          <tbody>{list.map(m => <tr key={m.modelId} data-model-id={m.modelId}>
            <td>{m.modelId}{m.settings.displayName && m.settings.displayName !== m.modelId && <small>{m.settings.displayName}</small>}</td>
            <td><button type="button" className="settings-switch" disabled={!!busy} role="switch" aria-checked={m.enabled}
              aria-label={`${t('启用模型')} ${m.modelId}`} onClick={e => {
                rememberLauncher(e.currentTarget);
                void commit({ kind: 'toggle', modelId: m.modelId, enabled: !m.enabled });
              }} /></td>
            <td><div className="settings-actions"><button disabled={!!busy} onClick={e => openEditor({ kind: 'save', model: m }, e.currentTarget)}>{t('编辑')}</button>
              <button disabled={!!busy} className="catalog-danger" onClick={e => openEditor({ kind: 'remove', modelId: m.modelId }, e.currentTarget)}>{t('删除')}</button></div></td>
          </tr>)}</tbody>
        </table>
        {!list.length && <p className="catalog-empty">{t('没有匹配的模型。')}</p>}
        <div className="catalog-footer settings-actions"><button ref={addModel} disabled={!!busy} onClick={e => openEditor({ kind: 'create' }, e.currentTarget)}><Icon name="plus" size={14}/>{t('添加模型')}</button></div>
      </>}
    </section>
    {editor && <ModelEditor row={row} contextLength={contextLength} editor={editor} close={() => openEditor()} busy={!!busy} save={commit} error={error} />}
    <section className="settings-card connection-test">
      <div className="preference-row"><div>{testError ? <strong role="alert">{t(testError)}</strong> :
        <strong role="status">{busy === 'test' ? t('正在测试…') : usage ? t('连接测试通过') : cancelled ? t('已取消测试。') : t('未测试连接')}</strong>}
        {usage && usage.input !== null && usage.output !== null && <p>{t('输入 {input} · 输出 {output} 词元', { input: usage.input, output: usage.output })}</p>}
        <p>{t(!native ? '配置仅在当前窗口保留。' : !enabled ? '已停用' : !model || !row.baseUrl ? '请检查已保存的服务地址和模型。' : '测试会向所选模型发送一条简短请求，可能产生费用。')}</p>
      </div>
      {native && <div className="settings-actions">
        {enabled && row.baseUrl && row.models.length > 1 && <Dropdown name="testModel" label={t('测试模型')} hideLabel
          disabled={row.needsKey || !!busy} value={model} onChange={changeModel}
          options={row.models.map(value => ({ value, label: modelLabel(row, value) }))} />}
        <button ref={testButton} disabled={row.needsKey || !enabled || !model || !row.baseUrl || (!!busy && busy !== 'test')}
          onClick={busy === 'test' ? cancel : check}>{t(busy === 'test' ? '取消测试' : '测试连接')}</button>
      </div>}
      </div>
    </section>
  </div>;
}
