import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Icon } from '../shell/Icon';
import type { Guard } from './McpPanel';
import { explain, failure, runTest, steps, templates, type Failure, type Kind, type Step } from './mcpServices';
import './providerModels.css';

const sources = ['.vscode/mcp.json', '.cursor/mcp.json', '.mcp.json'] as const;
type Source = typeof sources[number];
type Candidate = { label: string; kind: 'npx' | 'node' | 'http' | 'unknown'; preset: Exclude<Kind, 'custom'> | null; failure: Failure | null };
type File = { source: Source; stamp: string; rows: Candidate[]; error: string | null };
type Scan = { revision: string; files: File[] };
const tabNames: Record<Source, string> = { '.vscode/mcp.json': 'VS Code', '.cursor/mcp.json': 'Cursor', '.mcp.json': '.mcp.json' };
type Row = Candidate & { id: string; key: string };
const fileErrors: Record<string, Label> = {
  json: '配置文件格式有误。', format: '需要 servers 或 mcpServers 对象。',
  limit: '单个文件最多扫描 256 项。', text: '只支持不超过 1 MiB 的 UTF-8 文本。',
  read: '无法读取配置文件，请检查文件权限或链接。',
};

/** The source content stays native. Every successful test advances the next save's revision. */
export function McpImport({ projectId, guard, close }: { projectId: string; guard: Guard; close: () => void }) {
  const t = useText();
  const [scan, setScan] = useState<Scan>();
  const panelId = useId();
  const [source, setSource] = useState<Source>();
  const [problem, setProblem] = useState<Failure>();
  const [query, setQuery] = useState('');
  const [chosen, setChosen] = useState(new Set<string>());
  const [results, setResults] = useState(new Map<string, Failure | 'saved'>());
  const [current, setCurrent] = useState<{id: string; step: Step}>();
  const [leaving, setLeaving] = useState<() => void>();
  const [stopping, setStopping] = useState(false);
  const [reload, setReload] = useState(0);
  const run = useRef<ReturnType<typeof runTest> | null>(null);
  const stopped = useRef(false);
  const busy = !!current;
  const scanning = !scan && !problem;
  useEffect(() => {
    let live = true;
    queueMicrotask(() => {
      if (!live) return;
      void invoke<Scan>('mcp_service_scan', { projectId }).then(value => {
        if (!live) return;
        setSource(previous => value.files.find(file => file.source === previous)?.source
          ?? value.files.find(file => file.rows.some(row => !row.failure))?.source ?? value.files[0]?.source);
        setScan(value);
      }, reason => { if (live) setProblem(failure(reason)); });
    });
    return () => { live = false; if (!stopped.current) run.current?.cancel(); run.current = null; };
  }, [projectId, reload]);
  useLayoutEffect(() => {
    guard(busy ? proceed => { setLeaving(() => proceed); return false; } : null);
    return () => guard(null);
  }, [busy, guard]);
  const files = scan?.files ?? [];
  const file = files.find(item => item.source === source);
  // Only the active file contributes candidates. Successful labels remain taken across tabs.
  const rows = file?.rows.map(row => ({ ...row, id: `${file.source}:${row.label}`, key: row.label.toLowerCase() })) ?? [];
  const saved = new Set<string>();
  for (const item of files) for (const row of item.rows) {
    if (results.get(`${item.source}:${row.label}`) === 'saved') saved.add(row.label.toLowerCase());
  }
  function switchSource(next: Source) {
    if (next === source || busy || run.current) return;
    setSource(next); setChosen(new Set()); setQuery('');
  }
  const outcomes = rows.map(row => results.get(row.id));
  const sourceIssue = outcomes.find((outcome): outcome is Failure => !!outcome && outcome !== 'saved' && outcome.code === 'sourceChanged');
  const alert = problem ?? sourceIssue;
  const usable = (row: Row) => !row.failure && !saved.has(row.key);
  const selected = rows.filter(row => chosen.has(row.id) && usable(row));
  const filter = query.trim().toLowerCase();
  const visible = rows.filter(row => [row.label, row.kind, row.preset && templates[row.preset].title]
    .some(text => text?.toLowerCase().includes(filter)));
  const names = new Map<string, number>();
  for (const row of rows) if (usable(row)) names.set(row.key, (names.get(row.key) ?? 0) + 1);
  // Only case variants within this one file still need manual disambiguation.
  const bulk = visible.filter(row => usable(row) && names.get(row.key) === 1);
  const all = bulk.length > 0 && bulk.every(row => chosen.has(row.id));
  function toggle(items: Row[], remove: boolean) {
    const next = new Set(chosen);
    for (const item of items) {
      if (remove) next.delete(item.id);
      else {
        for (const peer of selected) if (peer.key === item.key) next.delete(peer.id);
        next.add(item.id);
      }
    }
    setChosen(next);
  }
  function refresh() {
    setScan(undefined); setQuery(''); setProblem(undefined); setChosen(new Set()); setResults(new Map());
    setReload(n => n + 1);
  }
  async function submit() {
    if (!scan || !file || busy || run.current || !selected.length || alert) return;
    // Bind the whole batch to one reviewed file, even across asynchronous saves.
    const {source, stamp} = file;
    stopped.current = false;
    setStopping(false); setQuery('');
    let revision = scan.revision;
    for (const {id, label} of selected) {
      if (stopped.current) break;
      setCurrent({id, step: 'check'});
      const test = runTest('mcp_service_import', { projectId, revision, selection: { source, stamp, label } },
        step => setCurrent(old => old?.id === id ? {id, step} : old));
      run.current = test;
      try {
        const next = await test.done;
        if (run.current !== test) return;
        if (!next || typeof next !== 'string' || next === revision) throw { code: 'storage' };
        revision = next;
        setScan({ ...scan, revision });
        setResults(old => new Map(old).set(id, 'saved'));
        setChosen(old => { const left = new Set(old); left.delete(id); return left; });
      } catch (reason) {
        if (run.current !== test) return;
        const error = failure(reason);
        setResults(old => new Map(old).set(id, error));
        if (error.code === 'cancelled' || error.code === 'sourceChanged') break;
        if (['conflict','locked','unavailable','storage','damaged','foreign','newer','running'].includes(error.code)) {
          setProblem(error); break;
        }
      }
    }
    run.current = null;
    setCurrent(undefined); setLeaving(undefined); setStopping(false);
  }
  function cancel() {
    if (stopped.current) return;
    stopped.current = true;
    setStopping(true);
    run.current?.cancel();
  }
  const imported = outcomes.filter(value => value === 'saved').length;
  const failed = outcomes.filter(value => value && value !== 'saved').length;
  const active = rows.find(row => row.id === current?.id);
  const tabId = (name: Source) => `${panelId}-tab-${sources.indexOf(name)}`;
  return <div className="mcp-import" aria-busy={busy || scanning}>
    <div className="mcp-body">
      {file && <div className="settings-segments mcp-source-tabs" role="tablist" aria-label={t('配置来源')}>
        {files.map((item, index) => <button key={item.source} type="button" role="tab" id={tabId(item.source)}
          aria-selected={file === item} aria-controls={panelId} tabIndex={file === item ? 0 : -1} disabled={busy}
          title={item.source} onClick={() => switchSource(item.source)} onKeyDown={event => {
            const last = files.length - 1;
            const next = event.key === 'ArrowRight' ? (index + 1) % files.length
              : event.key === 'ArrowLeft' ? (index + last) % files.length
              : event.key === 'Home' ? 0 : event.key === 'End' ? last : undefined;
            if (next === undefined) return;
            event.preventDefault();
            const target = files[next]!.source;
            switchSource(target);
            document.getElementById(tabId(target))?.focus();
          }}>{tabNames[item.source]}</button>)}
      </div>}
      <div className="models-heading">
        {file && <span className="mcp-source-path">{file.source}</span>}
        <span aria-live="polite">{t('已选 {count} 个', {count: selected.length})}</span>
        <button className="models-fetch" disabled={busy || scanning} onClick={refresh}><Icon name="retry" size={14}/>{t('重新扫描')}</button>
      </div>
      {scanning && <p role="status">{t('正在读取…')}</p>}
      {scan && !scan.files.length && <div className="provider-empty"><Icon name="folder" size={22}/>
        <strong>{t('未找到项目 MCP 配置。')}</strong><p>{sources.join(' · ')}</p></div>}
      {file && <div key={file.source} id={panelId} role="tabpanel" aria-labelledby={tabId(file.source)}>
        {file.error || !rows.length ? <p role={file.error ? 'alert' : 'status'}>
          {file.error ? t(fileErrors[file.error] ?? fileErrors.read!) : t('还没有工具')}</p> : <>
        <div className="model-results">
          <div className="model-filter"><Icon name="search" size={15}/>
            <input type="search" aria-label={t('搜索工具')} placeholder={t('搜索工具')} value={query} disabled={busy}
              autoComplete="off" spellCheck={false} onChange={event => setQuery(event.target.value)}/>
            <button disabled={!bulk.length || busy} onClick={() => toggle(bulk, all)}>{t(all ? '取消全选' : '全选结果')}</button>
          </div>
          <div className="model-options" key={filter}>
            {!visible.length && <p role="status">{t('没有匹配的工具。')}</p>}
            {visible.map(row => {
              const checked = chosen.has(row.id), result = results.get(row.id);
              const duplicate = saved.has(row.key) || row.failure?.code === 'duplicate';
              const issue = result === 'saved' || duplicate ? null : row.failure ?? result;
              const note = result === 'saved' ? t('已导入') : duplicate ? t('当前工作区已存在')
                : issue ? (issue === alert ? '' : explain(t, issue)) : (names.get(row.key) ?? 0) > 1 ? t('同名，请选择其中一个') : '';
              const kind = row.preset ? templates[row.preset].title : row.kind === 'http' ? 'HTTP' : row.kind === 'unknown' ? '' : row.kind;
              return <button key={row.id} role="checkbox" aria-checked={checked} disabled={busy || !usable(row)}
                data-result={result === 'saved' ? 'saved' : issue ? 'failed' : undefined} onClick={() => toggle([row], checked)}>
                <span className="model-check">{(checked || result === 'saved') && <Icon name="check" size={13}/>}</span>
                <span><b title={row.label}>{row.label || t('工具标志')}</b>{kind && <small>{kind}</small>}
                  {note && <small className="mcp-import-note">{note}</small>}</span>
              </button>;
            })}
          </div>
        </div>
        <p className="mcp-note">{t('只导入可信项目的工具。将逐个启动并测试，成功后加密保存并启用，不修改来源文件。')}</p>
        </>}
      </div>}
    </div>
    <footer className="mcp-footer">
      {alert && <p role="alert">{explain(t, alert)}</p>}
      {current && <output role="status">{active?.label} · {t(stopping ? '正在取消…' : steps[current.step])}</output>}
      {!busy && imported + failed > 0 && <output role="status">{t('已导入 {count} 个，未导入 {failed} 个。', {count:imported, failed})}</output>}
      {leaving && busy ? <div className="mcp-question" role="alertdialog"><strong>{t('测试还在进行，离开会取消测试。')}</strong>
        <div className="settings-actions"><button autoFocus onClick={() => setLeaving(undefined)}>{t('继续等待')}</button>
          <button className="catalog-danger" onClick={() => { cancel(); leaving(); }}>{t('离开')}</button></div></div>
        : <div className="settings-actions">
          {busy ? <button disabled={stopping} onClick={cancel}>{t('取消导入')}</button> : <button onClick={close}>{t('返回')}</button>}
          <button className="filled" disabled={busy || !selected.length || !!alert} onClick={() => void submit()}>{t('导入并测试')}</button>
        </div>}
    </footer>
  </div>;
}
