import { expect, type FrameLocator, type TestInfo } from '@playwright/test';

// One ordinary reference, one escaped opener and an unclosed destination in
// both surfaces. Never compare the desktop palette with the other host's.
const long = 'https://docs.invalid/' + 'long-path-'.repeat(14);
const lines = [`A · [Guide](${long}) · end`, `B · \\![Guide](${long}) · end`,
  `C · \\![Guide](${long}`, `D · [${'long-label-'.repeat(9)}](${long})`];
const text = lines.join('\n');
export const linkSample = [
  { id: 'body', kind: 'text', text: `${text}\n\n\`\`\`ts\n${'word '.repeat(48)}\n\`\`\`` },
  { id: 'tool', kind: 'tool', tool: { name: 'Read', status: 'success', input: { file_path: 'sample' }, resultText: text } },
];

export async function linkLayout(frame: FrameLocator, language: string, info: TestInfo,
    resize: (width: number, theme: 'light' | 'dark') => Promise<void>) {
  const row = frame.locator('[data-id=sample]'), input = frame.locator('[data-role=composer]');
  const toggle = row.locator('.toolSummary_ZUQaOA');
  await expect(frame.locator('html')).toHaveAttribute('lang', language);
  await toggle.hover(); await toggle.press('Space');
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await input.fill('first\nsecond');
  await input.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(1, 7));
  const body = row.locator('[data-segment-id=body]'), tool = row.locator('.toolResultMarkdown_ZUQaOA');
  await expect(tool).toBeVisible();
  const failures: string[] = [];
  for (const width of [320, 760]) for (const theme of ['light', 'dark'] as const) {
    await resize(width, theme);
    await expect(frame.locator('html')).toHaveAttribute('data-theme', theme);
    await expect.poll(() => frame.locator('[data-chat-view]').evaluate(el => el.clientWidth)).toBe(width);
    // Let the iframe's ResizeObserver restore its reading anchor before hit testing.
    await row.evaluate(el => new Promise<void>(resolve => {
      const win = el.ownerDocument.defaultView!;
      win.requestAnimationFrame(() => win.requestAnimationFrame(() => resolve()));
    }));
    const shot = language === 'ja' && (width === 320 ? theme === 'light' : theme === 'dark');
    for (const [surface, root] of [['body', body], ['tool', tool]] as const) {
      const ps = root.locator('p');
      await expect(ps).toHaveCount(4);
      const hover = async (i: number) => {
        const a = ps.nth(i).locator('a');
        // Focus may scroll either the tool or the outer list. Move the mouse last
        // and verify the pseudo-state before comparing the two anchors.
        await a.focus(); await a.hover(); await expect(a).toBeFocused();
        await expect(a).toHaveCSS('text-decoration-line', 'underline');
        return a.evaluate(el => {
          if (!el.matches(':hover:focus')) throw new Error('link lost hover or focus');
          const s = getComputedStyle(el);
          return [s.fontSize, s.lineHeight, s.color, s.textDecorationLine, s.padding, s.borderWidth, s.outlineStyle];
        });
      };
      const adjacent = await hover(0);
      expect(await hover(1)).toEqual(adjacent);
      const m = await root.evaluate((el, { long, lines }) => {
        const doc = el.ownerDocument, p = Array.from(el.querySelectorAll('p'));
        const overflow = Math.max(...[doc.documentElement, doc.querySelector('[data-chat-view]')!,
          el.closest('[data-role=messages]')!, el.closest('[data-id=sample]')!, el, ...p].map(n => n.scrollWidth - n.clientWidth));
        const a = p[1]!.querySelector('a')!, s = getComputedStyle(p[1]!);
        const code = el.querySelector('pre');
        if (code) code.scrollLeft = 32;
        const aligned = p.every(n => Math.abs(n.getBoundingClientRect().left - p[0]!.getBoundingClientRect().left) <= 1);
        return { overflow, aligned, margin: s.marginBottom, pad: s.padding, border: s.borderWidth,
          localScroll: !code || (code.scrollLeft > 0 && getComputedStyle(code).overflowX === 'auto'),
          controls: p.map(n => n.querySelectorAll('a, img, button, [role=link]').length),
          label: a.textContent === 'Guide' && a.getAttribute('href') === long && p[1]!.textContent === 'B · \\!Guide · end',
          literal: p[2]!.textContent === lines[2], long: p[3]!.querySelector('a')?.href === long,
          height: Math.round(el.getBoundingClientRect().height) };
      }, { long, lines });
      console.log('Z58:' + JSON.stringify({ surface, language, width, theme, adjacent, ...m }));
      if (shot) await root.screenshot({path:info.outputPath(`${surface}-${width}.png`), animations:'disabled'});
      if (m.overflow > 1 || !m.aligned || !m.localScroll || !m.label || !m.literal || !m.long || m.controls.join() !== '1,1,0,1') {
        failures.push(`${width}/${theme}/${surface}`);
      }
    }
  }
  expect(await input.evaluate((el: HTMLTextAreaElement) => el.value === 'first\nsecond' && el.selectionStart === 1 && el.selectionEnd === 7)).toBe(true);
  await toggle.press('Enter'); await expect(toggle).toHaveAttribute('aria-expanded', 'false'); await expect(toggle).toBeFocused();
  expect.soft(failures).toEqual([]);
}
