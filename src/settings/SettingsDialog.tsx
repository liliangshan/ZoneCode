import { useText } from '../i18n/context';
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { getTauriVersion, getVersion } from '@tauri-apps/api/app';
import { isTauri } from '@tauri-apps/api/core';
import { version } from '../../package.json';
import license from '../../LICENSE?raw';
import { Icon } from '../shell/Icon';
import { ConnectionInfo, type RemoteView } from '../shell/PanelDialog';
import type { Project, Target } from '../shell/projects';
import type { Leave } from './McpEditor';
import type { Guard } from './McpPanel';
import { BackupSettings, Releases } from './Releases';
import { Diagnostics } from './Diagnostics';
import { CloudSettings } from './CloudSettings';
import { RuntimeTools } from './RuntimeTools';
import { useRuntimeUpdates } from './runtimeUpdates';
import { modifier } from '../shell/systemControls';
import { Providers } from './Providers';
import { fonts, languages, sizes, themes, type PreferenceProps, type Preferences, type ProviderProps } from './preferences';

const categories = [
  ['general', '通用', 'general'], ['runtime', '本地运行环境', 'download'], ['providers', '模型供应商', 'provider'], ['cloud', '图片云存储', 'cloud'], ['mcp', 'MCP 工具', 'tools'],
  ['credentials', '项目凭据', 'shield'], ['remote', '远程办公', 'office'], ['browser', '浏览器', 'preview'], ['security', '安全', 'shield'], ['shortcuts', '快捷键', 'keyboard'],
  ['data', '数据与日志', 'archive'], ['about', '关于', 'info'],
] as const;
export type Category = typeof categories[number][0];

/** Keep descriptive text and the corresponding control together when the pane wraps. */
function Row({ title, note, children }: { title: string; note?: string; children: ReactNode }) {
  return <div className="preference-row"><div><strong>{title}</strong>{note && <p>{note}</p>}</div>{children}</div>;
}

/** Render mutually exclusive appearance or size choices with native keyboard activation. */
function Segments<K extends string>({ label, options, value, choose }: {
  label: string; options: Record<K, string>; value: K; choose: (value: K) => void;
}) {
  return <div className="settings-segments" role="group" aria-label={label}>
    {(Object.keys(options) as K[]).map(key => <button key={key} aria-pressed={key === value} onClick={() => choose(key)}>
      {key === 'light' && <Icon name="sun" size={14} />}{key === 'dark' && <Icon name="moon" size={14} />}{options[key]}
    </button>)}
  </div>;
}

/** Use a platform dropdown for language and font lists, including their keyboard and edge handling. */
function Choice<K extends string>({ label, options, value, choose }: {
  label: string; options: Record<K, string>; value: K; choose: (value: K) => void;
}) {
  return <label className="preference-choice"><select data-preference={options === languages ? 'language' : undefined} aria-label={label} value={value} onChange={event => choose(event.target.value as K)}>
    {(Object.keys(options) as K[]).map(key => <option key={key} value={key}>{options[key]}</option>)}
  </select><Icon name="chevron" size={14} /></label>;
}

/** Reflect each system preference independently. The UI does not register startup or post notifications. */
function Toggle({ title, note, value, toggle }: { title: string; note: string; value: boolean; toggle: () => void }) {
  return <Row title={title} note={note}><button className="settings-switch" role="switch" aria-label={title} aria-checked={value} onClick={toggle} /></Row>;
}

/** Read and update exactly the same preferences used by the gear menu and chat pane. */
function General({ prefs, change, warning }: PreferenceProps) {
  const t = useText();
  const fontOptions = { system: t(fonts.system), sans: t(fonts.sans), serif: t(fonts.serif), mono: t(fonts.mono) };
  return <>
    <h3>{t('外观')}</h3>
    <section className="settings-card">
      <Row title={t('外观')} note={t('选择应用的明暗外观')}>
        <Segments<Preferences['theme']> label={t('外观')} value={prefs.theme} options={{ light: t(themes.light), dark: t(themes.dark), system: t(themes.system) }} choose={theme => change({ theme })} />
      </Row>
      <Row title={t('语言')} note={t('选择界面显示语言')}>
        <Choice<Preferences['language']> label={t('语言')} value={prefs.language} options={languages} choose={language => change({ language })} />
      </Row>
    </section>
    {warning && <p role="alert" className="settings-note">{t(warning)}</p>}
    <h3>{t('字体与字型')}</h3>
    <section className="settings-card">
      <Row title={t('字体大小')} note={t('调整界面和消息文字大小')}>
        <Segments<Preferences['size']> label={t('字体大小')} value={prefs.size} options={{ small: t(sizes.small), normal: t(sizes.normal), large: t(sizes.large), largest: t(sizes.largest) }} choose={size => change({ size })} />
      </Row>
      <Row title={t('界面字体')} note={t('对话内容以外的界面文字')}>
        <Choice<Preferences['uiFont']> label={t('界面字体')} value={prefs.uiFont} options={fontOptions} choose={uiFont => change({ uiFont })} />
      </Row>
      <Row title={t('对话字体')} note={t('对话消息的正文文字')}>
        <Choice<Preferences['chatFont']> label={t('对话字体')} value={prefs.chatFont} options={{ inherit: t('与界面字体相同'), ...fontOptions }} choose={chatFont => change({ chatFont })} />
      </Row>
    </section>
    <h3>{t('启动与后台运行')}</h3>
    <section className="settings-card">
      <Toggle title={t('开机自动启动')} note={t('登录系统时自动打开 ZoneCode')} value={prefs.startup} toggle={() => change({ startup: !prefs.startup })} />
    </section>
    <p className="settings-note">{t(isTauri() ? '关闭窗口后，任务继续在后台运行。从系统托盘或菜单栏选择「显示主窗口」可返回，选择「退出 ZoneCode」才会结束后台运行。' : '桌面端接入后台运行后，关闭窗口将保留系统托盘或菜单栏中的应用，任务和远程办公会继续运行。选择「退出 ZoneCode」才会结束后台运行。')}</p>
    <h3>{t('通知')}</h3>
    <section className="settings-card">
      <Toggle title={t('任务结束')} note={t('每条任务结束时单独提醒')} value={prefs.finished} toggle={() => change({ finished: !prefs.finished })} />
      <Toggle title={t('等待回答')} note={t('任务需要你补充信息时提醒')} value={prefs.question} toggle={() => change({ question: !prefs.question })} />
      <Toggle title={t('等待授权')} note={t('任务需要你授权时提醒')} value={prefs.authorization} toggle={() => change({ authorization: !prefs.authorization })} />
    </section>
    <p className="settings-note">{isTauri() ? <>{t('偏好由系统保存。')} {t('系统通知只显示项目、区域和状态。首次提醒时可能需要系统许可。自动启动尚未接入。')}</> : t('除语言外，偏好仅在当前窗口保留。自动启动和系统通知尚未接入。')}</p>
  </>;
}

/** What the AI may do without asking. Each chat area keeps its own access setting. */
function Security({ prefs, change, warning }: PreferenceProps) {
  const t = useText();
  return <>
    <h3>{t('安全')}</h3>
    <section className="settings-card">
      <Row title={t('AI 上传项目外的文件')} note={t('AI 在内置浏览器中向网页提交文件时')}>
        <Segments<Preferences['browserUpload']> label={t('AI 上传项目外的文件')} value={prefs.browserUpload} options={{ ask: t('每次确认'), allow: t('自动允许') }} choose={browserUpload => change({ browserUpload })} />
      </Row>
    </section>
    {warning && <p role="alert" className="settings-note">{t(warning)}</p>}
    <p className="settings-note">{t(prefs.browserUpload === 'allow' ? 'AI 上传任何文件都不再询问，请只在信任所用网页时开启。' : '项目内的文件按聊天区域的访问权限处理，项目外的文件每次都先问您。')} {t('下载的文件存到系统的「下载」文件夹，不会自动打开。')}</p>
  </>;
}

/** Show the packaged version and license without making an update or network request. */
function About() {
  const t = useText();
  const [runtime, setRuntime] = useState('');
  /** Keep the original desktop runtime check available in the About category. */
  async function checkRuntime() {
    if (!isTauri()) { setRuntime(t('浏览器预览 · 未连接桌面端')); return; }
    try {
      const [appVersion, tauri] = await Promise.all([getVersion(), getTauriVersion()]);
      setRuntime(`ZoneCode ${appVersion} · Tauri ${tauri}`);
    } catch { setRuntime(t('无法读取版本，请重试。')); }
  }
  return <div className="settings-card settings-copy">
    <strong>ZoneCode {version} · {t('测试版 · 无发行签名')}</strong>
    <Releases />
    <div className="settings-actions"><button onClick={checkRuntime}>{t('检查运行环境')}</button></div>
    {runtime && <output aria-live="polite">{runtime}</output>}
    <details><summary>{t('开源许可')}</summary><pre>{license}</pre></details>
  </div>;
}

/** Present the category's currently available local information without implying system integration. */
function OtherSettings({ section, guard, ...view }: RemoteView & { section: Category; project?: Project; target?: Target | null; guard: Guard }) {
  const t = useText();
  if (section === 'about') return <About />;
  if (section === 'shortcuts') return <>
    <section className="settings-card">
      <Row title={t('发送')}><kbd>Enter</kbd></Row><Row title={t('换行')}><kbd>Shift + Enter</kbd></Row>
      <Row title={t('停止当前任务')}><kbd>{modifier} + .</kbd></Row>
      <Row title={t('切换区域')}><kbd>{modifier} + [</kbd></Row>
      <Row title={t('切换项目')}><kbd>{modifier} + ]</kbd></Row>
      <Row title={t('打开设置')}><kbd>{modifier} + ,</kbd></Row>
      <Row title={t('关闭菜单或设置')}><kbd>Esc</kbd></Row>
    </section>
    <p className="settings-note">{t('只在当前窗口生效。发送和停止仅作用于当前聊天区域。')}</p>
  </>;
  return <section className="settings-card settings-copy">
    {(section === 'remote' || section === 'mcp' || section === 'credentials') && <ConnectionInfo {...view} kind={section === 'remote' ? 'device' : section} guard={guard} />}
    {section === 'browser' && <p>{t('在隔离视图中打开项目内的静态 HTML。仅运行可信项目。')}</p>}
  </section>;
}

/** Keep one modal above the existing workspace. Closing restores the persistent opener, not a menu row. */
export function SettingsDialog({ prefs, change, warning, providers, providerError, addProvider, imported, contextDefault, prepare, projects, conversationTitle, project, target, navigation, initial, onClose }: PreferenceProps & ProviderProps & RemoteView & {
  prepare?: () => void; project?: Project; target?: Target | null; initial?: Category; onClose: () => void;
}) {
  const t = useText();
  const { available } = useRuntimeUpdates();
  const [section, setSection] = useState<Category>(initial ?? 'general');
  const dialog = useRef<HTMLDialogElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const leave = useRef<Leave | null>(null);
  const hold = useRef<Guard>(next => { leave.current = next; }).current;
  /** An editor with unsaved text answers before its page goes away. */
  function ask(proceed: () => void) { if (!leave.current || leave.current(proceed)) proceed(); }
  useLayoutEffect(() => {
    const modal = dialog.current!;
    const opener = document.activeElement;
    modal.showModal();
    return () => {
      modal.close();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);
  useLayoutEffect(() => { content.current!.scrollTop = 0; }, [section]);
  useLayoutEffect(() => {
    const active = dialog.current!.querySelector<HTMLElement>('[data-category][aria-current=page]')!;
    /** Keep the selected category fully visible when the rail turns into a horizontal strip. */
    function reveal() { active.scrollIntoView({ inline: 'nearest', block: 'nearest' }); }
    const observer = new ResizeObserver(reveal);
    observer.observe(active.parentElement!);
    observer.observe(active);
    reveal();
    return () => observer.disconnect();
  }, [section, prefs.language]);
  const title = t(categories.find(([key]) => key === section)![1]);
  return <dialog className="settings-dialog" ref={dialog} aria-labelledby="settings-title"
    onCancel={event => { event.preventDefault(); ask(onClose); }}
    onClick={event => { if (event.target === dialog.current) ask(onClose); }}>
    <div className="settings-layout">
      <div className="settings-rail">
        <h2 id="settings-title">{t('设置')}</h2>
        <nav aria-label={t('设置分类')}>{categories.filter(([key]) => key !== 'runtime' || prepare).map(([key, label, icon]) =>
          <button key={key} className="nav-button" data-category={key} aria-current={section === key ? 'page' : undefined}
            onClick={e => { if (key !== section) ask(() => setSection(key)); e.currentTarget.scrollIntoView({ inline: 'nearest', block: 'nearest' }); }}>
            <Icon name={icon} size={15} />{t(label)}
            {key === 'runtime' && available && <span className="update-dot" role="img" aria-label={t('组件有新版本')} />}
          </button>)}</nav>
      </div>
      <button className="icon-button settings-close" aria-label={t('关闭设置')} title={t('关闭设置')} onClick={() => ask(onClose)}><Icon name="close" size={16} /></button>
      <div className="settings-content" ref={content} role="region" aria-label={title}>
        {section === 'runtime' && prepare ? <RuntimeTools prepare={prepare} /> : section === 'cloud' ? <CloudSettings providers={providers} /> : section === 'data' ? <><Diagnostics projects={projects} /><BackupSettings imported={imported} /></> : section === 'general' ? <General prefs={prefs} change={change} warning={warning} /> : section === 'security' ? <Security prefs={prefs} change={change} warning={warning} /> : section === 'providers' ?
          <Providers providers={providers} contextDefault={contextDefault} providerError={providerError} imported={imported} addProvider={addProvider} /> : <><h3>{title}</h3><OtherSettings section={section} project={project} projects={projects} conversationTitle={conversationTitle} target={target} navigation={navigation} guard={hold} /></>}
      </div>
    </div>
  </dialog>;
}
