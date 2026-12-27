import { lexer, type Token, type Tokens } from 'marked';
import { useMemo, useRef, type ReactNode } from 'react';

/** A link to a file, as a path from the project root. A web address, or a path that leaves the project, has none. */
export function linkedFile(from: string, href: string) {
  if (/^(?:[a-z][a-z\d+.-]*:|\/\/|#)/i.test(href) || href.includes('\\')) return undefined;
  let target: string;
  try { target = decodeURIComponent(href.replace(/[?#].*$/, '')); } catch { return undefined; }
  if (!target || target.endsWith('/')) return undefined;
  const parts = target.startsWith('/') ? [] : from.split('/').slice(0, -1);
  for (const part of target.split('/')) {
    if (part === '..') { if (!parts.length) return undefined; parts.pop(); } else if (part && part !== '.') parts.push(part);
  }
  return parts.join('/') || undefined;
}
/** The name that a link inside the document uses for a heading. */
export const slug = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\p{M}\s_-]/gu, '').replace(/\s/g, '-');

/** Names such as &copy; become characters. The content of a textarea is only ever text. */
function plain(text: string) {
  return text.replace(/&(?:#\d{1,7}|#x[\da-f]{1,6}|[a-z][a-z\d]{1,31});/gi, name => {
    const field = document.createElement('textarea');
    field.innerHTML = name;
    return field.value;
  });
}

const blocks = new Set(['p', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'ul', 'ol', 'li', 'blockquote', 'pre', 'table', 'caption', 'thead', 'tbody', 'tr', 'th', 'td']);
const marks = new Set(['b', 'strong', 'i', 'em', 'del', 's', 'code', 'kbd', 'sub', 'sup']);
const unseen = new Set(['script', 'style', 'template', 'iframe', 'object', 'svg', 'head', 'noscript', 'colgroup']);

/** A formatted document. Only known elements are made, without attributes from the file, so nothing in it can run or load. */
export function Markdown({ text, path, openFile }: { text: string; path: string; openFile: (path: string) => void }) {
  const root = useRef<HTMLDivElement>(null);
  const latest = useRef(openFile);
  latest.current = openFile;
  const body = useMemo(() => {
    const [front, rest] = split(text);
    function jump(href: string) {
      let name = href.slice(1);
      try { name = decodeURIComponent(name); } catch { /* Keep the name as it is. */ }
      const seen = new Map<string, number>();
      for (const node of root.current?.querySelectorAll<HTMLElement>('[data-heading]') ?? []) {
        const base = slug(node.textContent ?? ''), count = seen.get(base) ?? 0;
        seen.set(base, count + 1);
        if (name === (count ? `${base}-${count}` : base)) { node.scrollIntoView({ block: 'start' }); return; }
      }
    }
    function link(href: string, children: ReactNode, key: number) {
      const file = linkedFile(path, href), inside = /^#./.test(href);
      if (file === undefined && !inside) return <span key={key} className="md-address" title={href}>{children}</span>;
      const go = () => inside ? jump(href) : latest.current(file!);
      return <span key={key} className="md-link" role="link" tabIndex={0} title={file ?? href} onClick={go}
        onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); go(); } }}>{children}</span>;
    }
    const image = (label: string, src: string, key: number) => <span key={key} className="md-image" title={src}>{label || src}</span>;
    /** Inert: a parsed document neither runs scripts nor loads pictures. */
    function html(raw: string, key: number) {
      function convert(node: Node, i: number): ReactNode {
        if (node.nodeType === Node.TEXT_NODE) return node.textContent;
        if (!(node instanceof Element)) return null;
        const Name = node.localName;
        if (unseen.has(Name)) return null;
        if (Name === 'br') return <br key={i} />;
        if (Name === 'hr') return <hr key={i} />;
        if (Name === 'img') return image(node.getAttribute('alt') ?? '', node.getAttribute('src') ?? '', i);
        const children = Array.from(node.childNodes, convert);
        if (Name === 'a') return link(node.getAttribute('href') ?? '', children, i);
        if (Name === 'summary') return <p key={i}><strong>{children}</strong></p>;
        if (blocks.has(Name) || marks.has(Name)) {
          // Tables take no loose text between their cells.
          const Tag = Name as 'p', inner = ['table', 'thead', 'tbody', 'tr'].includes(Name) ? children.filter(child => typeof child !== 'string') : children;
          return <Tag key={i} {...(/^h\d$/.test(Name) ? { 'data-heading': '' } : {})}>{inner}</Tag>;
        }
        return <span key={i}>{children}</span>;
      }
      const nodes = Array.from(new DOMParser().parseFromString(raw, 'text/html').body.childNodes);
      return nodes.some(node => node.textContent?.trim() || (node instanceof Element && (node.localName === 'img' || node.querySelector('img')))) ? <div key={key} className="md-html">{nodes.map(convert)}</div> : null;
    }
    const all = (tokens: readonly Token[] | undefined, inline: boolean) => tokens?.map((token, i) => one(token, i, inline));
    function one(token: Token, key: number, inline: boolean): ReactNode {
      switch (token.type) {
        case 'heading': { const Tag = `h${token.depth}` as 'h1'; return <Tag key={key} data-heading="">{all(token.tokens, true)}</Tag>; }
        case 'paragraph': return <p key={key}>{all(token.tokens, true)}</p>;
        case 'text': return token.tokens ? <span key={key}>{all(token.tokens, true)}</span> : plain(token.text);
        case 'escape': return token.text;
        case 'strong': return <strong key={key}>{all(token.tokens, true)}</strong>;
        case 'em': return <em key={key}>{all(token.tokens, true)}</em>;
        case 'del': return <del key={key}>{all(token.tokens, true)}</del>;
        case 'codespan': return <code key={key}>{token.text}</code>;
        case 'br': return <br key={key} />;
        case 'hr': return <hr key={key} />;
        case 'code': return <pre key={key}><code>{token.text}</code></pre>;
        case 'blockquote': return <blockquote key={key}>{all(token.tokens, false)}</blockquote>;
        case 'link': return link(plain(token.href), all(token.tokens, true), key);
        case 'image': return image(plain(token.text), plain(token.href), key);
        case 'checkbox': return <input key={key} type="checkbox" checked={token.checked} disabled readOnly />;
        case 'list': {
          const list = token as Tokens.List;
          const items = list.items.map((item, i) => <li key={i} data-task={item.task || undefined}>{all(item.tokens, false)}</li>);
          return list.ordered ? <ol key={key} start={Number(list.start) || (list.start === 0 ? 0 : 1)}>{items}</ol> : <ul key={key}>{items}</ul>;
        }
        case 'table': {
          const table = token as Tokens.Table;
          const cell = (Tag: 'th' | 'td') => (value: Tokens.TableCell, i: number) =>
            <Tag key={i} data-align={table.align[i] ?? undefined}>{all(value.tokens, true)}</Tag>;
          return <div key={key} className="md-table"><table><thead><tr>{table.header.map(cell('th'))}</tr></thead>
            <tbody>{table.rows.map((row, i) => <tr key={i}>{row.map(cell('td'))}</tr>)}</tbody></table></div>;
        }
        // Tags inside a line arrive one by one. The words between them stay.
        case 'html': return inline ? (/^<br\s*\/?>$/i.test(token.raw.trim()) ? <br key={key} /> : /^<img\s/i.test(token.raw) ? html(token.raw, key) : null) : html(token.raw, key);
        default: return null;
      }
    }
    return <>{front && <pre><code>{front}</code></pre>}{all(lexer(rest), false)}</>;
  }, [text, path]);
  return <div className="md-view" ref={root} tabIndex={0}>{body}</div>;
}

/** Settings at the top of a document would otherwise turn into a heading. */
function split(text: string): [string | undefined, string] {
  const found = /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(text);
  return found ? [found[1], text.slice(found[0].length)] : [undefined, text];
}
