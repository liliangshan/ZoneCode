import { useContext } from 'react';
import type { Cause, Deliveries, DeliveryIssue, OfficeIssue } from '../bridge/office';
import type { Label } from '../i18n';
import { DisplayLanguage, useText } from '../i18n/context';
import { areaName } from '../shell/projects';

const standings = { temporarilyUnavailable: '等待发送', needsReview: '待核对', undeliverable: '无法送达' } as const;
/** Why it waits, and what would send it after all. None of them promises more than the native side has proved. */
const causes: Record<Cause, Label> = {
  unverified: '登记暂时无法核对，核对后再发送。', unregistered: '这台电脑尚未登记到当前账号，登记后再核对。',
  signedOut: '未登录。登录发起任务的账号后才能发送。', otherAccount: '由另一个账号发起。登录该账号后才能发送。',
  unproven: '旧版本没有记录发起账号，无法确认应发往哪里。', unclear: '目录归属有冲突，核对后才能发送。',
  revoked: '此目录的远程授权已解除。重新授权后，登记未变的结果会继续发送。', moved: '此目录已由另一应用或电脑管理。',
  identity: '这台电脑已重新登记，原来的登记不再有效。', target: '目录或会话已不是任务发起时的那一个。',
};
const outcomes: Record<string, Label> = { succeeded: '任务已完成', failed: '任务失败', cancelled: '任务已取消' };
/** What went wrong with an ended delivery. The result itself is safe in every case. */
export const deliveryProblems: Partial<Record<OfficeIssue, Label>> = {
  storage: '未能保存，结果仍在等待。请检查磁盘空间后重试。', changed: '情况已变化，请按最新内容重新确认。',
};

/** How many results of one folder need the user. Those that only wait for a connection do not. */
export function undecided(deliveries?: Deliveries) {
  return (deliveries?.issues ?? []).reduce((sum, issue) => issue.standing === 'temporarilyUnavailable' ? sum : sum + issue.count, 0);
}

/** Finished work that the phone has not heard about. Ending a delivery is offered only where nothing can send it by itself. */
export function DeliveryIssues({ deliveries, disabled, end }: { deliveries?: Deliveries; disabled: boolean; end: (issue: DeliveryIssue) => void }) {
  const t = useText();
  if (!deliveries || !deliveries.waiting && !deliveries.issues.length) return null;
  return <div className="office-local office-results"><strong>{t('未送达手机的结果')}</strong>
    {deliveries.issues.map(issue => <div key={`${issue.chatArea}:${issue.cause}`} data-cause={issue.cause}>
      <span>{t(areaName[issue.chatArea])} · {t('{count} 条', { count: issue.count })}</span>
      <span className="small-status" data-status={issue.standing === 'temporarilyUnavailable' ? undefined : 'waiting'}><span className="dot" />{t(standings[issue.standing])}</span>
      <span className="office-path">{t(causes[issue.cause])}</span>
      {issue.records.length > 0 && <span className="settings-actions"><button type="button" disabled={disabled}
        aria-label={`${t('结束补报')} · ${t(areaName[issue.chatArea])}`} onClick={() => end(issue)}>{t('结束补报')}</button></span>}
    </div>)}
    {deliveries.waiting > 0 && <p>{t('连接后自动发送：{count} 条。', { count: deliveries.waiting })}</p>}
  </div>;
}

/** Exactly what one confirmation covers. Only the account that sent the messages sees more than a number. */
export function EndedResults({ issue }: { issue: DeliveryIssue }) {
  const t = useText(), language = useContext(DisplayLanguage);
  const { records, count } = issue, known = records.filter(record => record.executionId);
  return <>
    <p>{t('结束后，这些结果不再发往手机，也不能恢复补报。本机的任务结果、历史和队列不变。')}</p>
    <div className="office-affected"><p>{t(areaName[issue.chatArea])} · {t('{count} 条', { count: records.length })}</p>
      {known.length > 0 && <ul>{known.map(({ id, executionId, status, occurredAt }) => <li key={id}>
        {t(outcomes[status ?? ''] ?? '待核对')}{occurredAt !== undefined && <> · <time dateTime={new Date(occurredAt).toISOString()}>{new Date(occurredAt).toLocaleString(language)}</time></>}{' '}
        <small>{executionId}</small>
      </li>)}</ul>}
    </div>
    {!known.length && <p>{t('无法确认由当前账号发起，只显示数量。')}</p>}
    {count > records.length && <p>{t('每次最多处理 {listed} 条，其余 {rest} 条需再次确认。', { listed: records.length, rest: count - records.length })}</p>}
  </>;
}
