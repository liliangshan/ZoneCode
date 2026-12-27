import { useEffect, useLayoutEffect, useRef, useState, type FormEvent } from 'react';
import type { Area } from '../../packages/chat-protocol/index.ts';
import { useOffice, type DeliveryIssue, type OfficeAction, type OfficeIssue, type OfficeStep, type Review } from '../bridge/office';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon } from '../shell/Icon';
import { areaName, areas, displayName, labels, type Project } from '../shell/projects';
import { DeliveryIssues, deliveryProblems, EndedResults } from './OfficeDeliveries';
import { Connection, grantLabels, Holder, offered, PhoneAreas, RemoteProjectList, Totals } from './OfficeDevice';
import { explainReview, Folders, Holders, TakeoverDecision, Tasks } from './OfficeOwnership';
import './office.css';

const problems: Record<OfficeIssue, Label> = {
  disabled: '远程连接不可用', offline: '远程状态暂不可用，本地任务和草稿不受影响。',
  login: '登录失败，请核对邮箱和密码。', expired: '登录已失效，请重新连接手机。',
  conflict: '电脑或目录已有其他登记，未接管。', vault: '无法使用系统凭据存储，请解锁后刷新。',
  localLogout: '本机已退出，未确认服务端退出。', unconfirmed: '未收到确认，请刷新核对。未自动重试。',
  invalid: '操作未完成，请核对账号和目录后刷新。', rejected: '操作未完成，请核对账号和目录后刷新。',
  stale: '操作未完成，请核对账号和目录后刷新。',
  verify: '密码不正确，未作更改。', changed: '情况已变化，请按最新内容重新确认。',
  name: '已有同名电脑，请换一个名称。', enroll: '本应用的登记已失效。请退出登录，重新登录后再试。', unsupported: '中控版本较旧，无法核对目录占用。原登记未改变。',
  storage: '连接选择未能保存，请检查磁盘空间后重试。',
};
/** These answer one request. On another page they would blame a folder that has nothing to do with them. */
const answers: readonly OfficeIssue[] = ['conflict', 'rejected', 'invalid', 'stale', 'verify', 'changed', 'name'];
const submitLabels = { login: '登录', authorize: '确认授权', revoke: '确认解除', inspect: '继续', relate: '确认', switch: '确认切换', takeover: '暂停并核对', retire: '结束补报' } as const;
type Step = keyof typeof submitLabels;
/** The folder that is shown, and how it was reached: a question asked from the switch in the list returns there. */
type View = { id: string; from?: 'row' | 'switch' } | null;

/** One native projection as two pages: this computer with all its folders, and one folder. Both dialogs use it, and the entry
 * decides where it starts. Only the current question belongs to this component. Leaving it unmounts a typed password without
 * touching the composer or a local task. */
export function RemoteOffice({ initial, project, projects, conversationTitle }: {
  initial: 'device' | 'project'; project?: Project; projects: readonly Project[];
  conversationTitle?: (project: Project, area: Area) => string | undefined;
}) {
  const t = useText();
  const { snapshot, act, busy, wake } = useOffice();
  const { email, checked, computer, revision, answer } = snapshot;
  const [view, setView] = useState<View>(() => initial === 'project' && project && !project.archived && !project.closed ? { id: project.id } : null);
  const [step, setStep] = useState<Step | null>(null);
  const [ending, setEnding] = useState<DeliveryIssue | null>(null); // Exactly the results that were on the page when it was asked.
  const [failure, setFailure] = useState<OfficeIssue | null>(null);
  const [typed, setTyped] = useState('');
  const root = useRef<HTMLElement>(null);
  const moves = useRef(0);
  const here = view ? projects.find(item => item.id === view.id) : undefined;
  const open = !!here && offered(here);
  const grant = !email || here?.example ? 'unauthorized' : open ? snapshot.grants[here.id] ?? 'unknown' : 'unknown';
  const partial = grant === 'mainOnly';
  const registered = here && grant === 'conflict' && !snapshot.held?.[here.id] ? snapshot.registeredComputers?.[here.id] : undefined;
  const review = here && grant === 'conflict' && snapshot.review?.projectId === here.id ? snapshot.review : undefined;
  const takeover = review?.takeover;
  const can = (action: Review['actions'][number]) => !!review?.actions.includes(action) && !takeover;
  const others = snapshot.differentComputers ?? [];
  const shared = step === 'relate' && answer?.shared || [];
  const lost = takeover?.stage === 'unknown'; // Its own message names the lookup, not a refresh.
  const replaced = !!snapshot.replaced && !computer; // The reason for the change, so it needs no second message.
  const elsewhere = snapshot.about !== undefined && snapshot.about !== (here?.id ?? '') && !!snapshot.problem && answers.includes(snapshot.problem);
  const problem = elsewhere ? null : snapshot.problem;
  const issue = lost && problem === 'unconfirmed' || replaced && problem === 'changed' ? null : problem ?? (grant === 'conflict' && !review && !replaced ? 'conflict' : null);
  // A slow answer of the controller keeps neither the connection nor a saved result from being decided about.
  const blocked = problem === 'disabled' || problem === 'vault', writing = !!busy.session && busy.session.kind !== 'refresh';
  const disabled = blocked || !!busy.session, uncertain = !!email && !checked || problem === 'unconfirmed';
  const checking = !checked || grant === 'unknown';
  // On a restored session or newly opened project, fetch missing status once, never a grant.
  const [needsLookup] = useState(!!email && !problem && (!checked || projects.some(item => offered(item) && (snapshot.grants[item.id] ?? 'unknown') === 'unknown')));
  useEffect(() => { if (needsLookup) void act({ kind: 'refresh' }); }, [act, needsLookup]);
  const usable: Record<Step, boolean> = {
    login: !email, relate: !!email && !!answer, retire: open && !!ending,
    authorize: open && !!email && !checking && (grant === 'unauthorized' || partial || can('authorize')),
    revoke: open && !!email && !checking && (grant === 'authorized' || partial),
    inspect: open && grant === 'conflict' && !computer, switch: can('transfer'),
    takeover: can('force') || !!review?.recoveryAvailable && !takeover,
  };
  const edit = !!step && usable[step] && (step === 'retire' || problem !== 'vault' && problem !== 'unconfirmed');
  const waits = step === 'retire' ? !!busy.outbox : writing;

  /** Every page and question that is opened or left counts, so a late answer never moves a page it was not asked on. */
  function show(next: View, question: Step | null = null, issue: DeliveryIssue | null = null) {
    moves.current++;
    setView(next); setStep(question); setEnding(issue); setFailure(null);
  }
  const leave = () => show(view?.from === 'switch' ? null : view);
  const run = (action: OfficeAction) => act(action, action.kind === 'refresh' ? undefined : here?.id ?? '');

  /** The keyboard stays inside the page. A dialog places the first focus itself. */
  const seen = useRef<{ view: View; step: Step | null }>({ view, step });
  useLayoutEffect(() => {
    const before = seen.current, pane = root.current!;
    if (before.view === view && before.step === step) return;
    seen.current = { view, step };
    const form = step && pane.querySelector<HTMLElement>('form');
    if (form) {
      form.scrollIntoView({ block: 'nearest' });
      if (!form.contains(document.activeElement)) form.querySelector<HTMLElement>('input, button')?.focus();
      return;
    }
    if (before.view?.id !== view?.id) pane.closest('.settings-content, .panel-dialog')?.scrollTo(0, 0);
    const row = !view && before.view && [...pane.querySelectorAll<HTMLElement>('.office-list > li')].find(item => item.dataset.id === before.view!.id);
    const asked = row ? before.view?.from === 'switch' && row.querySelector<HTMLElement>('[role=switch]:enabled')
      : pane.querySelector<HTMLElement>(`[data-step=${before.step}]:enabled`);
    (asked || (row || pane).querySelector<HTMLElement>(row ? '.provider-row' : '.go-back, button:enabled'))?.focus();
  }, [step, view]);

  /** Ask the controller who holds this folder. A computer without a record needs a name first. */
  function inspect() {
    if (!here) return;
    if (computer) void run({ kind: 'inspect', projectId: here.id, name: computer });
    else show(view, 'inspect');
  }
  /** Show what an answer would change before asking for the password. */
  async function ask(computerId: string, same: boolean) {
    const at = moves.current, reply = await run({ kind: 'answer', computerId, same });
    if (at === moves.current) show(view, reply.answer && !reply.problem ? 'relate' : null);
  }
  function decide(next: OfficeStep) {
    if (here) void run({ kind: 'takeover', projectId: here.id, step: next });
  }

  /** After explicit sign-in, look up the existing grants first. Never follow a login with a write. */
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!step || !edit || waits || step !== 'retire' && disabled || shared.length) return;
    const form = event.currentTarget;
    const fields = new FormData(form);
    const field = form.elements.namedItem('password') as HTMLInputElement | null;
    if (field) field.value = '';
    const password = String(fields.get('password') ?? ''), at = moves.current;
    if (step === 'login') {
      const receipt = await run({ kind: 'login', route: fields.get('route') === 'cn' ? 'cn' : 'global',
        email: String(fields.get('email')).trim(), password });
      if (!receipt.email || receipt.problem) return;
      const catalog = await run({ kind: 'refresh' });
      if (at === moves.current) show(view, here && !catalog.problem && catalog.grants[here.id] === 'unauthorized' ? 'authorize' : null);
      return;
    }
    if (step === 'relate') {
      const reply = await run({ kind: 'relate', password });
      if (at === moves.current && reply.problem !== 'verify') show(view);
      return;
    }
    if (!here) return;
    const projectId = here.id;
    if (step === 'retire') {
      const { chatArea, cause, records } = ending!;
      const reply = await act({ kind: 'retire', projectId, chatArea, cause, records: records.map(item => item.id) });
      if (at !== moves.current) return;
      if (reply.problem !== 'storage') show(view); // Only a full disk keeps the question open: nothing else about it has changed.
      setFailure(reply.problem);
      return;
    }
    const name = computer ?? String(fields.get('name')).trim();
    setTyped(name);
    const actions: Record<Exclude<Step, 'login' | 'relate' | 'retire'>, OfficeAction> = {
      authorize: { kind: 'authorize', projectId, name }, inspect: { kind: 'inspect', projectId, name }, revoke: { kind: 'revoke', projectId },
      switch: { kind: 'takeover', projectId, step: { kind: 'switch' } }, takeover: { kind: 'takeover', projectId, step: { kind: 'begin', password } },
    };
    const reply = await run(actions[step]);
    // Only a wrong password or a taken name keeps the question open. Any other trouble is explained on the page of the folder.
    if (at !== moves.current || reply.problem === 'verify' || reply.problem === 'name') return;
    if (reply.problem) show({ id: projectId, from: view?.from && 'row' }); else leave();
  }
  const nameField = !computer && <label>{t('电脑名称')}<input name="name" required pattern=".*\S.*" maxLength={64} defaultValue={typed} disabled={writing} autoFocus /></label>;
  // A background refresh must not take the focus from a password that is being typed.
  const passwordField = <label>{t('密码')}<input name="password" type="password" maxLength={1024} required disabled={writing} autoFocus={step !== 'login'} /></label>;
  const advice = review && !takeover ? explainReview(review) : undefined;
  const next = can('transfer') ? 'switch' : can('authorize') ? 'authorize' : null;
  const hint: Label | undefined = !here ? email ? undefined : '登录后在这里管理本机的所有项目。'
    : here.example ? '示例项目没有远程状态。' : !open ? '请先打开一个本地项目。' : email && checked && grant === 'unknown' ? '目录暂时无法读取。重新打开项目后再查看。'
    : grant === 'conflict' || edit ? undefined : partial ? '沿用原目录授权。登记并行区后，手机可操作此目录的两个区域。' : '电脑需保持在线。手机可查看进度和提交任务，确认和答题请在电脑上完成。';
  const button = (label: Label, press: () => void, { off = disabled, filled = false, opens }: { off?: boolean; filled?: boolean; opens?: Step } = {}) =>
    <button type="button" className={filled ? 'filled' : undefined} data-step={opens} disabled={off} onClick={press}>{t(label)}</button>;
  const signOut = button('退出登录', () => { show(view); void run({ kind: 'logout' }); }, { off: !!busy.session });
  const refresh = (email || problem === 'vault' || problem === 'unconfirmed') && button('刷新', () => { setFailure(null); wake(); void run({ kind: 'refresh' }); }, { off: !!busy.session });

  return <section className="remote-office" ref={root} data-view={here ? 'project' : 'device'} aria-busy={Object.values(busy).some(Boolean)} onKeyDown={event => {
    if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.keyCode === 229 || edit && waits || !edit && !view?.from) return;
    event.preventDefault(); event.stopPropagation(); // One level at a time. From the first page on, the dialog closes as usual.
    if (edit) leave(); else show(null);
  }}>
    {here && <h3 className="office-title"><button type="button" className="icon-button go-back" aria-label={t('全部远程项目')} title={t('全部远程项目')} onClick={() => show(null)}><Icon name="chevron" /></button>
      <span className="truncate" title={here.path}>{displayName(here, projects)}</span></h3>}
    <dl className="office-summary">
      <div><dt>{t('账号')}</dt><dd dir="auto">{email ?? t('未登录')}</dd></div>
      {here ? <>
        <div><dt>{t('目录授权')}</dt><dd>{t(grantLabels[grant])}</dd><dd className="office-path" dir="auto">{here.path}</dd></div>
        {grant !== 'unauthorized' && grant !== 'unknown' && <div><dt>{t('当前主控')}</dt><dd><Holder snapshot={snapshot} project={here} /></dd></div>}
      </> : email && snapshot.route && <div><dt>{t('访问线路')}</dt><dd>{t(snapshot.route === 'cn' ? '中国大陆' : '非中国大陆')}</dd></div>}
      <Connection snapshot={snapshot} device={!here} said={issue ? problems[issue] : undefined} disabled={blocked || !!busy.link} change={kind => void run({ kind })} />
      {!here && email && <div><dt>{t('目录授权')}</dt><dd><Totals snapshot={snapshot} projects={projects} /></dd></div>}
      {!here && others.length > 0 && <div><dt>{t('已确认为其他电脑')}</dt><dd className="office-row office-others">{others.map(other => <span key={other.computerId}>
        <bdi>{other.computer}</bdi>{other.canPair && <span className="settings-actions"><button type="button" aria-label={`${t('更正')} ${other.computer}`} disabled={disabled} onClick={() => void ask(other.computerId, true)}>{t('更正')}</button></span>}
      </span>)}</dd></div>}
    </dl>
    {here && <>
      {!edit && <PhoneAreas snapshot={snapshot} project={here} />}
      <div className="office-local"><strong>{t('本地任务')}</strong>
        {areas.map(area => {
          const runtime = here.runtimes?.[area], status = here.status[area], title = conversationTitle?.(here, area);
          const waiting = status === 'running' && runtime?.waitingFor;
          const label = here.archived || here.closed ? '只读' : here.closing || runtime?.outcome === 'unknown' ? '待核对' :
            waiting === 'permission' ? '等待授权' : waiting === 'question' ? '待回答' : labels[status];
          return <div key={area}>{t(areaName[area])}<span className="small-status" data-status={waiting ? 'waiting' : status}><span className="dot" />{t(label)}</span>
            {title && <span className="office-path truncate" dir="auto" title={title}>{title}</span>}</div>;
        })}
      </div>
      {!edit && <DeliveryIssues deliveries={snapshot.deliveries?.[here.id]} disabled={problem === 'disabled' || !!busy.outbox} end={item => show(view, 'retire', item)} />}
    </>}
    {replaced && <div role="alert">{t('这台电脑原来的登记已被其他应用恢复或移除。下次确认时请用新名称重新登记，本地任务不受影响。')}</div>}
    {issue && <div role="alert">{issue === 'conflict' && registered ? t('已登记电脑：{name}。无法核实主控应用，未接管。', {name: registered}) : t(problems[issue])}</div>}
    {failure && <div role="alert">{t(deliveryProblems[failure] ?? problems[failure])}</div>}
    {review && !edit && !takeover && <>
      <Holders holders={review.holders.filter(item => item.relation !== 'different')} disabled={disabled} ask={(id, same) => void ask(id, same)} />
      <Tasks title="未完成的任务" tasks={review.tasks} />
    </>}
    {edit ? <form className="provider-form" key={`${here?.id}:${step}:${step === 'login' || step === 'retire' ? '' : revision}`} onSubmit={submit} autoComplete="off">
      {step === 'login' ? <>
        <label>{t('访问线路')}<select name="route" disabled={writing}><option value="cn">{t('中国大陆')}</option><option value="global">{t('非中国大陆')}</option></select></label>
        <label>{t('邮箱')}<input name="email" type="email" maxLength={320} required disabled={writing} autoFocus /></label>
        {passwordField}
      </> : step === 'authorize' ? <>
        <p>{t(partial ? '沿用原目录授权。登记并行区后，手机可操作此目录的两个区域。' : '确认后会向中控发送电脑名称和目录路径。一次授权覆盖两个区域。')}</p>
        {nameField}
      </> : step === 'inspect' ? <>
        <p>{t('查看时会登记这台电脑，并向中控发送电脑名称和目录路径，不更改授权。')}</p>
        {nameField}
      </> : shared.length > 0 ? <Folders title="两个应用都已授权以下目录。请先在其中一个应用解除授权，再确认为同一台电脑。" folders={shared} /> : step === 'relate' && answer ? <>
        <p>{t(answer.same ? '确认「{name}」就是这台电脑？两个应用各自保留凭据和历史，目录不会自动转移。' : '确认「{name}」是另一台电脑？两台电脑可以各自使用相同路径。', { name: answer.computer })}</p>
        <Folders title="以下目录的管理关系也会改变：" folders={answer.affected} />
        <p>{t('输入账号密码，确认是你本人操作。')}</p>
        {passwordField}
      </> : step === 'switch' ? <p>{t('切换的是此目录两个区域的远程控制权，原应用将不再接收远程任务。本地聊天、进程、任务队列和凭据不会迁移，其他目录不受影响。')}</p> : step === 'takeover' ? <>
        <p>{t(can('force') ? '仅用于原应用无法完成或停止这些任务。继续后，它在此目录的新任务会暂停 10 分钟，并重新列出未完成的任务。现在不更改授权。'
          : '仅用于旧应用已卸载或无法升级。继续后，它在此目录的新任务会暂停 10 分钟，并列出中控已知的未完成任务。现在不更改授权。')}</p>
        <p>{t('输入账号密码，确认是你本人操作。')}</p>
        {passwordField}
      </> : step === 'retire' && ending ? <EndedResults issue={ending} /> : <p>{t('解除此目录两个区域的远程授权？本地任务不会停止。')}</p>}
      <div className="settings-actions">{button('取消', leave, { off: waits })}
        {!shared.length && <button type="submit" className="filled" disabled={step === 'retire' ? waits : disabled}>{t(submitLabels[step!])}</button>}</div>
    </form> : takeover?.stage === 'frozen' ? <TakeoverDecision key={takeover.revision} takeover={takeover} disabled={disabled} send={decide} /> : <>
      {advice && <p>{t(advice.text, advice.values)}{advice.more && <> {t(advice.more)}</>}</p>}
      {lost && <div role="alert">{t('未收到接管结果。请查询，不会重复提交。')}</div>}
      {hint && <p>{t(hint)}</p>}
      <div className="settings-actions">
        {!here ? <>
          {email && signOut}{refresh}
          {!email && button('登录', () => show(null, 'login'), { off: disabled || uncertain, filled: true, opens: 'login' })}
        </> : <>
          {email && (snapshot.remote === 'unproven' || problem === 'enroll') && signOut}{!review && refresh}
          {open && <>
            {grant === 'conflict' && !review && button('查看占用情况', inspect, { filled: true, opens: 'inspect' })}
            {lost && button('查询结果', () => decide({ kind: 'check' }), { filled: true })}
            {review && !takeover && <>
              {(review.recoveryAvailable || can('force')) && button(can('force') ? '强制接管' : '旧应用无法升级', () => show(view, 'takeover'), { opens: 'takeover' })}
              {button(review.mode === 'upgradeRequired' ? '升级后重新检查' : '重新检查', inspect, { filled: review.mode === 'upgradeRequired' || can('force') })}
              {next && button(next === 'switch' ? '切换到 ZoneCode' : '重新授权', () => show(view, next), { filled: true, opens: next })}
            </>}
            {grant === 'unauthorized' && button('连接手机', () => show(view, email ? 'authorize' : 'login'), { off: disabled || uncertain, filled: true, opens: email ? 'authorize' : 'login' })}
            {partial && button('补齐并行区', () => show(view, 'authorize'), { off: disabled || checking, filled: true, opens: 'authorize' })}
            {(grant === 'authorized' || partial) && button('解除授权', () => show(view, 'revoke'), { off: disabled || checking, opens: 'revoke' })}
          </>}
        </>}
      </div>
    </>}
    {!here && !edit && <RemoteProjectList projects={projects} snapshot={snapshot} working={writing ? busy.session?.project : undefined}
      disabled={disabled || uncertain} open={(id, question) => show({ id, from: question ? 'switch' : 'row' }, question)} />}
  </section>;
}
