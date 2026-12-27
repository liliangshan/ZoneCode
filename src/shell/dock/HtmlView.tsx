import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { useText } from '../../i18n/context';
import { follow, send, type Bounds, type Scope } from '../surface';

/** A page of the project in the isolated native view. There is only one such view, so the tab on screen takes it over
 * and opens its page again when it returns. When the page cannot be shown, its source is. */
export function HtmlView({ projectId, path, active, version, source }: {
  projectId: string; path: string; active: boolean; version: string; source: ReactNode;
}) {
  const t = useText();
  const slot = useRef<HTMLDivElement>(null);
  const scope = useRef<Scope>(null);
  const wanted = useRef<Bounds>(undefined);
  const loaded = useRef(version);
  const [failed, setFailed] = useState<string>();
  const [busy, setBusy] = useState(true);
  const broken = failed === version;
  useLayoutEffect(() => {
    const node = slot.current;
    if (!node) return;
    function start(bounds: Bounds) {
      const mine: Scope = { projectId, sessionId: crypto.randomUUID() };
      scope.current = mine; loaded.current = version;
      setBusy(true);
      void send(mine, { kind: 'open', path, bounds }).then(() => { if (scope.current === mine) setBusy(false); }, () => {
        if (scope.current === mine) { scope.current = null; setFailed(version); }
      });
    }
    const stop = follow(node, active, bounds => {
      wanted.current = bounds;
      const mine = scope.current;
      if (!bounds) { if (mine) void send(mine, { kind: 'hide' }).catch(() => {}); return; }
      if (!mine) return start(bounds);
      void send(mine, { kind: 'layout', bounds }).catch(reason => {
        // Another page took the view meanwhile.
        if (reason === 'stale' && scope.current === mine && wanted.current) start(wanted.current);
      });
    });
    // The file or something it uses may have changed.
    if (active && scope.current && loaded.current !== version) {
      loaded.current = version;
      void send(scope.current, { kind: 'reload' }).catch(() => { loaded.current = ''; });
    }
    return stop;
  }, [projectId, path, active, version, broken]);
  useLayoutEffect(() => () => {
    const mine = scope.current;
    scope.current = null;
    if (mine) void send(mine, { kind: 'close' }).catch(() => {});
  }, [projectId, path]);
  if (broken) return <><p role="alert">{t('无法预览此网页，已显示源码。')}</p>{source}</>;
  return <div className="preview-slot" ref={slot} aria-busy={busy}>{busy && <p role="status">{t('正在读取…')}</p>}</div>;
}
