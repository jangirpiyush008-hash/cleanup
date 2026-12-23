// One selection model for everything that can go to the Trash.
//
// The backend holds the real candidate sets. The page only knows a session
// id, the items to show and which ids are ticked, and only ids travel back.
// "scan" is the Smart Scan; the others are an uninstall plan, build output
// and duplicate files.

const EMPTY = { session_id: null, title: '', items: [], sel: new Set() };

export function getSet(S, key = 'scan') {
  if (key === 'scan' || !key) return { key: 'scan', session_id: S.report?.session_id, title: 'Smart Scan', items: S.report?.items || [], sel: S.selection, back: 'results' };
  const s = S.sets[key];
  return s ? { key, ...s } : { key, ...EMPTY };
}
export const active = (S) => getSet(S, S.flow);
export const selected = (set) => set.items.filter((i) => set.sel.has(i.id));
export const canSelect = (i) => i.eligible !== false && i.risk !== 'protected';
/** Space an item uses on disk; falls back to its length when unknown. */
export const onDisk = (i) => i.allocated ?? i.size;
export const total = (items) => items.reduce((a, i) => a + onDisk(i), 0);

export function putSet(S, key, view, back, extra = {}) {
  S.sets[key] = { session_id: view.session_id, title: view.title, items: view.items, sel: new Set(), back, ...extra };
}

/** Drop what was moved, everywhere it was listed. */
export function dropMoved(S, key, movedIds) {
  const set = getSet(S, key);
  const items = set.items.filter((i) => !movedIds.has(i.id));
  movedIds.forEach((id) => set.sel.delete(id));
  if (set.key === 'scan') { if (S.report) S.report.items = items; } else if (S.sets[set.key]) S.sets[set.key].items = items;
}

/** Similar photos: may `id` be ticked while everything ticked still has a
 *  look-alike that stays? `set.peers` lists direct look-alikes per item. */
export function leavesNoPeer(set, id) {
  const gone = new Set([...set.sel, id]);
  const here = new Set(set.items.map((i) => i.id)); // moved ones no longer count
  return [...gone].some((x) => !(set.peers?.[x] || []).some((p) => here.has(p) && !gone.has(p)));
}

/** Would ticking `path` select every copy of a duplicate group? The backend
 *  refuses that too; this keeps the page from offering it. */
export function leavesNoCopy(set, group, path) {
  const ids = new Map(set.items.map((i) => [i.path, i.id]));
  // A file that is no longer listed was moved, so it isn't a copy that stays.
  return group.files.every((f) => f.path === path || !ids.has(f.path) || set.sel.has(ids.get(f.path)));
}
