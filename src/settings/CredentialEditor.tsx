import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import { Dropdown } from '../shell/Dropdown';
import type { Guard } from './McpPanel';
import { destination, reason, type Fields, type JsonPosition, type Row, type Save } from './credentials';

const blank: Fields = { id: '', name: '', description: '', urlPrefix: '', inject: 'header', key: '' };
type Question = { message: Label; confirm: Label; proceed: () => void };
type Mode = 'header' | 'json' | 'text';

/** Hold the new value only in the local field, never in a list, history message or reusable draft. */
export function CredentialEditor({ original, prefill, project, busy, stale, error, guard, close, save }: {
  original?: Row; prefill?: Fields; project: string; busy: boolean; stale?: Label; error?: Label; guard?: Guard;
  close: () => void; save: (action: Save) => Promise<JsonPosition | undefined>;
}) {
  const t = useText();
  const initial = original ?? prefill ?? blank;
  const [id, setId] = useState(initial.id);
  const [name, setName] = useState(initial.name);
  const [description, setDescription] = useState(initial.description);
  const [prefix, setPrefix] = useState(initial.urlPrefix);
  const [key, setKey] = useState(initial.key ?? '');
  const [mode, setMode] = useState<Mode>(initial.inject === 'header' ? 'header' : original?.bodyFormat ?? 'json');
  const [hasValue, setHasValue] = useState(false);
  const [localError, setLocalError] = useState<Label | JsonPosition>();
  const [question, setQuestion] = useState<Question>();
  const form = useRef<HTMLFormElement>(null);
  const secret = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);
  const previous = useRef<HTMLElement | null>(null);
  const target = destination(prefix);
  const header = mode === 'header';
  const changed = hasValue || id !== initial.id || name !== initial.name || description !== initial.description ||
    prefix !== initial.urlPrefix || header !== (initial.inject === 'header') || key !== (initial.key ?? '');
  const problem = stale ?? localError ?? error;

  function ask(next: Question) {
    previous.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setQuestion(next);
  }
  function dismiss() {
    setQuestion(undefined);
    requestAnimationFrame(() => { if (previous.current?.isConnected) previous.current.focus(); });
  }
  function leave(proceed: () => void) {
    if (busy) return false;
    if (question) { dismiss(); return false; }
    if (!changed) return true;
    ask({ message: '有未保存的修改。', confirm: '放弃修改', proceed });
    return false;
  }
  function back() { if (leave(close)) close(); }
  useLayoutEffect(() => {
    guard?.(leave);
    return () => guard?.(null);
  });
  useLayoutEffect(() => {
    const el = form.current!;
    el.closest('dialog, .settings-content')?.scrollTo(0, 0);
    el.querySelector<HTMLInputElement>(prefill ? 'input[name=urlPrefix]' : 'input:not(:disabled)')?.focus();
    return () => {
      const field = el.querySelector<HTMLInputElement | HTMLTextAreaElement>('[data-sensitive]');
      if (field) field.value = '';
    };
  }, []);
  useLayoutEffect(() => {
    if (stale && secret.current) secret.current.value = '';
    if (question) form.current?.querySelector<HTMLButtonElement>('[role=alertdialog] button')?.focus();
    else if (stale) {
      form.current?.querySelector<HTMLButtonElement>('.mcp-footer button')?.focus();
    } else if (!busy && typeof localError === 'object' && secret.current) {
      const field = secret.current;
      const lines = field.value.split('\n');
      const start = lines.slice(0, localError.line - 1).reduce((n, line) => n + line.length + 1, 0);
      const column = Array.from(lines[localError.line - 1] ?? '').slice(0, localError.column - 1).join('').length;
      field.focus();
      field.setSelectionRange(start + column, start + column);
    }
  }, [question, stale, busy, localError]);
  function switchMode(next: Mode) {
    function apply() {
      if (secret.current) secret.current.value = '';
      if (next !== 'header') setKey('');
      setHasValue(false); setMode(next); setLocalError(undefined); setQuestion(undefined);
    }
    if (secret.current?.value) ask({ message: '切换后将清除已输入的凭据值。', confirm: '确认切换', proceed: apply });
    else apply();
  }
  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy || question || stale) return;
    if (!target) { setLocalError('请填写不含账号、查询串和片段的 HTTP(S) 地址。'); return; }
    const raw = secret.current?.value ?? '';
    if (!raw && !original) { setLocalError('请填写凭据值。'); secret.current?.focus(); return; }
    // Only the native parser can reject duplicate keys and provide consistent positions in both engines.
    const fields: Fields = { id, name, description, urlPrefix: prefix, ...(header ? { inject: 'header', key } : { inject: 'body' }) };
    const value = mode === 'json' ? { json: raw } : { text: raw };
    setLocalError(undefined);
    const at = await save(!original ? { kind: 'create', fields, value } : raw ? { kind: 'replace', id: original.id, fields, value } : { kind: 'keep', id: original.id, fields });
    if (at) setLocalError(at);
  }
  const disabled = busy || !!question || !!stale;
  const blockExport = (event: FormEvent) => { event.preventDefault(); event.stopPropagation(); };
  const sensitive = { 'data-sensitive': true, autoComplete: 'off', spellCheck: false, autoCorrect: 'off', autoCapitalize: 'none',
    onCopy: blockExport, onCut: blockExport, onDragStart: blockExport,
    'aria-invalid': typeof localError === 'object' || undefined,
    disabled, required: !original, placeholder: original ? t('已保存，留空不变') : undefined,
    ref: (node: HTMLInputElement | HTMLTextAreaElement | null) => { secret.current = node; },
    onInput: (e: FormEvent<HTMLInputElement | HTMLTextAreaElement>) => { setHasValue(!!e.currentTarget.value); setLocalError(undefined); } };
  return <form className="provider-form mcp-editor credential-editor" ref={form} autoComplete="off" aria-busy={busy} onSubmit={submit}
    onKeyDown={e => { if (e.key === 'Escape' && !e.nativeEvent.isComposing) { e.preventDefault(); e.stopPropagation(); back(); } }}>
    {!prefill && <div className="provider-heading"><h3>
      <button type="button" className="icon-button go-back" onClick={back} disabled={busy} aria-label={t('返回列表')}><Icon name="chevron" /></button>
      <span>{t(original ? '编辑凭据' : '新增凭据')}</span>
    </h3><span className="truncate" title={project}>{project}</span></div>}
    <div className="mcp-body" onInput={() => setLocalError(undefined)}>
      {prefill && <div className="credential-request-source"><strong>{project}</strong><span>{t('由当前对话发起')}</span></div>}
      <div className="mcp-columns">
        <div className="mcp-inputs">
          <label>{t('凭据标志')}<input name="id" required pattern="[A-Za-z0-9_\-]+" maxLength={64} spellCheck={false} autoCapitalize="none" disabled={disabled || !!original} value={id} onChange={e => setId(e.target.value)} />
            <small>{t('工作区内唯一，保存后不能修改。')}</small></label>
          <label>{t('显示名称')}<input name="name" required maxLength={120} value={name} disabled={disabled} onChange={e => setName(e.target.value)} /></label>
          <label>{t('用途说明')}<input name="description" maxLength={1024} value={description} disabled={disabled} onChange={e => setDescription(e.target.value)} /></label>
          <p>{t('AI 能看到标志、名称和说明，请勿填写密码。')}</p>
        </div>
        <div className="mcp-inputs">
          <label>{t('授权 URL 前缀')}<input name="urlPrefix" required type="url" maxLength={32768} spellCheck={false} autoCapitalize="none" placeholder="https://example.com/api/" disabled={disabled} value={prefix} onChange={e => setPrefix(e.target.value)} /></label>
          {target ? <div className="credential-target"><small>{t('授权范围：此地址及其子路径')}</small><bdi dir="ltr">{target}</bdi>
            {prefill && <p>{t('你填写的内容会发送到这个地址。保存时不会发出请求。')}</p>}
            {target.startsWith('http:') && <p role="alert">{t('HTTP 传输不加密。')}</p>}</div> : prefix && <p role="alert">{t('请填写不含账号、查询串和片段的 HTTP(S) 地址。')}</p>}
          <Dropdown<'header' | 'body'> name="inject" label={t('注入位置')} disabled={disabled} value={header ? 'header' : 'body'}
            options={[{value:'header', label:'Header'}, {value:'body', label:'Body'}]} onChange={next => switchMode(next === 'header' ? 'header' : 'json')} />
          {header ? <label>{t('字段名')}<input name="key" required maxLength={256} spellCheck={false} disabled={disabled} value={key} onChange={e => setKey(e.target.value)} /></label> :
            <Dropdown<'json' | 'text'> name="format" label={t('请求体格式')} disabled={disabled} value={mode === 'json' ? 'json' : 'text'}
              options={[{value:'json',label:t('JSON 对象')},{value:'text',label:t('原始文本')}]} onChange={switchMode} />}
          <label>{t('凭据值')}{header ? <input type="password" {...sensitive} /> : <textarea key={mode} rows={5} {...sensitive} />}
            <small>{t('字段值将按原样发送。')}</small></label>
          {original?.sourceRevoked && <p role="alert">{t(reason(original))} · {t('旧值无法再使用。填写新值后保存即可接管。')}</p>}
          {original?.source === 'automatic' && <p>{t('更换凭据值后归你管理，AI 不再自动更新。')}</p>}
        </div>
      </div>
    </div>
    <footer className="mcp-footer">
      {problem && !question && <p role="alert">{typeof problem === 'string' ? t(problem) : t('JSON 对象第 {line} 行第 {column} 列有误，请检查格式或重复字段。', problem)}</p>}
      {question ? <div className="mcp-question" role="alertdialog" aria-label={t(question.message)}><strong>{t(question.message)}</strong>
        <div className="settings-actions"><button type="button" onClick={dismiss}>{t('继续编辑')}</button>
          <button type="button" className="catalog-danger" onClick={question.proceed}>{t(question.confirm)}</button></div></div> :
        <div className="settings-actions"><button type="button" disabled={busy} onClick={back}>{t('取消')}</button>
          <button className="filled" type="submit" disabled={disabled || !target}>{t(busy ? '正在保存…' : '保存')}</button></div>}
    </footer>
  </form>;
}
