import { useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { storageError } from '../bridge/storage';
import type { Provider, ProviderProps } from './preferences';

const failedCheck = '检查更新失败。当前版本未变，请稍后重试或查看发行页。';
const failedOpen = '无法打开发行页。未安装更新，请检查默认浏览器。';

/** Checks run on explicit request only. Neither returned tags nor page content can supply a URL. */
export function Releases() {
  const t = useText();
  const [busy, setBusy] = useState(false);
  const [update, setUpdate] = useState<{ version: string; newer: boolean }>();
  const [error, setError] = useState<Label>();
  const pending = useRef(false);
  async function request(open: boolean) {
    if (pending.current) return;
    pending.current = true; setBusy(true); setError(undefined);
    try {
      if (open) await invoke('open_releases');
      else {
        setUpdate(undefined);
        const next = await invoke<{ version: string; newer: boolean }>('check_update');
        if (!next?.version || typeof next.version !== 'string' || typeof next.newer !== 'boolean') throw new Error();
        setUpdate(next);
      }
    } catch { setError(open ? failedOpen : failedCheck); }
    finally { pending.current = false; setBusy(false); }
  }
  return <>
    <details className="release-notes"><summary>{t('版本说明')}</summary>
      <p>{t('聊天缩略图最高显示 200 像素，点击可查看大图。')} {t('任务执行时，图片预览显示在对应的 Read 步骤下方，不再一直占着聊天底部。')} {t('自定义 MCP 工具支持本机程序名或绝对路径，例如 uvx、python3 和 docker。')} {t('执行过程和最终答复的时间后会显示任务累计用时，不计排队、暂停和等待你回复的时间。')} {t('执行过程中的缓存命中率后会显示该次模型请求的完成时间。')} {t('聊天消息在「复制」旁显示本地日期和时间。复制时只复制正文。')} {t('从 Claude Code 恢复时会显示会话标题和加载进度。大记录在后台读取，已加载的会话可以先预览。')} {t('压缩模型与普通模型可分开设置和同步上下文长度。会话列表支持从 Claude Code 预览并恢复文字记录。')} {t('OpenAI Chat 和 Responses 的普通对话与工具回传会在请求头中使用同一会话 ID，方便网关复用同一服务实例，无需开启显式缓存。')} {t('Responses 请求会在请求头中标明 ZoneCode 版本，并将模型 ID 放在对话内容之前。')} {t('远程办公不再把电脑忙碌误判为休眠。远程停止或答题请求在等待回执名额时过期，电脑不会再执行。')} {t('Responses 普通聊天和工具回传使用同一会话标识，便于服务商复用缓存，不附带设备或账号标识。')} {t('「强制继续」会按当前界面语言发送一次「继续」，不重发原文或附件，也不改动草稿。')} {t('普通任务确认停止后，执行过程自动收起，队列继续执行下一项。没有排队任务时，可直接发送新消息。')} {t('「文件目录」工具栏只保留「本次修改」和刷新。点击 HTML 文件仍可预览。')} {t('新增模型默认使用 512000 个上下文 Token。可在引导页或「模型供应商」中修改，选择仅用于新模型或同步全部已有模型。')} {t('任务历史会保留原结果和结束补报的原因。点开完成通知只查看原执行的状态，不会重跑或审批。')} {t('项目请求卡片会显示发送和响应状态。重新添加已移除的目录时，可选择恢复或清空原有凭据。')} {t('断线后只补报原结果，不会重跑任务、恢复暂停的队列或重复提醒。')} {t('重复确认同一份语音草稿不会重复入队。可为空闲会话切换模型，查看共享任务正在使用的内置工具名称。')} {t('手机可预览和调整队列图片的顺序。电脑收齐图片后才会保存任务，中转文件过期不影响已保存的任务。')} {t('AI 可用一次性引用保存自动凭据。同一项目的新会话可获取新引用再更新。你手动更换值后，AI 不能再修改该凭据。')} {t('调试接口时，请在本机窗口填写凭据，不要发到聊天里。凭据按原值发送，结果不明时请在 MCP 工具中核对，不会自动重发。')} {t('使用 Responses 聊天时，新增的系统提醒会留在原位置，方便模型服务复用此前的缓存。')} {t('连接支持批量同步时，已授权的项目会分批登记。未收到确认时只重试受影响的项目，其他项目仍可使用。')} {t('可从聊天工具栏或设置管理项目凭据，按域名和来源筛选。两区共用本机加密存储，配置备份不包含凭据。')} {t('可在网页或小程序回答普通问题，也可单次允许或拒绝已核实的项目文档读写。其他操作仍在电脑上确认。切换会话或重置上下文后，请重新读取该区域的队列。')} {t('在网页或小程序打开「任务结果」，可查看当前会话最近 20 项共享任务的状态，阅读或复制已核实的最终回复。')} {t('网页和小程序通过同一队列提交任务。断线后会查询原提交，不会自动重发。停止只针对您看到的那次执行。')} {t('可以让 AI 定时唤醒：到点后自动在原会话发送消息，支持重复，重启后仍有效。需保持 ZoneCode 运行并打开该会话。')} {t('图片、视频和 PDF 可直接在右侧预览，不受 1 MiB 限制。能否显示取决于系统支持的格式。')} {t('AI 会把敏感数据保存到 .LLSOAI 目录。仓库还没有屏蔽它时，会自动加入 .gitignore。')} {t('右键点击「文件目录」中的文件或文件夹，可在访达或资源管理器中打开所在位置。')} {t('请求和错误会按日期和会话保存到 .LLSOAI/zonecode，密钥会先隐去，保留 7 天。这些文件只能拖入聊天，不能在应用中打开。')} {t('「文件目录」会显示 .LLSOAI 目录，敏感数据请保存在其中。仓库还没有屏蔽它时，可一键加入 .gitignore。')} {t('点开 .md 和 .html 文件默认显示预览，可用工具栏的「查看源码」切换。HTML 在隔离视图中运行，不能联网。')} {t('右键点击右侧标签，可关闭其他、右侧或全部标签。「浏览器」和「浏览器预览」不会被一起关闭，需点标签上的 ×。')} {t('右侧的「概览」固定在最左边，标签再多也不会被挤走。')} {t('从访达或资源管理器拖入聊天的文件和文件夹，也只添加路径，不再上传。粘贴的图片和用按钮选择的文件仍作为附件。')} {t('点击右侧「文件目录」中的文件，会在标签中打开。文件、文件夹和文件标签可拖入聊天，只添加路径，不发送内容。')} {t('右侧「浏览器」可模拟手机和平板的屏幕、触控和浏览器标识，支持横屏。AI 也可切换设备。')} {t('右侧「浏览器」的每个标签都是独立的浏览器，登录状态和数据互不相通。主工作区和并行任务区可同时打开多个。')} {t('内置浏览器支持上传和下载文件，下载的文件存到系统的「下载」文件夹。AI 上传项目外的文件前会先问您，可在「设置 → 安全」改为自动允许。')} {t('内置浏览器可由 AI 打开网页、点击输入、截图并查看内容和源码。右侧「浏览器」显示同一页面，您也可直接操作。')} {t('Anthropic 聊天沿用 CLI 的思考显示设置，支持的模型服务可在工具调用之间返回进度。')} {t('任务队列改为待办清单样式。悬停或聚焦任务行可查看结果或编辑等待中的任务。')}{t('CLI 停止后，核对并跳过的任务会在聊天中标为已跳过。可从暂停的队列重启 CLI，再点「继续」。重启不会重发任务。')} {t('选择聊天模型和缓存时长的下拉菜单跟随应用主题，支持键盘操作。')} {t('远程办公可查看目录由哪款应用管理，并把远程控制权切换到 ZoneCode。原应用还有任务时不会切换；它已离线或无法升级时，核对任务后可强制接管。')} {t('登录后，这台电脑会保持一条加密的远程连接，断线后自动恢复。可在「远程办公」中断开，重启后也不会自动连接。')} {t('已授权并打开的目录会随这条连接开放，手机可查看进度和提交任务。')} {t('断线期间完成的结果会分批补报，补报时仍可请求停止任务。')} {t('「远程办公」可总览本机所有项目的远程状态。未能送达手机的结果会列出原因，也可结束补报，本机结果不变。')} {t('聊天菜单可创建新会话并打开会话列表，原会话会保留。')} {t('按 VS Code、Cursor 和 .mcp.json 分页多选导入 MCP 工具，每次只导入当前来源。')} {t('内置 Playwright Core。首次设置必须安装完整版 Chromium，支持显示浏览器窗口和后台运行。')} {t('可以为每个工作区添加并测试 MCP 工具，内置 SSH、MySQL、SQL Server 和 Redis 模板，配置在本机加密保存。工具可按区域启用，也可复制到其他工作区，启用后可在聊天中直接使用。')} {t('内置网页读取工具 http_fetch，取代 CLI 的 WebFetch。联网搜索由所选模型服务完成，服务需支持该功能。')}</p>
    </details>
    <div className="settings-actions">
      <button disabled={busy || !isTauri()} onClick={() => request(false)}>{t('检查更新')}</button>
      <button disabled={busy || !isTauri()} onClick={() => request(true)}>{t('下载安装')}</button>
    </div>
    {error ? <p role="alert">{t(error)}</p> : update && <p role="status">{update.newer ? t('发现新版本 {version}。', { version: update.version }) : t('未发现更新的稳定版。')}</p>}
    <p>{isTauri() ? t('前往 GitHub 发行页，核对版本、签名和校验值后手动安装。') : t('浏览器预览 · 未连接桌面端')}</p>
  </>;
}

type Plan = { token: string; sourceVersion: number; rows: Provider[] };
const errors = {
  backup_config: '备份失败。原配置未变，请另选新文件。',
  preview_restore: '无法读取备份。原配置未变，请选择兼容的 ZoneCode 备份。',
  restore_config: '恢复未确认。请核对原配置和自动备份后重试。',
} as const;

/** Preview is native-owned. The confirmation contains a one-use token, never a file path or catalog. */
export function BackupSettings({ imported }: Pick<ProviderProps, 'imported'>) {
  const t = useText();
  const [plan, setPlan] = useState<Plan>();
  const [status, setStatus] = useState<Label>();
  const [error, setError] = useState<Label>();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  async function run(action: keyof typeof errors) {
    if (pending.current || (action === 'restore_config' && !plan)) return;
    pending.current = true; setBusy(true); setStatus(undefined); setError(undefined);
    try {
      if (action === 'backup_config') {
        if (await invoke<boolean>(action) === true) setStatus('备份已保存。');
      } else if (action === 'preview_restore') {
        const next = await invoke<Plan | null>(action);
        if (next === null) return;
        if (!next?.token || ![0, 1].includes(next.sourceVersion) || !Array.isArray(next.rows)) throw new Error();
        setPlan(next);
      } else {
        const rows = await invoke<Provider[]>(action, { token: plan!.token });
        if (!Array.isArray(rows)) throw new Error();
        imported(rows); setPlan(undefined); setStatus('已恢复模型配置。未测试连接，缺少的密钥需重新填写。');
      }
    } catch (reason) { setPlan(undefined); setError(storageError(reason, errors[action])); }
    finally { pending.current = false; setBusy(false); }
  }
  return <>
    <h3>{t('模型配置备份')}</h3>
    <section className="settings-card settings-copy import-review" aria-busy={busy} data-backup>
      <p>{t('仅含供应商、服务地址、模型和默认选择。不含密钥、项目、聊天或任务。')}</p>
      {plan && <>
        <strong>{t('恢复预览 · 格式 {version}', {version: plan.sourceVersion})}</strong>
        <p>{t('确认前请核对下方合并结果。恢复前自动备份，保留本机新增项，不测试连接。')}</p>
        {plan.rows.map(row => <section className="import-entry" key={row.id}>
          <strong>{row.name} · {row.protocol}</strong>
          <p>{row.baseUrl}</p><p>{row.modelDetails?.map(m => `${m.modelId} · ${m.settings.contextLength} tokens`).join(' / ') || row.models.join(' · ') || t('{count} 个模型', {count:0})}</p>
          {row.enabled === false && <p>{t('已停用')}</p>}
          {row.defaultModel && <p>{t('默认模型：{model}', {model:row.defaultModel})}</p>}
        </section>)}
        {!plan.rows.some(p => p.defaultModel) && <p>{t('未设置默认模型')}</p>}
      </>}
      {error && <p role="alert">{t(error)}</p>}
      {status && <p role="status">{t(status)}</p>}
      <div className="settings-actions">{plan ? <>
        <button disabled={busy} onClick={() => setPlan(undefined)}>{t('取消')}</button>
        <button className="filled" disabled={busy} onClick={() => run('restore_config')}>{t('确认恢复')}</button>
      </> : <>
        <button disabled={busy || !isTauri()} onClick={() => run('backup_config')}>{t('备份配置')}</button>
        <button disabled={busy || !isTauri()} onClick={() => run('preview_restore')}>{t('恢复配置')}</button>
      </>}</div>
    </section>
  </>;
}
