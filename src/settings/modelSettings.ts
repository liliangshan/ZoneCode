import { invoke, isTauri } from '@tauri-apps/api/core';
import type { Provider } from './preferences';

export type ModelSettings = {
  displayName: string; contextLength: number; maxTokens: number; temperature: number; topP: number;
  samplingMode: 'temperature' | 'top_p' | 'both' | 'none'; cacheMode: 'auto' | 'passthrough' | 'off';
  explicitCache: boolean; reasoningMode: 'passthrough' | 'off';
};
export type ModelRow = { modelId: string; enabled: boolean; settings: ModelSettings };
export const DEFAULT_CONTEXT = 512_000;
export const DEFAULT_COMPACTION_CONTEXT = 1_000_000;
export type CatalogView = { providers: Provider[]; defaultContextLength: number; defaultCompactionContextLength?: number; revision?: string };
export function checkedCatalog(value: CatalogView | Provider[]): CatalogView {
  // Legacy desktop bridges returned rows only. Their explicit model settings still win.
  if (Array.isArray(value)) return { providers: value, revision: value[0]?.revision, defaultContextLength: DEFAULT_CONTEXT };
  if (!value?.revision || !Array.isArray(value.providers) || value.providers.some(row => row.revision !== value.revision) ||
      (value.defaultCompactionContextLength !== undefined && (!Number.isInteger(value.defaultCompactionContextLength) || value.defaultCompactionContextLength < 1 || value.defaultCompactionContextLength > 4294967295)) ||
      !Number.isInteger(value.defaultContextLength) || value.defaultContextLength < 1 || value.defaultContextLength > 4294967295) {
    throw new Error('Invalid catalog snapshot');
  }
  return value;
}
export async function loadCatalog() {
  return checkedCatalog(await invoke<CatalogView | Provider[]>('list_providers'));
}
export const newModel = (modelId = '', contextLength = DEFAULT_CONTEXT): ModelRow => ({ modelId, enabled: true, settings: {
  displayName: '', contextLength, maxTokens: 0, temperature: 1, topP: 1,
  samplingMode: 'temperature', cacheMode: 'auto', explicitCache: false, reasoningMode: 'passthrough',
} });
export const details = (p: Provider) => p.modelDetails ?? p.models.map(id => newModel(id));
export const modelName = (p: Provider, id: string) => p.modelDetails?.find(m => m.modelId === id)?.settings.displayName || id;
export const modelLabel = (p: Provider, id: string) => {
  const name = modelName(p, id);
  return name === id ? id : `${name} · ${id}`;
};
export type CatalogAction = ({ kind: 'save' | 'create' } & ModelRow)
  | { kind: 'toggle'; modelId: string; enabled: boolean } | { kind: 'remove'; modelId: string }
  | { kind: 'add'; modelIds: string[] } | { kind: 'deleteProvider' };

/** The offline preview retains the same management/selection split for this window only. */
export function previewProvider(p: Provider, rows: ModelRow[]): Provider {
  const models = rows.filter(m => m.enabled).map(m => m.modelId);
  return { ...p, modelDetails: rows, models, defaultModel: p.enabled !== false && p.defaultModel && models.includes(p.defaultModel) ? p.defaultModel : null };
}
export async function changeCatalog(providers: readonly Provider[], row: Provider, action: CatalogAction, contextLength: number): Promise<Provider[]> {
  if (isTauri()) {
    if (!row.revision) throw '供应商配置已变化，请重新加载后重试。';
    const rows = await invoke<Provider[]>('change_catalog', { providerId: row.id, revision: row.revision, action });
    const result = rows?.find(p => p.id === row.id);
    if (!Array.isArray(rows) || (action.kind === 'deleteProvider' ? !!result : !result?.modelDetails || result.revision === row.revision)) throw '供应商配置已变化，请重新加载后重试。';
    return rows;
  }
  if (action.kind === 'deleteProvider') return providers.filter(p => p.id !== row.id);
  const map = new Map(details(row).map(m => [m.modelId, m]));
  if (action.kind === 'add') {
    for (const id of action.modelIds) if (!map.has(id)) map.set(id, newModel(id, contextLength));
  } else if (action.kind === 'remove') map.delete(action.modelId);
  else if (action.kind === 'toggle') map.set(action.modelId, { ...map.get(action.modelId)!, enabled: action.enabled });
  else map.set(action.modelId, { modelId: action.modelId, enabled: action.enabled, settings: action.settings });
  return providers.map(p => p.id === row.id ? previewProvider(p, [...map.values()]) : p);
}
