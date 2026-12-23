// History and recovery, storage growth, search, and protection settings.
import { html, raw } from '../lib/html.js';
import * as fmt from '../lib/fmt.js';
import { collect, filter, sortBy, options, KINDS, TYPES } from '../lib/search.js';
import { pageHead, loadState } from './shell.js';
import { activityList, categoryBars } from './home.js';
import { ico, stat, note, empty, seg, select, search as searchBox, reveal } from './parts.js';

const short = (S, p, n = 78) => fmt.shortPath(p, S.meta?.home, n);

// ─── History ──────────────────────────────────────────────────────
const RECOVERY = {
  restorable: ['safe', 'In the Trash'], 'in-trash-blocked': ['review', 'In the Trash, original place is taken or gone'],
  gone: ['protected', 'No longer in the Trash'], unverified: ['protected', 'Look for it in the Trash'],
};
const STATUS = { restored: ['safe', 'Put back'], skipped: ['review', 'Skipped'], failed: ['danger', 'Failed'], pending: ['review', 'Interrupted'] };

export function history(S) {
  const tab = S.histTab;
  const head = pageHead({ eyebrow: 'History', title: 'What MacBot has done', sub: 'Kept only on this Mac.',
    actions: seg('Section', 'hist-tab', tab, [['cleanups', 'Cleanups'], ['totals', 'Totals'], ['activity', 'Activity']]) });
  if (tab === 'activity') return html`${head}<section class="card card--pad">${activityList(S.activity)}</section>${S.activity.length ? html`<div><button class="btn btn--ghost" data-action="clear-history">Clear activity</button></div>` : ''}`;
  if (tab === 'totals') {
    const st = loadState(S.data.histTotals, { what: 'totals' });
    if (st) return html`${head}${st}`;
    const t = S.data.histTotals.data;
    if (!t.items_moved) return html`${head}${empty('Nothing moved yet', 'Totals appear after your first cleanup.')}`;
    return html`${head}
      <div class="storage-stats">${stat('Cleanups', t.sessions)}${stat('Items moved', t.items_moved.toLocaleString())}${stat('Moved to the Trash', fmt.bytes(t.bytes_moved), 'space is free once the Trash is emptied')}</div>
      <div class="grid-2"><section class="card card--pad"><div class="card-head"><h3>By category</h3></div>${categoryBars(Object.fromEntries(t.by_category), 8)}</section>
      <section class="card card--pad"><div class="card-head"><h3>By month</h3></div>${categoryBars(Object.fromEntries(t.by_month), 12, false)}</section></div>
      ${t.repeated.length ? html`<section class="card"><div class="card-head card-head--pad"><h3>Came back after cleaning</h3><span class="subtle">Apps rebuild these, so cleaning them again gains little</span></div><div class="list">${t.repeated.map((r) => html`<div class="row two"><span class="item__main"><b>${r.name}</b><span class="item__path mono">${short(S, r.path)}</span></span><span class="subtle num">${r.times} times, last ${fmt.bytes(r.last_bytes)}</span></div>`)}</div></section>` : ''}`;
  }
  const st = loadState(S.data.histSessions, { what: 'past cleanups' });
  if (st) return html`${head}${st}`;
  const list = S.data.histSessions.data;
  return html`${head}
    ${list.length ? list.map((s) => session(S, s)) : empty('No cleanups yet', 'Every item you move to the Trash is listed here, with a way to put it back.')}
    ${list.length ? html`<div><button class="btn btn--ghost" data-action="hist-clear" data-what="operations">${S.clearArmed === 'operations' ? 'Click again to clear' : 'Clear this list'}</button> <span class="subtle">Clearing doesn’t touch the Trash.</span></div>` : ''}`;
}
function session(S, s) {
  const open = S.histOpen === s.id;
  const slot = open ? S.data.histItems : null;
  return html`<section class="card"><button class="hist__head" data-action="hist-open" data-id="${s.id}" aria-expanded="${open}">
      <span class="item__main"><b>${s.title}</b><span class="subtle">${fmt.dateTime(s.started_at)} · ${s.moved} moved${s.skipped ? `, ${s.skipped} skipped` : ''}${s.failed ? `, ${s.failed} failed` : ''}${s.finished_at ? '' : ' · interrupted'}</span></span>
      <span class="num item__size">${fmt.bytes(s.bytes)}</span>${ico(open ? 'chevronDown' : 'chevronRight')}</button>
    ${open ? loadState(slot, { what: 'its items' }) || html`<div class="list">${slot.data.map((i) => {
      const [b, l] = (i.status === 'moved' ? RECOVERY[i.recovery] : STATUS[i.status]) || ['protected', i.status];
      return html`<div class="row item item--hist"><div class="item__main"><div class="item__name">${i.name}</div><div class="item__path mono" title="${i.path}">${short(S, i.path)}</div>${i.reason ? html`<div class="item__why subtle">${i.reason}</div>` : ''}</div>
        <span class="badge badge--${b}">${l}</span><span class="item__size num">${i.bytes ? fmt.bytes(i.bytes) : ''}</span>
        ${i.status === 'moved' && i.recovery === 'restorable' ? html`<button class="btn btn--secondary btn--sm" data-action="hist-restore" data-id="${i.id}">Put back</button>` : html`<span></span>`}</div>`;
    })}</div>` : ''}</section>`;
}

// ─── Growth ───────────────────────────────────────────────────────
export function growth(S) {
  const slot = S.data.growth;
  const head = pageHead({ eyebrow: 'Storage Explorer', title: 'What has grown', sub: 'Compares two storage maps of the same kind made on this Mac.',
    actions: html`<button class="btn btn--secondary" data-action="go" data-route="intel">${ico('scan')} Map storage</button>` });
  const st = loadState(slot, { what: 'earlier measurements' });
  if (st) return html`${head}${st}`;
  const g = slot.data;
  if (!g.from || !g.to) return html`${head}${empty('Not enough measurements yet', `${fmt.count(g.points.length, 'storage map')} kept so far. Make a deep map now and another in a few days to see what grew.`)}`;
  const top = Math.max(1, ...g.folders.map((f) => Math.abs(f.delta)));
  const sign = (n) => `${n > 0 ? '+' : n < 0 ? '−' : ''}${fmt.bytes(Math.abs(n))}`;
  const table = (title, rows, label) => html`<section class="card"><div class="card-head card-head--pad"><h3>${title}</h3><span class="subtle">${fmt.dateTime(g.from)} to ${fmt.dateTime(g.to)}</span></div>
    ${rows.length ? html`<div class="list">${rows.map((f) => html`<div class="row growth-row"><span class="item__main"><b>${label(f)}</b><span class="subtle num">${fmt.bytes(f.before)} → ${fmt.bytes(f.after)}</span></span><span class="bar__track"><span class="bar__fill ${f.delta < 0 ? 'bar__fill--less' : ''}" data-css="width:${Math.max(1, Math.abs(f.delta) / top * 100).toFixed(1)}%"></span></span><b class="num item__size">${sign(f.delta)}</b></div>`)}</div>` : html`<div class="card-body subtle">No change.</div>`}</section>`;
  return html`${head}
    ${g.not_comparable ? note(`${fmt.count(g.not_comparable, 'folder')} left out: not fully readable both times, so the change can’t be known.`) : ''}
    ${table('Folders', g.folders, (f) => short(S, f.path))}
    ${table('Categories', g.categories, (f) => S.data.intel?.data?.categories.find((c) => c.category === f.path)?.label || f.path.replace(/-/g, ' '))}
    <div><button class="btn btn--ghost" data-action="hist-clear" data-what="snapshots">${S.clearArmed === 'snapshots' ? 'Click again to clear' : 'Clear saved measurements'}</button></div>`;
}

// ─── Search ───────────────────────────────────────────────────────
const MB = 1024 ** 2;
const SIZE = [['0', 'Any size'], [String(10 * MB), 'Over 10 MB'], [String(100 * MB), 'Over 100 MB'], [String(1024 * MB), 'Over 1 GB']];
const AGE = [['0', 'Any age'], ['30', 'Older than 30 days'], ['180', 'Older than 6 months'], ['365', 'Older than a year']];
const RISKS = [['', 'Any risk'], ['safe-to-clean', 'Safe'], ['review', 'Review'], ['protected', 'Protected'], ['unclassified', 'Unknown']];
export function searchView(S) {
  const f = S.find;
  const all = collect(S);
  const vols = [['', 'Any disk'], ['/', 'This Mac'], ...(S.data.volumes?.data || []).map((v) => v.mount_point).filter((m) => m.startsWith('/Volumes/')).map((m) => [m, m.slice(9)])];
  const list = sortBy(filter(all, f), f.sort);
  const label = Object.fromEntries(KINDS);
  const picks = list.filter((e) => e.selectable && e.set === 'scan' && e.risk === 'safe-to-clean');
  return html`
    ${pageHead({ eyebrow: 'Search', title: 'Search what MacBot has measured', sub: 'Covers this session’s scans, storage maps, apps and duplicates. It doesn’t read the disk.' })}
    <section class="card card--pad find">
      ${searchBox('find-q', f.q, 'Name, path, app or category')}
      <div class="toolbar">${select('Kind', 'find-kind', f.kind, KINDS)}${select('File type', 'find-type', f.type, TYPES)}${select('Size', 'find-minSize', f.minSize, SIZE)}${select('Age', 'find-age', f.age, AGE)}${select('Risk', 'find-risk', f.risk, RISKS)}
        ${select('Found by', 'find-scanner', f.scanner, [['', 'Any source'], ...options(all, 'scanner').map((x) => [x, x])])}
        ${select('App', 'find-app', f.app, [['', 'Any app'], ...options(all, 'app').map((x) => [x, x])])}
        ${vols.length > 2 ? select('Disk', 'find-volume', f.volume, vols) : ''}
        ${select('Sort', 'find-sort', f.sort, [['size', 'Largest first'], ['oldest', 'Oldest first'], ['name', 'Name']])}</div>
    </section>
    ${all.length ? html`<div class="results-tools"><b>${fmt.count(list.length, 'result')}</b>
        ${picks.length ? html`<button class="btn btn--secondary btn--sm" data-action="find-select">Select ${fmt.count(picks.length, 'safe item')} shown</button>` : ''}
        ${S.selection.size ? html`<button class="btn btn--ghost btn--sm" data-action="review-set" data-set="scan">Review ${S.selection.size} selected</button>` : ''}</div>
      ${list.length ? html`<section class="card"><div class="list">${list.slice(0, 300).map((e) => html`<div class="row item item--find">
        <div class="item__main"><div class="item__name">${e.name}<span class="subtle">${label[e.kind]}</span></div>${e.path ? html`<div class="item__path mono" title="${e.path}">${short(S, e.path)}</div>` : ''}
          <div class="item__why subtle">${[e.scanner, e.app, e.modified && `changed ${fmt.agoSecs(e.modified)}`].filter(Boolean).join(' · ')}</div></div>
        <span class="item__size num">${fmt.bytes(e.bytes)}</span>${e.path ? reveal(e.path, e.name) : html`<button class="btn btn--ghost btn--icon btn--sm" data-action="intel-cat" data-cat="${e.category}" aria-label="Open ${e.name}">${ico('chevronRight')}</button>`}</div>`)}</div>
        ${list.length > 300 ? html`<div class="card-foot subtle">Showing the first 300. Narrow the search to see the rest.</div>` : ''}</section>` : empty('No matches', 'Try fewer words or wider filters.')}`
      : empty('Nothing measured yet', 'Run a scan or map your storage, then search here.', html`<button class="btn btn--primary" data-action="quick-start" data-mode="deep">Start Smart Scan</button>`)}`;
}

// ─── Protection rules and folders (part of Settings) ──────────────
export function rules(S) {
  const slot = S.data.settings;
  const st = loadState(slot, { what: 'your protection rules' });
  if (st) return st;
  const c = slot.data;
  const block = (k, title, sub, items, add) => html`<div class="setting setting--list"><div><div class="setting__title">${title}</div><div class="subtle">${sub}</div>
    ${items.length ? html`<ul class="tags">${items.map((x) => html`<li class="tag"><span class="mono">${short(S, x, 60)}</span><button data-action="rule-remove" data-k="${k}" data-v="${x}" aria-label="Remove ${x}">${ico('x')}</button></li>`)}</ul>` : ''}</div>${add}</div>`;
  const pick = (k) => html`<button class="btn btn--secondary btn--sm" data-action="rule-pick" data-k="${k}">Add folder…</button>`;
  return html`<section class="card settings"><div class="card-head card-head--pad"><h3>${ico('shield')} Protection and folders</h3></div>
    ${block('paths', 'Never touch these folders', 'Nothing inside them, and no folder containing them, can be cleaned.', c.rules.paths, pick('paths'))}
    ${block('apps', 'Never touch these apps', 'Use the app’s name or identifier.', c.rules.apps, html`<form class="inline-form" data-form="rule-app"><input class="input input--sm" data-input="rule-app" value="${S.ruleApp}" placeholder="App name" aria-label="App to protect"><button class="btn btn--secondary btn--sm" data-action="rule-add-app" ${S.ruleApp.trim().length > 1 ? '' : raw('disabled')}>Add</button></form>`)}
    ${block('app_folders', 'Extra app folders', 'Looked at by the App Manager besides Applications.', c.app_folders, pick('app_folders'))}
    ${block('project_folders', 'Project folders', 'Where the Developer Center looks for build output.', c.project_folders, pick('project_folders'))}</section>`;
}
