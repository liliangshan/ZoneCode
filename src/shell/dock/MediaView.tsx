import { convertFileSrc } from '@tauri-apps/api/core';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../../i18n/context';

const kinds = {
  image: /\.(?:png|jpe?g|gif|webp|bmp|ico|avif|svg|heic|heif|tiff?)$/i,
  video: /\.(?:mp4|m4v|mov|webm|ogv|mkv|avi)$/i,
  pdf: /\.pdf$/i,
} as const;
export type Media = keyof typeof kinds;
/** The native side has the same list. Everything else is read as text. */
export const mediaKind = (path: string) => (Object.keys(kinds) as Media[]).find(kind => kinds[kind].test(path));

/** A picture, video or PDF file, loaded by address and not through a command, so its size does not matter.
 * The address only changes with the file: a video plays on while the panel refreshes. */
export function MediaView({ kind, projectId, path, tag, version, active, actual, toggle }: {
  kind: Media; projectId: string; path: string; tag: string; version: string; active: boolean; actual: boolean; toggle: () => void;
}) {
  const t = useText();
  const video = useRef<HTMLVideoElement>(null);
  const [failed, setFailed] = useState<string>();
  const src = `${convertFileSrc(`${projectId}/${path}`, 'zcfile')}?v=${tag}`;
  const attempt = `${tag} ${version}`;
  useEffect(() => { if (!active) video.current?.pause(); }, [active]);
  if (failed === attempt) return <p role="alert">{t('无法显示此文件，可能已损坏或系统不支持该格式。')}</p>;
  const fail = () => setFailed(attempt);
  if (kind === 'pdf') return <iframe key={src} className="media-pdf" src={src} title={path} />;
  if (kind === 'video') return <div className="media-stage">
    <video key={src} ref={video} src={src} aria-label={path} controls playsInline preload="metadata" onError={fail} />
  </div>;
  return <div className="media-stage" data-actual={actual} tabIndex={0} onDoubleClick={toggle}>
    <img key={src} src={src} alt={path} draggable={false} onError={fail} />
  </div>;
}
