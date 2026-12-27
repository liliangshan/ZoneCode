import type { Message } from '../chat-protocol/index.ts';

/** Volatile presentation state for one area, never an executable queue. */
export interface ChatDraft {
  text: string;
  start: number;
  end: number;
  direction: 'forward' | 'backward' | 'none';
  scrollTop: number;
  bottom: boolean;
  attachments: Array<{ path: string; name: string; selectedText?: string }>;
  attachmentsCollapsed: boolean;
}

/** Renderer-facing port returned by an independently bound host. */
export interface ChatPort {
  /** The desktop layout host handles local selections, attachments and shortcuts. */
  desktop?: boolean;
  /** A history port cannot submit, edit or resend. Only a blank, window-local scratchpad may accept text. */
  historyMode?: 'archived' | 'saved' | 'scratch';
  /** Only enable the native model selector, never submission or history mutation. */
  modelPicker?: boolean;
  /** Expose area-local execution preferences only when supplied by the native owner. */
  areaPolicy?: boolean;
  /** Accept explicit project-relative file/open requests from tool fields. No read permission. */
  toolFileLinks?: boolean;
  /** Exchange the one-time ID of a drag from the shell for its project path. */
  takePath?(id: string): string | undefined;
  /** Paths of files dropped from the system. Without an answer the files are attached through `addFiles`. */
  dropPaths?(files: File[]): Promise<string[] | undefined>;
  /** Optional window-local file intake; no byte serialization or network request. */
  addFiles?(files: File[]): void;
  postMessage(message: Message): void;
  getState?(): unknown;
  setState?(value: unknown): void;
  dispose(): void;
}

export interface ChatOptions<K> {
  adapter: { open(view: K, receive: (message: Message) => void): ChatPort };
  view: K;
  page: string | { html: string };
  theme?: 'dark' | 'light';
  language?: string;
  title?: string;
  emptyLabel?: string;
  onRemote?: () => void;
  /** Synchronous optional lookup of packaged scan artwork; no path or network fallback. */
  resolveImage?: (file: string) => string | undefined;
  /** Resolve a display token issued by this document's adapter, never a filesystem path. */
  resolveChatImage?: (token: string) => Promise<{ url: string; open(): void } | undefined>;
  queueEnabled?: boolean;
}

/** Mount a single trusted chat document. The host owns routing; the renderer owns its DOM. */
export function mountChat<K>(container: HTMLElement, options: ChatOptions<K>): {
  readonly ready: Promise<boolean>;
  updateTheme(theme: 'dark' | 'light'): void;
  /** Update menu and message typography without replacing the renderer. */
  updateFonts(fonts: { ui: string; chat: string; size: number }): void;
  updateLanguage(code: string, labels?: { title: string; emptyLabel: string }): void;
  switchView(view: K): Promise<boolean>;
  /** Reflect the shell's actual preview visibility in the shortcut bar. */
  /** Highlight a matching transcript row, returning the 1-based position and match count. */
  findHistory(query: string, index: number): { position: number; count: number };
  /** Read only the presentation state of the mounted area. */
  captureDraft(): ChatDraft | undefined;
  restoreDraft(draft: ChatDraft): void;
  unmount(): void;
};
