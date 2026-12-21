// @ts-check
/** @file Preserve the visible part of a conversation across changes to the embedding pane. */

/** @typedef {{ bottom: true } | { row: Element, target: Element | Range, offset: number }} Anchor */

/** Locate the first visible row in a chronological transcript without scanning its full history.
 * @param {Element} list @param {number} top */
function firstVisible(list, top) {
  const rows = list.children;
  let low = 0;
  let high = rows.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    const row = rows[mid];
    if (!row) return;
    if (row.getBoundingClientRect().bottom <= top) low = mid + 1;
    else high = mid;
  }
  return rows[low];
}

/** A caret belongs to the iframe, so don't test it against the outer window's Text constructor.
 * @param {Node | null | undefined} node @returns {node is Text} */
function isText(node) {
  return node?.nodeType === 3;
}

/** For a long wrapped reply, preserve a character on the reading line, not a fraction of the document.
 * @param {Element} row @param {number} top @returns {Element | Range} */
function readingLine(row, top) {
  const doc = row.ownerDocument;
  const box = row.getBoundingClientRect();
  if (box.top >= top - 24 || box.bottom < top + 16) return row;
  const x = box.left + box.width / 3;
  const y = top + 12;
  try {
    const caret = doc.caretPositionFromPoint?.(x, y);
    let range = caret ? null : doc.caretRangeFromPoint?.(x, y);
    const node = caret ? caret.offsetNode : range?.startContainer;
    const offset = caret ? caret.offset : range?.startOffset;
    // Form controls report offsets in their value, not in their child list.
    // A hit on detached text or another message isn't a reading anchor either.
    if (!isText(node) || !node.isConnected || node.ownerDocument !== doc || !row.contains(node) ||
        !node.length || offset === undefined || !Number.isInteger(offset) || offset < 0 || offset > node.length) return row;
    if (caret) {
      range = doc.createRange();
      range.setStart(node, offset);
    }
    if (!range) return row;
    range.collapse(true);
    return range.getBoundingClientRect().height ? range : row;
  } catch {
    // A stale native hit can still fail while constructing or measuring the range.
    return row;
  }
}

/**
 * Keep one presentation-only anchor for this renderer. A resize may change every preceding row's
 * height. Native scroll offsets alone cannot track that, especially while opening the preview.
 * @param {HTMLElement} root @param {() => void} resizeComposer @param {AbortSignal} signal
 */
export function observeLayout(root, resizeComposer, signal) {
  const messages = root.querySelector('[data-role=messages]');
  const win = root.ownerDocument.defaultView;
  if (!messages || !win) throw new Error('Chat document is missing its layout context');
  const list = messages;
  let width = root.clientWidth;
  let height = root.clientHeight;
  let listHeight = list.clientHeight;
  /** @type {Anchor | undefined} */
  let anchor;
  /** @type {number | undefined} */
  let restoredTop;

  /** Ignore our own corrections: remembering a rounded offset each time accumulates drift in WebKit. */
  function remember() {
    if (width !== root.clientWidth || height !== root.clientHeight || listHeight !== list.clientHeight || !listHeight) return;
    if (list.scrollTop === restoredTop) return;
    restoredTop = undefined;
    if (list.scrollHeight - listHeight - list.scrollTop <= 2) {
      anchor = { bottom: true };
      return;
    }
    const top = list.getBoundingClientRect().top;
    const row = firstVisible(list, top);
    if (!row) return;
    const target = readingLine(row, top);
    anchor = { row, target, offset: target.getBoundingClientRect().top - top };
  }

  /** Refit the input only for pane changes, not for each arriving message or keystroke. */
  function reflow() {
    if (signal.aborted || !root.clientWidth || !root.clientHeight) return;
    if (width !== root.clientWidth || height !== root.clientHeight) {
      width = root.clientWidth;
      height = root.clientHeight;
      resizeComposer();
    }
    listHeight = list.clientHeight;
    if (!listHeight) return;
    if (anchor && 'bottom' in anchor) list.scrollTop = list.scrollHeight;
    else if (anchor && list.contains(anchor.row) &&
        (!('startContainer' in anchor.target) || anchor.row.contains(anchor.target.startContainer))) {
      const delta = anchor.target.getBoundingClientRect().top - list.getBoundingClientRect().top - anchor.offset;
      if (Math.abs(delta) > 0.5) list.scrollTop = Math.round(list.scrollTop + delta);
    } else {
      restoredTop = undefined;
      remember();
      return;
    }
    restoredTop = list.scrollTop;
  }

  // The list is still empty here. Let the initial resize capture the position after
  // history and the saved draft are restored, not a provisional bottom anchor.
  const observer = new win.ResizeObserver(reflow);
  observer.observe(root);
  observer.observe(list);
  list.addEventListener('scroll', remember, { passive: true, signal });
  signal.addEventListener('abort', () => { observer.disconnect(); anchor = undefined; }, { once: true });
}
