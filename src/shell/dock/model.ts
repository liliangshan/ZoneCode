import type { Change } from './Changes';
import { distinctPath } from '../projects.ts';

/** One entry of the right panel. The file tree is always first and is not a closeable entry. */
export type Tab = { id: 'browser' | 'preview' } | { id: string; file: string } | { id: string; change: Change };
export type Dock = { tabs: readonly Tab[]; active: string | null };
export const emptyDock: Dock = { tabs: [], active: null };

export const fileTab = (file: string): Tab => ({ id: `file:${file}`, file });
export const changeTab = (change: Change): Tab => ({ id: `change:${change.id}`, change });
/** Only a project file has a path that can go to the chat. */
export const tabPath = (tab: Tab) => 'file' in tab ? tab.file : 'change' in tab ? tab.change.path : undefined;

/** Opening the same thing twice shows the tab that is already there. */
export function open(dock: Dock, tab: Tab): Dock {
  return { active: tab.id, tabs: dock.tabs.some(row => row.id === tab.id) ? dock.tabs : [...dock.tabs, tab] };
}
/** Closing the shown tab moves to its right neighbour, then to the left one, then to the pinned files tab. */
export function close(dock: Dock, id: string): Dock {
  const index = dock.tabs.findIndex(tab => tab.id === id);
  if (index < 0) return dock;
  const tabs = dock.tabs.filter(tab => tab.id !== id);
  return { tabs, active: dock.active === id ? (tabs[index] ?? tabs[index - 1])?.id ?? null : dock.active };
}
/** Web pages close one at a time, by hand. Closing several tabs leaves them open. */
export const keeps = (tab: Tab) => tab.id === 'browser' || tab.id === 'preview';
export type Bulk = 'others' | 'right' | 'all';
/** The tabs that the menu of one tab would close. */
export function closing({ tabs }: Dock, id: string, bulk: Bulk) {
  const index = tabs.findIndex(tab => tab.id === id);
  return index < 0 ? [] : tabs.filter((tab, i) => !keeps(tab) && (bulk === 'all' || (bulk === 'right' ? i > index : i !== index)));
}
/** When the shown tab goes, the tab of the menu takes its place, or the pinned files tab if that is gone too. */
export function closeMany(dock: Dock, id: string, bulk: Bulk): Dock {
  const gone = new Set(closing(dock, id, bulk).map(tab => tab.id));
  if (!gone.size) return dock;
  const active = dock.active !== null && gone.has(dock.active) ? (gone.has(id) ? null : id) : dock.active;
  return { tabs: dock.tabs.filter(tab => !gone.has(tab.id)), active };
}
/** Files with the same name show enough of their folders to tell them apart. */
export function tabName(tab: Tab, tabs: readonly Tab[]) {
  const path = tabPath(tab);
  if (path === undefined) return undefined;
  return distinctPath(path, tabs.flatMap(other => tabPath(other) ?? []).filter(other => other !== path));
}

/** The chat keeps 480 px. The right panel becomes a drawer when that leaves it less than 360 px. */
export function layout(windowWidth: number, left: number, hasTabs: boolean, preferred?: number) {
  const available = windowWidth - left;
  if (windowWidth < 1000 || (hasTabs && available < 840)) return { drawer: true, width: hasTabs ? 440 : 280 };
  if (!hasTabs) return { drawer: false, width: 280 };
  const wanted = preferred ?? Math.min(800, Math.max(440, windowWidth / 4));
  return { drawer: false, width: Math.max(360, Math.min(wanted, available - 480)) };
}
