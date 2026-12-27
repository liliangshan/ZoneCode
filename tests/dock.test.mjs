import { test } from 'node:test';
import assert from 'node:assert/strict';
import { changeTab, close, closeMany, closing, emptyDock, fileTab, layout, open, tabName, tabPath } from '../src/shell/dock/model.ts';
import { hold, PATH_TYPE, release, take } from '../src/shell/dock/drag.ts';

test('dock: one tab for each file, and closing moves right, then left, then to the overview', () => {
  let dock = [fileTab('a.md'), fileTab('b.md'), fileTab('c.md'), fileTab('a.md')].reduce(open, emptyDock);
  assert.deepEqual([dock.tabs.map(tabPath), dock.active], [['a.md', 'b.md', 'c.md'], 'file:a.md']);
  dock = close({ ...dock, active: 'file:b.md' }, 'file:b.md');
  assert.equal(dock.active, 'file:c.md');
  dock = close(dock, 'file:c.md');
  assert.equal(dock.active, 'file:a.md');
  assert.equal(close(dock, 'file:gone').active, 'file:a.md');
  assert.deepEqual(close(dock, 'file:a.md'), emptyDock);
  // Closing a tab behind the shown one changes nothing else.
  assert.equal(close([fileTab('a.md'), fileTab('b.md')].reduce(open, emptyDock), 'file:a.md').active, 'file:b.md');
});

test('dock: closing several tabs leaves the web pages open', () => {
  const dock = [fileTab('a.md'), { id: 'browser' }, fileTab('b.md'), { id: 'preview' }, fileTab('c.md')].reduce(open, emptyDock);
  const after = (id, bulk, active = dock.active) => { const next = closeMany({ ...dock, active }, id, bulk); return [next.tabs.map(tab => tab.id), next.active]; };
  assert.deepEqual(after('file:a.md', 'others'), [['file:a.md', 'browser', 'preview'], 'file:a.md']);
  assert.deepEqual(after('file:b.md', 'right'), [['file:a.md', 'browser', 'file:b.md', 'preview'], 'file:b.md']);
  assert.deepEqual(after('file:b.md', 'right', null)[1], null);
  assert.deepEqual(after('file:b.md', 'all'), [['browser', 'preview'], null]);
  assert.deepEqual(after('file:b.md', 'all', 'browser')[1], 'browser');
  assert.deepEqual(closing(dock, 'file:c.md', 'right'), []);
  assert.deepEqual(closeMany(dock, 'gone', 'all'), dock);
});

test('dock: equal names show enough folders, and only project files have a path', () => {
  const tabs = ['src/a/index.ts', 'src/b/index.ts', 'readme.md'].map(fileTab);
  assert.deepEqual(tabs.map(tab => tabName(tab, tabs)), ['a/index.ts', 'b/index.ts', 'readme.md']);
  const change = changeTab({ id: '1', path: 'readme.md' });
  assert.equal(tabName(change, [...tabs, change]), 'readme.md');
  assert.equal(tabPath({ id: 'browser' }), undefined);
});

test('dock: widths at every window size of the design', () => {
  for (const [windowWidth, right] of [[2560, 640], [1920, 480], [1440, 440], [1280, 440]]) {
    assert.deepEqual(layout(windowWidth, 270, true), { drawer: false, width: right });
    assert.deepEqual(layout(windowWidth, 270, false), { drawer: false, width: 280 });
  }
  assert.equal(layout(1024, 270, true).drawer, true);
  assert.equal(layout(1024, 0, true).drawer, false);
  assert.equal(layout(999, 0, false).drawer, true);
  // A chosen width gives way in a small window, and is not lost.
  assert.equal(layout(1440, 270, true, 690).width, 690);
  assert.equal(layout(1280, 270, true, 690).width, 530);
  assert.equal(layout(1920, 270, true, 100).width, 360);
});

test('dock: a dragged path is behind an ID that works once, in the same project', () => {
  const data = new Map();
  const transfer = { effectAllowed: '', setData: (type, value) => data.set(type, value) };
  const start = (project, path) => { data.clear(); hold(transfer, project, path); return data.get(PATH_TYPE); };
  let id = start('one', 'docs/plan.md');
  assert.deepEqual([...data.keys()], [PATH_TYPE]);
  assert.ok(!id.includes('plan'));
  assert.equal(take(id, 'one'), 'docs/plan.md');
  assert.equal(take(id, 'one'), undefined);
  id = start('one', 'docs/plan.md');
  assert.equal(take(id, 'two'), undefined);
  start('one', 'docs/plan.md');
  assert.equal(take('docs/plan.md', 'one'), undefined);
  id = start('one', 'docs/plan.md');
  release();
  assert.equal(take(id, 'one'), undefined);
});
