import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useText } from '../i18n/context';
import type { Startup } from '../bridge/storage';

type Status = NonNullable<Startup['vault']>;
const Vault = createContext<{ state: Status; busy: boolean; check: (retry: boolean) => void } | null>(null);

/** One public status per main window. A status refresh never initiates another unlock attempt. */
export function VaultProvider({ initial, children }: { initial: Startup['vault']; children: ReactNode }) {
  const [state, setState] = useState<Status>(initial ?? 'ready');
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const check = useCallback((retry: boolean) => {
    if (!initial || pending.current) return;
    pending.current = true;
    if (retry) setBusy(true);
    void invoke<Status>('credential_vault', { retry }).then(value => {
      if (value === 'ready' || value === 'locked' || value === 'recoveryRequired') setState(value);
    }).catch(() => { if (retry) setState('locked'); }).finally(() => {
      pending.current = false; setBusy(false);
    });
  }, [initial]);
  return <Vault.Provider value={initial ? { state, busy, check } : null}>{children}</Vault.Provider>;
}

/** The native startup result is shared. Reading it here never requests access. */
export function useVaultBlocked() {
  const vault = useContext(Vault);
  return !!vault && vault.state !== 'ready';
}

/** Reuse the normal settings row. No dialog, per-key controls or automatic request replay. */
export function VaultNotice({ refresh }: { refresh?: unknown }) {
  const t = useText();
  const vault = useContext(Vault);
  const check = vault?.check;
  useEffect(() => { check?.(false); }, [check, refresh]);
  if (!vault || vault.state === 'ready') return null;
  const locked = vault.state === 'locked';
  return <section className="settings-card vault-notice" aria-busy={vault.busy}>
    <div className="preference-row">
      <div role="status"><strong>{t(locked ? '凭据库已锁定' : '凭据库需要恢复')}</strong>
        <p>{t(locked ? '解锁后可使用已保存的密钥。不会自动重发请求。' : '无法验证主密钥或加密文件。请检查原系统账户和文件，原数据未覆盖。')}</p></div>
      {locked && <div className="settings-actions"><button type="button" disabled={vault.busy}
        onClick={() => vault.check(true)}>{t(vault.busy ? '正在解锁…' : '重试解锁')}</button></div>}
    </div>
  </section>;
}
