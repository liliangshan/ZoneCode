/** Shared Markdown link tokenizer for the extension host and the chat Webview. */
(function () {
    'use strict';
    function lastOnLine(text, i) {
        while (i + 1 < text.length && !/[\r\n]/.test(text[i + 1])) i++;
        return i;
    }

    /** Scan balanced labels and destinations in linear time. Offsets refer to the original, unescaped input.
     * The renderer uses exclusive tick ends and the starts of partial targets. */
    function scanMarkdownLinks(text, unfinished, codeSpans, markdown = true, isFile) {
        const hasLinks = text.includes('](');
        if (!hasLinks && (!codeSpans || !text.includes('`'))) return [];
        // Markdown keeps the rest of an unmatched line literal. Plain text
        // still protects paired spans and treats an empty pair conservatively.
        const codeSpan = /`[^`\r\n]+`/y;
        const pairs = new Map(), brackets = [], parens = [], links = [];
        const escaped = new Set(), titles = new Map();
        // A separated title may itself contain delimiters. Until the closing quote arrives,
        // even a ')' inside it cannot end a streamed destination or expose a bare link.
        const quotedTitle = /"((?:[^"\\\r\n]|\\[^\r\n])*)"|'((?:[^'\\\r\n]|\\[^\r\n])*)'/y;
        const titleEnd = /[ \t]*\)/y;
        const destinations = new Set();
        // When a literal pair contains a label, its target can extend beyond
        // the closing tick. Keep that original range for the second pass.
        const enclosingTick = !markdown && hasLinks ? new Map() : null;
        // An incomplete file example in a closed literal pair is still just
        // an example. Only the caller's existing path predicate can confirm it.
        const quotedFile = /^(?!\s)[^!\[\]]*\[[^\[\]]*\]\(([^\s\[\]()"']+)(?:[ \t]+(["'])[^"'\[\]()]+)?$/;
        // A file example is opaque to the outer label/target stacks. Remember
        // only where a real continuation could close, not a live title opener.
        const continuations = [];
        // A title can contain brackets or a tick. Do not take the opening
        // quote of another link's title as the end of this one.
        function titleClose(at, from = at) {
            quotedTitle.lastIndex = at;
            const match = quotedTitle.exec(text);
            if (!match || match[0].includes('](')) return 0;
            titleEnd.lastIndex = quotedTitle.lastIndex;
            if (!titleEnd.test(text)) return 0;
            const close = titleEnd.lastIndex;
            // Start outside the file's own pair. A title may cross whole
            // literals, but must not consume just the opener of another pair.
            for (let i = from; i < close; i++) {
                if (text[i] !== '`') continue;
                codeSpan.lastIndex = i;
                if (!codeSpan.test(text)) break;
                if (codeSpan.lastIndex > close) return 0;
                i = codeSpan.lastIndex - 1;
            }
            return close;
        }
        // A crossing target can quote a parenthesis, even with padding. If the
        // target ends before a separate span, leave that span's opener intact.
        const targetLiteral = /[^`\r\n]+`/y;
        const followingSpan = /`[^`\s](?:[^`\r\n]*[^`\s])?`/y;
        let span, targetDepth = 0;
        // Only delimiters on the same line can pair. A quoted delimiter is literal, not structural.
        for (let i = 0; i < text.length; i++) {
            const ch = text[i];
            if (ch === '`') {
                if (span && i === span.end - 1) {
                    span = undefined;
                    targetLiteral.lastIndex = i + 1;
                    if (targetDepth && targetLiteral.test(text)) {
                        const next = targetLiteral.lastIndex - 1;
                        const fragment = text.slice(i + 1, next);
                        followingSpan.lastIndex = next;
                        // A single quoted delimiter is always literal. If the
                        // next tick also starts a complete pair, consume that
                        // pair here so its end cannot steal a later opener.
                        if (/[()]/.test(fragment)) {
                            if (!followingSpan.test(text)) i = next;
                            else if (fragment.length === 1) i = followingSpan.lastIndex - 1;
                        }
                    }
                    continue;
                }
                codeSpan.lastIndex = i;
                if (!codeSpan.test(text)) {
                    if (!markdown && text[i + 1] !== '`') {
                        // A lone literal consumes just itself. Keep scanning for
                        // protected links and images later on this same line.
                        codeSpans?.set(i, i + 1);
                    } else i = lastOnLine(text, i);
                    continue;
                }
                const end = codeSpan.lastIndex;
                codeSpans?.set(i, end);
                // In a destination, a quoted ')' must stay opaque. Outside it,
                // track labels without exposing any action inside the pair.
                if (enclosingTick && !targetDepth) {
                    const body = text.slice(i + 1, end - 1);
                    if (body.includes('[')) {
                        const example = quotedFile.exec(body);
                        if (example && isFile?.(example[1])) {
                            // Don't parse example-local delimiters. A quoted title
                            // can cross the tick only if its actual terminator follows.
                            if (example[2]) {
                                const close = titleClose(i + 1 + body.lastIndexOf(example[2]), end);
                                if (close) {
                                    codeSpans?.set(i, close);
                                    i = close - 1;
                                    continue;
                                }
                            } else continuations.push({start: i, depth: parens.length});
                        } else {
                            span = { start: i, end };
                            continue;
                        }
                    }
                }
                i = end - 1;
                continue;
            }
            if (!hasLinks) continue;
            if (ch === '\\' && /[\\!()[\]]/.test(text[i + 1] || '')) { escaped.add(++i); continue; }
            if (ch === '\n' || ch === '\r') {
                brackets.length = parens.length = targetDepth = 0;
                continuations.length = 0;
                span = undefined;
                continue;
            }
            const open = parens.at(-1);
            const quote = (ch === '"' || ch === "'") && /[ \t]/.test(text[i - 1]);
            if (!span && (ch === ')' || quote) && continuations.at(-1)?.depth === parens.length) {
                const close = quote ? titleClose(i) : i + 1;
                if (close) {
                    codeSpans?.set(continuations.at(-1).start, close);
                    continuations.pop();
                    i = close - 1;
                    continue;
                }
            }
            if (quote && destinations.has(open)) {
                quotedTitle.lastIndex = i;
                const match = quotedTitle.exec(text);
                if (!match) {
                    i = lastOnLine(text, i);
                    continue;
                }
                titleEnd.lastIndex = quotedTitle.lastIndex;
                if (titleEnd.test(text)) {
                    titles.set(open, { start: i, value: (match[1] ?? match[2]).replace(/\\([\\"'])/g, '$1') });
                }
                i = quotedTitle.lastIndex - 1;
                continue;
            }
            if (ch === '[') {
                if (span && i < span.end) enclosingTick.set(i, span);
                brackets.push(i);
            } else if (ch === ']' && brackets.length) {
                pairs.set(brackets.pop(), i);
                if (text[i + 1] === '(') destinations.add(i + 1);
            } else if (ch === '(') {
                parens.push(i);
                if (destinations.has(i)) targetDepth++;
            } else if (ch === ')' && parens.length) {
                const start = parens.pop();
                if (destinations.has(start)) targetDepth--;
                pairs.set(start, i);
                // A trailing parenthesized title is distinct from a balanced URL component:
                // it needs whitespace before it and only whitespace up to the outer ')'.
                const outer = parens.at(-1);
                if (destinations.has(outer) && /[ \t]/.test(text[start - 1])) {
                    titleEnd.lastIndex = i + 1;
                    if (titleEnd.test(text)) titles.set(outer, { start, value: text.slice(start + 1, i) });
                }
            }
        }
        if (!hasLinks) return links;
        // Preserve ordinary path separators; remove only Markdown escapes on literal delimiters.
        const literal = (from, to) => {
            let value = '', start = from;
            for (let i = from; i < to; i++) if (escaped.has(i) && text[i] !== '\\') {
                value += text.slice(start, i - 1); start = i;
            }
            return value + text.slice(start, to);
        };
        for (let i = 0; i < text.length; i++) {
            if (text[i] !== '[') continue;
            const labelEnd = pairs.get(i);
            if (labelEnd === undefined || text[labelEnd + 1] !== '(') continue;
            const open = labelEnd + 1, close = pairs.get(open);
            const image = text[i - 1] === '!' && !escaped.has(i - 1);
            const start = i - Number(image);
            const pair = enclosingTick?.get(i);
            if (pair) {
                // A self-contained quoted example stays local to the pair. If
                // a target crosses the closing tick, skip the union, not just
                // the pair, so neither its label nor its body becomes a URL.
                if (close === undefined) {
                    unfinished?.add(pair.start);
                } else {
                    if (close >= pair.end) codeSpans?.set(pair.start, close + 1);
                    i = close;
                }
                continue;
            }
            if (close === undefined) {
                unfinished?.add(start);
                continue;
            }
            const title = titles.get(open);
            const link = { start, end: close + 1, image, label: literal(i + 1, labelEnd),
                href: literal(open + 1, title?.start ?? close).trim() };
            if (title) link.title = title.value;
            links.push(link);
            i = close;
        }
        return links;
    }
    if (typeof module !== 'undefined' && module.exports) module.exports = { scanMarkdownLinks };
    else globalThis.llsScanMarkdownLinks = scanMarkdownLinks;
})();
