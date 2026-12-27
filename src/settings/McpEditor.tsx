import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Dropdown } from '../shell/Dropdown';
import { customFields, example, explain, failure, freeLabel, runTest, steps, template, templates, unwrap,
  type Failure, type Kind, type Step, type Usage } from './mcpServices';

const kinds: Kind[] = ['custom', 'ssh', 'mysql', 'mssql', 'redis'];
export type Original = { label: string; preset: Kind; content: string };
export type Leave = (proceed: () => void) => boolean;
type Question = { text: Label; keep: Label; go: Label; proceed: () => void };

/** Add or edit one service. The saved text is shown completely, and this component is the only place that holds it. */
export function McpEditor({ projectId, revision, used, original, guard, saved, close }: {
  projectId: string; revision: string; used: readonly string[]; original?: Original;
  guard: (leave: Leave | null) => void; saved: (label: string) => void; close: () => void;
}) {
  const t = useText();
  const [kind, setKind] = useState<Kind>(original?.preset ?? 'custom');
  const [label, setLabel] = useState(original?.label ?? '');
  const [content, setContent] = useState(original?.content ?? '');
  const [step, setStep] = useState<Step>();
  const [cancelling, setCancelling] = useState(false);
  const [problem, setProblem] = useState<Failure>();
  const [question, setQuestion] = useState<Question>();
  const test = useRef<ReturnType<typeof runTest> | null>(null);
  const pasted = useRef(false);
  const text = useRef<HTMLTextAreaElement>(null);
  const table = useRef<HTMLTableElement>(null);
  const alert = useRef<HTMLDivElement>(null);
  const changed = original ? content !== original.content : content !== template(kind) || label !== freeLabel(kind, used);
  const fields = kind === 'custom' ? customFields : templates[kind].fields;
  const labelProblem = problem && ['label', 'duplicate'].includes(problem.code);

  // Closing the dialog and switching the settings page both ask here first.
  useLayoutEffect(() => {
    guard(proceed => {
      if (!step && !changed) return true;
      setQuestion(step ? { text: '测试还在进行，离开会取消测试。', keep: '继续等待', go: '离开', proceed }
        : { text: '有未保存的修改。', keep: '继续编辑', go: '放弃修改', proceed });
      return false;
    });
    return () => guard(null);
  });
  useEffect(() => () => { test.current?.cancel(); }, []);
  useEffect(() => { if (question) alert.current?.querySelector('button')?.focus(); }, [question]);
  /** Put the caret on the reported line, or bring the row of the missing field into view. */
  useEffect(() => {
    if (!problem) return;
    if (problem.code === 'json' && problem.at) {
      const before = content.split('\n').slice(0, problem.at[0] - 1).join('\n').length;
      const start = problem.at[0] > 1 ? before + 1 : 0;
      const end = content.indexOf('\n', start);
      text.current?.focus();
      text.current?.setSelectionRange(start, end < 0 ? content.length : end);
    } else if (problem.field) table.current?.querySelector('[aria-invalid]')?.scrollIntoView({ block: 'nearest' });
  }, [problem]);

  function choose(next: Kind) {
    const apply = () => {
      setKind(next); setLabel(freeLabel(next, used)); setContent(template(next)); setProblem(undefined); setQuestion(undefined);
    };
    if (content.trim() && content !== template(kind)) setQuestion({ text: '切换类型会替换当前配置内容。', keep: '继续编辑', go: '替换内容', proceed: apply });
    else apply();
  }
  /** Take a pasted client configuration apart. Typing never rewrites the text. */
  function edit(value: string) {
    const found = pasted.current ? unwrap(value) : null;
    pasted.current = false;
    setProblem(found === 'several' ? { code: 'several' } : undefined);
    if (found && found !== 'several') {
      setContent(found.content);
      if (!original) setLabel(found.label);
    } else setContent(value);
  }
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (step) return;
    if (unwrap(content) === 'several') { setProblem({ code: 'several' }); return; }
    setProblem(undefined); setQuestion(undefined); setCancelling(false); setStep('check');
    const draft = { label: label.trim(), content, preset: kind === 'custom' ? null : kind, replace: !!original };
    const run = runTest('mcp_service_save', { projectId, revision, draft }, setStep);
    test.current = run;
    try {
      await run.done;
      if (test.current !== run) return;
      test.current = null;
      saved(draft.label);
    } catch (reason) {
      if (test.current !== run) return;
      test.current = null;
      setStep(undefined); setQuestion(undefined); setProblem(failure(reason));
    }
  }
  const required = { true: t('是'), false: t('否'), either: t('二选一') };
  return <form className="provider-form mcp-editor" onSubmit={submit} autoComplete="off" aria-busy={!!step}>
    <div className="mcp-body">
    <div className="mcp-columns">
      <div className="mcp-inputs">
        <Dropdown<Kind> name="preset" label={t('工具类型')} value={kind} disabled={!!step || !!original} onChange={choose}
          options={kinds.map(value => ({ value, label: value === 'custom' ? t('自定义') : templates[value].title }))} />
        <label>{t('工具标志')}<input name="label" value={label} maxLength={64} required disabled={!!step || !!original} spellCheck={false} autoCapitalize="none" autoCorrect="off"
          aria-invalid={labelProblem || undefined} onChange={e => { setLabel(e.target.value); setProblem(undefined); }} />
          {labelProblem ? <span role="alert">{explain(t, problem)}</span> : <small>{t('工作区内唯一，保存后不能修改。')}</small>}</label>
        <label>{t('配置内容（JSON）')}<textarea ref={text} name="content" value={content} required disabled={!!step} rows={kind === 'custom' ? 10 : 18} placeholder={example}
          spellCheck={false} autoCapitalize="none" autoCorrect="off" aria-invalid={problem?.code === 'json' || undefined}
          onPaste={() => { pasted.current = true; }} onChange={e => edit(e.target.value)} /></label>
      </div>
      <section className="mcp-fields" aria-label={t('字段说明')}>
        <table ref={table}>
          <thead><tr><th>{t('字段')}</th><th>{t('说明')}</th><th>{t('必填')}</th>{kind !== 'custom' && <th>{t('默认值')}</th>}</tr></thead>
          <tbody>{fields.map(row => <tr key={row.name} aria-invalid={problem?.field === row.name || undefined}>
            <td><code>{row.name}</code></td><td>{t(row.note)}</td><td>{required[`${row.required}`]}</td>
            {kind !== 'custom' && <td>{row.value ? <code>{row.value}</code> : t('空')}</td>}</tr>)}</tbody>
        </table>
        {kind === 'custom' ? <p>{t('除内置的 npx 和 node 外，其他程序需自行安装，并通过标准输入输出（stdio）提供 MCP 服务。')}</p>
          : templates[kind].notes.map(note => <p key={note}>{t(note)}</p>)}
      </section>
    </div>
    <p>{t('保存时会启动这个程序，它拥有你当前账户的权限。模型调用它时不会再询问。只在当前工作区有效。')}</p>
    <p>{t('密码会传给这个程序，同一账户下的其他程序也可能读到。建议使用最小权限的账号。')}</p>
    </div>
    <footer className="mcp-footer">
    {problem && !labelProblem && <Trouble failure={problem} />}
    {question ? <div className="mcp-question" ref={alert} role="alertdialog" aria-label={t(question.text)}><strong>{t(question.text)}</strong>
      <div className="settings-actions"><button type="button" onClick={() => setQuestion(undefined)}>{t(question.keep)}</button>
        <button type="button" className="catalog-danger" onClick={question.proceed}>{t(question.go)}</button></div></div> :
      <div className="settings-actions">
        {step && <output role="status">{t(cancelling ? '正在取消…' : steps[step])}</output>}
        {step ? <button type="button" disabled={cancelling || step === 'save'} onClick={() => { setCancelling(true); test.current?.cancel(); }}>{t('取消测试')}</button> :
          <button type="button" onClick={close}>{t('取消')}</button>}
        <button type="submit" className="filled" disabled={!!step}>{t('保存并测试')}</button>
      </div>}
    </footer>
  </form>;
}

/** A translated reason first. The program's own words stay plain text behind a summary. */
export function Trouble({ failure: reason, title, usage }: { failure: Failure; title?: Label; usage?: Usage }) {
  const t = useText();
  return <div className="mcp-trouble"><p role="alert">{title && <strong>{t(title)}{' · '}</strong>}{explain(t, reason, usage)}</p>
    {reason.detail && <details open><summary>{t('错误输出')}</summary><pre>{reason.detail}</pre></details>}</div>;
}
