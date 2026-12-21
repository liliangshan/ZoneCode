import { useContext, useLayoutEffect, useRef, useState } from 'react';
import { DisplayLanguage, useText } from '../i18n/context';
import { Icon } from './Icon';
import './shortcuts.css';

/** A local-only API is required. Do not fall back to a vendor's network speech service. */
interface Dictation {
  lang: string; processLocally: boolean; start(): void; abort(): void;
  onerror: () => void; onend: () => void;
  onresult: (event: { results: ArrayLike<{ isFinal: boolean; 0: { transcript: string } }> }) => void;
}

/** Capture one final utterance into an editable draft. Unmount invalidates callbacks before aborting. */
function Voice({ insert }: { insert: (text: string) => void }) {
  const t = useText(), language = useContext(DisplayLanguage);
  const Speech = (window as Window & { SpeechRecognition?: new () => Dictation }).SpeechRecognition;
  const active = useRef<Dictation | null>(null);
  const [listening, setListening] = useState(false), [failed, setFailed] = useState(false);
  const [text, setText] = useState('');
  useLayoutEffect(() => () => {
    const capture = active.current; active.current = null; capture?.abort();
  }, []);
  /** Request microphone access only after an explicit click and only with local processing enabled. */
  function listen() {
    if (!Speech || active.current) return;
    try {
      const capture = new Speech();
      capture.lang = language;
      capture.processLocally = true;
      if (!capture.processLocally) throw new Error();
      capture.onresult = event => {
        if (capture !== active.current) return;
        const utterance = Array.from(event.results).filter(row => row.isFinal).map(row => row[0].transcript).join('');
        if (utterance.trim()) setText(utterance);
      };
      capture.onerror = () => { if (active.current === capture) { active.current = null; setFailed(true); setListening(false); } };
      capture.onend = () => { if (active.current === capture) { active.current = null; setListening(false); } };
      active.current = capture; setListening(true); capture.start();
    } catch { active.current = null; setFailed(true); setListening(false); }
  }
  if (!Speech || !('processLocally' in Speech.prototype) || failed) return <p role="status">{t('本机缺少可用的离线语音识别或麦克风权限。可使用系统听写编辑草稿。')}</p>;
  return <>
    <textarea aria-label={t('语音输入')} rows={4} value={text} disabled={listening} onChange={event => setText(event.target.value)} />
    <div className="settings-actions">
      <button disabled={listening} onClick={listen}>{t(listening ? '正在听写…' : '开始本机听写')}</button>
      <button className="filled" disabled={listening || !text.trim()} onClick={() => insert(text)}>{t('插入草稿，不发送')}</button>
    </div>
  </>;
}

/** Dictation is local and never dispatches a request. */
export function ShortcutDialog({ insert, insertFailed, close }: {
  insert: (text: string) => void; insertFailed: boolean; close: () => void;
}) {
  const t = useText();
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => { const dialog = ref.current!; dialog.showModal(); return () => dialog.close(); }, []);
  return <dialog className="panel-dialog shortcut-dialog" ref={ref} aria-labelledby="shortcut-title" onCancel={e => { e.preventDefault(); close(); }}>
    <div className="dialog-content">
      <div className="dialog-top"><h2 id="shortcut-title">{t('语音输入')}</h2>
        <button className="icon-button" aria-label={t('关闭')} onClick={close}><Icon name="close" /></button></div>
      <div className="provider-form mcp-panel">
        {insertFailed && <div role="alert">{t('本区有未结束的任务，输入已保留。')}</div>}
        <Voice insert={insert} />
      </div>
    </div>
  </dialog>;
}

/** Display only text from an explicitly picked file. A slower old read cannot replace the latest selection. */
export function CodePreview() {
  const t = useText();
  const current = useRef(0);
  const picker = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<{ name: string; text: string }>();
  const [invalid, setInvalid] = useState(false);
  /** Decode bounded, strict UTF-8 without interpreting markup, following links or retaining paths. */
  async function load(source: File) {
    const id = ++current.current;
    setFile(undefined); setInvalid(false);
    try {
      if (source.size > 1024 * 1024) throw new Error();
      const text = new TextDecoder('utf-8', { fatal: true }).decode(await source.arrayBuffer());
      if (text.includes('\0')) throw new Error();
      if (current.current === id) setFile({ name: source.name, text });
    } catch { if (current.current === id) setInvalid(true); }
  }
  return <section className="source-preview">
    <input hidden type="file" ref={picker} onChange={event => { const file = event.target.files?.[0]; event.target.value = ''; if (file) void load(file); }} />
    <div className="settings-actions"><button onClick={() => picker.current?.click()}>{t('选择代码文件')}</button></div>
    <p role={invalid ? 'alert' : undefined}>{t('只读预览 UTF-8 文本，最大 1 MiB。不会执行或上传。')}</p>
    {file && <><strong>{file.name}</strong><pre>{file.text}</pre></>}
  </section>;
}
