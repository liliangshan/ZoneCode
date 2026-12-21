import { useEffect, useState, type FormEvent } from 'react';
import { useOffice, type OfficeIssue } from '../bridge/office';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { areaName, areas, labels, type Project } from '../shell/projects';
import './office.css';

const problems: Record<OfficeIssue, Label> = {
  disabled: '远程连接不可用', offline: '远程状态暂不可用，本地任务和草稿不受影响。',
  login: '登录失败，请核对邮箱和密码。', expired: '登录已失效，请重新连接手机。',
  conflict: '电脑或目录已有其他登记，未接管。', vault: '无法使用系统凭据存储，请解锁后刷新。',
  localLogout: '本机已退出，未确认服务端退出。', unconfirmed: '未收到确认，请刷新核对。未自动重试。',
  invalid: '操作未完成，请核对账号和目录后刷新。', rejected: '操作未完成，请核对账号和目录后刷新。',
  stale: '操作未完成，请核对账号和目录后刷新。',
};
const connections = { online: '在线', offline: '离线', disconnected: '未连接', unavailable: '远程连接不可用' } as const;
const grants = { unknown: '待确认', unauthorized: '未授权', authorized: '已授权', conflict: '待确认', mainOnly: '仅主区已登记' } as const;

/** Render one projection for both dialogs. Only the current consent step belongs to this component;
 * dismissing it unmounts the password field without touching the composer or either local runtime. */
export function RemoteOffice({ project, cancel }: { project?: Project; cancel: () => void }) {
  const t = useText();
  const { snapshot, act, busy } = useOffice();
  const { email, connection, computer, problem, revision } = snapshot;
  const [step, setStep] = useState<'login' | 'authorize' | 'revoke' | null>(null);
  const available = project && !project.archived && !project.closed && !project.closing && !project.example;
  const grant = !email ? 'unauthorized' : available ? snapshot.grants[project.id] ?? 'unknown' : 'unknown';
  const partial = grant === 'mainOnly';
  const registered = project && grant === 'conflict' ? snapshot.registeredComputers?.[project.id] : undefined;
  const issue = problem ?? (grant === 'conflict' ? 'conflict' : null);
  const disabled = busy !== null || problem === 'disabled' || problem === 'vault';
  const checking = connection === 'unavailable' || grant === 'unknown';
  // On a restored session or newly opened project, fetch missing status once, never a grant.
  const [needsLookup] = useState(!!email && !problem && (connection === 'unavailable' || grant === 'unknown'));
  useEffect(() => { if (needsLookup) void act({ kind: 'refresh' }); }, [act, needsLookup]);
  const edit = available && problem !== 'vault' && problem !== 'unconfirmed' && (step === 'login' && !email || email && !checking &&
    (step === 'authorize' && (grant === 'unauthorized' || partial) || step === 'revoke' && (grant === 'authorized' || partial)));

  /** After explicit sign-in, look up the existing grants first. Never follow a login with a write. */
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!edit || disabled || !project) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    if (step === 'login') {
      const password = form.elements.namedItem('password') as HTMLInputElement;
      password.value = '';
      const receipt = await act({ kind: 'login', route: fields.get('route') === 'cn' ? 'cn' : 'global',
        email: String(fields.get('email')).trim(), password: String(fields.get('password')) });
      if (!receipt.email || receipt.problem) return;
      const catalog = await act({ kind: 'refresh' });
      setStep(!catalog.problem && catalog.grants[project.id] === 'unauthorized' ? 'authorize' : null);
      return;
    }
    if (step === 'authorize') await act({ kind: 'authorize', projectId: project.id, name: computer ?? String(fields.get('name')).trim() });
    else if (step === 'revoke') await act({ kind: 'revoke', projectId: project.id });
    setStep(null);
  }

  return <section className="remote-office" aria-busy={busy !== null}>
    <dl className="office-summary">
      <div><dt>{t('账号')}</dt><dd dir="auto">{email ?? t('未登录')}</dd></div>
      <div><dt>{t('目录授权')}</dt><dd>{t(grants[grant])}</dd>
        {project && <dd className="office-path" dir="auto">{project.path}</dd>}</div>
      <div><dt>{t('电脑连接')}</dt><dd>{computer && <><bdi>{computer}</bdi> · </>}{t(connections[connection])}</dd></div>
    </dl>
    {project && <div className="office-local"><strong>{t('本地任务')}</strong>
      {areas.map(area => {
        const runtime = project.runtimes?.[area];
        const status = project.status[area];
        const waiting = status === 'running' && runtime?.waitingFor;
        const label = project.archived || project.closed ? '只读' : project.closing || runtime?.outcome === 'unknown' ? '待核对' :
          waiting === 'permission' ? '等待授权' : waiting === 'question' ? '待回答' : labels[status];
        return <div key={area}>{t(areaName[area])}<span className="small-status" data-status={waiting ? 'waiting' : status}><span className="dot" />{t(label)}</span></div>;
      })}
    </div>}
    {issue && <div role="alert">{issue === 'conflict' && registered ? t('已登记电脑：{name}。无法核实主控应用，未接管。', {name: registered}) : t(problems[issue])}</div>}
    {!available && !project?.example && <p>{t('请先打开一个本地项目。')}</p>}
    {edit ? <form className="provider-form" key={`${step}:${step === 'login' ? '' : revision}`} onSubmit={submit} autoComplete="off">
      {step === 'login' ? <>
        <label>{t('访问线路')}<select name="route" disabled={!!busy}><option value="cn">{t('中国大陆')}</option><option value="global">{t('非中国大陆')}</option></select></label>
        <label>{t('邮箱')}<input name="email" type="email" maxLength={320} required disabled={!!busy} autoFocus /></label>
        <label>{t('密码')}<input name="password" type="password" maxLength={1024} required disabled={!!busy} /></label>
      </> : step === 'authorize' ? <>
        <p>{t(partial ? '沿用原目录授权，仅登记并行区。不会接收手机任务。' : '确认后会向中控发送电脑名称和目录路径。一次授权覆盖两个区域。')}</p>
        {!computer && <label>{t('电脑名称')}<input name="name" required pattern=".*\S.*" maxLength={64} disabled={!!busy} autoFocus /></label>}
      </> : <p>{t('解除此目录两个区域的远程授权？本地任务不会停止。')}</p>}
      <div className="settings-actions"><button type="button" onClick={cancel} disabled={!!busy}>{t('取消')}</button>
        <button type="submit" className="filled" disabled={disabled}>{t(step === 'login' ? '登录' : step === 'authorize' ? '确认授权' : '确认解除')}</button></div>
    </form> : <>
      {available && grant !== 'conflict' && <p>{t(partial ? '沿用原目录授权，仅登记并行区。不会接收手机任务。' : grant === 'authorized' ? '授权不等于连接。主控归属核实前，不接收手机任务。' : '电脑需保持在线。连接后，手机可查看进度、回答问题和提交任务。')}</p>}
      <div className="settings-actions">
        {email && <button disabled={!!busy} onClick={() => { setStep(null); void act({ kind: 'logout' }); }}>{t('退出登录')}</button>}
        {(email || problem === 'vault' || problem === 'unconfirmed') && <button disabled={!!busy} onClick={() => { setStep(null); void act({ kind: 'refresh' }); }}>{t('刷新')}</button>}
        {available && grant === 'unauthorized' && <button className="filled" disabled={disabled || !!email && checking || problem === 'unconfirmed'}
          onClick={() => setStep(email ? 'authorize' : 'login')}>{t('连接手机')}</button>}
        {available && partial && <button className="filled" disabled={disabled || checking} onClick={() => setStep('authorize')}>{t('补齐并行区')}</button>}
        {available && (grant === 'authorized' || partial) && <button disabled={disabled || checking} onClick={() => setStep('revoke')}>{t('解除授权')}</button>}
      </div>
    </>}
  </section>;
}
