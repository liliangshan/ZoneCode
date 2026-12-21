import { invoke, isTauri } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';
import { storageError } from '../bridge/storage';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon } from '../shell/Icon';
import { details } from './modelSettings';
import type { Provider } from './preferences';
import './providerModels.css';

const failed = '无法拉取模型，请检查服务地址或手动添加。';
const cancelled = '已取消拉取。';
const validId = (value: unknown): value is string => typeof value === 'string' && !!value.trim() &&
  new TextEncoder().encode(value).length <= 512 && !/\p{Cc}/u.test(value);

/** The draft owns selection, not the remote results. Never retain a key in state or in a receipt. */
export function useModelDraft(original?: Provider) {
  const [selected, select] = useState<string[]>(() => original ? details(original).map(m => m.modelId) : []);
  const [manual, setManual] = useState('');
  const [query, setQuery] = useState('');
  const [options, setOptions] = useState<string[]>();
  const [error, setError] = useState<Label>();
  const [busy, setBusy] = useState(false);
  const active = useRef<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const url = useRef<HTMLInputElement>(null);
  const key = useRef<HTMLInputElement>(null);

  function abort() {
    const requestId = active.current;
    active.current = null;
    if (requestId) void invoke('cancel_provider_test', { requestId }).catch(() => {});
  }
  useEffect(() => abort, []);
  function invalidate() {
    abort(); setBusy(false); setOptions(undefined); setQuery(''); setError(undefined);
  }
  function requireKey() {
    if (!original?.needsKey || key.current?.value) return true;
    setError('请重新填写并保存密钥。'); key.current?.focus(); return false;
  }
  async function fetchList(protocol: Provider['protocol']) {
    if (active.current || !isTauri()) return;
    const baseUrl = url.current?.value.trim();
    if (!baseUrl) { setError('请先填写服务地址。'); url.current?.focus(); return; }
    if (!url.current?.reportValidity()) return;
    const apiKey = key.current?.value;
    if (!requireKey()) return;
    const saved = original?.hasKey && !apiKey ? { providerId: original.id, revision: original.revision } : undefined;
    const requestId = crypto.randomUUID();
    active.current = requestId;
    setBusy(true); setError(undefined); setOptions(undefined); setQuery('');
    try {
      const reply = await invoke<unknown>('fetch_provider_models', {
        requestId, source: { protocol, baseUrl, ...(saved ? { saved } : {}) }, ...(apiKey ? { apiKey } : {}),
      });
      if (active.current !== requestId) return;
      if (!Array.isArray(reply) || reply.length > 4096 || !reply.every(validId)) throw failed;
      setOptions([...new Set(reply.map(id => id.trim()))]); setQuery('');
    } catch (reason) {
      if (active.current === requestId) setError(storageError(reason, failed));
    } finally {
      if (active.current === requestId) { active.current = null; setBusy(false); }
    }
  }
  function cancel() { abort(); setBusy(false); setError(cancelled); }
  function update(next: string[]) { select(next); setError(undefined); }
  function type(text: string) { setManual(text); setError(undefined); }
  // A final ID typed immediately before Save should not be silently dropped.
  function commitInput(): string[] | undefined {
    const id = manual.trim();
    setError(undefined);
    if (!id) return selected;
    input.current?.focus();
    if (!validId(id)) { setError('配置无效，请检查名称、服务地址和模型 ID。'); return; }
    if (selected.includes(id)) { setError('已添加此模型，请勿重复添加。'); return; }
    const next = [...selected, id];
    update(next); setManual('');
    return next;
  }
  return { selected, update, manual, type, commitInput, query, setQuery, options, busy, error,
    input, url, key, invalidate, requireKey, fetchList, cancel };
}

export function ProviderModels({ draft, protocol, disabled }: {
  draft: ReturnType<typeof useModelDraft>; protocol: Provider['protocol']; disabled: boolean;
}) {
  const t = useText();
  const { selected, update, manual, query, options, busy, error } = draft;
  const chosen = new Set(selected);
  const filter = query.trim().toLowerCase();
  const results = options?.filter(id => id.toLowerCase().includes(filter)) ?? [];
  const all = results.length > 0 && results.every(id => chosen.has(id));
  function toggle(ids: string[], remove: boolean) {
    const next = new Set(selected);
    for (const id of ids) { if (remove) next.delete(id); else next.add(id); }
    update([...next]);
  }
  return <div className="provider-models" role="group" aria-label={t('模型列表')}>
    <div className="models-heading">
      <strong>{t('模型列表')}</strong>
      <span aria-live="polite">{t('已选 {count} 个', {count:selected.length})}</span>
      {isTauri() && <button type="button" className="models-fetch" disabled={disabled}
        onClick={() => busy ? draft.cancel() : void draft.fetchList(protocol)}>
        <Icon name={busy ? 'close' : 'retry'} size={14}/>{t(busy ? '取消拉取' : '自动拉取')}
      </button>}
    </div>
    {selected.length > 0 && <div className="model-chips">{selected.map(id =>
      <span className="model-chip" key={id}><span title={id}>{id}</span>
        <button type="button" disabled={disabled} aria-label={t('移除模型 {model}',{model:id})} onClick={() => toggle([id],true)}>
          <Icon name="close" size={13}/>
        </button>
      </span>)}
    </div>}
    {busy && <progress aria-label={t('自动拉取')}/>}
    {error && error !== '请重新填写并保存密钥。' && <p role={error === cancelled ? 'status' : 'alert'}>{t(error)}</p>}
    {!busy && options && (options.length === 0 ? <p role="status">{t('供应商未返回模型，可手动添加。')}</p> :
      <div className="model-results">
        <div className="model-filter">
          <Icon name="search" size={15}/>
          <input type="search" aria-label={t('搜索模型')} placeholder={t('搜索模型')} spellCheck={false} disabled={disabled}
            value={query} onChange={e=>draft.setQuery(e.target.value)} onKeyDown={e=>{if(e.key==='Enter') e.preventDefault();}}/>
          <button type="button" disabled={disabled || !results.length} onClick={()=>toggle(results,all)}>{t(all ? '取消全选' : '全选结果')}</button>
        </div>
        <div className="model-options" key={filter}>
          {results.length === 0 && <p role="status">{t('没有匹配的模型。')}</p>}
          {results.map(id => <button key={id} type="button" role="checkbox" disabled={disabled}
            aria-checked={chosen.has(id)} onClick={()=>toggle([id],chosen.has(id))}>
            <span className="model-check">{chosen.has(id) && <Icon name="check" size={13}/>}</span><span>{id}</span>
          </button>)}
        </div>
      </div>)}
    <div className="model-manual settings-actions">
      <input name="modelId" ref={draft.input} aria-label={t('模型 ID')} placeholder={t('输入模型 ID')} disabled={disabled}
        spellCheck={false} autoCapitalize="none" value={manual} onChange={e=>draft.type(e.target.value)}
        onKeyDown={e => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) { e.preventDefault(); draft.commitInput(); } }}/>
      <button type="button" disabled={disabled || !manual.trim()} onClick={draft.commitInput}><Icon name="plus" size={14}/>{t('手动添加')}</button>
    </div>
  </div>;
}
