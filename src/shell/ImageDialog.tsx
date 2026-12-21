import type { ChatPreview } from '../bridge/chatImages';
import { VaultNotice } from '../settings/VaultNotice';
import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { DisplayLanguage, useText } from '../i18n/context';
import { formats, imageFailure, imageTasks, imageText, previewImage, sameScope, watchImages, type FormatKey, type ImageConfig, type ImageRef, type ImageScope, type ImageTask, type ImageView, type Preview } from '../bridge/images';
import { modelLabel } from '../settings/modelSettings';
import type { Provider } from '../settings/preferences';
import type { ModelKey } from '../bridge/storage';
import { Dropdown } from './Dropdown';
import { Icon } from './Icon';
import '../../packages/chat-ui/legacy/imageGeneration.css';
import './imageDialog.css';

const keys = Object.keys(formats) as FormatKey[];
const emptyRevision = '00000000-0000-0000-0000-000000000000';
type Props = {
  scope: ImageScope; providers: readonly Provider[]; fallback?: ModelKey | null;
  saved: (state: ImageView) => void; close: () => void;
};

/** The password never leaves this input except on an explicit Save with keyAction=replace. */
export function ImageDialog({ scope, providers, fallback, saved, close }: Props) {
  const lang = useContext(DisplayLanguage), t = useText();
  const l = (key: string) => imageText(lang, key);
  const dialog = useRef<HTMLDialogElement>(null), password = useRef<HTMLInputElement>(null);
  const [view, setView] = useState<ImageView>();
  const [config, setConfig] = useState<ImageConfig>();
  const [custom, setCustom] = useState(''), [providerModel, setProviderModel] = useState('');
  const [remove, setRemove] = useState(false), [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState<'load' | 'check' | 'save' | 'generate' | null>('load');
  const [error, setError] = useState(''), [check, setCheck] = useState('unchecked');
  const [tasks, setTasks] = useState<ImageTask[]>(), [taskError, setTaskError] = useState(false);
  const [preview, show] = useState<ImageRef>();
  const [size, setSize] = useState('1024x1024'), [prompt, setPrompt] = useState(''), [format, setFormat] = useState('');
  const [frames, setFrames] = useState('9'), [duration, setDuration] = useState('200');
  const taskBox = useRef<HTMLDetailsElement>(null), feedback = useRef<HTMLParagraphElement>(null);
  const loadId = useRef(0), taskRead = useRef(0), sending = useRef(false);
  const available = providers.filter(p => p.enabled !== false && p.revision && p.baseUrl);
  const provider = available.find(p => p.id === config?.providerId);
  const isProvider = config?.source === 'provider';
  const enabledFormats = keys.filter(k => config?.[k]);
  const missing = isProvider ? provider?.needsKey : config?.authMode === 'bearer' && view?.needsKey;
  const keyLabel = remove ? 'keyPending' : view?.hasApiKey ? 'keySaved' : 'keyEmpty';
  function changed() { setCheck('unchecked'); setError(''); setDirty(true); }
  function patch(values: Partial<ImageConfig>) { changed(); setConfig(c => c && ({ ...c, ...values })); }
  async function refreshTasks() {
    const id = ++taskRead.current;
    try {
      const rows = await imageTasks(scope);
      if (id === taskRead.current) { setTasks(rows); setTaskError(false); }
    } catch { if (id === taskRead.current) setTaskError(true); }
  }
  async function reload() {
    const id = ++loadId.current;
    setBusy('load'); setError(''); setCheck('unchecked'); setRemove(false); setDirty(false); setFormat('');
    if (password.current) password.current.value = '';
    try {
      const next = await invoke<ImageView>('image_config');
      if (id !== loadId.current) return;
      const c = { ...next.config };
      if (next.revision === emptyRevision && !c.modelId && fallback) Object.assign(c, fallback);
      setConfig(c); setProviderModel(c.source === 'provider' ? c.modelId : '');
      setCustom(c.source === 'custom' ? c.modelId : next.customModel || ''); setView(next); saved(next);
    } catch { if (id === loadId.current) { setView(undefined); setConfig(undefined); setError(l('error')); } }
    finally { if (id === loadId.current) setBusy(null); }
  }
  useLayoutEffect(() => {
    const el = dialog.current!; el.showModal();
    return () => el.close();
  }, []);
  // Start the reads after the development mount probe, not between the
  // layout and passive effects. Never renew a dialog for a different scope.
  useEffect(() => {
    let live = true;
    queueMicrotask(() => { if (live) { void reload(); void refreshTasks(); } });
    const stop = watchImages(scope, () => void refreshTasks());
    return () => { live = false; ++loadId.current; ++taskRead.current; stop(); };
  }, []);
  useEffect(() => { if (error) feedback.current?.scrollIntoView({ block: 'nearest' }); }, [error]);
  function reason(e: unknown) {
    const message = imageFailure(e);
    if (message) return t(message);
    if (e === 'IMAGE_CONFIG_CONFLICT') return l('conflict');
    if (e === 'IMAGE_MODEL_INVALID') return l('chooseModel');
    if (e === 'IMAGE_KEY_REQUIRED' || e === 'IMAGE_CONFIG_INVALID') return t('请检查服务地址、模型和密钥。更换地址需要重新输入或移除密钥。');
    return l('error');
  }
  async function submit(local: boolean) {
    if (!view || !config || busy || sending.current) return;
    const modelId = (isProvider ? providerModel : custom).trim();
    const apiKey = password.current?.value.trim() ?? '';
    const keyAction = isProvider ? 'keep' : remove ? 'delete' : apiKey && config.authMode === 'bearer' ? 'replace' : 'keep';
    let issue = '';
    if (!enabledFormats.length) issue = t('至少启用一种输出格式。');
    else if (missing && keyAction === 'keep' && (local || config.enabled)) issue = t(isProvider ? '请先在供应商设置中重新保存密钥。' : '请重新填写并保存密钥。');
    else if (isProvider && (local || config.enabled) && !provider?.models.includes(modelId)) issue = l('chooseModel');
    else if (!isProvider && keyAction === 'replace' && !/^[\x21-\x7e]{1,8192}$/.test(apiKey)) issue = reason('IMAGE_KEY_REQUIRED');
    if (issue) { setError(issue); if (local) setCheck('invalid'); return; }
    const edit = { expectedRevision: view.revision, config: { ...config, modelId }, keyAction,
      catalogRevision: isProvider ? provider?.revision : undefined };
    sending.current = true; setBusy(local ? 'check' : 'save'); setError('');
    try {
      const next = await invoke<ImageView>('image_configure', { edit, check: local,
        ...(!local && keyAction === 'replace' ? { apiKey } : {}) });
      if (!next?.config || !next.revision || (local ? next.revision !== view.revision : next.revision === view.revision)) throw 'IMAGE_CONFIG_CONFLICT';
      if (local) setCheck('checked');
      else { if (password.current) password.current.value = ''; saved(next); close(); }
    } catch (e) { setError(reason(e)); if (local) setCheck('invalid'); }
    finally { sending.current = false; setBusy(null); }
  }
  async function generate() {
    if (busy || dirty || !view?.config.enabled || !prompt.trim() || sending.current) return;
    const requestId = crypto.randomUUID();
    const input = { prompt: prompt.trim(), size: size.trim(), ...(format ? { output_format: format } : {}),
      ...(format === 'gif' ? { frame_count: Number(frames), frame_duration_ms: Number(duration) } : {}) };
    setError(''); sending.current = true; setBusy('generate');
    try {
      const receipt = await invoke<ImageTask>('image_generate', { scope, revision: view.revision, catalog: isProvider ? provider?.revision : undefined, requestId, input });
      if (receipt?.taskId !== requestId || !sameScope(receipt.scope, scope)) { setError(t('结果与请求不符或格式不支持，未显示。')); return; }
      setPrompt(''); await refreshTasks();
      if (taskBox.current) { taskBox.current.open = true; taskBox.current.scrollIntoView({block:'nearest'}); }
    } catch (e) { setError(e === 'IMAGE_ARGUMENT_INVALID' ? l('invalid') : reason(e)); }
    finally { sending.current = false; setBusy(null); }
  }
  function toggle(key: FormatKey | 'enabled', title: string) {
    return <label key={key} className="image-picker__field image-picker__toggle">
      <input type="checkbox" role="switch" name={key} checked={!!config?.[key]} onChange={e => { patch({ [key]: e.target.checked }); setFormat(''); }} /><span>{title}</span>
    </label>;
  }
  function options(items: { value: string; label: string }[], selected: string, key: string) {
    return items.some(i => i.value === selected) ? items : [{ value: selected, label: selected ? `${l('unavailable')} · ${selected}` : l(key), disabled: true }, ...items];
  }
  const dismiss = () => { if (busy !== 'save') close(); };
  return <dialog ref={dialog} data-role="image-picker" className="image-picker desktop-image" aria-labelledby="desktop-image-title"
    onCancel={e => { e.preventDefault(); e.stopPropagation(); dismiss(); }}>
    <form className="image-picker__form" autoComplete="off" onSubmit={e => { e.preventDefault(); void submit(false); }}>
      <header className="image-picker__header"><div><h2 id="desktop-image-title">{l('title')}</h2><p className="image-picker__subtitle">{l('globalHint')}</p></div>
        <button type="button" className="image-picker__close" aria-label={l('close')} disabled={busy === 'save'} onClick={dismiss}><Icon name="close" /></button></header>
      <div className="image-picker__body" aria-busy={!!busy}>
        <div className="image-picker__enable-row"><fieldset className="image-plain" disabled={!!busy || !config}>{toggle('enabled', l('enabled'))}</fieldset>
          <button type="button" className="image-picker__reload" aria-label={l('refresh')} title={l('refresh')} disabled={!!busy} onClick={() => { void reload(); void refreshTasks(); }}><Icon name="retry" size={18} /></button></div>
        <VaultNotice refresh={error} />
        <div className="image-picker__summary"><div>{l(!view ? 'notConfigured' : view.config.enabled ? 'toolsOn' : 'disabled')}</div>
          <div role="status">{l('localCheck')}：{l(check)}</div><div>{l('lastImageTask')}：{l(taskError ? 'error' : !tasks ? 'readingTasks' : tasks[0]?.status || 'notVerified')}</div></div>
        {config && <fieldset className="image-plain" disabled={!!busy}>
          <h3 className="image-picker__section-title">{l('source')}</h3>
          <div className="image-picker__source" role="radiogroup" aria-label={l('source')}>
            {(['provider','custom'] as const).map(source => <label key={source} className="image-picker__source-option">
              <input type="radio" name="source" value={source} checked={config.source === source} onChange={() => patch({source})}/><span>{l(`${source}Mode`)}</span>
            </label>)}
          </div>
          <div className="image-picker__fields" hidden={!isProvider}>
            <Dropdown name="providerId" label={l('provider')} value={config.providerId ?? ''} disabled={!!busy}
              options={options(available.map(p => ({ value:p.id, label:p.name })), config.providerId ?? '', 'chooseModel')}
              onChange={providerId => { patch({ providerId }); setProviderModel(''); }} />
            <Dropdown name="providerModel" label={l('model')} value={providerModel} disabled={!!busy}
              options={options(provider?.models.map(value => ({ value, label:modelLabel(provider,value) })) ?? [], providerModel, 'chooseModel')}
              onChange={value => { setProviderModel(value); changed(); }} />
            <p className="image-picker__summary">{provider?.baseUrl}</p><p className="image-picker__hint">{provider?.needsKey && !error ? t('请先在供应商设置中重新保存密钥。') : l('unverified')}</p>
          </div>
          <fieldset className="image-picker__fields" hidden={isProvider} disabled={isProvider || !!busy}>
            <label className="image-picker__field"><span>{l('baseUrl')}</span><input type="url" name="baseUrl" value={config.baseUrl} placeholder="https://images.example.org/v1" maxLength={2048} spellCheck={false} onChange={e => patch({baseUrl:e.target.value})}/></label>
            <label className="image-picker__field"><span>{l('model')}</span><input name="customModel" value={custom} maxLength={512} spellCheck={false} onChange={e => { setCustom(e.target.value); changed(); }} /></label>
            <label className="image-picker__field"><span>{l('key')}</span><input ref={password} name="apiKey" type="password" disabled={remove || config.authMode === 'none'} placeholder={l(keyLabel)} autoComplete="new-password" maxLength={8192} onInput={changed}/></label>
            <div className="image-picker__key-row"><p className="image-picker__hint">{missing && !error ? t('请重新填写并保存密钥。') : l(keyLabel)}</p>{view?.hasApiKey && <button type="button" className="image-picker__text-button" aria-pressed={remove} onClick={() => { setRemove(!remove); changed(); }}>{l(remove ? 'undoRemove' : 'deleteKey')}</button>}</div>
            <label className="image-picker__field image-picker__toggle"><input name="noAuth" type="checkbox" checked={config.authMode === 'none'} onChange={e => patch({authMode:e.target.checked ? 'none':'bearer'})}/><span>{l('noAuth')}</span></label>
          </fieldset>
          <fieldset className="image-picker__formats"><legend className="image-picker__section-title">{l('formats')}</legend>
            {keys.map(k => toggle(k,l(k)))}<p className="image-picker__hint">{l('formatsHint')}</p>
          </fieldset>
          <aside className="image-picker__note"><p>{l('sizeHint')}</p><p className="image-picker__hint">{t('保存后下一轮生效，无需重启 CLI。已受理的图片任务会继续执行。')}</p>
            <p className="image-picker__hint">{l('storage')}</p><code>.LLSOAI/openapi-image-generation/</code></aside>
        </fieldset>}
        <p ref={feedback} className="image-picker__feedback" role={error ? 'alert' : 'status'}>{error}</p>
        <details ref={taskBox} className="image-picker__tasks"><summary>{l('tasks')}</summary>
          {!tasks?.length && <p className="image-picker__hint">{l(taskError ? 'error' : tasks ? 'empty':'readingTasks')}</p>}
          {tasks?.map(task => <article className="image-picker__task" key={task.taskId}><strong>{l(task.status)} · {task.model} · {task.size}</strong>
            <p>{task.prompt}</p>{task.error && <p>{reason(task.error)}</p>}
            {task.images.map(file => <div key={file.id}><button type="button" className="image-picker__button" onClick={() => show({taskId:task.taskId,imageId:file.id})}>{l('open')} · {file.bytes} B</button><p>{file.relativePath}</p></div>)}
          </article>)}
          <button type="button" className="image-picker__text-button" onClick={() => void refreshTasks()}>{l('refresh')}</button>
        </details>
        <details className="image-picker__tasks"><summary>{t('生成图片')}</summary>
          {missing || dirty || !view?.config.enabled ? <p className="image-picker__hint">{t('先保存图片配置，再生成图片。')}</p> : <div className="image-picker__fields">
            <label className="image-picker__field"><span>{t('图片描述')}</span><textarea rows={3} value={prompt} onChange={e => setPrompt(e.target.value)} maxLength={10000} /></label>
            <label className="image-picker__field"><span>{t('图片尺寸')}</span><input value={size} onChange={e=>setSize(e.target.value)} /></label>
            <Dropdown name="outputFormat" label={l('formats')} value={format} onChange={setFormat} options={[{value:'',label:t('自动')}, ...enabledFormats.map(k=>({value:formats[k],label:l(k)}))]} />
            {format === 'gif' && <><label>{t('帧数')}<input type="number" value={frames} onChange={e=>setFrames(e.target.value)} /></label><label>{t('每帧毫秒数')}<input type="number" value={duration} onChange={e=>setDuration(e.target.value)} /></label></>}
            <button className="image-picker__button" type="button" disabled={!!busy || !prompt.trim() || !size.trim()} onClick={() => void generate()}>{t(busy === 'generate' ? '请求中…' : '生成图片')}</button>
          </div>}
        </details>
      </div>
      <footer className="image-picker__footer"><button type="button" className="image-picker__button" disabled={!view || !!busy} onClick={() => void submit(true)}>{l('check')}</button>
        <div className="image-picker__actions"><button type="button" className="image-picker__button" disabled={busy === 'save'} onClick={dismiss}>{l('cancel')}</button>
          <button type="submit" className="image-picker__button image-picker__button--primary" disabled={!view || !!busy}>{l('save')}</button></div>
      </footer>
    </form>
    {preview && <ImagePreview scope={scope} image={preview} close={() => show(undefined)} />}
  </dialog>;
}

export function ImagePreview({ scope, image, close }: { scope: ImageScope; image: ChatPreview; close: () => void }) {
  const lang = useContext(DisplayLanguage);
  const dialog = useRef<HTMLDialogElement>(null);
  const [data, setData] = useState<Preview | null>();
  useLayoutEffect(() => {
    const el = dialog.current!; el.showModal(); let live = true;
    setData(undefined);
    queueMicrotask(() => {
      if (!live) return;
      if ('url' in image) { setData(image); return; }
      void previewImage(scope, image).then(value => { if (live) setData(value); }, () => { if (live) setData(null); });
    });
    return () => { live = false; el.close(); };
  }, [image, scope]);
  const title = imageText(lang,'open');
  return <dialog className="panel-dialog image-preview" ref={dialog} aria-label={title} onCancel={e=>{e.preventDefault();e.stopPropagation();close();}}>
    <div className="dialog-top"><strong>{title}</strong><button className="icon-button" aria-label={imageText(lang,'close')} onClick={close}><Icon name="close"/></button></div>
    {data === null ? <p role="alert">{imageText(lang,'error')}</p> : data && ('source' in data ? <pre>{data.source}</pre> : <img src={data.url} alt={title}/>)}
  </dialog>;
}
