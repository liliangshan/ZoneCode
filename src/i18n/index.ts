import { cloud } from './cloud.ts';
import { runtimeTools } from './runtimeTools.ts';
import { shell, type Translations } from './shell.ts';
import { settings } from './settings.ts';
import { providers } from './providers.ts';
import { desktop } from './desktop.ts';
import { projects } from './projects.ts';
import { onboarding } from './onboarding.ts';
import { management } from './management.ts';
import { files } from './files.ts';
import { dock } from './dock.ts';
import { browser } from './browser.ts';
import { preview } from './preview.ts';
import { shortcuts } from './shortcuts.ts';
import { credentials } from './credentials.ts';
import { mcp } from './mcp.ts';
import { releases } from './releases.ts';
import { system } from './system.ts';
import { conversations } from './conversations.ts';
import { office } from './office.ts';

export const languages = { 'zh-cn': '简体中文', 'zh-tw': '繁體中文', en: 'English', ja: '日本語', ko: '한국어', fr: 'Français', de: 'Deutsch' } as const;
export type Language = keyof typeof languages;
const columns = { en: 0, 'zh-tw': 1, ja: 2, ko: 3, fr: 4, de: 5 } as const;
export const messages = { ...cloud, ...runtimeTools, ...shell, ...settings, ...providers, ...desktop, ...projects, ...onboarding, ...management, ...mcp, ...credentials, ...shortcuts, ...files, ...dock, ...preview, ...browser, ...office, ...system, ...releases, ...conversations };
export type Label = keyof typeof messages;
const preferenceKey = 'zonecode.language';

/** Prefer the first supported system locale; explicit Chinese scripts take precedence over regions. */
export function systemLanguage(locales: readonly string[]): Language {
  for (const tag of locales) {
    try {
      const locale = new Intl.Locale(tag.replaceAll('_', '-'));
      if (locale.language === 'zh') return locale.maximize().script === 'Hant' ? 'zh-tw' : 'zh-cn';
      if (Object.hasOwn(languages, locale.language)) return locale.language as Language;
    } catch { /* Ignore malformed OS locale tags and try the next language. */ }
  }
  return 'en';
}

/** Only an explicit choice overrides the OS; never write during render or store other window data. */
export function deviceLanguage(): Language {
  try { return systemLanguage(navigator.languages?.length ? navigator.languages : [navigator.language]); }
  catch { return 'en'; }
}

export function initialLanguage(): Language {
  try {
    const saved = localStorage.getItem(preferenceKey);
    if (saved && Object.hasOwn(languages, saved)) return saved as Language;
  } catch { /* Storage may be unavailable in private windows. */ }
  return deviceLanguage();
}

/** Save a single non-sensitive preference, reporting failure separately from live switching. */
export function saveLanguage(value: Language) {
  try { localStorage.setItem(preferenceKey, value); return true; } catch { return false; }
}

/** Resolve a partial translation row against the required English cell, including blank translations. */
export function localize(language: Language, source: string, row: Partial<Translations> & { 0: string }) {
  if (language === 'zh-cn') return source;
  const translated = row[columns[language]];
  return translated?.trim() ? translated : row[0];
}

/** Translate only catalog keys; interpolated names, paths, counts and other values are not parsed again. */
export function translator(language: Language) {
  return function translate(key: Label, values: Record<string, string | number> = {}): string {
    const text = localize(language, key, messages[key]);
    return text.replace(/\{(\w+)\}/g, (match, name) => Object.hasOwn(values, name) ? String(values[name]) : match);
  };
}

/** Provide wording to the wizard, tray, permission and notification hosts without enabling system services. */
export function systemCopy(language: Language) {
  const t = translator(language);
  return {
    setup: [t('语言与区域'), t('配置模型'), t('准备本地环境'), t('下载'), t('重新检测'), t('重试'), t('选择项目')],
    tray: { show: t('显示主窗口'), quit: t('退出 ZoneCode') },
    permission: { allow: t('允许'), deny: t('拒绝') },
    /** Identify the originating area in each notification without leaking message contents. */
    notification(event: 'finished' | 'failed' | 'question' | 'authorization', project: string, area: 'main' | 'parallel') {
      const titles = { finished: '任务结束', failed: '任务失败', question: '等待回答', authorization: '等待授权' } as const;
      return { title: t(titles[event]), body: `${project} · ${t(area === 'main' ? '主工作区' : '并行任务区')}` };
    },
  };
}
