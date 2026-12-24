import { useText } from '../i18n/context';
import { names, order, progressText, useRuntimeProgress } from '../settings/RuntimeTools';
import { dismissUpdates, useRuntimeUpdates } from '../settings/runtimeUpdates';
import { Icon } from './Icon';

/** Takes layout space at the end of the right panel: a native page preview would cover an overlay. */
export function RuntimeNotice({ open }: { open: () => void }) {
  const t = useText();
  const { available, prompt } = useRuntimeUpdates();
  const progress = useRuntimeProgress();
  if (!progress && !prompt) return null;
  const detail = progress ? progressText(t, progress)
    : order.flatMap((key, i) => available?.[i] ? [`${names[key]} ${available[i]}`] : []).join(' · ');
  return <div className="runtime-notice">
    <button className="runtime-notice-open" onClick={open} title={detail}>
      <Icon name="retry" size={15} />
      <span><strong>{t(progress ? '本地运行环境' : '组件有新版本')}</strong><small className="truncate">{detail}</small></span>
    </button>
    {!progress && <button onClick={dismissUpdates}>{t('稍后')}</button>}
  </div>;
}
