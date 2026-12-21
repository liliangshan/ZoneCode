import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { VaultNotice } from './VaultNotice';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { Dropdown } from '../shell/Dropdown';
import type { ProviderProps } from './preferences';
import './cloud.css';

const regions = { 'aws-s3': 'us-east-1', 'tencent-cos': 'ap-guangzhou', 'aliyun-oss': 'oss-cn-hangzhou', 's3-compatible': 'auto' };
type Kind = keyof typeof regions;
type Access = 'signed' | 'public';
type Config = { name: string; kind: Kind; bucket: string; region: string; prefix: string; endpoint: string;
  pathStyle: boolean; ttl: number; onFailure: 'inline' | 'stop' };
type Row = { id: string; config: Config; hasKeys: boolean; needsKey?: boolean; access: Access | null; expires: number | null };
type View = { revision: string; profiles: Row[]; active: string | null; inline: string[]; proof?: string; access?: Access };
type Mode = 'keep' | 'clear' | 'long' | 'temp';
type Panel = { kind: 'edit'; row?: Row } | { kind: 'remove' | 'enable'; row: Row };
const defaults: Config = { name: '', kind: 'aws-s3', bucket: '', region: regions['aws-s3'], prefix: 'llsoai/images/', endpoint: '', pathStyle: false, ttl: 60, onFailure: 'inline' };
const errors: Record<string, Label> = {
  KEYS: '请检查凭据和到期时间。更换端点须重新输入密钥。', INVALID: '请检查存储桶、区域、前缀及 HTTPS 端点。',
  BUCKET: '找不到存储桶，请核对桶名。', REGION: '请核对存储桶所在区域和端点。', DENIED: '访问被拒绝，请检查该前缀的读写权限。',
  CONFLICT: '其他窗口已修改设置，请刷新后再保存。', TIMEOUT: '测试超时，请检查网络后重试。', VERIFY: '未能验证上传的测试图片，请检查对象内容和读取策略。',
  RETIRED: '设置已更改，但无法移除旧凭据。',
};
function issue(error: unknown): Label { return typeof error === 'string' && Object.hasOwn(errors, error) ? errors[error]! : '操作失败，请刷新后重试。'; }
function call(action: Record<string, unknown>, revision?: string) {
  return invoke<View>('cloud_settings', { request: { action, revision } });
}
function services(t: ReturnType<typeof useText>): Record<Kind, string> {
  return { 'aws-s3': 'AWS S3', 'tencent-cos': 'Tencent COS', 'aliyun-oss': 'Aliyun OSS', 's3-compatible': t('自定义 S3 兼容存储') };
}
function Modal({ children, close, busy }: { children: ReactNode; close: () => void; busy: boolean }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  return <dialog className="panel-dialog model-editor cloud-dialog" ref={dialog} aria-labelledby="cloud-title"
    onKeyDown={e => e.stopPropagation()} onCancel={e => { e.preventDefault(); e.stopPropagation(); if (!busy) close(); }}>{children}</dialog>;
}
function destination(c: Config) { return [c.kind, c.endpoint, c.pathStyle, c.bucket, c.region, c.prefix].join('\n'); }
function expired(row: Row) { return !!row.expires && row.expires <= Date.now() / 1000 + 60; }
function Editor({ view, row, update, close, refresh }: {
  view: View; row?: Row; update: (next: View) => void; close: () => void; refresh: () => void;
}) {
  const t = useText();
  const [c, set] = useState(row?.config ?? defaults);
  const [mode, setMode] = useState<Mode>(row?.hasKeys ? 'keep' : 'long');
  const [error, setError] = useState<Label>();
  const [receipt, setReceipt] = useState<View>();
  const [testing, test] = useState(false);
  const [saving, save] = useState(false);
  const pending = useRef<string | null>(null);
  const form = useRef<HTMLFormElement>(null);
  const canKeep = row?.hasKeys && destination(c) === destination(row.config);
  const access = receipt?.access ?? (canKeep && mode === 'keep' ? row?.access : null);
  const service = services(t);
  const custom = c.kind === 's3-compatible', cos = c.kind === 'tencent-cos', oss = c.kind === 'aliyun-oss';
  function cancelTest() {
    const id = pending.current;
    pending.current = null;
    if (id) void call({ op: 'cancel', id }).catch(() => {});
  }
  useEffect(() => cancelTest, []);
  function invalidate() { cancelTest(); test(false); setError(undefined); setReceipt(undefined); }
  function change(patch: Partial<Config>) {
    invalidate();
    const next = { ...c, ...patch };
    if (mode === 'keep' && row && destination(next) !== destination(row.config)) setMode('long');
    set(next);
  }
  async function submit(probe: boolean) {
    if (pending.current || saving || !form.current?.reportValidity() || !isTauri()) return;
    const data = new FormData(form.current);
    const field = (key: string) => String(data.get(key) ?? '').trim();
    const expires = mode === 'temp' ? Math.floor(Date.parse(field('expires')) / 1000) : null;
    const config = { ...c, name: c.name.trim(), region: c.region.trim(), bucket: c.bucket.trim(), prefix: c.prefix.trim().replace(/\/?$/, '/'), endpoint: c.endpoint.trim().replace(/\/$/, '') };
    const keys = mode === 'temp' || mode === 'long' ? { access: field('access'), secret: field('secret'), token: field('token'), expires } : null;
    if (mode === 'temp' && (!expires || expires < Date.now() / 1000 + 60)) { setError(errors.KEYS); return; }
    const draft = { config, id: row?.id, keep: mode === 'keep', keys };
    const id = crypto.randomUUID();
    setError(undefined);
    if (probe) { pending.current = id; test(true); setReceipt(undefined); } else save(true);
    try {
      const result = await call(probe ? { op: 'test', id, draft } : { op: 'save', draft, proof: receipt?.proof }, view.revision);
      if (probe) {
        if (pending.current !== id) return;
        if (!result.proof || !result.access) throw new Error();
        update(result); setReceipt(result);
      } else { update(result); close(); }
    } catch (e) {
      if (!probe || pending.current === id) { setError(issue(e)); setReceipt(undefined); if (probe || e === 'RETIRED') refresh(); }
    } finally {
      if (pending.current === id) { pending.current = null; test(false); }
      if (!probe) save(false);
    }
  }
  const field = (key: 'name' | 'bucket' | 'prefix' | 'region' | 'endpoint', label: Label, hint = '') =>
    <label>{t(label)}<input required name={key} spellCheck={false} maxLength={key === 'name' ? 64 : 512} placeholder={hint} value={c[key]} onChange={e => change({ [key]: e.target.value })} /></label>;
  const password = (name: string, label: string) => <label>{label}<input type="password" required name={name} autoComplete="new-password" spellCheck={false} /></label>;
  return <Modal busy={saving} close={close}>
    <form ref={form} className="provider-form" autoComplete="off" onInput={invalidate} onSubmit={e => { e.preventDefault(); void submit(false); }}>
      <h2 id="cloud-title">{t(row ? '编辑连接' : '新增连接')}</h2>
      <fieldset disabled={saving} className="model-fields">
        {field('name', '连接名称')}
        <Dropdown<Kind> name="kind" label={t('存储类型')} value={c.kind} options={(Object.keys(regions) as Kind[]).map(value => ({ value, label: service[value] }))}
          onChange={kind => change({ kind, region: regions[kind], endpoint: '', pathStyle: false, bucket: '' })} />
        {field('bucket', '存储桶', cos ? 'bucket-1250000000' : 'my-bucket')}{field('region', '区域', regions[c.kind])}
        {custom && <>{field('endpoint', 'HTTPS 端点', 'https://s3.example.com')}
          <Dropdown name="addressing" label={t('寻址方式')} value={c.pathStyle ? 'path' : 'virtual'} options={[{ value: 'virtual', label: t('虚拟主机式') }, { value: 'path', label: t('路径式') }]}
            onChange={style => change({ pathStyle: style === 'path' })} /></>}
        {field('prefix', '对象前缀')}
        <Dropdown<Config['onFailure']> name="onFailure" label={t('图片准备失败时')} value={c.onFailure} options={[{ value: 'inline', label: t('全部回退至 Base64') }, { value: 'stop', label: t('停止发送') }]}
          onChange={onFailure => change({ onFailure })} />
        <Dropdown<Mode> name="mode" label={t('凭据')} value={mode} options={[
          ...(canKeep ? [{ value: 'keep' as const, label: t('保留已存凭据') }] : []), { value: 'long', label: t('输入长期密钥') },
          { value: 'temp', label: t('输入临时凭据（STS）') }, ...(row?.hasKeys ? [{ value: 'clear' as const, label: t('清除凭据') }] : []),
        ]} onChange={value => { invalidate(); setMode(value); }} />
        {access !== 'public' && <label>{t('签名链接有效期（分钟）')}<input type="number" required name="ttl" min={10} max={1440} value={c.ttl || ''} onChange={e => change({ ttl: Number(e.target.value) })} /></label>}
      </fieldset>
      {isTauri() && (mode === 'long' || mode === 'temp') && <fieldset className="model-fields" disabled={saving} key={`${c.kind}-${mode}`}>
        {password('access', cos ? 'SecretId' : 'AccessKeyId')}{password('secret', cos ? 'SecretKey' : oss ? 'AccessKey' + 'Secret' : 'SecretAccessKey')}
        {mode === 'temp' && <>{password('token', cos || oss ? 'Security' + 'Token' : 'SessionToken')}<label>{t('到期时间（本地时间）')}<input type="datetime-local" name="expires" required /></label></>}
      </fieldset>}
      <div className="cloud-notes">
        <p className="settings-note">{t(isTauri() ? '测试会上传一张合成图片到 _probe/，可能产生费用。' : '浏览器预览 · 未连接桌面端')}</p>
        {access === 'public' && <p className="settings-note">{t('公有读')} · {t('任何拿到链接的人都能查看图片，公开链接不会自动过期。')}</p>}
        {error ? <p role="alert">{t(error)}</p> : (testing || receipt) && <p role="status">{t(testing ? '正在测试…' : '测试通过，请点击保存。')}</p>}
      </div>
      <div className="settings-actions">
        <button type="button" onClick={close} disabled={saving}>{t('取消')}</button>
        <button type="button" data-probe disabled={!isTauri() || saving || mode === 'clear'} onClick={() => testing ? invalidate() : void submit(true)}>{t(testing ? '取消测试' : '测试连接')}</button>
        <button className="filled" type="submit" disabled={!isTauri() || testing || saving}>{t('保存')}</button>
      </div>
    </form>
  </Modal>;
}

export function CloudSettings({ providers }: Pick<ProviderProps, 'providers'>) {
  const t = useText();
  const [view, update] = useState<View>();
  const [error, setError] = useState<Label>();
  const [panel, show] = useState<Panel>();
  const [busy, setBusy] = useState(false);
  const [choice, choose] = useState('');
  const seq = useRef(0);
  async function run(action: Record<string, unknown>, stay = false) {
    if (!isTauri()) return;
    const token = ++seq.current;
    setBusy(true); setError(undefined);
    try {
      const next = await call(action, view?.revision);
      if (token !== seq.current) return;
      update(next); if (!stay) show(undefined);
      if (next.active) choose(next.active);
    } catch (e) { if (token === seq.current) setError(issue(e)); }
    finally { if (token === seq.current) setBusy(false); }
  }
  useEffect(() => { void run({ op: 'list' }); return () => { seq.current++; }; }, []);
  const rows = view?.profiles ?? [];
  const paused = rows.some(row => row.id === view?.active && row.needsKey);
  const eligible = rows.filter(row => row.hasKeys && row.access && !expired(row));
  const selected = eligible.find(p => p.id === (view?.active || choice)) ?? (eligible.length === 1 ? eligible[0] : undefined);
  const service = services(t);
  const close = () => { show(undefined); setError(undefined); };
  const confirm = panel?.kind === 'enable' || panel?.kind === 'remove' ? panel : undefined;
  return <div className="cloud-settings">
    <div className="provider-heading"><h3>{t('图片云存储')}</h3><div className="settings-actions">
      {isTauri() && <button disabled={busy} onClick={() => void run({ op: 'list' })}>{t('刷新')}</button>}
      <button className="filled" data-add-connection disabled={busy || (isTauri() && !view)} onClick={e => { e.currentTarget.focus(); show({ kind: 'edit' }); }}>{t('新增连接')}</button>
    </div></div>
    <VaultNotice refresh={error} />
    {!panel && error && <p role="alert">{t(error)}</p>}
    <section className="settings-card">
      {!rows.length && <div className="preference-row"><p>{t('尚无连接，图片仍以 Base64 发送。')}</p></div>}
      {rows.map(row => <div key={row.id} className="preference-row cloud-row">
        <div><strong>{row.config.name}</strong><p>{service[row.config.kind]} · {row.config.bucket} · {row.config.region}</p>
          <p>{t(row.needsKey ? '请重新填写并保存密钥。' : expired(row) ? '已过期' : !row.hasKeys ? '未保存凭据' : !row.access ? '未验证' : row.access === 'public' ? '公有读' : '私有读')}{!row.needsKey && view?.active === row.id && ` · ${t('全局使用中')}`}</p></div>
        <div className="settings-actions"><button disabled={busy} onClick={() => show({ kind: 'edit', row })}>{t('编辑')}</button>
          <button disabled={busy} onClick={() => show({ kind: 'remove', row })}>{t('移除连接')}</button></div>
      </div>)}
    </section>
    <h3>{t('图片传输方式')}</h3>
    <section className="settings-card">
      {eligible.length > 1 && <div className="preference-row"><Dropdown name="destination" label={t('全局存储连接')} value={selected?.id ?? ''} disabled={busy}
        options={[...(!selected ? [{ value: '', label: t('选择已验证的连接') }] : []), ...eligible.map(p => ({ value: p.id, label: `${p.config.name} · ${p.config.bucket}` }))]}
        onChange={id => {const row = eligible.find(p => p.id === id); if (row && view?.active && view.active !== id) show({ kind: 'enable', row }); else choose(id); }} /></div>}
      <div className="preference-row"><div><strong>{t('启用网络 URL 取图')}</strong>
        <p>{t(paused ? '原连接缺少密钥，图片发送已暂停。请重新测试并保存，或关闭链接取图。' : !eligible.length ? '请先测试并保存一个连接，再开启。' : '开启后，所有受信任的工作区都使用图片链接，强制 Base64 的提供商除外。关闭后统一发送 Base64。')}</p></div>
        <button className="settings-switch" role="switch" aria-label={t('启用网络 URL 取图')} aria-checked={!!view?.active} disabled={busy || (!view?.active && !selected)}
          onClick={() => view?.active ? void run({ op: 'enable', id: null }) : selected && show({ kind: 'enable', row: selected })} /></div>
    </section>
    {!!providers?.length && !!rows.length && <><h3>{t('强制 Base64')}</h3><section className="settings-card">{providers.map(p => <div key={p.id} className="preference-row"><strong>{p.name}</strong>
      <button className="settings-switch" role="switch" aria-checked={!!view?.inline.includes(p.id)} aria-label={`${p.name} · ${t('强制 Base64')}`}
        disabled={busy} onClick={() => void run({ op: 'inline', id: p.id, enabled: !view?.inline.includes(p.id) })} /></div>)}</section></>}
    {panel?.kind === 'edit' && <Editor view={view ?? { revision: '', profiles: [], active: null, inline: [] }} row={panel.row} close={close} update={update} refresh={() => void run({ op: 'list' }, true)} />}
    {confirm && <Modal busy={busy} close={close}><div className="provider-form">
      <h2 id="cloud-title">{t(confirm.kind === 'remove' ? '确认删除' : '启用网络 URL 取图')}</h2>
      <div className="model-confirm"><strong>{confirm.row.config.name}</strong><p>{confirm.row.config.endpoint || service[confirm.row.config.kind]} · {confirm.row.config.region} · {confirm.row.config.bucket}/{confirm.row.config.prefix}</p>
        <p>{t(confirm.kind === 'remove' ? '只移除本机连接和凭据，不删除云端图片。' : '所有项目的聊天图片（含历史图片和工具结果）将上传至此桶，模型服务将收到图片链接。')}</p>
        {confirm.kind === 'enable' && confirm.row.access === 'public' && <p>{t('任何拿到链接的人都能查看图片，公开链接不会自动过期。')}</p>}</div>
      {error && <p role="alert">{t(error)}</p>}
      <div className="settings-actions"><button disabled={busy} onClick={close}>{t('取消')}</button>
        <button className={confirm.kind === 'remove' ? 'catalog-danger' : 'filled'} disabled={busy} onClick={() => void run({ op: confirm.kind, id: confirm.row.id })}>{t(confirm.kind === 'remove' ? '移除连接' : '启用')}</button></div>
    </div></Modal>}
  </div>;
}
