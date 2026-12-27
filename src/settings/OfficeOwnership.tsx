import { useContext, useState, type FormEvent } from 'react';
import type { Folder, Holder, OfficeStep, Review, Takeover, Unfinished } from '../bridge/office';
import type { Label } from '../i18n';
import { DisplayLanguage, useText } from '../i18n/context';
import { areaName } from '../shell/projects';

type Ask = (computerId: string, same: boolean) => void;
const products: Record<string, string> = { zonecode: 'ZoneCode' };
/** What another application calls itself. It is a label, not proof. */
export function productName(product: string, t: ReturnType<typeof useText>) {
  return product === 'vscode' ? t('VS Code 扩展') : products[product] ?? t('旧版应用');
}
const states: Record<string, Label> = { unverified: '队列未知', pending: '等待执行', running: '运行中' };

/** Show a registered address as a path. Text that does not decode stays as it is; it is never opened. */
function readablePath(uri: string) {
  try { return decodeURIComponent(uri.replace(/^file:\/\//, '')).replace(/^\/(?=[a-z]:)/i, ''); } catch { return uri; }
}

/** What the user can do next. An older app has to be updated and unfinished work ended first; forcing it is not a second default. */
export function explainReview({ mode, actions, holders, minimumVersion }: Review): { text: Label; more?: Label; values?: Record<string, string> } {
  const open = holders.filter(item => item.relation === 'undecided');
  if (mode === 'upgradeRequired') return { text: '旧版应用还不能证明身份。请在上述电脑把 VS Code 扩展升级到 {version} 或更高版本并登录，再重新检查。原授权不变。',
    values: { version: minimumVersion ?? '' } };
  if (mode === 'pair') return { text: '对方应用已能证明身份。请确认它是不是这台电脑。' };
  if (actions.includes('transfer')) return { text: '没有未完成的任务，可以切换到 ZoneCode。' };
  if (actions.includes('force')) return { text: '原应用可能还有未完成的任务，不能直接切换。请在原应用中完成或停止，再重新检查。' };
  if (mode === 'needsReview') return { text: '中控记录了相近的目录或未完成的任务，核对前不能授权。',
    more: open.some(item => !item.canPair) ? '旧版应用升级并登录后，才能确认为同一台电脑。' : undefined };
  return { text: '没有其他应用占用此目录，但旧登记与当前项目不一致。重新授权后改为登记当前项目。' };
}

/** List who else registered this folder. Neither a name nor a path decides whether it is this computer. */
export function Holders({ holders, disabled, ask }: { holders: Holder[]; disabled: boolean; ask: Ask }) {
  const t = useText();
  if (!holders.length) return null;
  return <div className="office-local office-holders"><strong>{t('目录占用')}</strong>
    {holders.map(({ computerId, computer, product, online, relation, canPair, workspacePath }) => <div key={`${computerId}:${workspacePath}`}>
      <span><bdi>{computer}</bdi> · {productName(product, t)}</span>
      <span className="small-status" data-status={online ? 'idle' : undefined}><span className="dot" />{t(online ? '在线' : '离线')}</span>
      {workspacePath && <span className="office-path" dir="auto">{readablePath(workspacePath)}</span>}
      <div role="group" aria-label={computer}><span>{t(relation === 'same' ? '已确认为同一台电脑' : canPair ? '是这台电脑吗？' : '不是这台电脑？')}</span>
        <span className="settings-actions">
          {relation === 'undecided' && canPair && <button type="button" disabled={disabled} onClick={() => ask(computerId, true)}>{t('同一台电脑')}</button>}
          <button type="button" disabled={disabled} onClick={() => ask(computerId, false)}>{t(relation === 'same' ? '更正' : '另一台电脑')}</button>
        </span></div>
    </div>)}
  </div>;
}

/** Folders an answer is about, each with the computer that registered it. */
export function Folders({ title, folders }: { title: Label; folders: Folder[] }) {
  const t = useText();
  if (!folders.length) return null;
  return <div className="office-affected"><p>{t(title)}</p>
    <ul>{folders.map((item, index) => <li key={index} dir="auto"><bdi>{item.computer}</bdi> · {readablePath(item.workspacePath)}</li>)}</ul></div>;
}

/** Name unfinished work by computer, area and state only. */
export function Tasks({ title, tasks }: { title: Label; tasks: Unfinished[] }) {
  const t = useText();
  if (!tasks.length) return null;
  return <div className="office-local office-tasks"><strong>{t(title)}</strong>
    {tasks.map((task, index) => <div key={index}>
      <span><bdi>{task.computer}</bdi>{task.chatArea && <> · {t(areaName[task.chatArea])}</>}</span>
      <span className="small-status" data-status={task.state === 'running' ? 'running' : 'waiting'}><span className="dot" />{t(states[task.state] ?? '结果未知')}</span>
    </div>)}
  </div>;
}

/** Decide about a suspended folder. Signing in again never accepts the listed work; that is a separate choice. */
export function TakeoverDecision({ takeover, disabled, send }: { takeover: Takeover; disabled: boolean; send: (step: OfficeStep) => void }) {
  const t = useText();
  const language = useContext(DisplayLanguage);
  const [accepted, setAccepted] = useState(false);
  const { ready, tasks, revision, expiresAt } = takeover;
  const blocked = disabled || !!tasks.length && !accepted;
  const time = new Date(expiresAt).toLocaleTimeString(language, { hour: '2-digit', minute: '2-digit' });
  function confirm(event: FormEvent) {
    event.preventDefault();
    if (ready && !blocked) send({ kind: 'confirm', accept: revision });
  }
  return <form className="provider-form" onSubmit={confirm}>
    <p>{t('已暂停原应用在此目录的新任务，{time} 自动恢复。', { time })}</p>
    {!ready ? <p>{t('登记情况已变化。请取消接管，再重新检查。')}</p> : !tasks.length ? <p>{t('没有未完成的任务，可以切换到 ZoneCode。')}</p> : <>
      <Tasks title="接管前请核对" tasks={tasks} />
      <label className="office-accept"><input type="checkbox" checked={accepted} disabled={disabled} onChange={event => setAccepted(event.target.checked)} />
        <span>{t('原应用可能仍在执行这些任务。接管不会停止它们，之后可能重复修改文件或产生费用。我接受此风险。')}</span></label>
    </>}
    <div className="settings-actions"><button type="button" disabled={disabled} onClick={() => send({ kind: 'cancel' })}>{t('取消接管')}</button>
      {ready && <button type="submit" className="filled" disabled={blocked}>{t('由 ZoneCode 接管')}</button>}</div>
  </form>;
}
