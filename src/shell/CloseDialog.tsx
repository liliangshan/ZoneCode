import { useLayoutEffect, useRef } from 'react';
import { useText } from '../i18n/context';
import type { Label } from '../i18n';
import { areaName, type ClosePlan, type Project } from './projects';

export type CloseRequest = { project: Project; plan: ClosePlan; review?: boolean; stopping?: boolean; pendingRelease?: Project['pendingRelease'] };
const titles = { close: '关闭项目', archive: '归档项目', remove: '从列表移除', exit: '退出 ZoneCode' } as const;
const status = { running: '运行中', question: '等待回答', permission: '等待授权', unknown: '待核对' } as const;

/** Display only the original project's frozen inventory. Escape cancels only before a stop has been sent. */
export function CloseDialog({ request, busy, error, decide }: {
  request: CloseRequest; busy: boolean; error?: Label; decide: (confirm: boolean) => void;
}) {
  const t = useText();
  const modal = useRef<HTMLDialogElement>(null);
  const { project, plan, review, stopping, pendingRelease } = request;
  const action = pendingRelease === 'cancel' ? '重试取消' : pendingRelease ? '重试' :
    review ? '核对并保持关闭' : stopping ? '重试' : '停止任务并继续';
  useLayoutEffect(() => {
    const node = modal.current!;
    node.showModal();
    return () => node.close();
  }, []);
  return <dialog ref={modal} className="panel-dialog project-dialog close-dialog" aria-labelledby="close-heading"
    onCancel={event => { event.preventDefault(); if (!busy) decide(false); }}>
    <div className="dialog-content provider-form">
      <div className="dialog-top"><h2 id="close-heading">{t(review ? '核对关闭操作' : titles[plan.intent.kind])}</h2></div>
      <div><strong>{project.name}</strong><p className="path">{project.path}</p></div>
      {!pendingRelease && !stopping && <p>{t(review ? '上次操作中断。请先查看两区历史。核对后项目保持关闭，未确认的任务不会重发。' : '已暂停派发新任务。返回后保留原来的队列状态。')}</p>}
      {!pendingRelease && stopping && plan.affected.length > 0 && <p>{t('停止已请求。返回后仍暂停派发，可从项目列表核对未确认的任务。')}</p>}
      {plan.affected.length > 0 && <div className="settings-card">
        {plan.affected.map(turn => <div className="preference-row" key={turn.area}>
          <span>{t(areaName[turn.area])}</span><span className="small-status">{t(status[turn.kind])}</span>
        </div>)}
      </div>}
      {pendingRelease ? <p role="alert">{t('上次操作尚未确认。重试只核对保存结果，不会重发任务。')}</p> : error && <p role="alert">{t(error)}</p>}
      <div className="settings-actions">
        <button disabled={busy} onClick={() => decide(false)}>{t('返回')}</button>
        <button disabled={busy} className="filled" onClick={() => decide(true)}>{t(action)}</button>
      </div>
    </div>
  </dialog>;
}
