import { useText } from '../i18n/context';
import { useLayoutEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { Area } from '../../packages/chat-protocol/index.ts';
import { examples, type Target, type Project } from './projects';
import { RemoteOffice } from '../settings/RemoteOffice';
import { CredentialPanel } from '../settings/CredentialPanel';
import { McpPanel, type Guard } from '../settings/McpPanel';
import type { Leave } from '../settings/McpEditor';
import { isTauri } from '@tauri-apps/api/core';

export type Panel = 'samples' | 'device' | 'remote' | 'feedback' | 'mcp' | 'credentials' | 'error';
const titles = { samples: '打开项目', device: '远程办公', remote: '远程办公', feedback: '反馈', mcp: 'MCP 工具', credentials: '项目凭据', error: '无法打开项目' } as const;

/** What the remote pages show. The entry is part of it: 'device' starts with this computer, 'remote' with the open folder. */
export type RemoteView = { projects: readonly Project[]; conversationTitle?: (project: Project, area: Area) => string | undefined; navigation?: Promise<void> };

/** Show identical connection information in settings and in the standalone remote or MCP panel. */
export function ConnectionInfo({ kind, project, projects, conversationTitle, target, guard, navigation }: RemoteView & {
  kind: 'device' | 'remote' | 'mcp' | 'credentials'; project?: Project; target?: Target | null; guard?: Guard;
}) {
  const t = useText();
  if (kind === 'credentials') {
    if (!isTauri() || !project || project.example || project.id !== target?.projectId || project.archived || project.closed || project.closing || project.pendingRelease || project.pendingConfirmation) return <p>{t('请先打开一个本地项目。')}</p>;
    return <CredentialPanel key={project.id} projectId={project.id} project={project.name} guard={guard} navigation={navigation} />;
  }
  if (kind === 'mcp' && isTauri() && !project?.example) {
    if (!project || !target || project.id !== target.projectId || project.archived || project.closed || project.closing) return <p>{t('请先打开项目，再连接 MCP 工具。')}</p>;
    return <McpPanel key={project.id} projectId={project.id} project={project.name} guard={guard} />;
  }
  return kind !== 'mcp' ? <RemoteOffice key={kind} initial={kind === 'remote' ? 'project' : 'device'} project={project} projects={projects} conversationTitle={conversationTitle} /> : <>
    <p className="small-status"><span className="dot" />{t('未连接工具')}</p>
    <p>{t('离线演示不安装或调用工具。关闭后可继续编辑草稿。')}</p>
  </>;
}

/** Use one native modal for all entry points. Dismissal never changes the selected project. */
export function PanelDialog({ panel, project, projects, conversationTitle, target, navigation, error, onClose, onSample }: RemoteView & {
  panel: Panel; project?: Project; target?: Target | null; error: string; onClose: () => void;
  onSample: (sample: typeof examples[number]) => void;
}) {
  const t = useText();
  const ref = useRef<HTMLDialogElement>(null);
  const [copied, setCopied] = useState('');
  const feedback = useRef<HTMLTextAreaElement>(null);
  const leave = useRef<Leave | null>(null);
  /** An editor with unsaved text answers first, whichever way the dialog is dismissed. */
  function close() { if (!leave.current || leave.current(onClose)) onClose(); }
  useLayoutEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  /** Copy only the user's own words. Never attach project data or send a report automatically. */
  async function copyFeedback() {
    const field = feedback.current!;
    if (!field.value.trim()) { field.focus(); return; }
    try { await navigator.clipboard.writeText(field.value); setCopied(t('已复制，未发送。')); }
    catch { field.select(); setCopied(t('无法自动复制，请手动复制已选中的内容。')); }
  }
  return <dialog ref={ref} aria-labelledby="panel-title" className="panel-dialog"
    onCancel={event => { event.preventDefault(); close(); }}
    onClick={event => { if (event.target === ref.current) close(); }}>
    <div className="dialog-content">
      <div className="dialog-top"><h2 id="panel-title">{t(titles[panel])}</h2>
        <button className="icon-button" aria-label={t('关闭')} onClick={close}><Icon name="close" /></button>
      </div>
      {panel === 'samples' && <>
        <p>{t('浏览器预览使用示例项目。要选择本地文件夹，请在桌面端打开。')}</p>
        {examples.map(item => <button key={item.path} className="dialog-row" onClick={() => onSample(item)}>
          <Icon name="folder" /><span>{item.path}</span><Icon name="chevron" size={14} />
        </button>)}
      </>}
      {(panel === 'device' || panel === 'remote' || panel === 'mcp' || panel === 'credentials') && <ConnectionInfo kind={panel} project={project} projects={projects} conversationTitle={conversationTitle}
        target={target} navigation={navigation} guard={next => { leave.current = next; }} />}
      {panel === 'feedback' && <>
        <p>{t('写下遇到的问题和复现步骤，复制后可自行提交。请勿包含密钥或个人信息。')}</p>
        <textarea aria-label={t('反馈内容')} ref={feedback} rows={5} onChange={() => setCopied('')} />
        <button className="dialog-row" onClick={copyFeedback}>{t('复制反馈')}</button>
        <output aria-live="polite">{copied}</output>
      </>}
      {panel === 'error' && <p role="alert">{error}</p>}
    </div>
  </dialog>;
}
