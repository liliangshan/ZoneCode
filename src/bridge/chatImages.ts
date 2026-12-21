import { previewImage, sameScope, type ImageRef, type ImageScope } from './images';

export type ChatPreview = ImageRef | { url: string };
type Entry = { url: string } | { scope: ImageScope; image: ImageRef };

/** Keep large Read results out of cloned stream patches, signatures, drafts and history.
 * Each mounted document can resolve only its own opaque tokens, never a path or URL. */
export function chatImages(open: (image: ChatPreview) => void, current: () => ImageScope | undefined) {
  function valid(entry: Entry) {
    if ('url' in entry) return true;
    const scope = current();
    return !!scope && sameScope(scope, entry.scope);
  }
  const entries = new Map<string, Entry>();
  let bytes = 0;
  function register(entry: Entry) {
    const token = crypto.randomUUID();
    entries.set(token, entry);
    if ('url' in entry) bytes += entry.url.length;
    while (entries.size > 256 || bytes > 32 * 1024 * 1024) {
      const [first, old] = entries.entries().next().value!;
      if ('url' in old) bytes -= old.url.length;
      entries.delete(first);
    }
    return token;
  }
  return {
    read(url: string) { return register({ url }); },
    generated(scope: ImageScope, image: ImageRef) { return register({ scope, image }); },
    async resolve(token: string) {
      const entry = entries.get(token);
      if (!entry || !valid(entry)) return;
      const data = 'url' in entry ? entry : await previewImage(entry.scope, entry.image);
      if (entries.get(token) !== entry || !valid(entry) || !('url' in data)) return;
      return { url: data.url, open: () => {
        if (entries.get(token) === entry && valid(entry)) open('url' in entry ? entry : entry.image);
      } };
    },
    clear() { entries.clear(); bytes = 0; },
  };
}

/** A filename or Markdown is never a read permission. Only structured raster
 * blocks in a successful Read result can contribute a preview. */
export function readResult(content: unknown, register: (url: string) => string, failed: boolean) {
  const parts = Array.isArray(content) ? content : [content];
  if (!parts.some(part => part?.type === 'image')) return;
  const images: string[] = [], text: string[] = [];
  for (const part of parts) {
    if (typeof part === 'string') text.push(part);
    if (part?.type === 'text' && typeof part.text === 'string') text.push(part.text);
    const source = part?.source;
    if (failed || part?.type !== 'image' || source?.type !== 'base64' || images.length >= 16) continue;
    const { media_type: mime, data } = source;
    if (typeof mime !== 'string' || typeof data !== 'string' || !data.length || data.length > 8 * 1024 * 1024) continue;
    // Never rely on a supplied media type alone; in particular a mislabeled SVG
    // must not be offered to a decoder. The renderer also requires img.decode().
    const raster = mime === 'image/png' ? data.startsWith('iVBORw0KGgo')
      : mime === 'image/jpeg' ? data.startsWith('/9j/')
      : mime === 'image/gif' ? /^R0lGOD[dl]h/.test(data)
      : mime === 'image/webp' && data.startsWith('UklGR') && data.length >= 16
        && /^[a-zA-Z0-9+/]{16}/.test(data) && atob(data.slice(0, 16)).endsWith('WEBP');
    if (!raster || !/^[a-zA-Z0-9+/]+={0,2}$/.test(data)) continue;
    images.push(register(`data:${mime};base64,${data}`));
  }
  return { images, text: text.join('\n') };
}
