import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Dropdown } from '../shell/Dropdown';
import type { Provider } from './preferences';
import { details, newModel, type CatalogAction, type ModelRow, type ModelSettings } from './modelSettings';

export type Editor = { kind: 'save'; model: ModelRow } | { kind: 'create' } | { kind: 'remove'; modelId: string } | { kind: 'deleteProvider' };

export function ModelEditor({ row, editor, save, close, busy, error, contextLength }: {
  contextLength: number;
  row: Provider; editor: Editor; save: (action: CatalogAction) => void; close: () => void; busy: boolean; error?: Label;
}) {
  const t = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  const original = editor.kind === 'save' ? editor.model : newModel('', contextLength);
  const [enabled, enable] = useState(original.enabled);
  const [settings, set] = useState(original.settings);
  const [invalid, setInvalid] = useState<Label>();
  const native = row.protocol === 'anthropic';
  const explicit = !native && settings.explicitCache;
  const deleting = editor.kind === 'deleteProvider' || editor.kind === 'remove';
  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    el.querySelector<HTMLElement>('input:not(:disabled), button:not(:disabled)')?.focus();
    return () => el.close();
  }, []);
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    if (editor.kind === 'remove' || editor.kind === 'deleteProvider') { save(editor); return; }
    const data = new FormData(event.currentTarget);
    const modelId = original.modelId || String(data.get('modelId') ?? '').trim();
    const displayName = String(data.get('displayName') ?? '').trim();
    const contextLength = Number(data.get('contextLength'));
    const maxTokens = Number(data.get('maxTokens'));
    if (!modelId || [modelId, displayName].some(s => new TextEncoder().encode(s).length > 512 || /\p{Cc}/u.test(s))) {
      setInvalid('配置无效，请检查名称、服务地址和模型 ID。'); return;
    }
    if (editor.kind === 'create' && details(row).some(m => m.modelId === modelId)) { setInvalid('已添加此模型，请勿重复添加。'); return; }
    if (maxTokens > contextLength) { setInvalid('最大输出不能超过上下文长度。'); return; }
    save({ kind: editor.kind, modelId, enabled, settings: { ...settings, displayName, contextLength, maxTokens,
      // Disabled fields are not part of the form data. Keep what was saved instead of writing zeros.
      ...(native ? {} : { temperature: Number(data.get('temperature')), topP: Number(data.get('topP')) }) } });
  }
  const number = (name: 'temperature' | 'topP' | 'contextLength' | 'maxTokens', label: string, max = 4294967295) =>
    <label>{label}<input type="number" name={name} required min={name === 'contextLength' ? 1 : 0} max={max}
      step={max <= 2 ? 'any' : 1} defaultValue={settings[name]}
      disabled={busy || (native && max <= 2)} /></label>;
  return <dialog className="panel-dialog model-editor" ref={dialog} aria-labelledby="model-title"
    onKeyDown={e => e.stopPropagation()} onCancel={e => { e.preventDefault(); e.stopPropagation(); if (!busy) close(); }}>
    <form className="provider-form" onSubmit={submit} onInput={() => setInvalid(undefined)} autoComplete="off" aria-busy={busy}>
      <h2 id="model-title">{t(deleting ? '确认删除' : editor.kind === 'create' ? '添加模型' : '编辑模型')}</h2>
      {deleting ? <div className="model-confirm"><strong>{editor.kind === 'remove' ? editor.modelId : row.name}</strong><p>{t('删除后，使用此配置的工作区需要重新选择模型。')}</p></div> : <>
        <div className="model-fields">
          <label>{t('模型 ID')}<input name="modelId" spellCheck={false} required disabled={busy || editor.kind === 'save'} defaultValue={original.modelId} title={original.modelId} /></label>
          <label>{t('显示名称')}<input name="displayName" maxLength={512} defaultValue={settings.displayName || original.modelId} disabled={busy} /></label>
          {number('contextLength', t('上下文长度'))}{number('maxTokens', t('最大输出 Tokens'))}
          {number('temperature', t('温度'), 2)}{number('topP', t('核采样（Top P）'), 1)}
        </div>
        <div><Dropdown<ModelSettings['samplingMode']> name="samplingMode" label={t('采样模式')} value={native ? 'none' : settings.samplingMode}
          options={[{ value: 'both', label: t('温度和 Top P') }, { value: 'temperature', label: t('仅温度') },
            { value: 'top_p', label: t('仅 Top P') }, { value: 'none', label: t('不传采样参数') }]}
          disabled={busy || native} onChange={samplingMode => set({ ...settings, samplingMode })} />
          {native && <p className="settings-note">{t('Anthropic 协议不发送温度和 Top P。')}</p>}</div>
        <label className="model-check-line"><input type="checkbox" name="enabled" disabled={busy} checked={enabled} onChange={e => enable(e.target.checked)} />{t('启用模型')}</label>
        <Dropdown<ModelSettings['cacheMode']> name="cacheMode" label={t('提示缓存模式')} value={settings.cacheMode} disabled={busy || explicit}
          options={[{ value: 'auto', label: t(native ? '自动（保留原生缓存断点）' : '自动（丢弃缓存断点）') },
            { value: 'passthrough', label: t('透传（需上游支持 cache_control）') }, { value: 'off', label: t('关闭（不发送缓存参数）') }]}
          onChange={cacheMode => set({ ...settings, cacheMode })} />
        <div><label className="model-check-line"><input type="checkbox" name="explicitCache" checked={explicit} disabled={busy || native}
          onChange={e => set({ ...settings, explicitCache: e.target.checked })} />{t('显式缓存')}</label>
          <p className="settings-note">{t(native ? 'Anthropic 使用原生缓存，不支持此选项。' : explicit ? '显式缓存优先，暂不使用上方模式。' : '使用稳定的会话 ID 作为缓存键，需 OpenAI Chat 或 Responses 网关支持。')}</p></div>
        <Dropdown<ModelSettings['reasoningMode']> name="reasoningMode" label={t('思考模式')} value={settings.reasoningMode} disabled={busy || native}
          options={[{ value: 'passthrough', label: t('透传（读回上游思考内容）') }, { value: 'off', label: t('关闭（不转换思考内容）') }]}
          onChange={reasoningMode => set({ ...settings, reasoningMode })} />
      </>}
      {(invalid || error) && <p role="alert">{t((invalid || error)!)}</p>}
      <div className="settings-actions"><button type="button" disabled={busy} onClick={close}>{t('取消')}</button>
        <button type="submit" className={deleting ? 'catalog-danger' : 'filled'} disabled={busy}>{t(deleting ? '确认删除' : '保存')}</button></div>
    </form>
  </dialog>;
}
