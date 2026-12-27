import { useText } from '../i18n/context';
import { isTauri } from '@tauri-apps/api/core';
import { storageError } from '../bridge/storage';
import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { ContextDefault } from './ContextDefault';
import { details } from './modelSettings';
import { VaultNotice } from './VaultNotice';
import { ProviderDetails } from './ProviderDetails';
import { ProviderModels, useModelDraft } from './ProviderModels';
import { Dropdown } from '../shell/Dropdown';
import { Icon } from '../shell/Icon';
import { protocols, type Provider, type ProviderProps } from './preferences';

/** Edit a fixed catalog revision. The optional key is never prefilled, put in React state or added to a row. */
function ProviderForm({ original, save, cancel }: {
  original?: Provider; save: ProviderProps['addProvider']; cancel: () => void;
}) {
  const t = useText();
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [protocol, setProtocol] = useState<Provider['protocol']>(original?.protocol ?? protocols[0]);
  const draft = useModelDraft(original);
  const submitButton = useRef<HTMLButtonElement>(null);
  const submissionId = useRef<string | null>(original?.id ?? null);
  const restoreAfterFailure = useRef(false);
  /** Re-enable keyboard navigation in the nested form after the busy button lost focus. */
  useLayoutEffect(() => {
    if (saving || !restoreAfterFailure.current) return;
    restoreAfterFailure.current = false;
    submitButton.current?.focus({ preventScroll: true });
    submitButton.current?.form?.scrollIntoView({ block: 'end', inline: 'nearest' });
  }, [saving, error]);
  /** Validate local metadata and reuse this form's provider ID if a disk receipt was lost. */
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving || draft.busy) return;
    const data = new FormData(event.currentTarget);
    const name = String(data.get('name') ?? '').trim();
    const baseUrl = String(data.get('baseUrl') ?? '').trim();
    const key = String(data.get('apiKey') ?? '');
    if (!name || !protocol) { setError(t('请填写供应商名称并选择协议。')); return; }
    if (!draft.requireKey()) { setError(''); return; }
    if (key && !baseUrl) { setError(t('配置无效，请检查名称、服务地址和模型 ID。')); return; }
    const models = draft.commitInput();
    if (!models) { setError(''); return; }
    submissionId.current ??= crypto.randomUUID();
    setSaving(true);
    setError('');
    try {
      await save({ ...original, id: submissionId.current, name, protocol, models, baseUrl: baseUrl || null }, key || undefined, !!original);
    } catch (reason) {
      restoreAfterFailure.current = true;
      setError(t(storageError(reason, '供应商保存失败。输入已保留，请检查模型配置和写入权限。')));
      setSaving(false);
    }
  }
  return <form className="settings-card provider-form" onSubmit={submit} aria-busy={saving} autoComplete="off"
    onInput={() => setError('')} onClick={e => { if ((e.target as Element).closest('.provider-models button')) setError(''); }}>
    <label>{t('供应商名称')}<input name="name" required autoFocus defaultValue={original?.name} autoComplete="off" disabled={saving} /></label>
    <Dropdown<Provider['protocol']> name="protocol" label={t('协议')} value={protocol} disabled={saving}
      options={protocols.map(value => ({ value, label: value }))} onChange={value => { draft.invalidate(); setProtocol(value); }} />
    {isTauri() && <>
      <label>{t('服务地址')}<input name="baseUrl" ref={draft.url} onChange={draft.invalidate} type="url" maxLength={2048} placeholder="https://api.example.org/v1" defaultValue={original?.baseUrl ?? ''} disabled={saving} spellCheck={false} autoCapitalize="none" /></label>
      <label>{t(original?.needsKey ? 'API 密钥' : 'API 密钥（可选）')}<input name="apiKey" ref={draft.key} onChange={draft.invalidate} type="password" autoComplete="off" maxLength={8192} disabled={saving}
        placeholder={original?.needsKey ? t('请重新填写并保存密钥。') : original?.hasKey ? t('已保存，留空不变') : undefined} spellCheck={false} autoCapitalize="none" /></label>
      {draft.error === '请重新填写并保存密钥。' && <p role="alert">{t(draft.error)}</p>}
    </>}
    <ProviderModels draft={draft} protocol={protocol} disabled={saving} />
    <p>{t(isTauri() ? '保存不发起请求。密钥在本机加密保存。' : '仅在当前窗口保留名称、协议和模型列表。不需要密钥，不会发起连接。')}</p>
    {error && <p role="alert">{error}</p>}
    <div className="settings-actions"><button type="button" disabled={saving} onClick={cancel}>{t('取消')}</button><button ref={submitButton} className="filled" type="submit" disabled={saving || draft.busy}>{t('保存')}</button></div>
  </form>;
}

type View = 'add' | { detail: string } | { edit: Provider };

/** Resolve details from live rows but keep edit revisions fixed. Escape returns to the originating control. */
export function Providers({ providers, providerError, addProvider, imported, contextDefault, onEditing }: ProviderProps & { onEditing?: (editing: boolean) => void }) {
  const t = useText();
  const [view, setView] = useState<View | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const restore = useRef<string | null>(null);
  const editing = view && typeof view === 'object' && 'edit' in view ? view.edit : undefined;
  const row = view && typeof view === 'object' && 'detail' in view ? providers?.find(p => p.id === view.detail) : undefined;
  useLayoutEffect(() => { onEditing?.(!!view); }, [view, onEditing]);
  /** Remember which launcher the nested page replaced, even if the list length changes. */
  function open(next: View, key: string) {
    restore.current = key;
    setView(next);
  }
  /** Back never commits a partially entered supplier. */
  function back() {
    if (root.current?.querySelector('.provider-form[aria-busy=true]')) return;
    setView(editing ? { detail: editing.id } : null);
  }
  useLayoutEffect(() => {
    const pane = root.current!;
    pane.parentElement!.scrollTop = 0;
    if (view) {
      (pane.querySelector<HTMLElement>('.provider-form input, .provider-details .edit-provider') ?? pane.querySelector('button'))?.focus();
    } else if (restore.current) {
      const original = pane.querySelector<HTMLButtonElement>(`[data-launch="${restore.current}"]`);
      // Deleting the provider also removed the row that opened its details.
      (original ?? pane.querySelector<HTMLButtonElement>('[data-launch=first], .provider-row'))?.focus();
      restore.current = null;
    }
  }, [view]);
  /** Return to the committed row on creation and to its refreshed detail page after editing. */
  async function save(provider: Provider, key?: string, editing = false) {
    await addProvider(provider, key, editing);
    restore.current = provider.id;
    setView(editing ? { detail: provider.id } : null);
  }
  if (!providers) return <div className="providers" ref={root} aria-busy={!providerError}>
    <h3>{t('模型供应商')}</h3>
    {providerError && <p className="settings-note" role="alert">{t(providerError)}</p>}
  </div>;
  return <div className="providers" ref={root} onKeyDown={event => {
    if (view && event.key === 'Escape' && !event.nativeEvent.isComposing) {
      event.preventDefault(); event.stopPropagation(); back();
    }
  }}>
    <VaultNotice refresh={view} />
    {view ? <>
      <h3 className="provider-heading"><button className="icon-button go-back" aria-label={t(editing ? '返回' : '返回供应商列表')} onClick={back}><Icon name="chevron" /></button>
        {view === 'add' ? t('添加供应商') : editing ? t('编辑供应商') : t('供应商详情')}</h3>
      {view === 'add' || editing ? <ProviderForm original={editing} cancel={back} save={save} /> :
        row && <ProviderDetails key={row.id} row={row} providers={providers} contextLength={contextDefault.length} deleted={() => setView(null)} edit={() => setView({ edit: row })}
          toggle={() => addProvider({ ...row, models: details(row).map(m => m.modelId), enabled: row.enabled === false }, undefined, true)} publish={imported} />}
    </> : <>
      <div className="provider-heading"><h3>{t('模型供应商')}</h3>
        <div className="settings-actions">
          <button data-launch="add" onClick={() => open('add', 'add')}><Icon name="plus" size={15} />{t('添加供应商')}</button>
        </div>
      </div>
      <ContextDefault providers={providers} contextDefault={contextDefault} imported={imported} />
      {providers.length === 0 ? <div className="settings-card provider-empty">
        <Icon name="provider" size={23} /><strong>{t('还没有模型供应商')}</strong>
        <p>{t('添加供应商和模型 ID 后，就可以在聊天工具栏选择模型。')}</p>
        <div className="settings-actions"><button data-launch="first" onClick={() => open('add', 'first')}>{t('添加第一个供应商')}</button></div>
      </div> : <>
        <h4>{t('自定义供应商')}</h4>
        <div className="settings-card provider-list">{providers.map(provider => <button className="provider-row" key={provider.id} data-launch={provider.id}
          data-disabled={provider.enabled === false || undefined} title={provider.name} onClick={() => open({ detail: provider.id }, provider.id)}>
          <span className="provider-letter" aria-hidden="true">{Array.from(provider.name)[0]}</span>
          <span className="provider-label"><span className="truncate">{provider.name}</span><small>{provider.needsKey ? t('待填写密钥') : provider.protocol}</small></span>
          <span className="provider-count">{provider.enabled === false && `${t('已停用')} · `}{t('{count} 个模型', { count: details(provider).length })}</span><Icon name="chevron" size={14} />
        </button>)}</div>
        <p className="settings-note">{t(!isTauri() ? '仅在当前窗口保留。尚未连接模型服务。' : providers[0]?.revision ? '保存不发起请求。密钥在本机加密保存。' : '配置已保存在本机，未测试连接。')}</p>
      </>}
    </>}
  </div>;
}
