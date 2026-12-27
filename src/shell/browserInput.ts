/** Turns what the user does on the picture of a page into events for the page itself. `at` is the time of the action,
 * because events can arrive late and a page takes the speed of a swipe from it. */
export type PageEvent =
  | { kind: 'move'; x: number; y: number; at: number }
  | { kind: 'down' | 'up'; x: number; y: number; at: number; button: 'left' | 'middle' | 'right'; count: number }
  | { kind: 'wheel'; x: number; y: number; dx: number; dy: number }
  | { kind: 'key'; key: string }
  | { kind: 'text'; text: string };

type Key = { key: string; keyCode: number; isComposing: boolean; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean };
const editing = ['a', 'z', 'x', 'c', 'y'];

/** The Playwright name of a key. Nothing for text that arrives as input, and for shortcuts of the app. */
export function pageKey(e: Key): string | undefined {
  // An input method still works on this key. Its text follows.
  if (e.isComposing || e.keyCode === 229) return;
  const command = e.ctrlKey || e.metaKey;
  if ([...e.key].length === 1) {
    if (command) return !e.altKey && editing.includes(e.key.toLowerCase())
      ? `${e.ctrlKey ? 'Control+' : 'Meta+'}${e.shiftKey ? 'Shift+' : ''}${e.key.toLowerCase()}` : undefined;
    // Accented letters and Option characters have no key of their own.
    return !e.altKey && /^[ -~]$/.test(e.key) ? e.key : undefined;
  }
  if (!/^(Enter|Tab|Escape|Backspace|Delete|Home|End|PageUp|PageDown|Arrow(Up|Down|Left|Right))$/.test(e.key)) return;
  return `${e.ctrlKey ? 'Control+' : ''}${e.metaKey ? 'Meta+' : ''}${e.altKey ? 'Alt+' : ''}${e.shiftKey ? 'Shift+' : ''}${e.key}`;
}

/** Only the last of several moves counts, and turns of the wheel add up. */
export function enqueue(queue: PageEvent[], next: PageEvent) {
  const last = queue.at(-1);
  if (next.kind === 'move' && last?.kind === 'move') queue[queue.length - 1] = next;
  else if (next.kind === 'wheel' && last?.kind === 'wheel') queue[queue.length - 1] = { ...next, dx: last.dx + next.dx, dy: last.dy + next.dy };
  else queue.push(next);
}

/** What people type into an address bar. Development servers have no certificate. */
export function pageAddress(text: string): string | undefined {
  const value = text.trim();
  if (!value || /\s/.test(value)) return;
  const local = /^(localhost|\[[\da-f:]+\]|\d{1,3}(\.\d{1,3}){3})(:\d+)?([/?#]|$)/i.test(value);
  const full = /^https?:\/\//i.test(value) ? value : /^[a-z][a-z\d+.-]*:(?!\d)/i.test(value) ? '' : `${local ? 'http' : 'https'}://${value}`;
  try { return new URL(full).href; } catch { return; }
}
