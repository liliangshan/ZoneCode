import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import type { Provider, ProviderProps } from './preferences';
import { checkedCatalog, details, loadCatalog, previewProvider, type CatalogView } from './modelSettings';

type Group = 'normal' | 'compaction';
type PreviewRow = { provider: string; model: string; length: number; maxTokens: number; disabled: boolean;
  uses: { project: string; area: 'main' | 'parallel'; compaction: boolean }[] };
type Preview = { rows: PreviewRow[]; token: string; retired: number };
const titles = { normal: '普通模型默认上下文长度', compaction: '压缩模型默认上下文长度' } as const;
const invalid = '请输入 1 到 4294967295 之间的整数。';
const stale = '供应商配置已变化，请重新加载后重试。';
type Props = Pick<ProviderProps, 'contextDefault' | 'imported'> & { providers: readonly Provider[] };

/** Same editor before adding a first provider and in the full settings center. */
export function ContextDefault({ contextDefault, providers, imported }: Props) {
  const t = useText();
  const launch = useRef<HTMLButtonElement | null>(null);
  const [open, setOpen] = useState<Group>();
  const [notice, setNotice] = useState<Label>();
  return <section className="settings-card context-default">
    {(['compaction', 'normal'] as const).map(group => <div className="preference-row" key={group} data-group={group}>
      <div><strong>{t(titles[group])}</strong><p>{group === 'normal' ? contextDefault.length : contextDefault.compaction} tokens</p></div>
      <div className="settings-actions"><button type="button" aria-haspopup="dialog" aria-label={t(group === 'normal' ? '修改默认上下文' : '修改压缩模型默认上下文')}
        onClick={e => { launch.current = e.currentTarget; setNotice(undefined); setOpen(group); }}>{t('编辑')}</button></div>
    </div>)}
    {notice && <p role="status">{t(notice)}</p>}
    {open && <ContextEditor group={open} providers={providers} contextDefault={contextDefault} imported={imported}
      close={message => { setNotice(message); setOpen(undefined); launch.current?.focus(); }} />}
  </section>;
}

function ContextEditor({ group, contextDefault, providers, imported, close }: Props & { group: Group; close: (message?: Label) => void }) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const initial = group === 'normal' ? contextDefault.length : contextDefault.compaction;
  const [text, setText] = useState(String(initial));
  const [preview, setPreview] = useState<Preview>();
  const [attempt, retry] = useState(0);
  const [revision, setRevision] = useState(contextDefault.revision);
  const [sync, setSync] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Label>();
  const models = preview?.rows ?? [];
  const length = Number(text);
  const valid = /^\d+$/.test(text) && length > 0 && length <= 4294967295;
  const reduced = models.filter(m => m.maxTokens > length).length;
  useLayoutEffect(() => {
    let live = true;
    if (isTauri() && revision !== contextDefault.revision) { setError(stale); return; }
    async function read() {
      if (!isTauri()) return { token: '', retired: 0, rows: group === 'compaction' ? [] : providers.flatMap(p => details(p).map(m => ({
        provider: p.name, model: m.modelId, length: m.settings.contextLength, maxTokens: m.settings.maxTokens, disabled: !m.enabled || p.enabled === false, uses: [],
      }))) };
      if (!revision) return { token: '', rows: [], retired: 0 };
      const result = await invoke<Preview>('preview_context', { revision, group });
      if (!result?.token || !Array.isArray(result.rows)) throw stale;
      return result;
    }
    void read().then(result => { if (live) setPreview(result); }, () => { if (live) setError(stale); });
    return () => { live = false; };
  }, [revision, contextDefault.revision, group, providers, attempt]);
  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    el.querySelector('input')?.focus();
    return () => el.close();
  }, []);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy || !valid || error === stale || (sync ? !preview || !models.length : length === initial)) return;
    setBusy(true); setError(undefined);
    try {
      let next: CatalogView;
      if (isTauri()) {
        let expected = revision;
        if (!expected) {
          const fresh = await loadCatalog();
          if (!fresh.revision || fresh.providers.length || fresh.defaultContextLength !== contextDefault.length ||
            (fresh.defaultCompactionContextLength ?? 1_000_000) !== contextDefault.compaction) throw stale;
          expected = fresh.revision;
        }
        if (sync && !preview?.token) throw stale;
        next = checkedCatalog(await invoke<CatalogView>('set_default_context', {
          revision: expected, group, contextLength: length, syncExisting: sync, preview: sync ? preview?.token : null,
        }));
        if (!next.revision || next.revision === expected || (group === 'normal' ? next.defaultContextLength : next.defaultCompactionContextLength) !== length) throw stale;
      } else {
        const rows = providers.map(p => previewProvider(p, details(p).map(m => !sync || !models.some(row => row.provider === p.name && row.model === m.modelId) ? m : {
          ...m, settings: { ...m.settings, contextLength: length, maxTokens: Math.min(length, m.settings.maxTokens) },
        })));
        next = { providers: rows, defaultContextLength: group === 'normal' ? length : contextDefault.length,
          defaultCompactionContextLength: group === 'compaction' ? length : contextDefault.compaction };
      }
      imported(next);
      close(sync ? '已同步本组全部模型的上下文长度。' : '已保存，已有模型保持不变。');
    } catch (reason) {
      setError(reason === stale ? stale : '保存失败，请重试。');
    } finally { setBusy(false); }
  }

  async function reload() {
    setBusy(true);
    try {
      const fresh = await loadCatalog();
      imported(fresh); setRevision(fresh.revision); setPreview(undefined); retry(v => v + 1);
      setText(String(group === 'normal' ? fresh.defaultContextLength : fresh.defaultCompactionContextLength ?? 1_000_000)); setSync(false); setError(undefined);
    } catch { setError(stale); }
    finally { setBusy(false); }
  }

  return <dialog className="panel-dialog model-editor context-editor" ref={dialog} aria-labelledby="context-title"
    onKeyDown={e => e.stopPropagation()} onCancel={e => { e.preventDefault(); e.stopPropagation(); if (!busy) close(); }}>
    <form className="provider-form" noValidate autoComplete="off" aria-busy={busy} onSubmit={submit}>
      <h2 id="context-title">{t(titles[group])}</h2>
      <p>{t('仅统计已打开项目明确指定的压缩模型，其他模型归入普通组。')}</p>
      <label>{t('上下文长度')} (tokens)
        <input type="number" min={1} max={4294967295} step={1} required name="defaultContextLength" value={text}
          disabled={busy} aria-invalid={!valid} onChange={e => { setText(e.target.value); if (error !== stale) setError(undefined); }} />
      </label>
      {!valid && <p role="alert">{t(invalid)}</p>}
      <fieldset disabled={busy}>
        <legend>{t('应用范围')}</legend>
        <label className="model-check-line"><input type="radio" name="contextScope" value="new" checked={!sync} onChange={() => setSync(false)} />{t('仅保存本组默认值')}</label>
        <label className="model-check-line"><input type="radio" name="contextScope" value="all" disabled={!models.length} checked={sync} onChange={() => setSync(true)} />{t('同步本组已有模型（{count} 个）', {count: models.length})}</label>
      </fieldset>
      {!preview && !error && <p role="status">{t('正在统计模型…')}</p>}
      {!!preview?.retired && <p>{t('已忽略 {count} 个失效的压缩模型。',{count:preview.retired})}</p>}
      {sync && valid && <div className="model-confirm" role="status">
        <p>{t('变更 {changed} 个 · 已停用 {disabled} 个 · 覆盖自定义长度 {custom} 个', { changed: models.filter(m => m.length !== length).length,
          disabled: models.filter(m => m.disabled).length, custom: models.filter(m => m.length !== initial && m.length !== length).length })}</p>
        {reduced > 0 && <p>{t('有 {count} 个模型的最大输出超过新长度，将一并调低至 {length}。', {count: reduced, length})}</p>}
        <details><summary>{t('查看影响范围')}</summary>{models.map((m,i) => <div className="context-impact" key={i}>
          <strong>{m.provider} / {m.model} {m.disabled && `· ${t('已停用')}`}</strong>
          <span>{m.length} → {length}</span>
          {m.uses.map((u,j) => <small key={j}>{u.project} / {t(u.area === 'main' ? '主工作区' : '并行任务区')}{u.compaction && ` · ${t('压缩模型')}`}</small>)}
        </div>)}</details>
      </div>}
      {error && <p role="alert">{t(error)}</p>}
      <div className="settings-actions">
        <button type="button" disabled={busy} onClick={() => close()}>{t('取消')}</button>
        {error === stale ? <button type="button" disabled={busy} onClick={() => void reload()}>{t('重新加载')}</button> :
          <button type="submit" className="filled" disabled={busy || !valid || (sync ? !preview || !models.length : length === initial)}>{t(busy ? '正在保存…' : sync ? '保存并同步' : '保存')}</button>}
      </div>
    </form>
  </dialog>;
}
