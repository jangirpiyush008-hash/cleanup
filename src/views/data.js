// Data screens: each shows one backend report as-is. Read-only — items
// here can be revealed in Finder; cleanup happens only through Smart Scan
// (which applies the safety tiers and the fingerprint re-check).
import { html, raw } from '../lib/html.js';
import { icon } from '../brand/icons.js';
import * as fmt from '../lib/fmt.js';
import { pageHead, loadState } from './shell.js';
import { itemRow } from './scan.js';

const CLASS_BADGE = { protected: ['protected', 'Protected'], review: ['review', 'Review'], safe: ['safe', 'Safe'] };
const classBadge = (c) => { const [b, l] = CLASS_BADGE[c] || ['protected', c]; return html`<span class="badge badge--${b}">${l}</span>`; };
const home = (S) => S.meta?.home || '';
const revealBtn = (path, label = '') => html`<button class="btn btn--ghost btn--icon btn--sm" data-action="reveal" data-path="${path}" title="Show in Finder" aria-label="Show ${label} in Finder">${raw(icon('external', 'icon icon--sm'))}</button>`;
const reloadBtn = (key, label = 'Refresh') => html`<button class="btn btn--secondary" data-action="reload" data-key="${key}">${raw(icon('refresh', 'icon icon--sm'))} ${label}</button>`;

function threeWay(t, hint) {
  const total = (t.protected_bytes || 0) + (t.review_bytes || 0) + (t.safe_bytes || 0);
  const seg = (v, cls, label) => (v > 0 ? html`<span class="stack__seg stack__seg--${cls}" data-css="width:${fmt.pct(v, total).toFixed(2)}%" title="${label}: ${fmt.bytes(v)}"></span>` : '');
  return html`
    <div class="card card--pad three-way">
      <div class="three-way__total"><span class="num">${fmt.bytes(total)}</span><span class="subtle">${hint}</span></div>
      <div class="stack" role="img" aria-label="Protected ${fmt.bytes(t.protected_bytes)}, review ${fmt.bytes(t.review_bytes)}, safe ${fmt.bytes(t.safe_bytes)}">
        ${seg(t.protected_bytes, 'protected', 'Protected')}${seg(t.review_bytes, 'review', 'Review')}${seg(t.safe_bytes, 'safe', 'Safe')}
      </div>
      <div class="legend-row">
        <span><i class="key key--protected"></i>Protected <b class="num">${fmt.bytes(t.protected_bytes)}</b></span>
        <span><i class="key key--review"></i>Review <b class="num">${fmt.bytes(t.review_bytes)}</b></span>
        <span><i class="key key--safe"></i>Safe <b class="num">${fmt.bytes(t.safe_bytes)}</b></span>
      </div>
    </div>`;
}

function skippedNote(skipped) {
  if (!skipped?.length) return '';
  return html`<div class="note note--warn">${raw(icon('lock', 'icon icon--sm'))}<div><b>${fmt.count(skipped.length, 'location')} couldn’t be read</b> without more permission. They’re left out of these totals, not counted as empty. <button class="link" data-action="go" data-route="permissions">Permissions</button></div></div>`;
}

function dataItems(S, items) {
  return html`<div class="list">
    ${items.sort((a, b) => b.size_bytes - a.size_bytes).map((i) => html`
      <div class="row item">
        <div class="item__main">
          <div class="item__name">${i.label}${i.contains_session ? html` <span class="badge badge--review badge--plain">signs you out</span>` : ''}</div>
          <div class="item__path mono" title="${i.path}">${fmt.shortPath(i.path, home(S), 72)}</div>
          <div class="item__why subtle">${i.reason}</div>
        </div>
        ${classBadge(i.class)}
        <span class="item__size num">${fmt.bytes(i.size_bytes)}</span>
        ${revealBtn(i.path, i.label)}
      </div>`)}
  </div>`;
}

// ─── Storage map ──────────────────────────────────────────────────
function squarify(items, x, y, w, h) {
  // Squarified treemap (Bruls et al.). items: [{value, ...}] sorted desc.
  const out = [];
  const total = items.reduce((a, i) => a + i.value, 0);
  if (!total || w <= 0 || h <= 0) return out;
  const scale = (w * h) / total;
  let rest = items.map((i) => ({ ...i, area: i.value * scale }));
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
  function worst(row, s) {
    const sum = row.reduce((a, r) => a + r.area, 0);
    const mx = Math.max(...row.map((r) => r.area)), mn = Math.min(...row.map((r) => r.area));
    return Math.max((s * s * mx) / (sum * sum), (sum * sum) / (s * s * mn));
  }
}

const KIND_ICON = { directory: 'folder', file: 'file', package: 'apps', 'mount-point': 'drive', aggregate: 'layers', other: 'file' };

export function storage(S) {
  const slot = S.data.storage;
  const r = slot?.data;
  const head = pageHead({
    eyebrow: 'Storage map',
    title: r ? (r.tree.name || r.root) : 'Where your space goes',
    sub: r ? html`<span class="mono">${placeLabel(r.root, S)}</span>` : 'Folder sizes, measured on disk. Click a folder to look inside.',
    actions: html`
      <button class="btn btn--ghost" data-action="storage-up" ${r ? '' : raw('disabled')}>${raw(icon('arrowLeft', 'icon icon--sm'))} Up</button>
      <button class="btn btn--ghost" data-action="storage-home">Home</button>
      <button class="btn btn--secondary" data-action="storage-pick">${raw(icon('folder', 'icon icon--sm'))} Choose…</button>`,
  });
  const st = loadState(slot, { what: 'folder sizes' });
  if (st) return html`${head}${st}`;
  const kids = r.tree.children.filter((c) => c.allocated_bytes > 0).sort((a, b) => b.allocated_bytes - a.allocated_bytes);
  const W = 1000, H = 560;
  const tiles = squarify(kids.map((c) => ({ value: c.allocated_bytes, node: c })), 0, 0, W, H);
  const total = r.tree.allocated_bytes || 1;
  return html`
    ${head}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">On disk</span><b class="num">${fmt.bytes(r.totals.allocated_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Files</span><b class="num">${r.totals.file_count.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Folders</span><b class="num">${r.totals.dir_count.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Unreadable folders</span><b class="num">${r.totals.dirs_skipped_permission.toLocaleString()}</b></div>
    </div>
    ${r.cancelled ? html`<div class="note note--warn">${raw(icon('info', 'icon icon--sm'))}<div>This map was stopped early; sizes may be low.</div></div>` : ''}
    <section class="card treemap-card">
      <div class="treemap" role="list" aria-label="Largest items in this folder">
        ${tiles.map((t) => {
          const n = t.node;
          const big = t.w > 90 && t.h > 44;
          const drill = n.kind === 'directory';
          return html`
            <button class="tm ${drill ? 'tm--dir' : ''} tm--${n.kind}" role="listitem"
              data-css="left:${(t.x / W * 100).toFixed(3)}%;top:${(t.y / H * 100).toFixed(3)}%;width:${(t.w / W * 100).toFixed(3)}%;height:${(t.h / H * 100).toFixed(3)}%;--share:${(n.allocated_bytes / total).toFixed(3)}"
              data-action="${drill ? 'storage-open' : 'reveal'}" data-path="${n.path}"
              title="${n.name} — ${fmt.bytes(n.allocated_bytes)}${n.incomplete ? ' (partial)' : ''}">
              ${big ? html`<span class="tm__name">${raw(icon(KIND_ICON[n.kind] || 'file', 'icon icon--sm'))}${n.name}</span><span class="tm__size num">${fmt.bytes(n.allocated_bytes)}</span>` : ''}
            </button>`;
        })}
      </div>
    </section>
    <section class="card">
      <div class="card-head card-head--pad"><h3>Contents</h3><span class="subtle">${r.tree.children_omitted ? 'largest items shown, smaller ones grouped' : 'all items'}</span></div>
      <div class="list">
        ${kids.map((n) => html`
          <div class="row storage-row">
            <span class="storage-row__icon">${raw(icon(KIND_ICON[n.kind] || 'file', 'icon icon--sm'))}</span>
            <div class="item__main"><div class="item__name">${n.name}${n.permission_denied ? html` <span class="badge badge--review badge--plain">no permission</span>` : ''}${n.kind === 'mount-point' ? html` <span class="badge badge--plain">other volume</span>` : ''}</div>
              <div class="subtle">${n.kind === 'file' ? '' : `${n.file_count.toLocaleString()} files`}</div></div>
            <span class="bar__track storage-row__bar"><span class="bar__fill" data-css="width:${Math.max(1, fmt.pct(n.allocated_bytes, total)).toFixed(1)}%"></span></span>
            <span class="item__size num">${fmt.bytes(n.allocated_bytes)}</span>
            ${n.kind === 'directory' ? html`<button class="btn btn--ghost btn--icon btn--sm" data-action="storage-open" data-path="${n.path}" aria-label="Open ${n.name}">${raw(icon('chevronRight', 'icon icon--sm'))}</button>` : revealBtn(n.path, n.name)}
          </div>`)}
      </div>
    </section>`;
}

function placeLabel(p, S) {
  const s = fmt.shortPath(p, home(S), 70);
  return s === '~' ? 'Home folder (~)' : (s || '—');
}

// ─── Large files ──────────────────────────────────────────────────
export function large(S) {
  const slot = S.data.large;
  const root = S.largeRoot || home(S);
  const th = S.scanOpts.threshold || 500 * 1024 ** 2;
  const head = pageHead({ eyebrow: 'Large files', title: 'Find large files', sub: 'Lists every file over the size you choose. Large files are personal by default: review them here and remove them yourself in Finder.' });
  const controls = html`
    <section class="card card--pad large-controls">
      <div class="root-pick">
        <div><div class="field__label">Folder</div><div class="root-pick__path mono">${placeLabel(root, S)}</div></div>
        <button class="btn btn--secondary" data-action="large-pick">${raw(icon('folder', 'icon icon--sm'))} Choose…</button>
      </div>
      <div class="threshold">
        <div class="field__label">At least</div>
        <div class="seg" role="group" aria-label="Minimum size">
          ${(S.presets || []).map((p) => html`<button class="seg__btn" aria-pressed="${th === p.bytes}" data-action="large-threshold" data-bytes="${p.bytes}">${p.label}</button>`)}
        </div>
      </div>
      <div class="large-go">
        <button class="btn btn--primary" data-action="large-run" ${slot?.status === 'loading' || S.scanning ? raw('disabled') : ''}>${raw(icon('search', 'icon icon--sm'))} Find large files</button>
        ${S.report ? html`<span class="subtle">This replaces the Smart Scan results currently in memory.</span>` : ''}
      </div>
    </section>`;
  if (!slot) return html`${head}${controls}`;
  const st = loadState(slot, { what: 'file sizes' });
  if (st) return html`${head}${controls}${st}`;
  const items = slot.data.items.filter((i) => i.category === 'large-file').sort((a, b) => b.size - a.size);
  const total = items.reduce((a, i) => a + i.size, 0);
  return html`
    ${head}${controls}
    <section class="card">
      <div class="card-head card-head--pad"><h3>${fmt.count(items.length, 'file')} · ${fmt.bytes(total)}</h3><span class="subtle">${fmt.duration(slot.data.coverage?.elapsed_ms)} · ${(slot.data.coverage?.paths_inspected || 0).toLocaleString()} paths read</span></div>
      ${items.length ? html`<div class="list">${items.map((i) => itemRow(S, i, false))}</div>` : html`<div class="empty"><div class="empty__title">No files over ${fmt.bytes(th)}</div><div>Try a smaller size or another folder.</div></div>`}
    </section>
    ${slot.data.errors?.length ? html`<div class="note">${raw(icon('info', 'icon icon--sm'))}<div>${fmt.count(slot.data.errors.length, 'location')} couldn’t be read and were skipped.</div></div>` : ''}`;
}

// ─── Duplicates ───────────────────────────────────────────────────
export function duplicates(S) {
  const tab = S.dupTab;
  const head = pageHead({
    eyebrow: 'Duplicates', title: tab === 'exact' ? 'Identical files' : 'Similar photos',
    sub: html`${tab === 'exact' ? 'Matched by size, then content hash, then byte-for-byte comparison. MacBot suggests which copy to keep; you decide.' : 'Visually similar images (resized, re-saved or lightly edited). Suggestions only — similar is not identical.'}
      <span class="where">Looking in <b>${S.dupRoot ? html`<span class="mono">${placeLabel(S.dupRoot, S)}</span>` : 'Downloads, Desktop, Documents, Pictures, Movies and Music'}</b></span>`,
    actions: html`<div class="seg" role="tablist">
      <button class="seg__btn" role="tab" aria-selected="${tab === 'exact'}" data-action="dup-tab" data-tab="exact">Identical</button>
      <button class="seg__btn" role="tab" aria-selected="${tab === 'similar'}" data-action="dup-tab" data-tab="similar">Similar photos</button>
    </div>
    ${S.dupRoot ? html`<button class="btn btn--ghost" data-action="dup-default">Personal folders</button>` : ''}
    <button class="btn btn--secondary" data-action="dup-pick">${raw(icon('folder', 'icon icon--sm'))} Choose…</button>
    ${reloadBtn(tab === 'exact' ? 'duplicates' : 'near')}`,
  });
  const slot = tab === 'exact' ? S.data.duplicates : S.data.near;
  const st = loadState(slot, { what: tab === 'exact' ? 'files for duplicates' : 'photos' });
  if (st) return html`${head}${st}`;
  const r = slot.data;
  const groups = r.groups || [];
  const statBlock = tab === 'exact'
    ? html`<div class="storage-stats">
        <div class="card card--pad mini-stat"><span class="subtle">Duplicate groups</span><b class="num">${r.stats.groups.toLocaleString()}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Extra copies</span><b class="num">${fmt.bytes(r.stats.reclaimable_bytes)}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Files compared</span><b class="num">${r.stats.files_considered.toLocaleString()}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Cloud-only skipped</span><b class="num">${r.stats.skipped_cloud_placeholders.toLocaleString()}</b></div>
      </div>`
    : html`<div class="storage-stats">
        <div class="card card--pad mini-stat"><span class="subtle">Similar groups</span><b class="num">${r.stats.groups.toLocaleString()}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Images compared</span><b class="num">${r.stats.decoded.toLocaleString()}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Unsupported format</span><b class="num">${r.stats.unsupported_format.toLocaleString()}</b></div>
        <div class="card card--pad mini-stat"><span class="subtle">Potential space</span><b class="num">${fmt.bytes(r.stats.potential_bytes)}</b></div>
      </div>`;
  return html`
    ${head}${statBlock}
    ${r.roots?.some((x) => x.status !== 'scanned') ? html`<div class="note">${raw(icon('info', 'icon icon--sm'))}<div>Folders not read: ${r.roots.filter((x) => x.status !== 'scanned').map((x) => `${x.label} (${x.status})`).join(', ')}.</div></div>` : ''}
    ${groups.length ? groups.slice(0, 60).map((g) => dupGroup(S, g, tab)) : html`<div class="card empty"><div class="empty__title">No ${tab === 'exact' ? 'duplicates' : 'similar photos'} found</div><div>Nothing matched in the folders MacBot checked.</div></div>`}
    ${groups.length > 60 || r.groups_truncated ? html`<p class="subtle center">Showing the ${Math.min(60, groups.length)} largest groups.</p>` : ''}`;
}

function dupGroup(S, g, tab) {
  const keep = tab === 'exact' ? g.suggested_keep : g.suggested_keep;
  const bytes = tab === 'exact' ? g.reclaimable_bytes : g.potential_bytes;
  return html`
    <section class="card dup">
      <div class="card-head card-head--pad">
        <h3>${raw(icon(tab === 'exact' ? 'copy' : 'photo'))} ${fmt.count(g.files.length, 'copy', 'copies')}${tab === 'exact' ? html` · <span class="mono subtle">${g.file_type || 'file'}</span>` : html` · <span class="subtle">distance ≤ ${g.max_distance}</span>`}</h3>
        <span class="num">${fmt.bytes(bytes)} extra</span>
      </div>
      <div class="list">
        ${g.files.map((f, i) => html`
          <div class="row item">
            <span class="dup__keep">${i === keep ? html`<span class="badge badge--accent badge--plain">Keep</span>` : ''}</span>
            <div class="item__main">
              <div class="item__name">${f.path.split(/[\\/]/).pop()}${tab === 'similar' ? html` <span class="subtle">${f.width}×${f.height} · ${f.format}</span>` : ''}</div>
              <div class="item__path mono" title="${f.path}">${fmt.shortPath(f.path, home(S), 74)}</div>
              ${f.reason ? html`<div class="item__why subtle">${f.reason}</div>` : ''}
            </div>
            ${classBadge(f.class)}
            <span class="item__size num">${fmt.bytes(f.size_bytes)}</span>
            ${revealBtn(f.path)}
          </div>`)}
      </div>
      ${g.suggestion_reason ? html`<div class="card-foot subtle">${raw(icon('info', 'icon icon--sm'))} ${g.suggestion_reason}</div>` : ''}
    </section>`;
}

// ─── Photos & media ───────────────────────────────────────────────
export function media(S) {
  const slot = S.data.media;
  const head = pageHead({
    eyebrow: 'Photos & media', title: 'Photos, videos and audio',
    sub: S.mediaRoot
      ? html`<span class="mono">${placeLabel(S.mediaRoot, S)}</span> · photo libraries are measured, never opened or modified.`
      : 'Pictures, Movies and Downloads. Photo libraries are measured, never opened or modified.',
    actions: html`${S.mediaRoot ? html`<button class="btn btn--ghost" data-action="media-default">Personal folders</button>` : ''}
      <button class="btn btn--secondary" data-action="media-pick">${raw(icon('folder', 'icon icon--sm'))} Choose…</button>
      ${reloadBtn('media')}`,
  });
  const st = loadState(slot, { what: 'your media folders' });
  if (st) return html`${head}${st}`;
  const r = slot.data;
  const t = r.totals;
  const kinds = [...r.by_kind].sort((a, b) => b.size_bytes - a.size_bytes);
  const top = kinds.reduce((a, k) => Math.max(a, k.size_bytes), 0) || 1;
  return html`
    ${head}
    ${threeWay({ protected_bytes: t.protected_bytes, review_bytes: t.review_bytes, safe_bytes: t.safe_bytes }, `in ${t.file_count.toLocaleString()} media files`)}
    <div class="grid-2">
      <section class="card card--pad">
        <div class="card-head"><h3>By type</h3></div>
        <div class="bars">${kinds.map((k) => html`
          <div class="bar" title="${k.kind}: ${fmt.bytes(k.size_bytes)}"><span class="bar__label">${k.kind[0].toUpperCase() + k.kind.slice(1)}s <span class="subtle">${k.file_count.toLocaleString()}</span></span>
          <span class="bar__track"><span class="bar__fill" data-css="width:${Math.max(1.5, k.size_bytes / top * 100).toFixed(1)}%"></span></span><span class="bar__value num">${fmt.bytes(k.size_bytes)}</span></div>`)}</div>
      </section>
      <section class="card card--pad">
        <div class="card-head"><h3>Libraries</h3><span class="subtle">${t.cloud_placeholder_count ? `${t.cloud_placeholder_count.toLocaleString()} cloud-only files not counted` : ''}</span></div>
        ${r.libraries.length ? html`<div class="list list--tight">${r.libraries.map((l) => html`
          <div class="row item"><div class="item__main"><div class="item__name">${l.label}</div><div class="subtle">${l.reason}</div></div>${classBadge(l.class)}<span class="item__size num">${l.permission_denied ? 'no access' : fmt.bytes(l.size_bytes)}</span></div>`)}</div>`
          : html`<p class="subtle">No Photos, iMovie or similar libraries found.</p>`}
      </section>
    </div>
    ${[['Largest videos', r.largest_videos], ['Largest photos', r.largest_photos]].map(([title, list]) => list.length ? html`
      <section class="card">
        <div class="card-head card-head--pad"><h3>${title}</h3></div>
        <div class="list">${list.slice(0, 10).map((f) => html`
          <div class="row item item--media"><div class="item__main"><div class="item__name">${f.file_name}</div><div class="item__path mono">${fmt.shortPath(f.path, home(S), 74)}</div></div>
          <span class="subtle mono">${f.format}</span>${classBadge(f.class)}<span class="item__size num">${fmt.bytes(f.size_bytes)}</span>${revealBtn(f.path, f.file_name)}</div>`)}</div>
      </section>` : '')}`;
}

// ─── Applications ─────────────────────────────────────────────────
export function apps(S) {
  const slot = S.data.apps;
  const head = pageHead({ eyebrow: 'Applications', title: 'Installed apps', sub: 'App size plus the data each app keeps in your Library: support files, caches, logs and containers.', actions: reloadBtn('apps') });
  const st = loadState(slot, { what: 'installed apps' });
  if (st) return html`${head}${st}`;
  const list = [...slot.data.applications].sort((a, b) => b.total_bytes - a.total_bytes);
  const total = list.reduce((a, x) => a + x.total_bytes, 0);
  const top = list[0]?.total_bytes || 1;
  return html`
    ${head}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Apps</span><b class="num">${list.length}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Total, with data</span><b class="num">${fmt.bytes(total)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Running now</span><b class="num">${list.filter((a) => a.is_running).length}</b></div>
    </div>
    <section class="card">
      ${list.length ? '' : html`<div class="empty"><h3>No applications found</h3><p class="subtle">Nothing turned up in the folders this platform installs apps into.</p></div>`}
      <div class="list">
        ${list.map((a) => html`
          <button class="row row--hover app-row" data-action="open-app" data-path="${a.install_path}">
            <span class="app-row__icon">${a.display_name.slice(0, 1)}</span>
            <div class="item__main"><div class="item__name">${a.display_name}${a.is_running ? html` <span class="badge badge--safe badge--plain">Running</span>` : ''}</div>
              <div class="subtle">${[a.version && `v${a.version}`, a.publisher].filter(Boolean).join(' · ') || a.bundle_id || ''}</div></div>
            <span class="bar__track app-row__bar"><span class="bar__fill" data-css="width:${Math.max(1, a.total_bytes / top * 100).toFixed(1)}%"></span></span>
            <span class="item__size num">${fmt.bytes(a.total_bytes)}</span>
            ${raw(icon('chevronRight', 'icon icon--sm subtle'))}
          </button>`)}
      </div>
    </section>`;
}

export function appDetail(S) {
  const a = S.data.apps?.data?.applications.find((x) => x.install_path === S.appSel);
  if (!a) return apps(S);
  const d = a.data;
  const parts = [
    ['App bundle', a.bundle_bytes, 'The app itself'],
    ['Application Support', d.app_support_bytes, 'Settings, databases, downloaded content'],
    ['Caches', d.caches_bytes, 'Usually rebuilt automatically'],
    ['Containers', d.containers_bytes, 'Sandboxed app data'],
    ['Group containers', d.group_containers_bytes, 'Data shared between an app’s parts'],
    ['Logs', d.logs_bytes, 'Diagnostic logs'],
    ['Preferences', d.preferences_bytes, 'Settings files'],
  ];
  const top = Math.max(...parts.map((p) => p[1]), 1);
  return html`
    ${pageHead({ eyebrow: 'Applications', title: a.display_name, sub: html`<span class="mono">${fmt.shortPath(a.install_path, home(S), 70)}</span>`,
      actions: html`<button class="btn btn--ghost" data-action="go" data-route="apps">${raw(icon('arrowLeft', 'icon icon--sm'))} All apps</button>${revealBtn(a.install_path, a.display_name)}` })}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Total</span><b class="num">${fmt.bytes(a.total_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">App</span><b class="num">${fmt.bytes(a.bundle_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Data</span><b class="num">${fmt.bytes(d.total_data_bytes)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Status</span><b>${a.is_running ? 'Running' : 'Not running'}</b></div>
    </div>
    <section class="card card--pad">
      <div class="card-head"><h3>Storage breakdown</h3></div>
      <div class="bars bars--wide">${parts.map(([l, v, hint]) => html`
        <div class="bar" title="${l}: ${fmt.bytes(v)}"><span class="bar__label">${l}<span class="subtle bar__hint">${hint}</span></span>
        <span class="bar__track"><span class="bar__fill" data-css="width:${v ? Math.max(1.5, v / top * 100).toFixed(1) : 0}%"></span></span><span class="bar__value num">${fmt.bytes(v)}</span></div>`)}</div>
    </section>
    ${a.locations_skipped_permission.length ? skippedNote(a.locations_skipped_permission) : ''}
    <section class="card">
      <div class="card-head card-head--pad"><h3>Locations checked</h3><span class="subtle">${a.locations_inspected.length}</span></div>
      <div class="list">${a.locations_inspected.map((p) => html`<div class="row item item--loc"><div class="item__main"><div class="item__path mono">${fmt.shortPath(p, home(S), 90)}</div></div>${revealBtn(p)}</div>`)}</div>
    </section>
    <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>To remove an app’s caches safely, run a Smart Scan — cache folders show up there with their safety tier. Uninstalling apps isn’t part of Mac Cleaner yet.</div></div>`;
}

// ─── WhatsApp ─────────────────────────────────────────────────────
export function whatsapp(S) {
  const slot = S.data.whatsapp;
  const head = pageHead({ eyebrow: 'WhatsApp', title: 'WhatsApp storage', sub: 'Chats, media and backups are protected: measured, never deleted. Only caches can be cleaned, through Smart Scan.', actions: reloadBtn('whatsapp') });
  const st = loadState(slot, { what: 'WhatsApp data' });
  if (st) return html`${head}${st}`;
  const r = slot.data;
  if (!r.items.length && !r.roots_skipped_permission.length) return html`${head}<div class="card empty"><div class="empty__title">WhatsApp data not found</div><div>WhatsApp Desktop doesn’t seem to be installed for this user.</div></div>`;
  return html`
    ${head}
    ${r.is_running ? html`<div class="note">${raw(icon('info', 'icon icon--sm'))}<div>WhatsApp is open. Sizes can change while it runs.</div></div>` : ''}
    ${threeWay(r.totals_by_class, 'WhatsApp data on this Mac')}
    ${skippedNote(r.roots_skipped_permission)}
    <section class="card">${dataItems(S, r.items)}</section>`;
}

// ─── Messaging ────────────────────────────────────────────────────
export function messaging(S) {
  const slot = S.data.messaging;
  const head = pageHead({ eyebrow: 'Messaging', title: 'Messaging apps', sub: 'Telegram, Slack, Discord, Teams and Zoom. Message history is always protected.', actions: reloadBtn('messaging') });
  const st = loadState(slot, { what: 'messaging apps' });
  if (st) return html`${head}${st}`;
  const found = slot.data.apps.filter((a) => a.installed || a.items.length);
  if (!found.length) return html`${head}<div class="card empty"><div class="empty__title">No messaging apps found</div><div>None of the supported apps keep data for this user.</div></div>`;
  return html`${head}${found.sort((a, b) => b.totals.total_bytes - a.totals.total_bytes).map((a) => html`
    <section class="card">
      <div class="card-head card-head--pad"><h3>${raw(icon('messages'))} ${a.app_name}${a.is_running ? html` <span class="badge badge--safe badge--plain">Running</span>` : ''}</h3><span class="num">${fmt.bytes(a.totals.total_bytes)}</span></div>
      ${skippedNote(a.roots_skipped_permission)}
      ${a.items.length ? dataItems(S, a.items) : html`<p class="subtle card-body">No data found.</p>`}
    </section>`)}`;
}

// ─── Browsers ─────────────────────────────────────────────────────
export function browsers(S) {
  const slot = S.data.browsers;
  const head = pageHead({ eyebrow: 'Browsers', title: 'Browser data', sub: 'Passwords, cookies, history and bookmarks are protected. Caches are safe to clean through Smart Scan.', actions: reloadBtn('browsers') });
  const st = loadState(slot, { what: 'browser profiles' });
  if (st) return html`${head}${st}`;
  const found = slot.data.browsers.filter((b) => b.installed || b.profiles.length);
  if (!found.length) return html`${head}<div class="card empty"><div class="empty__title">No browser data found</div></div>`;
  return html`${head}${found.sort((a, b) => b.totals.total_bytes - a.totals.total_bytes).map((b) => html`
    <section class="card">
      <div class="card-head card-head--pad"><h3>${raw(icon('globe'))} ${b.browser_name}${b.is_running ? html` <span class="badge badge--safe badge--plain">Running</span>` : ''}</h3><span class="num">${fmt.bytes(b.totals.total_bytes)}</span></div>
      ${skippedNote(b.roots_skipped_permission)}
      ${b.profiles.map((p) => html`
        <div class="profile"><div class="profile__head"><b>${p.profile_name}</b><span class="subtle num">${fmt.bytes(p.totals.total_bytes)}</span></div>${dataItems(S, p.items)}</div>`)}
    </section>`)}`;
}

// ─── Developer ────────────────────────────────────────────────────
export function developer(S) {
  const head = pageHead({ eyebrow: 'Developer', title: 'Developer cleanup', sub: 'Package-manager caches, build output, Xcode, Docker and Homebrew. These come from the latest Smart Scan.',
    actions: html`<button class="btn btn--primary" data-action="quick-start" data-mode="deep" ${S.scanning ? raw('disabled') : ''}>${raw(icon('scan', 'icon icon--sm'))} Run deep scan</button>` });
  if (!S.report) return html`${head}<div class="card empty"><div class="empty__title">No scan in memory</div><div>Run a Deep scan to measure developer caches.</div></div>`;
  const items = S.report.items.filter((i) => fmt.DEV_CATEGORIES.includes(i.category)).sort((a, b) => b.size - a.size);
  const total = items.reduce((a, i) => a + i.size, 0);
  const sel = items.filter((i) => S.selection.has(i.id));
  return html`
    ${head}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Developer data found</span><b class="num">${fmt.bytes(total)}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Items</span><b class="num">${items.length}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Selected</span><b class="num">${fmt.bytes(sel.reduce((a, i) => a + i.size, 0))}</b></div>
    </div>
    ${items.length ? html`<section class="card"><div class="list">${items.map((i) => itemRow(S, i, true))}</div></section>
      <div class="selection-bar ${S.selection.size ? 'is-on' : ''}"><div><b class="num">${fmt.count(S.selection.size, 'item')}</b> selected in this scan</div>
      <button class="btn btn--primary" data-action="go" data-route="review" ${S.selection.size ? '' : raw('disabled')}>Review selection ${raw(icon('arrowRight', 'icon icon--sm'))}</button></div>`
      : html`<div class="card empty"><div class="empty__title">No developer caches in this scan</div><div>${S.report.mode === 'quick' ? 'Quick scans only check npm. Run a Deep scan for the rest.' : 'Nothing large enough turned up.'}</div></div>`}`;
}
