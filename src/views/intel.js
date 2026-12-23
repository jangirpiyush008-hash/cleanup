// v3.1 screens: Storage Intelligence, System Data, Hidden files, Drives,
// App storage & leftovers, folder drill-down, and the Cleanup Center.
//
// Every number comes from the Rust discovery engine (`storage_intelligence`
// or a Full System Smart Scan). Nothing here deletes anything: items are
// revealed in Finder, or — only for Smart Scan items — selected for the
// normal review → dry run → confirm → Trash flow.
import { html, raw } from '../lib/html.js';
import { icon } from '../brand/icons.js';
import * as fmt from '../lib/fmt.js';
import { pageHead } from './shell.js';
import { canSelect, onDisk } from '../lib/sets.js';
import { filter, sortBy } from '../lib/search.js';
import { search, select } from './parts.js';

const home = (S) => S.meta?.home || '';
const sp = (S, p, n = 72) => fmt.shortPath(p, home(S), n);
const revealBtn = (path, label = '') => html`<button class="btn btn--ghost btn--icon btn--sm" data-action="reveal" data-path="${path}" title="Show in Finder" aria-label="Show ${label} in Finder">${raw(icon('external', 'icon icon--sm'))}</button>`;

export const SAFETY = {
  safe: { label: 'Safe', badge: 'safe', hint: 'Verified regenerable data.' },
  review: { label: 'Review', badge: 'review', hint: 'Possibly unneeded — check it first.' },
  protected: { label: 'Protected', badge: 'protected', hint: 'Personal, sensitive or essential.' },
  unclassified: { label: 'Unclassified', badge: 'accent', hint: 'Ownership or safety not understood.' },
};
export const safetyBadge = (s) => { const x = SAFETY[s] || SAFETY.unclassified; return html`<span class="badge badge--${x.badge}">${x.label}</span>`; };

const STATUS = {
  'fully-inspected': ['safe', 'Fully read'],
  'partially-inspected': ['review', 'Partly read'],
  'permission-denied': ['danger', 'No permission'],
  unsupported: ['protected', 'Not measurable'],
  'excluded-for-safety': ['protected', 'Excluded for safety'],
  'not-mounted': ['protected', 'Not mounted'],
  'not-present': ['protected', 'Not on this Mac'],
  'scan-failed': ['danger', 'Scan failed'],
  cancelled: ['review', 'Stopped'],
};
export const statusBadge = (s) => { const [b, l] = STATUS[s] || ['protected', s]; return html`<span class="badge badge--${b} badge--plain">${l}</span>`; };

const CAT_ICON = {
  'system-data': 'settings', applications: 'apps', 'application-support': 'apps', documents: 'file', downloads: 'download',
  desktop: 'monitor', photos: 'photo', videos: 'photo', music: 'sound', messaging: 'messages', browsers: 'globe',
  'developer-data': 'code', 'application-caches': 'layers', 'temporary-files': 'clock', 'logs-diagnostics': 'file',
  'cloud-storage': 'cloud', archives: 'copy', 'disk-images-installers': 'drive', 'virtual-machines': 'layers',
  emulators: 'code', 'external-drives': 'drive', 'hidden-files': 'eye', 'app-remnants': 'trash', trash: 'trash', other: 'folder',
};
const CAT_HUE = {
  'system-data': 220, applications: 260, 'application-support': 280, documents: 200, downloads: 30, desktop: 190,
  photos: 330, videos: 350, music: 300, messaging: 140, browsers: 175, 'developer-data': 95, 'application-caches': 45,
  'temporary-files': 55, 'logs-diagnostics': 65, 'cloud-storage': 205, archives: 20, 'disk-images-installers': 10,
  'virtual-machines': 240, emulators: 110, 'external-drives': 160, 'hidden-files': 270, 'app-remnants': 0, trash: 15, other: 210,
};

const SCOPES = [
  { id: 'quick', title: 'Quick', detail: 'Caches, logs, downloads, Trash and temporary files.' },
  { id: 'deep', title: 'Deep', detail: 'Your whole home folder (hidden folders too), apps and shared locations.', recommended: true },
  { id: 'full-system', title: 'Full system', detail: 'Every folder macOS lets Mac Cleaner read on the data volume. Takes longest.' },
  { id: 'custom', title: 'A folder or drive', detail: 'Map one location you choose.' },
];
const PERF = [
  { id: 'low-resource', label: 'Low resource' },
  { id: 'balanced', label: 'Balanced' },
  { id: 'thorough', label: 'Thorough' },
];

// Only narrows the lists on screen; the totals by type come from the backend.
export const FILE_TYPES = [
  ['video', 'Videos', /\.(mp4|mov|m4v|mkv|avi|webm|prores)$/i], ['photo', 'Photos', /\.(jpe?g|png|heic|heif|tiff?|raw|cr2|cr3|nef|arw|dng|gif|webp|psd)$/i],
  ['audio', 'Audio', /\.(mp3|m4a|wav|aiff?|flac|aac)$/i], ['archive', 'Archives', /\.(zip|rar|7z|tar|gz|tgz|xz|bz2|zst)$/i],
  ['image', 'Disk images and installers', /\.(dmg|iso|pkg|img|sparseimage|sparsebundle)$/i], ['doc', 'Documents', /\.(pdf|docx?|xlsx?|pptx?|pages|numbers|key|txt|csv)$/i],
  ['vm', 'Virtual machines', /\.(qcow2|vmdk|vdi|vhdx?|utm)$/i],
];
const typeOf = (name) => FILE_TYPES.find(([, , re]) => re.test(name))?.[0] || '';

// ─── Shared: squarified treemap (Bruls et al.) ────────────────────
export function squarify(items, x, y, w, h) {
  const out = [];
  const total = items.reduce((a, i) => a + i.value, 0);
  if (!total || w <= 0 || h <= 0) return out;
  const scale = (w * h) / total;
  let rest = items.map((i) => ({ ...i, area: i.value * scale }));
  const worst = (row, s) => {
    const sum = row.reduce((a, r) => a + r.area, 0);
    const mx = Math.max(...row.map((r) => r.area)), mn = Math.min(...row.map((r) => r.area));
    return Math.max((s * s * mx) / (sum * sum), (sum * sum) / (s * s * mn));
  };
  while (rest.length) {
    const short = Math.min(w, h);
    let row = [rest[0]], best = worst(row, short), k = 1;
    while (k < rest.length) {
      const next = [...row, rest[k]], wv = worst(next, short);
      if (wv > best) break;
      row = next; best = wv; k++;
    }
    const ra = row.reduce((a, r) => a + r.area, 0);
    if (w >= h) {
      const cw = ra / h; let cy = y;
      for (const r of row) { const rh = r.area / cw; out.push({ ...r, x, y: cy, w: cw, h: rh }); cy += rh; }
      x += cw; w -= cw;
    } else {
      const ch = ra / w; let cx = x;
      for (const r of row) { const rw = r.area / ch; out.push({ ...r, x: cx, y, w: rw, h: ch }); cx += rw; }
      y += ch; h -= ch;
    }
    rest = rest.slice(k);
  }
  return out;
}

function catTreemap(cats) {
  const W = 1000, H = 420;
  const items = cats.filter((c) => c.allocated_bytes > 0).map((c) => ({ value: c.allocated_bytes, c }));
  const total = items.reduce((a, i) => a + i.value, 0) || 1;
  const tiles = squarify(items, 0, 0, W, H);
  return html`
    <section class="card treemap-card">
      <div class="treemap treemap--cats" role="list" aria-label="Storage by category">
        ${tiles.map((t) => {
          const c = t.c;
          const big = t.w > 110 && t.h > 48;
          return html`<button class="tm tm--cat" role="listitem" data-action="intel-cat" data-cat="${c.category}"
            data-css="left:${(t.x / W * 100).toFixed(3)}%;top:${(t.y / H * 100).toFixed(3)}%;width:${(t.w / W * 100).toFixed(3)}%;height:${(t.h / H * 100).toFixed(3)}%;--hue:${CAT_HUE[c.category] ?? 210};--share:${(c.allocated_bytes / total).toFixed(3)}"
            title="${c.label} — ${fmt.bytes(c.allocated_bytes)}">
            ${big ? html`<span class="tm__name">${raw(icon(CAT_ICON[c.category] || 'folder', 'icon icon--sm'))}${c.label}</span><span class="tm__size num">${fmt.bytes(c.allocated_bytes)}</span>` : ''}
          </button>`;
        })}
      </div>
    </section>`;
}

function fourWay(o) {
  const total = o.safe_bytes + o.review_bytes + o.protected_bytes + o.unclassified_bytes;
  const seg = (v, cls, label) => (v > 0 ? html`<span class="stack__seg stack__seg--${cls}" data-css="width:${fmt.pct(v, total).toFixed(2)}%" title="${label}: ${fmt.bytes(v)}"></span>` : '');
  return html`
    <div class="stack stack--lg" role="img" aria-label="Safe ${fmt.bytes(o.safe_bytes)}, review ${fmt.bytes(o.review_bytes)}, protected ${fmt.bytes(o.protected_bytes)}, unclassified ${fmt.bytes(o.unclassified_bytes)}">
      ${seg(o.safe_bytes, 'safe', 'Safe')}${seg(o.review_bytes, 'review', 'Review')}${seg(o.protected_bytes, 'protected', 'Protected')}${seg(o.unclassified_bytes, 'unclassified', 'Unclassified')}
    </div>
    <div class="legend-row">
      <span><i class="key key--safe"></i>Safe <b class="num">${fmt.bytes(o.safe_bytes)}</b></span>
      <span><i class="key key--review"></i>Review <b class="num">${fmt.bytes(o.review_bytes)}</b></span>
      <span><i class="key key--protected"></i>Protected <b class="num">${fmt.bytes(o.protected_bytes)}</b></span>
      <span><i class="key key--unclassified"></i>Unclassified <b class="num">${fmt.bytes(o.unclassified_bytes)}</b></span>
    </div>`;
}

// ─── Live progress card (shared by the storage scan and Smart Scan) ─
export function liveDiscovery(p, { task = 'intelligence', paused = false } = {}) {
  if (!p) return html`<div class="row subtle">Starting the storage walk…</div>`;
  const c = p.counters || {};
  return html`
    <div class="disc-live">
      <div class="disc-live__grid">
        <div><span class="subtle">Files examined</span><b class="num">${(c.files || 0).toLocaleString()}</b></div>
        <div><span class="subtle">Folders examined</span><b class="num">${(c.dirs || 0).toLocaleString()}</b></div>
        <div><span class="subtle">Measured</span><b class="num">${fmt.bytes(c.allocated_bytes || 0)}</b></div>
        <div><span class="subtle">Apps found</span><b class="num">${(p.apps_discovered || 0).toLocaleString()}</b></div>
        <div><span class="subtle">Locations</span><b class="num">${p.locations_done}/${p.locations_total}</b></div>
        <div><span class="subtle">Hidden items</span><b class="num">${(c.hidden_items || 0).toLocaleString()}</b></div>
        <div><span class="subtle">No permission</span><b class="num">${(c.dirs_denied || 0).toLocaleString()}</b></div>
        <div><span class="subtle">Elapsed</span><b class="num">${fmt.duration(p.elapsed_ms)}</b></div>
        <div><span class="subtle">Remaining</span><b class="num">${p.eta_ms != null ? `≈ ${fmt.duration(p.eta_ms)}` : '—'}</b></div>
      </div>
      <div class="disc-live__now">
        <span class="eyebrow">${paused ? 'Paused' : (p.phase || 'Working')}</span>
        <div class="mono disc-live__dir" title="${p.current_dir}">${p.current_dir || '…'}</div>
        <div class="subtle">${p.threads} thread${p.threads === 1 ? '' : 's'}${p.on_battery === true ? ' · on battery' : ''}${p.eta_ms != null ? ' · remaining time is an estimate based on used space' : ''}</div>
      </div>
      <div class="live__actions">
        <button class="btn btn--secondary" data-action="${paused ? 'disc-resume' : 'disc-pause'}" data-task="${task}">${raw(icon(paused ? 'arrowRight' : 'clock', 'icon icon--sm'))} ${paused ? 'Resume' : 'Pause'}</button>
        <span class="subtle">Pausing holds the folder walk between folders. Nothing is ever changed.</span>
      </div>
    </div>`;
}

// ─── Storage Intelligence ─────────────────────────────────────────
export function intel(S) {
  const slot = S.data.intel;
  const o = S.intelOpts;
  const running = slot?.status === 'loading';
  const head = pageHead({
    eyebrow: 'Storage intelligence',
    title: 'Everything on your Mac, explained',
    sub: 'MacBot reads every folder it is allowed to — hidden ones too — measures it, and tells you what it is. It also tells you what it could not read.',
    actions: slot?.status === 'ready' ? html`<button class="btn btn--secondary" data-action="intel-run">${raw(icon('refresh', 'icon icon--sm'))} Scan again</button>` : '',
  });
  if (running) {
    return html`${head}
      <section class="live card">
        <div class="live__robot" data-robot-slot data-robot-roam data-robot-state="scanning"></div>
        <div class="live__body">
          ${liveDiscovery(S.intelLive, { task: 'intelligence', paused: S.intelPaused })}
          <div class="live__actions"><button class="btn btn--ghost" data-action="stop-task" data-key="intel">${raw(icon('stop', 'icon icon--sm'))} Stop</button><span class="subtle">Stopping keeps a partial map, clearly marked.</span></div>
        </div>
      </section>
      ${eventLog(S)}`;
  }
  const setup = html`
    <section class="card card--pad">
      <div class="card-head"><h3>What to map</h3></div>
      <div class="mode-grid mode-grid--4" role="radiogroup" aria-label="Scan scope">
        ${SCOPES.map((m) => html`
          <button class="mode card card--interactive ${m.id === o.scope ? 'card--selected' : ''}" role="radio" aria-checked="${m.id === o.scope}" data-action="intel-scope" data-scope="${m.id}">
            <span class="mode__title">${m.title}${m.recommended ? html` <span class="badge badge--accent badge--plain">Recommended</span>` : ''}</span>
            <span class="mode__detail subtle">${m.detail}</span>
          </button>`)}
      </div>
      ${o.scope === 'custom' ? html`<div class="root-pick"><div><div class="field__label">Location</div><div class="root-pick__path mono">${o.root ? sp(S, o.root, 80) : 'Nothing chosen yet'}</div></div><button class="btn btn--secondary" data-action="intel-pick">${raw(icon('folder', 'icon icon--sm'))} Choose…</button></div>` : ''}
      <div class="setting">
        <div><div class="setting__title">Speed</div><div class="subtle">Low resource uses one thread and short pauses (kind to older Macs and batteries). Thorough uses every core.</div></div>
        <div class="seg" role="group" aria-label="Speed">${PERF.map((p) => html`<button class="seg__btn" aria-pressed="${o.performance === p.id}" data-action="intel-perf" data-perf="${p.id}">${p.label}</button>`)}</div>
      </div>
      ${o.scope === 'full-system' ? html`<div class="setting"><div><div class="setting__title">Include other volumes</div><div class="subtle">Also walk connected drives and disk images. Network shares are never walked.</div></div><input type="checkbox" class="switch" data-action="intel-ext" ${o.include_external ? raw('checked') : ''} aria-label="Include other volumes"></div>` : ''}
      <div class="scan-go">
        <button class="btn btn--primary btn--lg" data-action="intel-run" ${o.scope === 'custom' && !o.root ? raw('disabled') : ''}>${raw(icon('scan', 'icon icon--sm'))} Map my storage</button>
        <span class="subtle">Read-only. Runs on this Mac only; nothing is uploaded.</span>
      </div>
    </section>`;
  if (!slot) return html`${head}${setup}`;
  if (slot.status === 'error') return html`${head}<div class="card card--pad state-card state-card--error" role="alert">${raw(icon('alert', 'icon icon--lg'))}<div class="grow"><div class="state-card__title">The storage scan failed</div><div class="subtle">${String(slot.error)}</div></div></div>${setup}`;
  const r = slot.data;
  const ov = r.overview;
  const find = (list) => sortBy(filter(list.map((x) => ({ ...x, bytes: x.allocated_bytes, app: x.owner_app })), { q: S.intelFind.q }), S.intelFind.sort);
  const dirs = find(r.largest_dirs);
  const files = find(r.largest_files).filter((f) => !S.intelFind.type || typeOf(f.name) === S.intelFind.type);
  const measuredPct = ov.used_bytes ? fmt.pct(ov.measured_bytes, ov.used_bytes) : 0;
  return html`
    ${head}
    ${r.cancelled ? html`<div class="note note--warn">${raw(icon('info', 'icon icon--sm'))}<div><b>Stopped early.</b> This is a partial map: sizes are lower than reality and the coverage report shows what wasn't reached.</div></div>` : ''}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Capacity</span><b class="num">${fmt.bytes(ov.capacity_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Used</span><b class="num">${fmt.bytes(ov.used_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Available</span><b class="num">${fmt.bytes(ov.available_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Measured by MacBot</span><b class="num">${fmt.bytes(ov.measured_bytes)}</b><span class="subtle">${measuredPct < 1 ? measuredPct.toFixed(1) : measuredPct.toFixed(0)}% of used space</span></div>
      ${ov.macos_system_volume_bytes != null ? html`<div class="card card--pad mini-stat"><span class="subtle">macOS (sealed system)</span><b class="num">${fmt.bytes(ov.macos_system_volume_bytes)}</b><span class="subtle">volume statistic</span></div>` : ''}
      <div class="card card--pad mini-stat"><span class="subtle">Not measured</span><b class="num">${fmt.bytes(ov.unmeasured_bytes)}</b><span class="subtle">difference, not a measurement</span></div>
    </div>
    <section class="card card--pad">
      <div class="card-head"><h3>By safety</h3><span class="subtle">${r.coverage_complete ? 'every location fully read' : html`<button class="link" data-action="go" data-route="coverage">coverage incomplete — see why</button>`}</span></div>
      ${fourWay(ov)}
      <p class="subtle">These labels describe the map. To actually free space, use <button class="link" data-action="go" data-route="cleanup-center">Cleanup Center</button>: only Smart Scan items can be moved to the Trash, after a dry run and your confirmation.</p>
    </section>
    <section class="card card--pad">
      <div class="card-head"><h3>Storage by category</h3><span class="subtle">${fmt.count(r.categories.length, 'category', 'categories')} with data · click one</span></div>
    </section>
    ${catTreemap(r.categories)}
    <section class="card">
      <div class="list">
        ${r.categories.map((c) => html`
          <button class="row cat-row" data-action="intel-cat" data-cat="${c.category}">
            <span class="cat-row__swatch" data-css="--hue:${CAT_HUE[c.category] ?? 210}"></span>
            <span class="item__main"><span class="item__name">${c.label}</span><span class="subtle">${fmt.count(c.file_count, 'file')}${c.logical_bytes !== c.allocated_bytes ? ` · ${fmt.bytes(c.logical_bytes)} logical` : ''}</span></span>
            <span class="bar__track storage-row__bar"><span class="bar__fill" data-css="width:${Math.max(1, fmt.pct(c.allocated_bytes, ov.measured_bytes || 1)).toFixed(1)}%"></span></span>
            <span class="item__size num">${fmt.bytes(c.allocated_bytes)}</span>
            ${raw(icon('chevronRight', 'icon icon--sm'))}
          </button>`)}
      </div>
    </section>
    <section class="card card--pad">
      <div class="card-head"><h3>By file type</h3><span class="subtle">all measured files</span></div>
      <div class="bars bars--wide">${(r.file_types || []).slice(0, 12).map((t) => html`<div class="bar" title="${t.label}: ${fmt.count(t.file_count, 'file')}"><span class="bar__label">${t.label}<span class="subtle bar__hint">${fmt.count(t.file_count, 'file')}</span></span><span class="bar__track"><span class="bar__fill" data-css="width:${Math.max(1, fmt.pct(t.allocated_bytes, r.file_types[0].allocated_bytes || 1)).toFixed(1)}%"></span></span><span class="bar__value num">${fmt.bytes(t.allocated_bytes)}</span></div>`)}</div>
    </section>
    <section class="card card--pad toolbar">
      ${search('intel-q', S.intelFind.q, 'Filter folders and files')}
      ${select('Type', 'intel-type', S.intelFind.type, [['', 'Any file type'], ...FILE_TYPES.map(([k, l]) => [k, l])])}
      ${select('Sort', 'intel-sort', S.intelFind.sort, [['size', 'Largest first'], ['oldest', 'Oldest first'], ['name', 'Name']])}
      <span class="grow"></span><button class="btn btn--ghost btn--sm" data-action="go" data-route="growth">What has grown</button>
    </section>
    <div class="grid-2">
      <section class="card">
        <div class="card-head card-head--pad"><h3>Largest folders</h3><span class="subtle">${dirs.length}</span></div>
        <div class="list">${dirs.slice(0, 25).map((d) => dirRow(S, d))}${dirs.length ? '' : html`<div class="row subtle">No folder matches.</div>`}</div>
      </section>
      <section class="card">
        <div class="card-head card-head--pad"><h3>Largest files</h3><span class="subtle">${files.length}</span></div>
        <div class="list">${files.slice(0, 25).map((f) => fileRow(S, f))}${files.length ? '' : html`<div class="row subtle">No file matches.</div>`}</div>
      </section>
    </div>
    <section class="card card--pad">
      <div class="card-head"><h3>How this was measured</h3><span class="subtle">${fmt.duration(r.elapsed_ms)} · ${r.threads} thread${r.threads === 1 ? '' : 's'} · ${r.os_version || r.platform} · ${r.arch}</span></div>
      <ul class="notes">${r.notes.map((n) => html`<li>${n}</li>`)}</ul>
      <div class="subtle">Counted: ${r.counters.files.toLocaleString()} files, ${r.counters.dirs.toLocaleString()} folders · hard links collapsed ${r.counters.hard_links_collapsed.toLocaleString()} · links not followed ${r.counters.symlinks_not_followed.toLocaleString()} · other volumes not crossed ${r.counters.mount_points_skipped.toLocaleString()} · vanished during scan ${r.counters.entries_vanished.toLocaleString()}</div>
    </section>
    ${setup}`;
}

function eventLog(S) {
  const ev = S.intelEvents || [];
  if (!ev.length) return '';
  return html`<section class="card"><div class="card-head card-head--pad"><h3>Discoveries</h3><span class="subtle">live</span></div>
    <div class="list scan-log">${[...ev].reverse().slice(0, 12).map((e) => html`<div class="row scan-log__row">${raw(icon(EV_ICON[e.kind] || 'info', 'icon icon--sm'))}<span>${EV_LABEL[e.kind] || e.kind}: ${e.label}</span><span class="subtle num">${e.bytes ? fmt.bytes(e.bytes) : ''}</span></div>`)}</div></section>`;
}
const EV_ICON = { large_file_discovered: 'fileBig', cache_discovered: 'layers', protected_item_discovered: 'shield', permission_denied: 'lock', folder_discovered: 'folder', module_started: 'scan', scan_completed: 'check' };
const EV_LABEL = { large_file_discovered: 'Large file', cache_discovered: 'Cache', protected_item_discovered: 'Protected data', permission_denied: 'No permission', folder_discovered: 'Big folder', module_started: 'Now reading', scan_completed: 'Done' };

export function dirRow(S, d) {
  return html`
    <div class="row item item--map">
      <span class="item__icon">${raw(icon(d.hidden ? 'eye' : 'folder', 'icon icon--sm'))}</span>
      <div class="item__main">
        <div class="item__name">${d.name}${d.owner_app ? html` <span class="badge badge--plain">${d.owner_app}</span>` : ''}${d.permission_denied ? html` <span class="badge badge--danger badge--plain">no permission</span>` : d.incomplete ? html` <span class="badge badge--review badge--plain">partly read</span>` : ''}</div>
        <div class="item__path mono" title="${d.path}">${sp(S, d.path)}</div>
        <div class="item__why subtle">${d.explanation}</div>
      </div>
      ${safetyBadge(d.safety)}
      <span class="item__size num" title="${fmt.bytes(d.logical_bytes)} logical">${fmt.bytes(d.allocated_bytes)}</span>
      <button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${d.path}" aria-label="Open ${d.name}">${raw(icon('chevronRight', 'icon icon--sm'))}</button>
    </div>`;
}

function fileRow(S, f) {
  return html`
    <div class="row item item--map">
      <span class="item__icon">${raw(icon(f.cloud_only ? 'cloud' : 'file', 'icon icon--sm'))}</span>
      <div class="item__main">
        <div class="item__name">${f.name}${f.cloud_only ? html` <span class="badge badge--plain">cloud only</span>` : ''}</div>
        <div class="item__path mono" title="${f.path}">${sp(S, f.path)}</div>
        <div class="item__why subtle">${f.modified ? `Modified ${fmt.ago(f.modified * 1000)}` : ''}</div>
      </div>
      ${safetyBadge(f.safety)}
      <span class="item__size num" title="${fmt.bytes(f.logical_bytes)} logical">${fmt.bytes(f.allocated_bytes)}</span>
      ${revealBtn(f.path, f.name)}
    </div>`;
}

function needIntel(S, title, eyebrow) {
  return html`${pageHead({ eyebrow, title })}
    <div class="card empty"><div class="empty__title">Map your storage first</div><p class="subtle">This view is built from a storage scan. Run one from Storage intelligence, or run a Full system Smart Scan.</p>
    <button class="btn btn--primary" data-action="go" data-route="intel">Open Storage intelligence</button></div>`;
}
const ready = (S) => S.data.intel?.status === 'ready' && S.data.intel.data;

// ─── Category drill-down ──────────────────────────────────────────
export function intelCategory(S) {
  const r = ready(S);
  if (!r) return needIntel(S, 'Category', 'Storage intelligence');
  const c = r.categories.find((x) => x.category === S.intelCat);
  const dirs = r.largest_dirs.filter((d) => d.category === S.intelCat);
  const files = r.largest_files.filter((f) => f.category === S.intelCat);
  return html`
    ${pageHead({ eyebrow: 'Storage intelligence', title: c ? c.label : 'Category', sub: c ? `${fmt.bytes(c.allocated_bytes)} on disk · ${fmt.count(c.file_count, 'file')}` : 'No data in this category.',
      actions: html`<button class="btn btn--ghost" data-action="go" data-route="intel">${raw(icon('arrowLeft', 'icon icon--sm'))} All categories</button>` })}
    ${c ? html`<section class="card card--pad">${fourWay({ safe_bytes: c.safe_bytes, review_bytes: c.review_bytes, protected_bytes: c.protected_bytes, unclassified_bytes: c.unclassified_bytes })}</section>` : ''}
    <section class="card"><div class="card-head card-head--pad"><h3>Largest folders</h3><span class="subtle">${dirs.length ? `${dirs.length} measured` : 'none recorded — files may be spread across many small folders'}</span></div>
      <div class="list">${dirs.slice(0, 60).map((d) => dirRow(S, d))}</div></section>
    <section class="card"><div class="card-head card-head--pad"><h3>Largest files</h3><span class="subtle">${files.length}</span></div>
      <div class="list">${files.slice(0, 60).map((f) => fileRow(S, f))}</div></section>`;
}

// ─── Folder drill-down (stat-only listing) ────────────────────────
export function folder(S) {
  const slot = S.data.folder;
  const f = S.folderOpts;
  const head = (l) => pageHead({
    eyebrow: 'Folder',
    title: l ? (l.path.split('/').pop() || l.path) : 'Folder',
    sub: l ? html`<span class="mono">${sp(S, l.path, 90)}</span>` : '',
    actions: html`
      <button class="btn btn--ghost" data-action="folder-up" ${l?.parent ? '' : raw('disabled')}>${raw(icon('arrowLeft', 'icon icon--sm'))} Up</button>
      ${l ? revealBtn(l.path, 'folder') : ''}`,
  });
  if (!slot || slot.status === 'loading') return html`${head(null)}<div class="card card--pad state-card"><div class="spinner"></div><div>Reading folder…</div></div>`;
  if (slot.status === 'error') return html`${head(null)}<div class="card card--pad state-card state-card--error">${raw(icon('alert', 'icon icon--lg'))}<div>${String(slot.error)}</div></div>`;
  const l = slot.data;
  if (l.content_private) return html`${head(l)}<div class="note">${raw(icon('lock', 'icon icon--sm'))}<div><b>Private — not listed.</b> This folder holds mail, messages, chats, keychains or credentials. Mac Cleaner measures it but never lists or reads what's inside.</div></div>`;
  if (l.permission_denied) return html`${head(l)}<div class="note note--warn">${raw(icon('lock', 'icon icon--sm'))}<div><b>No permission.</b> macOS doesn't let Mac Cleaner list this folder. <button class="link" data-action="go" data-route="permissions">About permissions</button></div></div>`;
  let entries = l.entries;
  if (!f.hidden) entries = entries.filter((e) => !e.hidden);
  if (f.type !== 'all') entries = entries.filter((e) => (f.type === 'folders' ? e.is_dir : !e.is_dir));
  if (f.sort === 'name') entries = [...entries].sort((a, b) => a.name.localeCompare(b.name));
  if (f.sort === 'date') entries = [...entries].sort((a, b) => (b.modified || 0) - (a.modified || 0));
  const hiddenCount = l.entries.filter((e) => e.hidden).length;
  return html`
    ${head(l)}
    <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>${safetyBadge(l.safety)} ${l.explanation}</div></div>
    <section class="card card--pad toolbar">
      <div class="seg" role="group" aria-label="Sort">${[['size', 'Size'], ['name', 'Name'], ['date', 'Date']].map(([v, lab]) => html`<button class="seg__btn" aria-pressed="${f.sort === v}" data-action="folder-sort" data-v="${v}">${lab}</button>`)}</div>
      <div class="seg" role="group" aria-label="Type">${[['all', 'All'], ['folders', 'Folders'], ['files', 'Files']].map(([v, lab]) => html`<button class="seg__btn" aria-pressed="${f.type === v}" data-action="folder-type" data-v="${v}">${lab}</button>`)}</div>
      <label class="toggle-label"><input type="checkbox" class="switch" data-action="folder-hidden" ${f.hidden ? raw('checked') : ''}> Show hidden (${hiddenCount})</label>
    </section>
    <section class="card">
      <div class="list">
        ${entries.length ? '' : html`<div class="row subtle">Empty${!f.hidden && hiddenCount ? ' (hidden items not shown)' : ''}.</div>`}
        ${entries.map((e) => html`
          <div class="row item item--map ${e.hidden ? 'is-hidden' : ''}">
            <span class="item__icon">${raw(icon(e.is_dir ? 'folder' : e.is_symlink ? 'external' : 'file', 'icon icon--sm'))}</span>
            <div class="item__main">
              <div class="item__name">${e.name}${e.hidden ? html` <span class="badge badge--plain">hidden</span>` : ''}${e.owner_app ? html` <span class="badge badge--plain">${e.owner_app}</span>` : ''}</div>
              <div class="item__why subtle">${e.kind}${e.file_count != null && e.is_dir ? ` · ${fmt.count(e.file_count, 'file')}` : ''}${e.modified ? ` · modified ${fmt.ago(e.modified * 1000)}` : ''}</div>
            </div>
            ${safetyBadge(e.safety)}
            <span class="item__size num">${e.allocated_bytes != null ? fmt.bytes(e.allocated_bytes) : html`<span class="subtle" title="Not measured by the last storage scan">—</span>`}</span>
            ${e.is_dir && !e.is_symlink ? html`<button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${e.path}" aria-label="Open ${e.name}">${raw(icon('chevronRight', 'icon icon--sm'))}</button>` : revealBtn(e.path, e.name)}
          </div>`)}
      </div>
      ${l.truncated ? html`<div class="row subtle">Showing the first ${l.entries.length.toLocaleString()} entries.</div>` : ''}
    </section>`;
}

// ─── System Data ──────────────────────────────────────────────────
export function systemData(S) {
  const r = ready(S);
  if (!r) return needIntel(S, 'System Data', 'System Data explorer');
  const measured = r.system_data.filter((e) => e.allocated_bytes > 0).reduce((a, e) => a + e.allocated_bytes, 0);
  return html`
    ${pageHead({ eyebrow: 'System Data explorer', title: 'What “System Data” is made of',
      sub: 'macOS lumps caches, app data, logs, backups and more into “System Data”. Here is each part, measured where macOS allows it. Locations overlap (e.g. diagnostic reports sit inside logs), so they are not added up.' })}
    <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>System Data is how macOS <i>accounts</i> for storage, not one folder. Mac Cleaner never claims that everything under Library is System Data, and it never deletes snapshots or system files.</div></div>
    <section class="card">
      <div class="list">
        ${r.system_data.map((e) => html`
          <div class="row item item--map">
            <span class="item__icon">${raw(icon('settings', 'icon icon--sm'))}</span>
            <div class="item__main">
              <div class="item__name">${e.label} ${statusBadge(e.status)}${e.fda_may_help ? html` <span class="badge badge--review badge--plain">Full Disk Access would help</span>` : ''}</div>
              <div class="item__path mono" title="${e.path}">${sp(S, e.path)} · ${e.component}</div>
              <div class="item__why subtle">${e.explanation}</div>
              <div class="item__why subtle"><b>Cleanup:</b> ${e.cleanup}</div>
            </div>
            ${safetyBadge(e.safety)}
            <span class="item__size num">${['fully-inspected', 'partially-inspected'].includes(e.status) ? fmt.bytes(e.allocated_bytes) : html`<span class="subtle">—</span>`}</span>
            ${['fully-inspected', 'partially-inspected'].includes(e.status) ? html`<button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${e.path}" aria-label="Open ${e.label}">${raw(icon('chevronRight', 'icon icon--sm'))}</button>` : html`<span></span>`}
          </div>`)}
      </div>
    </section>
    <p class="subtle">Largest single entry measured: ${fmt.bytes(Math.max(0, ...r.system_data.map((e) => e.allocated_bytes)))}. Entries marked “Not measurable” are never shown as zero.${measured ? '' : ''}</p>`;
}

// ─── Hidden files ─────────────────────────────────────────────────
export function hidden(S) {
  const r = ready(S);
  if (!r) return needIntel(S, 'Hidden files', 'Hidden files explorer');
  const q = (S.hiddenFilter || 'all');
  let items = r.hidden;
  if (q !== 'all') items = items.filter((h) => h.safety === q);
  return html`
    ${pageHead({ eyebrow: 'Hidden files explorer', title: 'Hidden files and folders',
      sub: `Finder hides these by default. ${r.counters.hidden_items.toLocaleString()} top-level hidden items use ${fmt.bytes(r.counters.hidden_bytes)}. Hidden doesn't mean unneeded — or essential: each one is classified on evidence.` })}
    <section class="card card--pad toolbar">
      <div class="seg" role="group" aria-label="Filter">${[['all', 'All'], ['safe', 'Safe'], ['review', 'Review'], ['protected', 'Protected'], ['unclassified', 'Unclassified']].map(([v, l]) => html`<button class="seg__btn" aria-pressed="${q === v}" data-action="hidden-filter" data-v="${v}">${l}</button>`)}</div>
      <span class="subtle">${items.length.toLocaleString()} shown (largest ${r.hidden.length.toLocaleString()} kept)</span>
    </section>
    <section class="card">
      <div class="list">
        ${items.slice(0, 400).map((h) => html`
          <div class="row item item--map">
            <span class="item__icon">${raw(icon(h.is_dir ? 'folder' : 'file', 'icon icon--sm'))}</span>
            <div class="item__main">
              <div class="item__name">${h.name}${h.owner_app ? html` <span class="badge badge--plain">${h.owner_app}</span>` : ''}</div>
              <div class="item__path mono" title="${h.path}">${sp(S, h.path)}</div>
              <div class="item__why subtle">${h.reason_hidden} ${h.explanation}${h.is_dir ? ` · ${fmt.count(h.file_count, 'file')}` : ''}${h.modified ? ` · modified ${fmt.ago(h.modified * 1000)}` : ''}</div>
            </div>
            ${safetyBadge(h.safety)}
            <span class="item__size num">${fmt.bytes(h.allocated_bytes)}</span>
            ${h.is_dir ? html`<button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${h.path}" aria-label="Open ${h.name}">${raw(icon('chevronRight', 'icon icon--sm'))}</button>` : revealBtn(h.path, h.name)}
          </div>`)}
      </div>
    </section>`;
}

// ─── Drives ───────────────────────────────────────────────────────
export function drives(S) {
  const slot = S.data.volumes;
  const vols = slot?.data || [];
  return html`
    ${pageHead({ eyebrow: 'Drives', title: 'Disks and volumes', sub: 'Every mounted volume, as macOS reports it. Map one to see what is on it.',
      actions: html`<button class="btn btn--secondary" data-action="reload" data-key="volumes">${raw(icon('refresh', 'icon icon--sm'))} Refresh</button>` })}
    ${slot?.status === 'loading' ? html`<div class="card card--pad state-card"><div class="spinner"></div><div>Reading volumes…</div></div>` : ''}
    ${slot?.status === 'ready' && !vols.length ? html`<div class="card empty"><div class="empty__title">No volumes reported</div></div>` : ''}
    <div class="vol-grid">
      ${vols.map((v) => html`
        <section class="card card--pad vol">
          <div class="vol__head">${raw(icon(v.is_external ? 'drive' : 'monitor'))}<div><h3>${v.name}</h3><div class="subtle mono">${v.mount_point} · ${v.filesystem}${v.is_read_only ? ' · read-only' : ''}${v.is_network ? ' · network' : ''}</div></div></div>
          <div class="meter"><span class="meter__fill" data-css="width:${fmt.pct(v.total_bytes - v.available_bytes, v.total_bytes).toFixed(1)}%"></span></div>
          <div class="subtle">${fmt.bytes(v.available_bytes)} available of ${fmt.bytes(v.total_bytes)}${v.is_root || v.is_data_volume ? ' · shares space with the other startup volumes' : ''}</div>
          <div class="vol__actions">
            ${v.is_network ? html`<span class="subtle">Network shares aren't walked.</span>` : html`<button class="btn btn--secondary btn--sm" data-action="intel-volume" data-path="${v.mount_point}">${raw(icon('scan', 'icon icon--sm'))} Map this volume</button>`}
          </div>
        </section>`)}
    </div>
    <p class="subtle">APFS volumes on one disk share the same free space, so “available” is the same for them. Sizes are what macOS reports for each volume; snapshots and purgeable space are included in those numbers.</p>`;
}

// ─── App storage & leftovers ──────────────────────────────────────
const CONF = { high: ['safe', 'High'], medium: ['review', 'Medium'], low: ['protected', 'Low'] };
const confBadge = (c) => { const [b, l] = CONF[c] || ['protected', c]; return html`<span class="badge badge--${b} badge--plain">${l} confidence</span>`; };

export function appStorage(S) {
  const r = ready(S);
  if (!r) return needIntel(S, 'App storage', 'Application intelligence');
  const tab = S.appTab || 'apps';
  const tabs = html`<div class="seg" role="tablist">${[['apps', `Installed apps (${r.apps.length})`], ['shared', `Shared (${r.shared_app_data.length})`], ['left', `Unattributed & leftovers (${r.unattributed.length})`]].map(([v, l]) => html`<button class="seg__btn" aria-pressed="${tab === v}" data-action="app-tab" data-v="${v}">${l}</button>`)}</div>`;
  const head = pageHead({ eyebrow: 'Application intelligence', title: 'Which apps use your space', sub: 'Apps are found from their bundles (no fixed list). Data folders are linked to apps by bundle identifier, name or vendor — with a confidence level — and never split between apps by guesswork.' });
  if (tab === 'shared') {
    return html`${head}<section class="card card--pad toolbar">${tabs}</section>
      <section class="card"><div class="list">${r.shared_app_data.map((s) => html`
        <div class="row item item--map"><span class="item__icon">${raw(icon('apps', 'icon icon--sm'))}</span>
          <div class="item__main"><div class="item__name">${s.vendor}</div><div class="item__why subtle">Shared by ${s.apps.join(', ')}</div>
          <div class="item__path mono">${s.locations.map((l) => sp(S, l.path, 60)).join(' · ')}</div></div>
          <span></span><span class="item__size num">${fmt.bytes(s.allocated_bytes)}</span><span></span></div>`)}
        ${r.shared_app_data.length ? '' : html`<div class="row subtle">No shared vendor folders.</div>`}</div></section>`;
  }
  if (tab === 'left') {
    return html`${head}<section class="card card--pad toolbar">${tabs}</section>
      <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>Low confidence means no installed app matches. Some of these belong to apps you removed; others to tools Mac Cleaner can't identify. A <b>Full system</b> Smart Scan offers old, unused leftovers for review — never automatically.</div></div>
      <section class="card"><div class="list">${r.unattributed.slice(0, 300).map((l) => html`
        <div class="row item item--map"><span class="item__icon">${raw(icon('folder', 'icon icon--sm'))}</span>
          <div class="item__main"><div class="item__name">${l.path.split('/').pop()} <span class="badge badge--plain">${l.kind}</span></div>
          <div class="item__path mono" title="${l.path}">${sp(S, l.path)}</div><div class="item__why subtle">${l.reason}${l.modified ? ` · last changed ${fmt.ago(l.modified * 1000)}` : ''}</div></div>
          ${confBadge(l.confidence)}<span class="item__size num">${fmt.bytes(l.allocated_bytes)}</span>
          <button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${l.path}" aria-label="Open">${raw(icon('chevronRight', 'icon icon--sm'))}</button></div>`)}</div></section>`;
  }
  const apps = r.apps.filter((a) => a.total_bytes > 0 || a.locations.length);
  return html`${head}<section class="card card--pad toolbar">${tabs}</section>
    <section class="card"><div class="list">${apps.slice(0, 400).map((a) => html`
      <details class="row app-fp">
        <summary class="app-fp__sum">
          <span class="item__icon">${raw(icon('apps', 'icon icon--sm'))}</span>
          <span class="item__main"><span class="item__name">${a.name}${a.is_running ? html` <span class="badge badge--review badge--plain">running</span>` : ''}</span>
            <span class="subtle">${a.bundle_id || 'no bundle id'}${a.version ? ` · v${a.version}` : ''}</span></span>
          <span class="app-fp__split subtle">app ${fmt.bytes(a.bundle_bytes)} · data ${fmt.bytes(a.support_bytes + a.container_bytes)} · caches ${fmt.bytes(a.cache_bytes)} · logs ${fmt.bytes(a.log_bytes)}</span>
          <span class="item__size num">${fmt.bytes(a.total_bytes)}</span>
        </summary>
        <div class="list">
          ${a.install_path ? html`<div class="row subtle mono">${sp(S, a.install_path, 90)}</div>` : ''}
          ${a.locations.map((l) => html`<div class="row item item--map"><span class="item__icon">${raw(icon('folder', 'icon icon--sm'))}</span>
            <div class="item__main"><div class="item__name">${l.kind}</div><div class="item__path mono" title="${l.path}">${sp(S, l.path)}</div><div class="item__why subtle">${l.reason}</div></div>
            ${confBadge(l.confidence)}<span class="item__size num">${fmt.bytes(l.allocated_bytes)}</span>
            <button class="btn btn--ghost btn--icon btn--sm" data-action="folder-open" data-path="${l.path}" aria-label="Open">${raw(icon('chevronRight', 'icon icon--sm'))}</button></div>`)}
          ${a.locations.length ? '' : html`<div class="row subtle">No data folders found in your Library for this app.</div>`}
        </div>
      </details>`)}</div></section>
    <p class="subtle">App sizes count the app bundle only when it was inside the mapped area. Apple's built-in apps live on the sealed system volume and show 0 for the bundle.</p>`;
}

// ─── Cleanup Center (four buckets) ────────────────────────────────
export function cleanupCenter(S) {
  const r = S.report;
  const intelR = ready(S);
  const head = pageHead({ eyebrow: 'Cleanup Center', title: 'Everything MacBot found, by safety',
    sub: 'Safe items are verified regenerable. Review items need your eyes. Protected items are never removed. Unclassified data is shown so nothing is hidden from you — it is never selectable.' });
  if (!r) {
    return html`${head}<div class="card empty"><div class="empty__title">No scan in memory</div><p class="subtle">Run a Smart Scan to get cleanup candidates. Full system finds the most.</p><button class="btn btn--primary" data-action="go" data-route="scan">Start a Smart Scan</button></div>`;
  }
  const bucket = (risk) => r.items.filter((i) => i.risk === risk).sort((a, b) => onDisk(b) - onDisk(a));
  const safe = bucket('safe-to-clean'), review = bucket('review'), prot = bucket('protected');
  const uncl = intelR ? intelR.largest_dirs.filter((d) => d.safety === 'unclassified').slice(0, 40) : [];
  const total = (a) => a.reduce((s, i) => s + onDisk(i), 0);
  const sel = r.items.filter((i) => S.selection.has(i.id));
  const tab = S.ccTab || 'safe';
  const list = { safe, review, protected: prot }[tab] || [];
  const tabs = [
    ['safe', 'Safe', total(safe), safe.length],
    ['review', 'Review', total(review), review.length],
    ['protected', 'Protected', total(prot), prot.length],
    ['unclassified', 'Unclassified', uncl.reduce((s, d) => s + d.allocated_bytes, 0), uncl.length],
  ];
  return html`
    ${head}
    <div class="bucket-grid">
      ${tabs.map(([id, label, bytes, n]) => html`
        <button class="card card--pad card--interactive bucket ${tab === id ? 'card--selected' : ''}" data-action="cc-tab" data-v="${id}">
          <span class="badge badge--${SAFETY[id === 'safe' ? 'safe' : id].badge}">${label}</span>
          <b class="num">${fmt.bytes(bytes)}</b><span class="subtle">${fmt.count(n, 'item')}</span>
        </button>`)}
    </div>
    <section class="card card--pad toolbar">
      <button class="btn btn--secondary btn--sm" data-action="select-safe" ${safe.length ? '' : raw('disabled')}>Select all Safe</button>
      <button class="btn btn--ghost btn--sm" data-action="clear-selection" ${sel.length ? '' : raw('disabled')}>Clear</button>
      <span class="grow"></span>
      <span class="subtle">${fmt.count(sel.length, 'item')} selected · ${fmt.bytes(total(sel))}</span>
      <button class="btn btn--primary btn--sm" data-action="go" data-route="review" ${sel.length ? '' : raw('disabled')}>Review selection</button>
    </section>
    ${tab === 'unclassified' ? html`
      <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>${intelR ? 'Folders whose owner or purpose Mac Cleaner could not establish. Look inside before doing anything yourself in Finder.' : 'Unclassified data comes from a storage map. Run a Full system Smart Scan or Storage intelligence to see it.'}</div></div>
      <section class="card"><div class="list">${uncl.map((d) => dirRow(S, d))}</div></section>` : html`
      <section class="card"><div class="list">
        ${list.length ? '' : html`<div class="row subtle">Nothing in this bucket.</div>`}
        ${list.slice(0, 500).map((i) => ccRow(S, i))}
      </div></section>`}`;
}

function ccRow(S, i) {
  const selectable = canSelect(i);
  const checked = S.selection.has(i.id);
  const running = i.requires_app_closed ? S.appsRunning[i.requires_app_closed] : null;
  return html`
    <details data-key="cc-${i.id}" class="row cc-item ${checked ? 'is-selected' : ''}">
      <summary class="cc-item__sum">
        ${selectable ? html`<input type="checkbox" class="check" data-action="toggle-item" data-id="${i.id}" ${checked ? raw('checked') : ''} aria-label="Select ${i.display_name}">` : html`<span class="item__lock">${raw(icon('lock', 'icon icon--sm'))}</span>`}
        <span class="item__main"><span class="item__name">${i.display_name}</span><span class="item__path mono" title="${i.path}">${sp(S, i.path)}</span></span>
        <span class="badge badge--${(fmt.RISK[i.risk] || {}).badge || 'protected'}">${(fmt.RISK[i.risk] || {}).label || i.risk}</span>
        <span class="item__size num">${fmt.bytes(onDisk(i))}</span>
      </summary>
      <dl class="cc-why">
        <dt>What it is</dt><dd>${i.explanation || '—'}</dd>
        <dt>Where</dt><dd class="mono">${i.path}</dd>
        <dt>Category</dt><dd>${(fmt.CATEGORY[i.category] || {}).label || i.category}</dd>
        <dt>Why this class</dt><dd>${{ 'safe-to-clean': 'Verified regenerable data with a known, low-risk cleanup.', review: 'Possibly unneeded, but it may matter to you — check it first.', protected: 'Personal, sensitive or essential — never removed by Mac Cleaner.' }[i.risk]}</dd>
        <dt>If removed</dt><dd>${i.recovery || 'Moved to the Trash; restore it from there.'}</dd>
        <dt>Regenerates</dt><dd>${i.risk === 'safe-to-clean' ? 'Yes — the app or tool rebuilds it.' : 'Not guaranteed.'}</dd>
        ${selectable ? '' : html`<dt>Can’t be selected</dt><dd>${i.skip_reason || 'Protected'}</dd>`}
        <dt>Found by</dt><dd>${[i.scanner, ...(i.also_found_by || [])].filter(Boolean).join(', ') || '—'}</dd>
        <dt>Changed</dt><dd>${fmt.agoSecs(i.modified) || 'Unknown'}</dd>
        <dt>App must be closed</dt><dd>${i.requires_app_closed ? `${i.requires_app_closed}${running === true ? ' — running now, quit it first' : running === false ? ' — not running' : ''}` : 'No'}</dd>
      </dl>
    </details>`;
}

// ─── Permission & coverage: per-location status (discovery engine) ─
export function locationCoverage(S) {
  const r = ready(S);
  if (!r) return '';
  const fdaHelps = r.locations.some((l) => l.fda_may_help) || r.denied.some((l) => l.fda_may_help);
  const counts = {};
  for (const l of r.locations) counts[l.status] = (counts[l.status] || 0) + 1;
  const recheck = S.recheck || {};
  const row = (l) => {
    const rc = recheck[l.path];
    return html`
      <div class="row item item--map">
        <span class="item__icon">${raw(icon(l.status === 'fully-inspected' ? 'check' : l.status === 'permission-denied' ? 'lock' : 'info', 'icon icon--sm'))}</span>
        <div class="item__main">
          <div class="item__name">${l.label} ${statusBadge(l.status)}${l.fda_may_help ? html` <span class="badge badge--review badge--plain">Full Disk Access would help</span>` : ''}</div>
          <div class="item__path mono" title="${l.path}">${sp(S, l.path)}</div>
          ${l.reason ? html`<div class="item__why subtle">${l.reason}</div>` : ''}
          ${l.dirs_denied ? html`<div class="item__why subtle">${l.dirs_denied.toLocaleString()} folder${l.dirs_denied === 1 ? '' : 's'} inside could not be read.</div>` : ''}
          ${rc ? html`<div class="item__why ${rc.ok ? '' : 'subtle'}">Re-check: ${rc.text}</div>` : ''}
        </div>
        <span></span>
        <span class="item__size num">${['fully-inspected', 'partially-inspected', 'cancelled'].includes(l.status) ? fmt.bytes(l.allocated_bytes) : html`<span class="subtle" title="Not measured — never counted as zero">—</span>`}</span>
        ${['permission-denied', 'partially-inspected', 'scan-failed'].includes(l.status) ? html`<button class="btn btn--ghost btn--sm" data-action="recheck" data-path="${l.path}">Re-check</button>` : html`<span></span>`}
      </div>`;
  };
  return html`
    <section class="card card--pad">
      <div class="card-head"><h3>Storage map coverage</h3><span class="subtle">${r.coverage_complete ? 'complete' : 'incomplete'} · ${fmt.ago(Date.parse(r.generated_at))}</span></div>
      <div class="legend-row">${Object.entries(counts).map(([k, n]) => html`<span>${statusBadge(k)} <b class="num">${n}</b></span>`)}</div>
      ${fdaHelps ? html`<div class="note note--warn">${raw(icon('key', 'icon icon--sm'))}<div>macOS privacy protection (TCC) blocked some folders. Giving Mac Cleaner <b>Full Disk Access</b> in System Settings → Privacy &amp; Security lets it measure them. It's optional: Mac Cleaner never works around the block. <button class="link" data-action="open-permission" data-id="full-disk-access">Open the setting</button></div></div>` : ''}
    </section>
    <section class="card"><div class="card-head card-head--pad"><h3>Locations</h3><span class="subtle">${r.locations.length}</span></div>
      <div class="list">${r.locations.map(row)}</div></section>
    ${r.denied.length ? html`<section class="card"><div class="card-head card-head--pad"><h3>Folders macOS kept private</h3><span class="subtle">${r.denied.length.toLocaleString()}${r.denied_truncated ? '+' : ''}</span></div>
      <div class="list">${r.denied.slice(0, 300).map(row)}</div></section>` : ''}`;
}
