import { useText } from '../i18n/context';
import { translator, type Label } from '../i18n';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { mountChat } from '../../packages/chat-ui/index.js';
import { conversationKey, isScratch, savedDraft, type LayoutHost } from '../bridge/layoutHost';
import { loadArea, storageError, type AreaView } from '../bridge/storage';
import { typography, type Preferences } from '../settings/preferences';
import { ShortcutDialog } from './ShortcutDialog';
import { ImageDialog, ImagePreview } from './ImageDialog';
import { chatImages, type ChatPreview } from '../bridge/chatImages';
import { imageText, type ImageScope, type ImageView } from '../bridge/images';
import { modelName } from '../settings/modelSettings';
import type { Provider } from '../settings/preferences';
import type { Message } from '../../packages/chat-protocol/index.ts';
import { HistoryActions } from './HistoryActions';
import { areaName, labels, targetKey, type RuntimeState, type Target } from './projects';

/** The parent keys each document by destination. No outgoing response may update a later selection. */
export function ChatPane({ host, target, providers, dark, onRemote, onTools, onInspector, mode, prefs, runtime: observed, onReset }: {
  runtime?: RuntimeState; onReset: (state: RuntimeState) => void; providers: readonly Provider[] | null;
  prefs: Preferences; mode: 'example' | 'archived' | 'review' | 'open'; onTools: () => void;
  host: LayoutHost; target: Target; dark: boolean; onRemote: () => void; onInspector?: () => void;
}) {
  const t = useText();
  const area = t(areaName[target.chatArea]);
  const title = t('{area}聊天', { area });
  const container = useRef<HTMLDivElement>(null);
  const api = useRef<ReturnType<typeof mountChat<Target>> | null>(null);
  const controls = useRef({ dark, onRemote, onTools, prefs });
  const [voice, setVoice] = useState(false);
  const [insertFailed, setInsertFailed] = useState(false);
  const deliver = useRef<((message: Message) => void) | undefined>(undefined);
  const [error, setError] = useState<Label>();
  const [attempt, retry] = useState(0);
  // A committed or visibly renamed context invalidates the old owner now,
  // even if the first post-reset runtime poll has not arrived yet.
  const [retired, setRetired] = useState<number>();
  const blocked = retired !== undefined && observed?.generation === retired;
  const runtime = useMemo(() => blocked && observed ? { ...observed, executionReady: false } : observed, [blocked, observed]);
  const runtimeRef = useRef(runtime);
  const execution = useRef<((state?: RuntimeState) => void) | undefined>(undefined);
  useLayoutEffect(() => {
    runtimeRef.current = runtime;
    execution.current?.(runtime);
  }, [runtime]);
  const [snapshot, setSnapshot] = useState<AreaView>();
  const [showImages, setShowImages] = useState(false);
  const [savedImages, setSavedImages] = useState<ImageView>();
  const [openedImage, setOpenedImage] = useState<{ image: ChatPreview; scope: ImageScope }>();
  const { projectId, chatArea } = target;
  const imageView = savedImages ?? (snapshot?.state === 'open' ? snapshot.imageTools : undefined);
  const context = snapshot?.state === 'open' && runtime?.conversationId === snapshot.queue.queueId
    && runtime.projectId === projectId && runtime.chatArea === chatArea && Number.isSafeInteger(runtime.contextGeneration)
    ? runtime.contextGeneration : undefined;
  const imageScope = useMemo(() => !blocked && snapshot?.state === 'open' && snapshot.policy ? {
    projectId, chatArea, queueId: snapshot.queue.queueId, contextGeneration: Math.max(snapshot.imageContext ?? 0, context ?? 0),
  } : undefined, [projectId, chatArea, snapshot, context, blocked]);
  const scopeRef = useRef(imageScope);
  const previews = useMemo(() => chatImages(image => {
    const scope = scopeRef.current;
    if (scope) setOpenedImage({ image, scope });
  }, () => scopeRef.current), [snapshot]);
  useLayoutEffect(() => {
    scopeRef.current = imageScope;
    setOpenedImage(undefined);
    setShowImages(false);
  }, [imageScope]);
  const scratch = snapshot && isScratch(snapshot);
  const emptyLabel = mode === 'example' ? t('在{area}中输入任务', { area }) : t('暂无历史记录');
  const notice = runtime && mode === 'open'
    ? t(runtime.executionReady && snapshot?.state === 'open' && snapshot.policy ? 'CLI {status} · 支持文件和图片' : scratch ? 'CLI {status} · 草稿仅在本窗口保留' : 'CLI {status} · 仅查看记录', { status: t(runtime.waitingFor === 'permission' ? '等待授权' : runtime.waitingFor === 'question' ? '等待回答' : labels[runtime.status]) })
    : mode === 'example' || scratch
      ? t('{mode}，消息和附件仅在当前窗口保留', { mode: t(mode === 'example' ? '示例项目 · 离线演示' : '本地项目 · CLI 未启动') })
      : t(mode === 'review' ? '核对关闭操作' : mode === 'archived' ? '已归档 · 仅查看历史记录' : '本地记录只读 · CLI 未启动');
  useLayoutEffect(() => { controls.current = { dark, onRemote, onTools, prefs }; });
  useLayoutEffect(() => {
    if (mode === 'example') return;
    let live = true;
    // StrictMode disposes its probe before this microtask, so it never duplicates a native read.
    queueMicrotask(() => {
      if (!live) return;
      void loadArea({ projectId, chatArea }, mode === 'archived' || mode === 'review', attempt > 0).then(view => {
        if (live) setSnapshot(view);
      }, reason => {
        if (live) setError(storageError(reason, '无法读取区域记录。未发送任务，请检查项目配置和数据文件。'));
      });
    });
    return () => { live = false; };
  }, [projectId, chatArea, mode, attempt]);
  useLayoutEffect(() => {
    if (mode !== 'example' && !snapshot) return;
    const key = snapshot ? conversationKey(snapshot, runtimeRef.current) : host.sampleKey({ projectId, chatArea });
    let live = true;
    const handle = mountChat(container.current!, {
      view: { projectId, chatArea },
      page: '/chat/index.html', language: controls.current.prefs.language, theme: controls.current.dark ? 'dark' : 'light',
      title, emptyLabel, resolveChatImage: previews.resolve,
      onRemote: () => controls.current.onRemote(),
      adapter: {
        /** Never connect a native destination to the browser fixture's submit or resend paths. */
        open(view, receive) {
          deliver.current = receive;
          const port = snapshot ? host.history(snapshot, receive, runtimeRef.current, update => {
            execution.current = update;
          }, previews) : host.open(view, receive);
          return { ...port,
            /** Keep local window actions out of the execution protocol. */
            postMessage(message) {
              if (message.type === 'mcp/open' && live && (mode === 'open' || mode === 'example')) return controls.current.onTools();
              if (snapshot && port.areaPolicy && live && mode === 'open') {
                if (message.type === 'image/open') return setShowImages(!!scopeRef.current);
                if (message.type === 'imageGeneration/imageOpen') {
                  const scope = scopeRef.current;
                  if (scope && message.scopeId === scope.queueId && message.contextGeneration === scope.contextGeneration
                    && typeof message.taskId === 'string' && typeof message.imageId === 'string') {
                    setOpenedImage({scope, image: { taskId: message.taskId, imageId: message.imageId }});
                  }
                  return;
                }
                if (message.type === 'voice/open') {
                  if (message.editable === true) return setVoice(true);
                  return receive({ type: 'toast', level: 'warn', text: translator(controls.current.prefs.language)('本区有未结束的任务，输入已保留。') });
                }
                if (message.type === 'voice/inserted') {
                  if (message.ok === true) { setInsertFailed(false); setVoice(false); }
                  else setInsertFailed(true);
                  return;
                }
              }
              port.postMessage(message);
            },
          };
        },
      },
    });
    api.current = handle;
    handle.ready.then(ready => {
      if (!ready || !live) return;
      handle.updateFonts(typography(controls.current.prefs));
      const draft = snapshot?.state === 'archived' ? undefined : host.drafts.get(key) ?? (snapshot ? savedDraft(snapshot) : undefined);
      if (draft) handle.restoreDraft(draft);
      if (snapshot?.state === 'open' && snapshot.lostCalls) deliver.current?.({ type: 'mcp/lost', count: snapshot.lostCalls });
    }).catch(() => { if (live) setError('聊天组件加载失败。'); });
    return () => {
      live = false;
      if (!snapshot || scratch || (snapshot.state === 'open' && snapshot.policy && snapshot.selection)) {
        const draft = handle.captureDraft();
        if (draft) host.drafts.set(key, draft);
      }
      handle.unmount();
      previews.clear();
      api.current = null; deliver.current = undefined;
    };
  }, [host, projectId, chatArea, mode, snapshot, scratch, attempt, previews]);
  // The tool list knows the current number while it is open.
  useLayoutEffect(() => {
    const update = (event: Event) => {
      const { detail } = event as CustomEvent<{ projectId: string; count: number }>;
      if (detail.projectId === projectId) deliver.current?.({ type: 'mcp/lost', count: detail.count });
    };
    window.addEventListener('zonecode:mcp-lost', update);
    return () => window.removeEventListener('zonecode:mcp-lost', update);
  }, [projectId]);
  useLayoutEffect(() => { api.current?.updateLanguage(prefs.language, { title, emptyLabel }); }, [prefs.language, title, emptyLabel]);
  useLayoutEffect(() => { api.current?.updateTheme(dark ? 'dark' : 'light'); }, [dark]);
  useLayoutEffect(() => { api.current?.updateFonts(typography(controls.current.prefs)); }, [prefs.uiFont, prefs.chatFont, prefs.size]);
  useLayoutEffect(() => {
    if (!imageScope && !blocked) return;
    const c = imageView?.config;
    const provider = providers?.find(p => p.enabled !== false && p.id === c?.providerId && p.models.includes(c.modelId));
    const l = (key: string) => imageText(prefs.language, key);
    const name = !c ? l('invalid') : !c.modelId ? l('notConfigured') : !c.enabled ? l('disabled')
      : c.source === 'custom' ? c.modelId : provider ? modelName(provider, c.modelId) : l('unavailable');
    let live = true;
    void api.current?.ready.then(ready => {
      if (ready && live) deliver.current?.({ type: 'shortcut/image', label: l('image'), name, title: `${l('title')} · ${name}`,
        contextGeneration: imageScope?.contextGeneration ?? null });
    }).catch(() => {});
    return () => { live = false; };
  }, [imageScope, blocked, imageView, providers, prefs.language]);
  return <>
    {showImages && imageScope && snapshot?.state === 'open' && <ImageDialog scope={imageScope} providers={providers ?? []}
      fallback={snapshot.imageModel} saved={setSavedImages} close={() => setShowImages(false)} />}
    {openedImage && imageScope && openedImage.scope === imageScope && <ImagePreview scope={imageScope} image={openedImage.image} close={() => setOpenedImage(undefined)} />}
    {voice && snapshot?.state === 'open' && <ShortcutDialog
      insertFailed={insertFailed} insert={text => { setInsertFailed(false); deliver.current?.({ type: 'shortcut/insert', text }); }}
      close={() => { setInsertFailed(false); setVoice(false); }} />}
    {!error && (mode === 'example' || snapshot) && <HistoryActions host={host} onInspector={onInspector} target={target} notice={notice} snapshot={snapshot}
      runtime={runtime} onReset={onReset} onRetired={setRetired}
      find={(text, index) => api.current?.findHistory(text, index) ?? { position: 0, count: 0 }} />}
    <div className="chat-pane">
      <div ref={container} className="chat-mount" data-target={targetKey(target)} aria-busy={!error && mode !== 'example' && !snapshot} />
      {error && <div className="chat-error" role="alert">{t(error)}<button onClick={() => {
        setSnapshot(undefined); setError(undefined); retry(n => n + 1);
      }}>{t('重新加载')}</button></div>}
    </div>
  </>;
}
