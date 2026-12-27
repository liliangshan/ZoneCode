import { useMemo, useState } from 'react';
import { useText } from '../../i18n/context';
import { Icon } from '../Icon';
import { Read } from './Changes';
import { HtmlView } from './HtmlView';
import { Markdown } from './Markdown';
import { mediaKind, MediaView } from './MediaView';

/** Prose reads better wrapped. Code keeps its lines and shows their numbers. */
const prose = /\.(?:md|markdown|txt|log|rst|adoc)$/i;
/** These open as a formatted page. The source is one click away. */
const markdown = /\.(?:md|markdown)$/i, html = /\.html?$/i, drawing = /\.svg$/i;

/** One project file, never editable. Text is limited by the native reader; pictures, videos and PDF files are not. */
export function SourceView({ projectId, path, active, version, refresh, addPath, openFile }: {
  projectId: string; path: string; active: boolean; version: string; refresh: () => void; addPath?: (path: string) => void;
  openFile: (path: string) => void;
}) {
  const t = useText();
  const [wrap, setWrap] = useState(() => prose.test(path));
  const media = mediaKind(path);
  const formatted = markdown.test(path) || html.test(path) || drawing.test(path);
  const [source, setSource] = useState(!formatted && !media);
  const [actual, setActual] = useState(false);
  const [copied, setCopied] = useState(false);
  function copy() {
    void navigator.clipboard.writeText(path).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    }, () => {});
  }
  const shown = !source && media;
  const read = shown ? <Read<string> key="media" command="media_version" projectId={projectId} path={path} version={version} active={active}>
    {tag => <MediaView kind={shown} projectId={projectId} path={path} tag={tag} version={version} active={active} actual={actual} toggle={() => setActual(!actual)} />}
  </Read> : <Read<string> key="text" command="read_file" projectId={projectId} path={path} version={version} active={active}>
    {text => !text ? <p>{t('空文件')}</p> : !source && markdown.test(path) ? <Markdown text={text} path={path} openFile={openFile} /> : <Lines text={text} wrap={wrap} />}
  </Read>;
  return <section className="source-view" aria-label={path}>
    <div className="source-tools">
      <span className="truncate" title={path}><bdi>{path}</bdi></span>
      {formatted && <button className="icon-button" aria-pressed={source} title={t('查看源码')} aria-label={t('查看源码')} onClick={() => setSource(!source)}><Icon name="code" size={14} /></button>}
      {shown === 'image' && <button className="icon-button" aria-pressed={actual} title={t('原始大小')} aria-label={t('原始大小')} onClick={() => setActual(!actual)}><Icon name="actual" size={14} /></button>}
      {source && <button className="icon-button" aria-pressed={wrap} title={t('自动换行')} aria-label={t('自动换行')} onClick={() => setWrap(!wrap)}><Icon name="wrap" size={14} /></button>}
      <button className="icon-button" title={t(copied ? '已复制' : '复制相对路径')} aria-label={t(copied ? '已复制' : '复制相对路径')} onClick={copy}><Icon name={copied ? 'check' : 'copy'} size={14} /></button>
      <button className="icon-button" disabled={!addPath} title={t('添加到聊天')} aria-label={t('添加到聊天')} onClick={() => addPath?.(path)}><Icon name="attach" size={14} /></button>
      <button className="icon-button" title={t('刷新')} aria-label={t('刷新')} onClick={refresh}><Icon name="retry" size={14} /></button>
    </div>
    {!source && html.test(path) ? <HtmlView projectId={projectId} path={path} active={active} version={version} source={read} /> : read}
  </section>;
}

/** One block of text. A row for each line would make a large file slow. */
function Lines({ text, wrap }: { text: string; wrap: boolean }) {
  const numbers = useMemo(() => {
    if (wrap) return '';
    let count = text.endsWith('\n') ? 0 : 1;
    for (let i = text.indexOf('\n'); i >= 0; i = text.indexOf('\n', i + 1)) count++;
    return Array.from({ length: count }, (_, i) => i + 1).join('\n');
  }, [text, wrap]);
  return <div className="source-text" data-wrap={wrap} tabIndex={0}>
    {!wrap && <pre className="source-lines" aria-hidden="true">{numbers}</pre>}
    <pre>{text}</pre>
  </div>;
}
