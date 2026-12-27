import { useRef, useState } from 'react';
import type { OfficeSnapshot, Reach, RemoteState } from '../bridge/office';
import type { Label } from '../i18n';
import { useText } from '../i18n/context';
import { Icon } from '../shell/Icon';
import { areaName, areas, displayName, type Project } from '../shell/projects';
import { undecided } from './OfficeDeliveries';
import { productName } from './OfficeOwnership';

/** What this computer's connection is doing, what follows from it, and what the user can do about it. Without a login the
 * native side reports no connection, so nothing here has to ask for one. */
const remotes: Record<RemoteState, { label: Label; note?: Label; switch?: 'connect' | 'disconnect' }> = {
  disconnected: { label: '未连接' }, unavailable: { label: '远程连接不可用' },
  connecting: { label: '正在连接', switch: 'disconnect' }, online: { label: '在线', switch: 'disconnect' },
  recovering: { label: '正在恢复', note: '会自动重新连接，本地任务不受影响。', switch: 'disconnect' },
  paused: { label: '已断开', note: '重启或网络恢复后也不会自动连接。', switch: 'connect' },
  inUse: { label: '另一 ZoneCode 进程仍在线', note: '这里不会抢占。请先退出另一进程，再重新连接。', switch: 'connect' },
  unproven: { label: '需重新登录', note: '本应用的登记已失效。请退出登录，重新登录后再试。' },
  unsupported: { label: '中控版本较旧', note: '暂不支持 ZoneCode 远程连接，稍后会自动重试。', switch: 'connect' },
  outdated: { label: '需升级 ZoneCode', note: '当前版本过旧，升级后再连接。', switch: 'connect' },
  refused: { label: '中控拒绝连接', note: '请刷新核对账号和电脑，稍后会自动重试。', switch: 'connect' },
};
export const grantLabels = { unknown: '待确认', unauthorized: '未授权', authorized: '已授权', conflict: '待确认', mainOnly: '仅主区已登记' } as const;
const reaches: Record<Reach, Label> = { waiting: '等待同步', online: '在线', unready: '未就绪', tooLarge: '登记信息过大' };

/** Only an open folder of this computer can be offered to a phone. */
export const offered = (project: Project) => !project.archived && !project.closed && !project.closing && !project.example;
const granted = ({ grants }: OfficeSnapshot, id: string) => grants[id] === 'authorized' || grants[id] === 'mainOnly';
/** The folder needs a decision. One that was never allowed is no trouble, and one that is only offline needs none. */
const troubled = ({ grants, deliveries }: OfficeSnapshot, id: string) => grants[id] === 'conflict' || grants[id] === 'mainOnly' || undecided(deliveries?.[id]) > 0;

/** Whether a phone can use one area now. What the local assistant is doing proves nothing about that. */
function reach({ grants, presence }: OfficeSnapshot, id: string, area: typeof areas[number]): { label: Label; online?: boolean } {
  if (area === 'parallel' && grants[id] === 'mainOnly') return { label: '未登记' };
  const known = presence?.[id]?.[area];
  return { label: known ? reaches[known] : '离线', online: known === 'online' };
}

/** The connection serves every folder. One folder's page can bring it back, but only the overview ends it for all of them. */
export function Connection({ snapshot, device, said, disabled, change }: {
  snapshot: OfficeSnapshot; device: boolean; said?: Label; disabled: boolean; change: (kind: 'connect' | 'disconnect') => void;
}) {
  const t = useText();
  const { label, note, ...remote } = remotes[snapshot.remote];
  const kind = device || remote.switch === 'connect' ? remote.switch : undefined;
  return <div><dt>{t('电脑连接')}</dt><dd className="office-row"><span>
    <span>{snapshot.computer && <><bdi>{snapshot.computer}</bdi> · </>}{t(label)}</span>
    {kind && <span className="settings-actions"><button type="button" disabled={disabled} onClick={() => change(kind)}>{t(kind === 'connect' ? '重新连接' : '断开')}</button></span>}
  </span></dd>
    {note && note !== said && <dd className="office-path">{t(note)}</dd>}</div>;
}

/** Name the application that answers for a folder, but only as far as the controller's own record goes. */
export function Holder({ snapshot, project }: { snapshot: OfficeSnapshot; project: Project }) {
  const t = useText();
  const held = snapshot.held?.[project.id];
  if (granted(snapshot, project.id)) return <>ZoneCode</>;
  if (snapshot.grants[project.id] !== 'conflict') return null;
  return held ? <>{productName(held.product, t)} · <bdi>{held.computer}</bdi></> : <>{t('无法确认归属')}</>;
}

/** The two areas as a phone sees them. */
export function PhoneAreas({ snapshot, project }: { snapshot: OfficeSnapshot; project: Project }) {
  const t = useText();
  if (!granted(snapshot, project.id)) return null;
  return <div className="office-local office-phone"><strong>{t('手机可用状态')}</strong>
    {areas.map(area => {
      const { label, online } = reach(snapshot, project.id, area);
      return <div key={area}>{t(areaName[area])}<span className="small-status" data-status={online ? 'idle' : undefined}><span className="dot" />{t(label)}</span></div>;
    })}
  </div>;
}

/** Count only what was read completely. After a failed reading, a number would claim too much. */
export function Totals({ snapshot, projects }: { snapshot: OfficeSnapshot; projects: readonly Project[] }) {
  const t = useText();
  const rows = projects.filter(offered);
  if (!snapshot.checked) return <>{t('待确认')}</>;
  return <>{t('{granted} 个已授权 · {online} 个在线 · {pending} 个待处理', {
    granted: rows.filter(p => granted(snapshot, p.id)).length,
    online: rows.filter(p => granted(snapshot, p.id) && areas.some(area => reach(snapshot, p.id, area).online)).length,
    pending: rows.filter(p => troubled(snapshot, p.id)).length,
  })}</>;
}

/** Every local folder with its own remote state. The list never leaves this computer; the controller knows only what was allowed. */
export function RemoteProjectList({ projects, snapshot, working, disabled, open }: {
  projects: readonly Project[]; snapshot: OfficeSnapshot; working?: string; disabled: boolean;
  open: (id: string, step?: 'authorize' | 'revoke') => void;
}) {
  const t = useText();
  const input = useRef<HTMLInputElement>(null);
  const [search, setSearch] = useState('');
  const [only, setOnly] = useState(false);
  const rows = projects.filter(p => !p.archived);
  const needing = rows.filter(p => troubled(snapshot, p.id));
  const term = search.trim().toLocaleLowerCase();
  const shown = (only ? needing : rows).filter(p => !term || p.name.toLocaleLowerCase().includes(term) || p.path.toLocaleLowerCase().includes(term));
  function clear() { setSearch(''); input.current?.focus(); }

  return <section className="office-projects" aria-label={t('远程项目')}>
    <div className="office-tools"><strong>{t('远程项目')}</strong>
      {(only || needing.length > 0 && rows.length > 1) && <button type="button" className="office-filter" aria-pressed={only} onClick={() => setOnly(!only)}>{t('只看需要处理的项目')}</button>}
      {rows.length > 5 && <div className="search">
        <Icon name="search" size={15} />
        <input ref={input} aria-label={t('搜索项目')} placeholder={t('搜索项目或路径')} value={search} onChange={event => setSearch(event.target.value)}
          onKeyDown={event => {
            if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.keyCode === 229 || !search) return;
            event.preventDefault(); event.stopPropagation(); clear(); // The first Escape empties the search, only the next one closes the window.
          }} />
        {search && <button type="button" aria-label={t('清空搜索')} title={t('清空搜索')} onClick={clear}><Icon name="close" size={14} /></button>}
      </div>}
    </div>
    {!rows.length ? <p>{t('请先打开一个本地项目。')}</p> : !shown.length ? <p>{t(only && !term ? '没有需要处理的项目' : '没有匹配的项目')}</p> :
      <ul className="office-list">{shown.map(p => {
        const name = displayName(p, projects), waiting = undecided(snapshot.deliveries?.[p.id]);
        const known = !!snapshot.email && offered(p), grant = snapshot.grants[p.id] ?? 'unknown', allowed = known && granted(snapshot, p.id);
        const state: Label | undefined = p.closed ? '已关闭' : p.closing ? '待核对' : !known ? undefined : working === p.id ? '正在核对' : grantLabels[grant];
        return <li key={p.id} data-id={p.id}>
          <button type="button" className="provider-row" title={p.path} onClick={() => open(p.id)}>
            <span className="office-item"><span>{name}</span><small dir="auto">{p.path}</small>
              {known && grant === 'conflict' && <small>{snapshot.held?.[p.id] && <>{t('由另一应用管理')} · </>}<Holder snapshot={snapshot} project={p} /></small>}
              {allowed && <small>{areas.map(area => `${t(areaName[area])} ${t(reach(snapshot, p.id, area).label)}`).join(' · ')}</small>}
              {waiting > 0 && <small className="office-due">{t('{count} 条结果待处理', { count: waiting })}</small>}
            </span>
            {state && <span className="provider-count">{t(state)}</span>}<Icon name="chevron" size={14} />
          </button>
          {known && (allowed || grant === 'unauthorized') && <button type="button" className="settings-switch" role="switch" aria-checked={allowed} disabled={disabled}
            aria-label={t('远程操作 {name}', { name })} onClick={() => open(p.id, allowed ? 'revoke' : 'authorize')} />}
        </li>;
      })}</ul>}
  </section>;
}
