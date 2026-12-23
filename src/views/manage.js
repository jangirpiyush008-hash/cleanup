// App Manager, uninstall, Duplicate Finder, Developer Center, Maintenance.
// Anything selectable here goes through the same review → dry run → confirm
// → Trash flow as the Smart Scan (lib/sets.js).
import { html, raw } from '../lib/html.js';
import * as fmt from '../lib/fmt.js';
import { getSet, selected, total, canSelect, onDisk, leavesNoCopy, leavesNoPeer } from '../lib/sets.js';
import { pageHead, loadState } from './shell.js';
import { itemRow } from './scan.js';
import { ico, stat, note, empty, seg, select, search, reveal, reload } from './parts.js';

const short = (S, p, n = 74) => fmt.shortPath(p, S.meta?.home, n);
const SOURCE = { 'app-store': 'App Store', homebrew: 'Homebrew', apple: 'Apple', other: 'Downloaded' };

export function setBar(S, key, label = 'Review selection') {
  const set = getSet(S, key);
  const sel = selected(set);
  return html`
    <div class="selection-bar ${sel.length ? 'is-on' : ''}" role="region" aria-label="Selection">
      <div><b class="num">${fmt.count(sel.length, 'item')}</b> selected <span class="subtle">· ${fmt.bytes(total(sel))}</span></div>
      <div class="bar-actions">
        ${sel.length ? html`<button class="btn btn--ghost" data-action="clear-set" data-set="${key}">Clear</button>` : ''}
        <button class="btn btn--primary" data-action="review-set" data-set="${key}" ${sel.length ? '' : raw('disabled')}>${label} ${ico('arrowRight')}</button>
      </div>
    </div>`;
}

// ─── App Manager ──────────────────────────────────────────────────
const APP_SORT = [['size', 'Largest'], ['name', 'Name'], ['unused', 'Longest unused'], ['data', 'Most data']];
const APP_FILTER = [['all', 'All apps'], ['app-store', 'App Store'], ['homebrew', 'Homebrew'], ['other', 'Downloaded'], ['apple', 'Apple'], ['running', 'Running'], ['copies', 'More than one copy'], ['unused', 'Not used for 6 months']];
const HALF_YEAR = 182 * 86400;

export function filterApps(apps, o, now = Date.now() / 1000) {
  const q = (o.q || '').toLowerCase();
  const v = apps.filter((a) => {
    if (q && !`${a.name} ${a.bundle_id || ''} ${a.path}`.toLowerCase().includes(q)) return false;
    if (o.filter === 'running') return a.running;
    if (o.filter === 'copies') return a.duplicates.length > 0;
    // Only apps with a recorded last use: no record is not "unused".
    if (o.filter === 'unused') return a.last_used != null && now - a.last_used > HALF_YEAR;
    return !o.filter || o.filter === 'all' || a.source === o.filter;
  });
  const by = {
    name: (a, b) => a.name.localeCompare(b.name),
    unused: (a, b) => (a.last_used ?? Infinity) - (b.last_used ?? Infinity),
    data: (a, b) => (b.total_bytes - b.bundle_bytes) - (a.total_bytes - a.bundle_bytes),
  }[o.sort] || ((a, b) => b.total_bytes - a.total_bytes);
  return v.sort(by);
}

export function appManager(S) {
  const slot = S.data.appList;
  const head = pageHead({ eyebrow: 'App Manager', title: 'Your apps', sub: 'Every app with the data it keeps in your Library. Open one to see its parts or uninstall it.',
    actions: html`<button class="btn btn--secondary" data-action="brew-outdated" ${slot?.data?.homebrew_installed ? '' : raw('disabled')} title="${slot?.data?.homebrew_installed ? 'Asks Homebrew which packages have a newer version' : 'Homebrew was not found'}">Check Homebrew updates</button>${reload('appList')}` });
  const st = loadState(slot, { what: 'installed apps' });
  if (st) return html`${head}${st}`;
  const l = slot.data;
  const o = S.appOpts;
  const list = filterApps([...l.apps], o);
  const top = Math.max(1, ...list.map((a) => a.total_bytes));
  const brew = S.data.brew;
  return html`
    ${head}
    <div class="storage-stats">
      ${stat('Apps', l.apps.length.toLocaleString())}
      ${stat('Apps and their data', fmt.bytes(l.apps.reduce((a, x) => a + x.total_bytes, 0)))}
      ${stat('Shared between apps', fmt.bytes(l.shared_bytes), 'never part of an uninstall')}
      ${stat('Running now', l.apps.filter((a) => a.running).length)}
    </div>
    ${brew ? brewCard(brew) : ''}
    <section class="card card--pad toolbar">
      ${search('app-q', o.q, 'Search apps')}
      ${select('Show', 'app-filter', o.filter, APP_FILTER)}
      ${select('Sort by', 'app-sort', o.sort, APP_SORT)}
      <span class="grow"></span><span class="subtle">${fmt.count(list.length, 'app')}</span>
    </section>
    ${l.last_used_available ? '' : note('macOS did not report when apps were last opened, so "longest unused" can’t be worked out here.')}
    ${list.length ? html`<section class="card"><div class="list">${list.map((a) => html`
      <button class="row row--hover app-row" data-action="app-open" data-path="${a.path}">
        <span class="app-row__icon" aria-hidden="true">${a.name.slice(0, 1)}</span>
        <div class="item__main"><div class="item__name">${a.name}
            ${a.running ? html`<span class="badge badge--safe badge--plain">Running</span>` : ''}
            ${a.duplicates.length ? html`<span class="badge badge--review badge--plain">${a.older_copy ? 'Older copy' : `${a.duplicates.length + 1} copies`}</span>` : ''}</div>
          <div class="subtle">${[a.version && `v${a.version}`, SOURCE[a.source], a.last_used && `opened ${fmt.agoSecs(a.last_used)}`].filter(Boolean).join(' · ')}</div></div>
        <span class="bar__track app-row__bar"><span class="bar__fill" data-css="width:${Math.max(1, a.total_bytes / top * 100).toFixed(1)}%"></span></span>
        <span class="item__size num">${fmt.bytes(a.total_bytes)}</span>
        ${ico('chevronRight', 'icon icon--sm subtle')}
      </button>`)}</div></section>`
      : empty('No apps match', 'Clear the search or choose another filter.')}
    <p class="subtle">Looked in ${l.folders.map((f) => short(S, f, 50)).join(', ')}. Add folders in Settings.</p>`;
}

function brewCard(slot) {
  const st = loadState(slot, { what: 'Homebrew’s package list' });
  if (st) return st;
  const rows = slot.data;
  if (!rows.length) return note('Homebrew says everything it installed is up to date.');
  return html`<section class="card"><div class="card-head card-head--pad"><h3>Homebrew updates</h3><span class="subtle">${rows.length}</span></div>
    <div class="list">${rows.map(([n, a, b]) => html`<div class="row two"><b>${n}</b><span class="subtle num">${a} → ${b}</span></div>`)}</div>
    <div class="card-foot subtle">MacBot doesn’t install updates. Run <span class="mono">brew upgrade</span> yourself when you’re ready.</div></section>`;
}

export function appInfo(S) {
  const a = S.data.appList?.data?.apps.find((x) => x.path === S.appSel);
  if (!a) return appManager(S);
  const parts = [['App', a.bundle_bytes, 'The app itself'], ['Support files', a.support_bytes, 'Databases, downloaded content, settings'], ['Caches', a.cache_bytes, 'Usually rebuilt by the app'],
    ['Containers', a.container_bytes, 'Data of a sandboxed app'], ['Logs', a.log_bytes, 'Diagnostic logs'], ['Other', a.other_bytes, 'Preferences and small files']];
  const top = Math.max(1, ...parts.map((p) => p[1]));
  const sig = S.data.signature?.key === a.path ? S.data.signature : null;
  const signer = !sig || sig.status === 'loading' ? 'Checking…' : sig.status === 'error' ? sig.error : sig.data.signed_by || sig.data.unavailable || 'Not signed';
  return html`
    ${pageHead({ eyebrow: 'App Manager', title: a.name, sub: html`<span class="mono">${short(S, a.path)}</span>`,
      actions: html`<button class="btn btn--ghost" data-action="go" data-route="apps">${ico('arrowLeft')} All apps</button>${reveal(a.path, a.name)}
        <button class="btn btn--primary" data-action="uninstall-open" data-path="${a.path}" ${a.removable ? '' : raw('disabled')}>${ico('trash')} Uninstall…</button>` })}
    ${a.removable ? '' : note(html`<b>This app can’t be uninstalled here.</b> ${a.not_removable_reason}`)}
    ${a.running ? note(`${a.name} is running. Quit it before uninstalling, or its files will be skipped.`, true) : ''}
    <div class="grid-2">
      <section class="card card--pad"><div class="card-head"><h3>Storage</h3><b class="num">${fmt.bytes(a.total_bytes)}</b></div>
        <div class="bars bars--wide">${parts.map(([l, v, h]) => html`<div class="bar" title="${l}: ${fmt.bytes(v)}"><span class="bar__label">${l}<span class="subtle bar__hint">${h}</span></span>
          <span class="bar__track"><span class="bar__fill" data-css="width:${v ? Math.max(1.5, v / top * 100).toFixed(1) : 0}%"></span></span><span class="bar__value num">${fmt.bytes(v)}</span></div>`)}</div>
        <button class="btn btn--ghost btn--sm mt" data-action="open-app" data-path="${a.path}">See every location</button></section>
      <section class="card card--pad"><div class="card-head"><h3>Details</h3></div>
        <dl class="kv"><dt>Version</dt><dd>${a.version || 'Not stated'}</dd><dt>Identifier</dt><dd class="mono">${a.bundle_id || 'Not stated'}</dd>
          <dt>From</dt><dd>${SOURCE[a.source] || a.source}</dd><dt>Signed by</dt><dd>${signer}</dd>
          <dt>Last opened</dt><dd>${fmt.agoSecs(a.last_used) || 'Not recorded by macOS'}</dd><dt>Last changed</dt><dd>${fmt.agoSecs(a.modified) || 'Unknown'}</dd></dl></section>
    </div>
    ${a.duplicates.length ? html`<section class="card"><div class="card-head card-head--pad"><h3>Other copies of this app</h3>${a.older_copy ? html`<span class="badge badge--review">This copy is older</span>` : ''}</div>
      <div class="list">${a.duplicates.map((p) => html`<div class="row two"><span class="mono">${short(S, p)}</span>${reveal(p)}</div>`)}</div></section>` : ''}`;
}

export function uninstall(S) {
  const slot = S.data.uninstall;
  const app = S.data.appList?.data?.apps.find((x) => x.path === S.appSel);
  const back = html`<button class="btn btn--ghost" data-action="go" data-route="app">${ico('arrowLeft')} Back</button>`;
  const head = pageHead({ eyebrow: 'Uninstall', title: app ? `Uninstall ${app.name}` : 'Uninstall an app', sub: 'Choose what goes to the Trash. Nothing is ticked for you.', actions: back });
  const st = loadState(slot, { what: 'files that belong to this app' });
  if (st) return html`${head}${st}`;
  const set = getSet(S, 'uninstall');
  const main = set.items.filter((i) => i.category === 'application');
  const rest = set.items.filter((i) => i.category !== 'application');
  const own = rest.filter(canSelect), kept = rest.filter((i) => !canSelect(i));
  const block = (title, sub, items) => (items.length ? html`<section class="card"><div class="card-head card-head--pad"><h3>${title}</h3><span class="subtle">${sub}</span></div>
    <div class="list">${items.sort((a, b) => onDisk(b) - onDisk(a)).map((i) => itemRow(S, i, true, 'uninstall'))}</div></section>` : '');
  return html`
    ${head}
    ${app?.running ? note(`Quit ${app.name} first. Files of a running app are skipped.`, true) : ''}
    ${block('The app', 'Removing only this keeps your settings', main)}
    ${block('Files that belong to it', 'Can hold settings and content you made in the app', own)}
    ${block('Kept', 'Shared with other apps, personal, or not clearly this app’s', kept)}
    ${set.items.length ? '' : empty('Nothing to show', 'No files of this app were found.')}
    ${setBar(S, 'uninstall')}`;
}

// ─── Duplicate Finder: identical files ────────────────────────────
export function dupGroups(S, r, key = 'dup') {
  const near = key === 'near';
  const set = getSet(S, key);
  const byPath = new Map(set.items.map((i) => [i.path, i]));
  // Copies already moved are gone from the set; a group of one is settled.
  const groups = r.groups.map((g) => ({ ...g, keepPath: g.files[g.suggested_keep]?.path, files: g.files.filter((f) => byPath.has(f.path)) })).filter((g) => g.files.length > 1);
  const shown = groups.slice(0, S.dupShown);
  return html`
    ${near ? note('These are different files, so what you remove may not exist anywhere else. A photo can go only while one that looks like it stays. Use “Show in Finder” to compare at full size.', true)
      : note('Tick the copies you want gone. At least one copy of every file always stays, and each file is compared byte for byte with a kept copy right before it moves.')}
    ${shown.map((g) => {
      const image = near || /^(jpe?g|png|gif|webp|bmp|tiff?|heic)$/i.test(g.file_type || '');
      return html`<section class="card dup">
        <div class="card-head card-head--pad"><h3>${ico(image ? 'photo' : 'copy')} ${near ? fmt.count(g.files.length, 'similar photo') : html`${fmt.count(g.files.length, 'copy', 'copies')} · <span class="subtle">${g.file_type || 'file'}, ${fmt.bytes(g.size_bytes)} each</span>`}</h3><span class="num">${near ? html`up to ${fmt.bytes(g.potential_bytes)}` : html`${fmt.bytes(g.reclaimable_bytes)} extra`}</span></div>
        <div class="list">${g.files.map((f) => {
          const i = byPath.get(f.path);
          const last = i && !set.sel.has(i.id) && (near ? leavesNoPeer(set, i.id) : leavesNoCopy(set, g, f.path));
          const ok = i && canSelect(i) && !last;
          const checked = i && set.sel.has(i.id);
          const why = i?.skip_reason || (last ? (near ? 'A photo that looks like this one has to stay.' : 'The last copy always stays.') : f.last_modified ? `Changed ${fmt.ago(f.last_modified)}` : i?.modified ? `Changed ${fmt.agoSecs(i.modified)}` : '');
          return html`<div class="row item item--dup ${near ? 'item--near' : ''} ${checked ? 'is-selected' : ''}">
            <input type="checkbox" class="check" data-action="toggle-item" data-set="${key}" data-id="${i?.id || ''}" aria-label="Select ${near ? '' : 'this copy of '}${f.path.split(/[\\/]/).pop()}" ${checked ? raw('checked') : ''} ${ok || checked ? '' : raw('disabled')}>
            ${image ? html`<span class="thumb" data-preview="${f.path}"></span>` : ''}
            <div class="item__main"><div class="item__name">${f.path.split(/[\\/]/).pop()} ${near ? html`<span class="subtle">${f.width}×${f.height} ${f.format}</span>` : ''} ${f.path === g.keepPath ? html`<span class="badge badge--accent badge--plain">Suggested to keep</span>` : ''}</div>
              <div class="item__path mono" title="${f.path}">${short(S, f.path)}</div>
              <div class="item__why subtle">${why}</div></div>
            <span class="item__size num">${fmt.bytes(i ? onDisk(i) : f.size_bytes)}</span>${reveal(f.path)}</div>`;
        })}</div>
        ${g.suggestion_reason ? html`<div class="card-foot subtle">${ico('info')} ${g.suggestion_reason}</div>` : ''}
      </section>`;
    })}
    ${groups.length > shown.length ? html`<button class="btn btn--secondary" data-action="dup-more">Show more (${groups.length - shown.length} left)</button>` : ''}
    ${setBar(S, key)}`;
}

// ─── Developer Center ─────────────────────────────────────────────
const ROLE = { cache: ['safe', 'Cache'], installed: ['protected', 'Installed'], data: ['protected', 'Your data'] };
export function developerCenter(S) {
  const tab = S.devTab;
  const key = { storage: 'devUsage', artifacts: 'artifacts', services: 'devServices' }[tab];
  const head = pageHead({ eyebrow: 'Developer Center', title: 'Developer storage', sub: 'Source code, repositories, environment files and keys are never offered for cleanup.', actions: key ? reload(key) : '' });
  const tabs = seg('Section', 'dev-tab', tab, [['storage', 'Storage'], ['artifacts', 'Build output'], ['services', 'Docker and simulators'], ['caches', 'Caches from the last scan']]);
  const st = key ? loadState(S.data[key], { what: { storage: 'developer tools', artifacts: 'project folders', services: 'Docker and simulators' }[tab] }) : null;
  const body = st || { storage: devStorage, artifacts: devArtifacts, services: devServices, caches: devCaches }[tab](S);
  return html`${head}<div>${tabs}</div>${body}`;
}
function devStorage(S) {
  const tools = [...S.data.devUsage.data].sort((a, b) => b.bytes - a.bytes);
  if (!tools.length) return empty('No developer tools found', 'None of the known tools keep data on this Mac.');
  const part = (r) => tools.flatMap((t) => t.parts).filter((p) => p.role === r).reduce((a, p) => a + p.bytes, 0);
  const top = tools[0].bytes || 1;
  return html`
    <div class="storage-stats">${stat('Developer data', fmt.bytes(tools.reduce((a, t) => a + t.bytes, 0)))}${stat('Caches', fmt.bytes(part('cache')), 'can be downloaded or built again')}${stat('Installed tools', fmt.bytes(part('installed')))}${stat('Your data', fmt.bytes(part('data')))}</div>
    ${tools.map((t) => html`<details class="card tool" data-key="tool-${t.tool}"><summary class="tool__sum"><b>${t.tool}</b><span class="bar__track"><span class="bar__fill" data-css="width:${Math.max(1, t.bytes / top * 100).toFixed(1)}%"></span></span><span class="num item__size">${fmt.bytes(t.bytes)}</span></summary>
      <div class="list">${t.parts.map((p) => html`<div class="row item item--map"><span class="item__icon">${ico('folder')}</span><div class="item__main"><div class="item__name">${p.label}${p.incomplete ? html` <span class="badge badge--review badge--plain">partly read</span>` : ''}</div><div class="item__path mono">${short(S, p.path)}</div></div>
        <span class="badge badge--${ROLE[p.role]?.[0] || 'protected'}">${ROLE[p.role]?.[1] || p.role}</span><span class="item__size num">${fmt.bytes(p.bytes)}</span>${reveal(p.path, p.label)}</div>`)}</div></details>`)}
    ${note(html`To clean caches, run a Smart Scan; they appear there with their risk. <button class="link" data-action="go" data-route="scan">Open Smart Scan</button>`)}`;
}
function devArtifacts(S) {
  const set = getSet(S, 'artifacts');
  const items = [...set.items].sort((a, b) => onDisk(b) - onDisk(a));
  return html`
    ${note(html`Folders such as <span class="mono">node_modules</span> and <span class="mono">target</span> that the project can build again, including inside active projects. Looked in ${S.data.artifacts.data.folders.map((f) => short(S, f, 40)).join(', ') || 'no project folders'}. <button class="link" data-action="go" data-route="settings">Add project folders</button>`)}
    ${items.length ? html`<div class="storage-stats">${stat('Build output', fmt.bytes(total(items)))}${stat('Can be selected', fmt.bytes(total(items.filter(canSelect))))}</div>
      <section class="card"><div class="list">${items.slice(0, 400).map((i) => itemRow(S, i, true, 'artifacts'))}</div></section>${setBar(S, 'artifacts')}`
      : empty('No build output found', 'Add the folders where you keep projects in Settings.')}`;
}
function devServices(S) {
  const { docker: d, simulators: s } = S.data.devServices.data;
  const words = { running: 'Running', stopped: 'Not running', 'not-installed': 'Not installed', remote: 'Uses another computer', error: 'Unavailable' };
  return html`
    <section class="card"><div class="card-head card-head--pad"><h3>Docker</h3><span class="subtle">${words[d.state] || d.state}</span></div>
      ${d.state === 'running' ? html`<div class="table-wrap"><table class="table"><thead><tr><th>Kind</th><th>Total</th><th>In use</th><th>Size</th><th>Docker calls reclaimable</th></tr></thead>
        <tbody>${d.rows.map((r) => html`<tr><td>${r.kind}</td><td class="num">${r.total}</td><td class="num">${r.active}</td><td class="num">${r.size}</td><td class="num">${r.reclaimable}</td></tr>`)}</tbody></table></div>
        <div class="card-foot subtle">${fmt.count(d.running_containers, 'running container')}, ${fmt.count(d.stopped_containers, 'stopped container')}, ${fmt.count(d.dangling_images, 'untagged image')}. MacBot never touches containers or volumes.</div>`
        : html`<div class="card-body subtle">${d.detail || 'Start Docker to see its storage.'}</div>`}</section>
    <section class="card"><div class="card-head card-head--pad"><h3>Simulators</h3><span class="subtle">${s.available ? fmt.count(s.devices.length, 'device') : 'Unavailable'}</span></div>
      ${s.available && s.devices.length ? html`<div class="table-wrap"><table class="table"><thead><tr><th>Device</th><th>System</th><th>Last started</th><th>Size</th></tr></thead><tbody>${[...s.devices].sort((a, b) => b.bytes - a.bytes).map((v) => html`<tr><td>${v.name}${v.unusable ? html` <span class="badge badge--review badge--plain">Its system is gone</span>` : ''}</td><td>${v.runtime}</td><td>${v.last_booted ? fmt.ago(v.last_booted) : 'Not recorded'}</td><td class="num">${fmt.bytes(v.bytes)}</td></tr>`)}</tbody></table></div>`
        : html`<div class="card-body subtle">${s.detail || 'No simulators.'}</div>`}</section>
    ${note(html`Unused Docker data and simulators can be cleaned one by one in <button class="link" data-action="go" data-route="maintenance">System Maintenance</button>.`)}`;
}
function devCaches(S) {
  if (!S.report) return empty('No scan in memory', 'Run a deep scan to list developer caches.', html`<button class="btn btn--primary" data-action="quick-start" data-mode="deep">Run a deep scan</button>`);
  const items = S.report.items.filter((i) => fmt.DEV_CATEGORIES.includes(i.category)).sort((a, b) => onDisk(b) - onDisk(a));
  return items.length ? html`<section class="card"><div class="list">${items.map((i) => itemRow(S, i, true))}</div></section>${setBar(S, 'scan')}` : empty('No developer caches in this scan', S.report.mode === 'quick' ? 'Quick scans only check a few places. Run a deep scan for the rest.' : 'Nothing turned up.');
}

// ─── System Maintenance ───────────────────────────────────────────
const UNDO = { 'nothing-removed': ['safe', 'Removes nothing'], trash: ['review', 'Goes to the Trash'], permanent: ['danger', 'Can’t be undone'] };
export function maintenance(S) {
  const slot = S.data.maintenance;
  const head = pageHead({ eyebrow: 'System Maintenance', title: 'Fix one thing at a time', sub: 'Each task is separate and asks first. None of them makes a healthy Mac faster.', actions: reload('maintenance', 'Check again') });
  const st = loadState(slot, { what: 'what can be done' });
  if (st) return html`${head}${st}`;
  return html`${head}${slot.data.map((t) => {
    const [b, l] = UNDO[t.undo] || ['protected', t.undo];
    const res = S.taskResults[t.id];
    const busy = S.taskBusy === t.id;
    return html`<section class="card card--pad task"><div class="task__head"><div class="grow"><h3>${t.title}</h3><p class="subtle">${t.what}</p></div><span class="badge badge--${b}">${l}</span></div>
      <dl class="kv"><dt>What to expect</dt><dd>${t.impact}</dd>${t.finding ? html`<dt>Found now</dt><dd>${t.finding}</dd>` : ''}
        ${t.blocking_apps.length ? html`<dt>Quit first</dt><dd>${t.blocking_apps.join(', ')}</dd>` : ''}${!t.available && t.reason ? html`<dt>Not available</dt><dd>${t.reason}</dd>` : ''}</dl>
      <div class="task__foot"><button class="btn btn--secondary btn--sm" data-action="task-ask" data-id="${t.id}" ${t.available && !t.blocking_apps.length && !S.taskBusy ? '' : raw('disabled')}>${busy ? 'Working…' : 'Run…'}</button>
        ${res ? html`<span class="verdict ${res.ok ? 'verdict--ok' : 'verdict--no'}" role="status">${ico(res.ok ? 'check' : 'alert')} ${res.message}</span>` : ''}</div></section>`;
  })}`;
}
export function taskModal(S) {
  const t = S.data.maintenance?.data?.find((x) => x.id === S.taskAsk);
  if (!t) return '';
  return html`<div class="scrim" data-action="close-modal" data-self="1"><div class="modal" role="dialog" aria-modal="true" aria-labelledby="task-title">
    <h2 class="modal__title" id="task-title">${t.title}?</h2><div class="modal__body"><p>${t.what}</p><p>${t.impact}</p>${t.finding ? html`<p>${t.finding}</p>` : ''}
    ${t.undo === 'permanent' ? html`<p><b>This can’t be undone.</b> It doesn’t go through the Trash.</p>` : ''}</div>
    <div class="modal__actions"><button class="btn btn--secondary" data-action="close-modal" autofocus>Cancel</button><button class="btn ${t.undo === 'permanent' ? 'btn--danger' : 'btn--primary'}" data-action="task-run" data-id="${t.id}">${t.undo === 'permanent' ? 'Remove permanently' : 'Run'}</button></div></div></div>`;
}
