import { test, expect, type Page } from '@playwright/test';

async function open(page: Page, narrow = false, legacy = false) {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('request', r => { if (/^https?:/.test(r.url()) && new URL(r.url()).hostname !== '127.0.0.1') errors.push('external request'); });
  await page.addInitScript(({de, legacy}) => {
    if (window !== top) return;
    if (de) localStorage.setItem('zonecode.language', 'de');
    const state: any = { revision: crypto.randomUUID(), profiles: [], active: null, inline: [] };
    if (legacy) {
      state.active = 'legacy';
      state.profiles.push({ id:'legacy', needsKey:true, hasKeys:false, access:null, expires:null, config:{ name:'Bucket '.repeat(8).trim(), kind:'aws-s3', bucket:'example-bucket', region:'us-east-1', prefix:'images/', endpoint:'', pathStyle:false, ttl:60, onFailure:'inline' } });
    }
    const fixture = { ops: [] as string[], pending: false, fail: false, done: () => {} };
    Object.assign(window, { cloudFixture: fixture, isTauri: true, __TAURI_INTERNALS__: {
      async invoke(cmd: string, args: any) {
        if (cmd === 'list_projects') return { projects: [], setup: { finished: true } };
        if (cmd === 'load_preferences') return null;
        if (cmd === 'save_preferences') return true;
        if (cmd === 'list_providers') return [{ id: 'one', name: 'Model service', enabled: true, protocol: 'anthropic', models: ['local'] }];
        if (cmd === 'runtime_versions') return { components: [null,null,null], coreVersion:'1.61.1',chromium:null,browser:null,updated:false };
        if (cmd !== 'cloud_settings') throw Error('unexpected command');
        const { action: a, revision } = args.request;
        fixture.ops.push(a.op);
        if (a.op === 'list' || a.op === 'cancel') return structuredClone(state);
        if (revision !== state.revision) throw 'CONFLICT';
        if (a.op === 'test') {
          if (fixture.fail) throw 'DENIED';
          if (fixture.pending) await new Promise<void>(r => { fixture.done = r; });
          return { ...structuredClone(state), proof: 'native-proof', access: a.draft.config.kind === 'tencent-cos' ? 'public' : 'signed' };
        }
        if (a.op === 'save') {
          const d = a.draft;
          if ('keys' in d.config || 'proof' in d.config || (d.keep && d.keys)) throw Error('credentials in config');
          const access = a.proof === 'native-proof' ? (d.config.kind === 'tencent-cos' ? 'public' : 'signed') : null;
          state.profiles = state.profiles.filter((p: any) => p.id !== d.id);
          if (state.active === d.id && !d.keep) state.active = null;
          state.profiles.push({ id: d.id ?? crypto.randomUUID(), config: d.config, hasKeys: !!d.keys || d.keep, access, expires: null });
        } else if (a.op === 'enable') state.active = a.id;
        else if (a.op === 'inline') state.inline = a.enabled ? [a.id] : [];
        else if (a.op === 'remove') {state.profiles = state.profiles.filter((p: any) => p.id !== a.id); if (state.active === a.id) state.active = null;}
        else throw Error('bad op');
        state.revision = crypto.randomUUID();return structuredClone(state);
      },
    } });
  }, {de:narrow,legacy});
  await page.setViewportSize({ width: 1060, height: 780 });
  await page.emulateMedia({ colorScheme: narrow ? 'light' : 'dark' });
  await page.goto('/');
  await page.locator('.gear-anchor > button').click();await page.locator('[data-menu=settings]').click();
  if (narrow) await page.locator('[data-preference=language]').selectOption('de');
  await page.locator('[data-category=providers]').click();await page.locator('[data-launch=add]').hover();
  await page.locator('[data-category=cloud]').click();
  if (narrow) await page.setViewportSize({ width: 320, height: 590 });
  const add = page.locator('[data-add-connection]'), dialog = page.locator('.cloud-dialog');
  const choose = async (name: string, index: number) => {
    await page.locator(`button[name=${name}]`).click();await page.getByRole('option').nth(index).click();
  };
  const fill = async (n: number) => {
    await add.hover();await add.click();if (n) await choose('kind', n);
    await dialog.locator('[name=name]').fill(n === 1 ? 'COS Test' : 'Storage ' + n);
    await dialog.locator('[name=bucket]').fill('image-box-12345');
    if (n === 3) await dialog.locator('[name=endpoint]').fill('https://objects.example.com');
    for (const key of ['access', 'secret']) await dialog.locator(`[name=${key}]`).fill('fixture');
  };
  return { add, dialog, choose, fill, errors, probe: dialog.locator('[data-probe]'), save: dialog.locator('[type=submit]'), toggle: page.locator('.cloud-settings [role=switch]').first() };
}

test('global image link delivery requires a verified connection and explicit confirmation', async ({ page }, info) => {
  const { add, dialog, fill, choose, errors, probe, save, toggle } = await open(page);
  await expect(toggle).toBeDisabled();await fill(1);await expect(dialog.locator('input[type=password]')).toHaveCount(2);
  await probe.hover();await probe.click();await expect(dialog.getByRole('status')).toHaveText('测试通过，请点击保存。');await expect(dialog.locator('[name=ttl]')).toHaveCount(0);
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('editor.png') });
  await save.click();await expect(dialog).toHaveCount(0);await expect(add).toBeFocused();await expect(toggle).not.toBeChecked();
  await toggle.press('Space');await expect(dialog).toContainText('任何拿到链接');await page.keyboard.press('Escape');await expect(toggle).not.toBeChecked();
  await toggle.click();await dialog.locator('.filled').click();await expect(toggle).toBeChecked();
  await page.locator('.cloud-row').getByText('编辑').click();await expect(dialog.locator('input[type=password]')).toHaveCount(0);
  await dialog.locator('[name=bucket]').fill('another-12345');await expect(dialog.locator('[name=access]')).toHaveValue('');await page.keyboard.press('Escape');
  await fill(2);await probe.click();await expect(dialog.getByRole('status')).toBeVisible();await save.click();
  await expect(page.locator('.cloud-row')).toHaveCount(2);await choose('destination', 1);await dialog.locator('.filled').click();
  await expect(page.locator('.cloud-row').nth(1)).toContainText('全局使用中');await page.locator('.cloud-settings [role=switch]').last().click();
  await page.locator('[data-category=general]').click();await page.locator('[data-category=cloud]').click();await expect(toggle).toBeChecked();
  await expect(page.locator('.cloud-settings [role=switch]').last()).toBeChecked();
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('global.png') });
  await toggle.click();await expect(toggle).not.toBeChecked();await page.locator('.cloud-row').last().getByText('移除连接').click();await dialog.locator('.catalog-danger').click();
  await expect(page.locator('.cloud-row')).toHaveCount(1);expect(errors).toEqual([]);
});

test('probe failure, cancellation, stale results and unverified drafts', async ({ page }) => {
  const { dialog, fill, errors, probe, save, toggle } = await open(page);await fill(0);
  await page.evaluate(() => { Reflect.get(window,'cloudFixture').fail = true; });await probe.click();await expect(dialog.getByRole('alert')).toContainText('访问被拒绝');
  await page.evaluate(() => { Object.assign(Reflect.get(window,'cloudFixture'),{fail:false,pending:true}); });await probe.click();await expect(save).toBeDisabled();
  await dialog.locator('[name=name]').fill('changed');await expect(save).toBeEnabled();
  await page.evaluate(() => Reflect.get(window,'cloudFixture').done());await expect(dialog.getByRole('status')).toHaveCount(0);
  await save.click();await expect(toggle).toBeDisabled();await expect(page.locator('.cloud-row')).toContainText('未验证');
  expect(await page.evaluate(() => Reflect.get(window,'cloudFixture').ops)).toContain('cancel');expect(errors).toEqual([]);
});

test('320px German storage editor and temporary credentials remain reachable', async ({ page }, info) => {
  const { dialog, fill, choose, errors, save } = await open(page,true);await fill(3);await choose('addressing',1);await choose('mode',1);
  await expect(dialog.locator('input[type=password]')).toHaveCount(3);await dialog.locator('[name=expires]').scrollIntoViewIfNeeded();
  await save.scrollIntoViewIfNeeded();await expect(save).toBeInViewport();
  await expect(page.locator('html')).toHaveAttribute('lang', /^de/);
  for (const css of ['.settings-content','.cloud-settings','.cloud-dialog','.cloud-dialog form','.cloud-dialog .settings-actions']) {
    expect(await page.locator(css).evaluate(el => el.scrollWidth - el.clientWidth),css).toBeLessThanOrEqual(1);
  }
  if (info.project.name === 'chromium') await page.screenshot({ path: info.outputPath('narrow.png') });expect(errors).toEqual([]);
});


test('vault: a legacy cloud connection needs fresh keys and verification', async ({page},info) => {
  const { dialog, errors, toggle, probe, save } = await open(page,true,true);
  const settings=page.locator('.cloud-settings');
  await expect(settings).toContainText('Bildversand pausiert');
  await expect(settings).toContainText('Schlüssel erneut eingeben');
  await expect(toggle).toBeChecked();
  await page.locator('.cloud-row button').first().hover();
  await page.screenshot({path:info.outputPath('vault-cloud.png')});
  expect(await settings.evaluate(el=>el.scrollWidth-el.clientWidth)).toBeLessThanOrEqual(1);
  await page.locator('.cloud-row button').first().click();
  await expect(dialog.locator('[name=bucket]')).toHaveValue('example-bucket');
  for(const key of ['access','secret']) {
    const field=dialog.locator(`[name=${key}]`); await expect(field).toHaveValue(''); await field.fill('fixture');
  }
  await probe.click(); await expect(dialog.getByRole('status')).toBeVisible(); await save.click();
  await expect(dialog).toHaveCount(0); await expect(toggle).not.toBeChecked(); await expect(toggle).toBeEnabled();
  expect(errors).toEqual([]);
});
