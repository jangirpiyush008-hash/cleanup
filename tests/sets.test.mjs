import test from 'node:test';
import assert from 'node:assert/strict';
import { canSelect, dropMoved, getSet, leavesNoCopy, leavesNoPeer, onDisk, putSet, selected } from '../src/lib/sets.js';
import { collect, filter, sortBy, typeOf } from '../src/lib/search.js';
import { filterApps } from '../src/views/manage.js';
import { linePaths } from '../src/views/live.js';
import { visibleItems, itemRow } from '../src/views/scan.js';

const item = (id, o = {}) => ({ id, path: `/u/${id}`, display_name: id, size: 100, allocated: 4096, category: 'logs', risk: 'safe-to-clean', eligible: true, scanner: 'Logs', ...o });
const state = (items) => ({ report: { session_id: 's', items }, selection: new Set(), sets: {}, data: {}, resFilter: { q: '', risk: '', scanner: '', minSize: 0, age: 0 } });

test('protected and ineligible items can never be selected', () => {
  assert.equal(canSelect(item('a')), true);
  assert.equal(canSelect(item('a', { risk: 'protected' })), false);
  assert.equal(canSelect(item('a', { eligible: false })), false);
  const row = String(itemRow(state([]), item('a', { eligible: false, skip_reason: 'You protected it.' }), true));
  assert.ok(!row.includes('type="checkbox"') && row.includes('You protected it.'));
});

test('each set keeps its own session and starts with nothing ticked', () => {
  const S = state([item('a')]);
  putSet(S, 'uninstall', { session_id: 'u', title: 'Uninstall', items: [item('x')] }, 'uninstall');
  assert.equal(selected(getSet(S, 'uninstall')).length, 0);
  getSet(S, 'uninstall').sel.add('x');
  assert.equal(S.selection.size, 0);
  assert.equal(getSet(S, 'uninstall').session_id, 'u');
  assert.equal(getSet(S, 'scan').session_id, 's');
  dropMoved(S, 'uninstall', new Set(['x']));
  assert.equal(getSet(S, 'uninstall').items.length, 0);
  assert.equal(S.report.items.length, 1);
});

test('the last copy of a duplicate cannot be ticked', () => {
  const S = state([]);
  putSet(S, 'dup', { session_id: 'd', title: '', items: [item('a'), item('b')] }, 'duplicates');
  const set = getSet(S, 'dup'), group = { files: [{ path: '/u/a' }, { path: '/u/b' }] };
  assert.equal(leavesNoCopy(set, group, '/u/a'), false);
  set.sel.add('a');
  assert.equal(leavesNoCopy(set, group, '/u/b'), true);
});

test('filters never treat an unknown date or size as a match', () => {
  const now = 1_000_000_000, day = 86400;
  const S = state([item('old', { modified: now - 400 * day }), item('new', { modified: now }), item('unknown', { modified: null })]);
  const all = collect(S);
  assert.deepEqual(filter(all, { age: 180 }, now).map((e) => e.id), ['old']);
  assert.deepEqual(filter([{ name: 'x', path: '', bytes: null }], { minSize: 1 }), []);
  assert.deepEqual(filter(all, { q: 'LOGS new' }, now).map((e) => e.id), ['new']);
  assert.equal(sortBy(all, 'oldest')[0].id, 'old');
  S.resFilter.q = 'unknown';
  assert.deepEqual(visibleItems(S).map((i) => i.id), ['unknown']);
});

test('sizes shown are space on disk', () => {
  assert.equal(onDisk(item('a')), 4096);
  assert.equal(onDisk({ size: 7, allocated: null }), 7);
});

test('an app without a recorded last use is not called unused', () => {
  const app = (name, last_used) => ({ name, path: name, last_used, duplicates: [], total_bytes: 1, bundle_bytes: 1 });
  const now = 1_000_000_000;
  assert.deepEqual(filterApps([app('a', now - 400 * 86400), app('b', null), app('c', now)], { filter: 'unused' }, now).map((a) => a.name), ['a']);
});

test('a missing reading breaks the line instead of drawing zero', () => {
  const { line } = linePaths([1, null, 1], 1, 100, 10);
  assert.equal(line.split('M').length - 1, 2);
});

test('a similar photo needs a direct look-alike that stays', () => {
  const S = state([]);
  // a~b~c: a and c don't look alike.
  putSet(S, 'near', { session_id: 'n', title: '', items: [item('a'), item('b'), item('c')] }, 'duplicates', { peers: { a: ['b'], b: ['a', 'c'], c: ['b'] } });
  const set = () => getSet(S, 'near');
  assert.equal(leavesNoPeer(set(), 'a'), false);
  set().sel.add('a');
  assert.equal(leavesNoPeer(set(), 'c'), false);
  assert.equal(leavesNoPeer(set(), 'b'), true, 'a would have nothing left');
  dropMoved(S, 'near', new Set(['a', 'c']));
  assert.equal(leavesNoPeer(set(), 'b'), true, 'photos already moved do not count');
});

test('search by file type', () => {
  const f = (path, kind = 'file') => typeOf({ kind, path });
  assert.deepEqual([f('/a/x.JPG'), f('/a/x.dmg'), f('/a/x.tar.gz'), f('/a/x.weird'), f('/a/.npm', 'finding'), f('/a/com.apple.Safari', 'finding'), f('/a/Foo.app', 'finding'), f('/a', 'folder')],
    ['image', 'installer', 'archive', 'other', 'folder', 'folder', 'app', 'folder']);
  assert.deepEqual(filter([{ kind: 'file', name: 'a', path: '/a.mov' }, { kind: 'file', name: 'b', path: '/b.pdf' }], { type: 'video' }).map((e) => e.name), ['a']);
});
