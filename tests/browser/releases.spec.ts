import { expect, test, type Page } from '@playwright/test';
import manifest from '../../package.json' with { type: 'json' };

const { version } = manifest;

/** Exercise real main-window controls, replacing only the native boundary. No external network or picker. */
async function settings(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', err => errors.push(err.message));
  page.on('request', req => {
    if (/^https?:/.test(req.url()) && new URL(req.url()).hostname !== '127.0.0.1') errors.push('unexpected remote request');
  });
  const commands: { name: string; args: unknown }[] = [];
  let checks = 0, previews = 0, backups = 0, commits = 0;
  const row = { id: crypto.randomUUID(), name: '临时工作区 · ' + 'Example-'.repeat(9), protocol: 'anthropic',
    enabled: true, baseUrl: 'https://fixture.invalid/v1', models: ['legacy-model'], defaultModel: 'legacy-model', revision: crypto.randomUUID() };
  const tokens = [crypto.randomUUID(), crypto.randomUUID(), crypto.randomUUID()];
  await page.exposeFunction('releaseIPC', async (name: string, args?: unknown) => {
    if (name === 'list_projects') return { projects: [], setup: { finished: true } };
    if (name === 'load_preferences') return null;
    if (name === 'list_providers' || name === 'diagnostics') return [];
    commands.push({ name, args });
    if (name === 'check_update') {
      checks++;
      if (checks === 1) throw new Error('private network details');
      return checks === 2 ? { newer: false, version } : { newer: true, version: '0.10.0' };
    }
    if (name === 'open_releases') return;
    if (name === 'backup_config') return ++backups > 1;
    if (name === 'preview_restore') {
      if (++previews === 1) return null;
      if (previews === 2) throw '当前版本不支持此数据格式，原文件未改动。请用兼容版本打开。';
      return { token: tokens[previews-3], sourceVersion: 0, rows: [row] };
    }
    if (name === 'restore_config') {
      if (++commits === 1) throw new Error('private file details');
      return [row];
    }
    errors.push(name); throw new Error('Unexpected IPC');
  });
  await page.addInitScript(() => {
    if (window === top) Object.assign(window, { isTauri: true, __TAURI_INTERNALS__: { invoke: Reflect.get(window, 'releaseIPC') } });
  });
  await page.setViewportSize({ width: 1140, height: 846 });
  await page.goto('/');
  await page.locator('.gear-anchor > button').click();
  await page.locator('[data-menu=settings]').click();
  const modal = page.locator('.settings-dialog');
  const button = (name: string) => modal.getByRole('button', { name, exact: true });
  return { modal, button, commands, errors, tokens, row };
}

test('About: offline notes, explicit check, one failure, retry, stable result and fixed download action', async ({page}, info) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  const { modal, button, commands, errors } = await settings(page);
  await button('通用').hover();
  await modal.screenshot({ path: info.outputPath('reference.png') });
  await button('关于').click();
  await expect(modal).toContainText(`ZoneCode ${version} · 测试版 · 无发行签名`);
  await modal.locator('.release-notes summary').press('Enter');
  await expect(modal.locator('.release-notes p')).toBeVisible();
  await expect(modal.locator('.release-notes p')).toContainText('从 Claude Code 恢复时会显示会话标题和加载进度。');
  await expect(modal.locator('.release-notes p')).toContainText('压缩模型与普通模型可分开设置和同步上下文长度。会话列表支持从 Claude Code 预览并恢复文字记录。');
  await expect(modal.locator('.release-notes p')).toContainText('OpenAI Chat 和 Responses 的普通对话与工具回传会在请求头中使用同一会话 ID');
  await modal.screenshot({ path: info.outputPath('notes.png') });
  await expect(modal.locator('.release-notes')).toContainText('Responses 请求会在请求头中标明 ZoneCode 版本，并将模型 ID 放在对话内容之前。');
  await expect(modal.locator('.release-notes')).toContainText('远程办公不再把电脑忙碌误判为休眠。');
  await expect(modal.locator('.release-notes')).toContainText('Responses 普通聊天和工具回传使用同一会话标识');
  await expect(modal.locator('.release-notes')).toContainText('「强制继续」会按当前界面语言发送一次「继续」');
  await expect(modal.locator('.release-notes')).toContainText('普通任务确认停止后，执行过程自动收起，队列继续执行下一项。没有排队任务时，可直接发送新消息。');
  await expect(modal.locator('.release-notes')).toContainText('「文件目录」工具栏只保留「本次修改」和刷新。');
  await expect(modal.locator('.release-notes')).toContainText('新增模型默认使用 512000 个上下文 Token');
  await expect(modal.locator('.release-notes')).toContainText('重新添加已移除的目录时，可选择恢复或清空原有凭据。');
  await expect(modal.locator('.release-notes')).toContainText('同一项目的新会话可获取新引用再更新。你手动更换值后，AI 不能再修改该凭据。');
  await expect(modal.locator('.release-notes')).toContainText('凭据按原值发送，结果不明时请在 MCP 工具中核对，不会自动重发');
  await expect(modal.locator('.release-notes')).toContainText('可以为每个工作区添加并测试 MCP 工具');
  await expect(modal.locator('.release-notes')).toContainText('启用后可在聊天中直接使用');
  await expect(modal.locator('.release-notes')).toContainText('未收到确认时只重试受影响的项目');
  await expect(modal.locator('.release-notes')).toContainText('可在网页或小程序回答普通问题，也可单次允许或拒绝已核实的项目文档读写');
  await expect(modal.locator('.release-notes')).toContainText('切换会话或重置上下文后，请重新读取该区域的队列');
  await expect(modal.locator('.release-notes')).toContainText('任务历史会保留原结果和结束补报的原因。点开完成通知只查看原执行的状态，不会重跑或审批。');
  await expect(modal.locator('.release-notes')).toContainText('断线后只补报原结果，不会重跑任务、恢复暂停的队列或重复提醒。');
  await expect(modal.locator('.release-notes')).toContainText('重复确认同一份语音草稿不会重复入队');
  await expect(modal.locator('.release-notes')).toContainText('电脑收齐图片后才会保存任务，中转文件过期不影响已保存的任务');
  await expect(modal.locator('.release-notes')).toContainText('阅读或复制已核实的最终回复');
  await expect(modal.locator('.release-notes')).toContainText('断线后会查询原提交，不会自动重发');
  await expect(modal.locator('.release-notes')).toContainText('手机可查看进度和提交任务');
  await expect(modal.locator('.release-notes')).toContainText('首次设置必须安装完整版 Chromium');
  await expect(modal.locator('.release-notes')).toContainText('每次只导入当前来源');
  expect(commands).toEqual([]);
  await button('检查更新').click();
  await expect(modal.getByRole('alert')).toHaveCount(1);
  await expect(modal.getByRole('alert')).toContainText('当前版本未变');
  await expect(modal).not.toContainText('private network');
  await button('检查更新').click();
  await expect(modal).toContainText('未发现更新的稳定版');
  await expect(modal.getByRole('alert')).toHaveCount(0);
  await button('检查更新').click();
  await expect(modal).toContainText('发现新版本 0.10.0');
  await button('下载安装').hover();
  await modal.screenshot({path:info.outputPath('about.png')});
  await button('下载安装').click();
  await expect.poll(() => commands.map(c => c.name)).toEqual(['check_update','check_update','check_update','open_releases']);
  for (const cmd of commands) expect(cmd.args ?? {}).toEqual({});
  await expect(modal).not.toContainText('安装成功');
  expect(errors).toEqual([]);
});

test('About: long unsigned-build label and release notes fit at 320 px', async ({ page }, info) => {
  await page.setViewportSize({ width: 1060, height: 800 });
  await page.goto('/');
  await page.locator('.gear-anchor > button').click();
  await page.locator('[data-menu=settings]').click();
  const modal = page.locator('.settings-dialog');
  await modal.locator('[data-preference=language]').selectOption('de');
  await modal.locator('.settings-segments').last().locator('button').last().click();
  await page.setViewportSize({ width: 320, height: 750 });
  await modal.locator('[data-category=about]').click();
  const label = modal.locator('.settings-copy > strong');
  await expect(label).toHaveText(`ZoneCode ${version} · Testversion · Ohne Herausgebersignatur`);
  const notes = modal.locator('.release-notes summary');
  await notes.hover();
  await notes.press('Enter');
  await expect(modal.locator('.release-notes p')).toBeVisible();
  await expect(modal.locator('.release-notes p')).toContainText('OpenAI Chat und Responses senden für jedes Gespräch und die zugehörigen Werkzeugergebnisse dieselbe Sitzungs-ID im Header.');
  await expect(modal.locator('.release-notes p')).toContainText('Wenn Sie den Wert selbst ersetzen, kann die KI diese Zugangsdaten nicht mehr ändern.');
  await expect(modal.locator('.release-notes p')).toContainText('Warteschlangen bleiben pausiert');
  await expect(modal.locator('.release-notes p')).toContainText('Geprüfte Antworten können Sie lesen oder kopieren.');
  await expect(modal.locator('.release-notes p')).toContainText('Nur der angezeigte Lauf wird gestoppt.');
  await expect(label).toBeInViewport({ ratio: 1 });
  for (const el of [modal, label, modal.locator('.settings-content'), modal.locator('.settings-copy')]) {
    expect(await el.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
  }
  await page.screenshot({ path: info.outputPath('unsigned-narrow.png') });
});

test('Backup: cancel, reject future data, preview and retry with a fresh token at 320 px', async ({page}, info) => {
  await page.emulateMedia({ colorScheme: 'light' });
  const { modal, button, commands, errors, tokens, row } = await settings(page);
  await button('数据与日志').click();
  const card = modal.locator('[data-backup]');
  await button('备份配置').click(); await expect(button('备份配置')).toBeEnabled();
  await expect(card.getByRole('status')).toHaveCount(0);
  await button('备份配置').click(); await expect(card.getByRole('status')).toContainText('备份已保存');
  await button('恢复配置').click(); await expect(button('恢复配置')).toBeEnabled();
  await expect(card.getByRole('status')).toHaveCount(0);
  await button('恢复配置').click(); await expect(card.getByRole('alert')).toContainText('原文件未改动');
  await expect(button('确认恢复')).toHaveCount(0);
  await button('恢复配置').click(); await expect(card).toContainText('恢复预览 · 格式 0');
  await expect(card).toContainText(row.name); await expect(card).toContainText('默认模型：legacy-model');
  await button('确认恢复').hover(); await modal.screenshot({path:info.outputPath('preview.png')});
  await button('取消').click(); await expect(card.locator('.import-entry')).toHaveCount(0);
  expect(commands.some(c=>c.name==='restore_config')).toBe(false);
  await button('恢复配置').click(); await button('确认恢复').click();
  await expect(card.getByRole('alert')).toHaveCount(1); await expect(card.getByRole('alert')).toContainText('自动备份');
  await expect(card).not.toContainText('private file'); await expect(card.getByRole('status')).toHaveCount(0);
  await page.setViewportSize({ width:320, height:690 });
  await button('恢复配置').click(); await button('确认恢复').hover();
  await expect(button('确认恢复')).toBeInViewport({ ratio:1 });
  for (const el of [card,modal.locator('.settings-content')]) expect(await el.evaluate(node=>node.scrollWidth-node.clientWidth)).toBeLessThanOrEqual(1);
  await page.screenshot({ path:info.outputPath('narrow.png') });
  await button('确认恢复').click(); await expect(card.getByRole('status')).toContainText('未测试连接');
  await button('模型供应商').click(); await expect(modal.locator('.provider-row')).toHaveAttribute('title',row.name);
  expect(commands.filter(c=>c.name==='restore_config').map(c=>c.args)).toEqual([{token:tokens[1]},{token:tokens[2]}]);
  expect(errors).toEqual([]);
});
