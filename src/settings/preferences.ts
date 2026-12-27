import { useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { initialLanguage, saveLanguage, languages, deviceLanguage, type Label, type Language } from '../i18n';
import { storageError, type Startup } from '../bridge/storage';
export { languages };
export const themes = { light: '浅色', dark: '深色', system: '跟随系统' } as const;
export const sizes = { small: '小', normal: '标准', large: '大', largest: '特大' } as const;
export const fonts = { system: '系统默认', sans: '无衬线体', serif: '衬线体', mono: '等宽字体' } as const;
const families = {
  system: "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Microsoft YaHei', sans-serif",
  sans: 'Arial, sans-serif', serif: 'Georgia, serif', mono: 'Menlo, Consolas, monospace',
};
const pixels = { small: 12, normal: 13, large: 15, largest: 17 };
export type Preferences = {
  theme: keyof typeof themes; language: keyof typeof languages; size: keyof typeof sizes;
  uiFont: keyof typeof fonts; chatFont: keyof typeof fonts | 'inherit';
  startup: boolean; finished: boolean; question: boolean; authorization: boolean;
  /** Whether the AI may give a website files from outside the project without asking. */
  browserUpload: 'ask' | 'allow';
};
export type NativePreferences = Omit<Preferences, 'language'> & {
  schemaVersion: 1; language: Preferences['language'] | null; shortcuts: Record<string, string>;
};
export type PreferenceProps = { prefs: Preferences; warning?: Label; change: (patch: Partial<Preferences>) => void };
export const protocols = ['anthropic', 'openai-compatible', 'v1-response'] as const;
export type Provider = { id: string; name: string; protocol: typeof protocols[number]; models: string[]; modelDetails?: import('./modelSettings').ModelRow[];
  baseUrl?: string | null; enabled?: boolean; hasKey?: boolean; needsKey?: boolean; defaultModel?: string | null; revision?: string };
export type ProviderProps = {
  imported: (rows: Provider[] | import('./modelSettings').CatalogView) => void;
  contextDefault: { length: number; compaction: number; revision?: string };
  providers: readonly Provider[] | null; providerError?: Label; addProvider: (provider: Provider, key?: string, editing?: boolean) => Promise<void>;
};

/** Apply display defaults without persisting the system's current locale as an explicit selection. */
function displayPreferences(saved: NativePreferences | null): Preferences {
  const language = isTauri() ? saved?.language ?? deviceLanguage() : initialLanguage();
  return {
    theme: saved?.theme ?? 'system', language, size: saved?.size ?? 'normal', uiFont: saved?.uiFont ?? 'system',
    chatFont: saved?.chatFont ?? 'inherit', startup: saved?.startup ?? false, finished: saved?.finished ?? false,
    question: saved?.question ?? false, authorization: saved?.authorization ?? false, browserUpload: saved?.browserUpload ?? 'ask',
  };
}

/** Share live settings and order native saves. A failed read never authorizes an overwrite with defaults. */
export function usePreferences({ preferences, preferenceError }: Startup) {
  const [warning, setWarning] = useState<Label | undefined>(preferenceError);
  const [prefs, setPrefs] = useState(() => displayPreferences(preferences));
  const latest = useRef(prefs);
  const explicit = useRef(preferences?.language ?? null);
  const writes = useRef(Promise.resolve());

  /** Commit a complete revision per gesture, retaining unmapped shortcuts and the last explicit locale. */
  function change(patch: Partial<Preferences>, followSystem = false) {
    latest.current = { ...latest.current, ...patch };
    setPrefs(latest.current);
    if (!isTauri()) {
      if (patch.language) setWarning(saveLanguage(patch.language) ? undefined : '语言仅在此窗口生效，无法保存。请允许本地存储后重新选择。');
      return;
    }
    if (preferenceError) return;
    if (patch.language) explicit.current = followSystem ? null : patch.language;
    const snapshot: NativePreferences = { ...latest.current, schemaVersion: 1, language: explicit.current, shortcuts: preferences?.shortcuts ?? {} };
    writes.current = writes.current.then(async () => {
      try {
        await invoke('save_preferences', { preferences: snapshot, systemLanguage: deviceLanguage() });
        setWarning(undefined);
      } catch (reason) {
        setWarning(storageError(reason, '系统偏好保存失败。更改已在当前窗口生效，请检查写入权限后重新选择。'));
      }
    });
  }
  function changeLanguage(value: Language | 'auto') {
    change({ language: value === 'auto' ? deviceLanguage() : value }, value === 'auto');
  }
  return { prefs, change, warning, languageChoice: explicit.current ?? 'auto' as const, changeLanguage };
}

/** Resolve independent UI and message families, keeping code blocks in their own monospace face. */
export function typography(prefs: Preferences) {
  const ui = families[prefs.uiFont];
  return { ui, chat: prefs.chatFont === 'inherit' ? ui : families[prefs.chatFont], size: pixels[prefs.size] };
}
