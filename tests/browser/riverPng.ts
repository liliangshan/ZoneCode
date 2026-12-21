import type { Page } from '@playwright/test';

/** Local, deterministic raster for visual checks. No network or model request. */
export async function riverPng(page: Page, portrait = false) {
  return page.evaluate(vertical => {
    const canvas = document.createElement('canvas');
    canvas.width = vertical ? 600 : 900; canvas.height = vertical ? 900 : 600;
    const ctx = canvas.getContext('2d')!;
    ctx.scale(canvas.width / 900, canvas.height / 600);
    const sky = ctx.createLinearGradient(0, 0, 0, 380);
    sky.addColorStop(0, '#80bcc9'); sky.addColorStop(1, '#ffe3b3');
    ctx.fillStyle = sky; ctx.fillRect(0, 0, 900, 600);
    ctx.fillStyle = '#fff5ce'; ctx.beginPath(); ctx.ellipse(570, 187, vertical ? 115 : 54, 54, 0, 0, 7); ctx.fill();
    for (const [color, d] of [
      ['#689497', 'M0 220L150 120L270 245L350 180L530 300L790 105L900 180V430H0Z'],
      ['#406e71', 'M0 270Q80 190 310 330L435 350L640 280L730 222L900 130V420H0Z'],
      ['#8ac3c3', 'M0 347H900V600H0Z'],
      ['#20505a', 'M0 200L190 352L410 375Q210 405 490 428Q-10 420 180 600H0Z'],
      ['#244854', 'M900 248L765 330L550 358Q950 386 611 442T823 600H900Z'],
    ] as const) { ctx.fillStyle = color; ctx.fill(new Path2D(d)); }
    ctx.fillStyle = '#ffefc1';
    for (let i=0; i<18; i++) ctx.fillRect(533 + 21 * Math.cos(i) - i * 2, 362 + i * 11, 33 + i * 2, 3);
    return canvas.toDataURL('image/png');
  }, portrait);
}
