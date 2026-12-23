// Smart Scan flow: setup → live progress → results → review → done.
// Every number on these screens comes from the Rust core: the progress
// screen shows only what `mc:scan-progress` events report, and nothing is
// shown as cleaned until `cleanup` returns.
import { html, raw } from '../lib/html.js';
import { icon } from '../brand/icons.js';
import * as fmt from '../lib/fmt.js';
import { pageHead } from './shell.js';
import { modeLabel } from './home.js';
import { liveDiscovery } from './intel.js';
import { active, getSet, selected, canSelect, onDisk, total } from '../lib/sets.js';
import { collect, filter, options } from '../lib/search.js';
import { search, select } from './parts.js';

const MODES = [
  { id: 'quick', icon: 'bolt', title: 'Quick', detail: 'Browser caches, npm, temp files and logs. Seconds.' },
  { id: 'deep', icon: 'scan', title: 'Deep', detail: 'Every built-in scanner: app, developer, Xcode, Docker, large files.', recommended: true },
  { id: 'full-system', icon: 'layers', title: 'Full system', detail: 'Deep, plus app leftovers, and a full storage map of every folder macOS lets Mac Cleaner read — hidden ones included. Takes longest.' },
  { id: 'custom-folder', icon: 'folder', title: 'A folder', detail: 'Find large files inside a folder you choose.', needsRoot: true },
  { id: 'external-drive', icon: 'drive', title: 'External drive', detail: 'Find large files on a connected drive.', needsRoot: true },
];

// ─── Setup ────────────────────────────────────────────────────────
export function scanSetup(S) {
  const sel = MODES.find((m) => m.id === S.scanOpts.mode) || MODES[1];
  const needsRoot = sel.needsRoot && !S.scanOpts.root;
  const largeApplies = ['deep', 'full-system', 'custom-folder', 'external-drive'].includes(sel.id);
  return html`
    ${pageHead({ eyebrow: 'Smart Scan', title: 'What should MacBot look at?', sub: 'Scans only read your disk. You review everything before anything moves.' })}
    <div class="scan-setup">
      <div class="mode-grid" role="radiogroup" aria-label="Scan type">
        ${MODES.map((m) => html`
          <button class="mode card card--interactive ${m.id === sel.id ? 'card--selected' : ''}" role="radio" aria-checked="${m.id === sel.id}"
            data-action="set-mode" data-mode="${m.id}">
            <span class="mode__icon">${raw(icon(m.icon))}</span>
            <span class="mode__title">${m.title}${m.recommended ? html` <span class="badge badge--accent badge--plain">Recommended</span>` : ''}</span>
            <span class="mode__detail subtle">${m.detail}</span>
          </button>`)}
      </div>

      ${sel.needsRoot ? html`
        <div class="card card--pad root-pick">
          <div>
            <div class="field__label">${sel.id === 'external-drive' ? 'Drive' : 'Folder'}</div>
            <div class="root-pick__path mono">${S.scanOpts.root ? fmt.shortPath(S.scanOpts.root, S.meta?.home, 80) : 'Nothing chosen yet'}</div>
          </div>
          <button class="btn btn--secondary" data-action="pick-root">${raw(icon('folder', 'icon icon--sm'))} Choose…</button>
        </div>` : ''}

      ${largeApplies ? html`
        <div class="card card--pad threshold">
          <div>
            <div class="field__label">Large file threshold</div>
            <div class="field__hint">Files at least this big are listed for review. Large files are never selectable for cleanup.</div>
          </div>
          <div class="seg" role="group" aria-label="Large file threshold">
            ${(S.presets || []).map((p) => html`
              <button class="seg__btn" aria-pressed="${(S.scanOpts.threshold || 500 * 1024 ** 2) === p.bytes}" data-action="set-threshold" data-bytes="${p.bytes}">${p.label}</button>`)}
          </div>
        </div>` : ''}

      ${sel.id === 'full-system' ? html`
        <div class="card card--pad threshold">
          <div><div class="field__label">Speed</div><div class="field__hint">Low resource is gentle on older Macs and batteries. On battery, Balanced uses fewer threads automatically.</div></div>
          <div class="seg" role="group" aria-label="Speed">
            ${[['low-resource', 'Low resource'], ['balanced', 'Balanced'], ['thorough', 'Thorough']].map(([v, l]) => html`<button class="seg__btn" aria-pressed="${(S.scanOpts.performance || 'balanced') === v}" data-action="set-perf" data-perf="${v}">${l}</button>`)}
          </div>
        </div>
        <div class="card card--pad threshold">
          <div><div class="field__label">Include other volumes</div><div class="field__hint">Also map connected drives and disk images. Network shares are never walked.</div></div>
          <input type="checkbox" class="switch" data-action="set-external" aria-label="Include other volumes" ${S.scanOpts.includeExternal ? raw('checked') : ''}>
        </div>` : ''}

      <div class="scan-go">
        <button class="btn btn--primary btn--lg" data-action="start-scan" ${needsRoot ? raw('disabled') : ''}>
          ${raw(icon('scan', 'icon icon--sm'))} Start ${modeLabel(sel.id).toLowerCase()}
        </button>
        <span class="subtle">${needsRoot ? 'Choose a location first.' : 'You can stop at any time. Partial results are kept.'}</span>
      </div>
    </div>`;
}

// ─── Live progress ────────────────────────────────────────────────
export function scanning(S) {
  const L = S.live;
  const elapsed = L.lastElapsed != null ? L.lastElapsed : 0;
  return html`
    ${pageHead({ eyebrow: modeLabel(L.mode), title: L.cancelling ? 'Stopping…' : 'MacBot is reading your disk', sub: 'Read-only. Nothing is being changed or deleted.' })}
    <section class="live card">
      <div class="live__robot" data-robot-slot data-robot-roam data-robot-state="scanning"></div>
      <div class="live__body">
        <div class="live__now">
          <span class="eyebrow">Now reading</span>
          <div class="live__scanner">${L.running.length ? L.running[0] : L.done.length ? 'Finishing up…' : 'Starting…'}${L.running.length > 1 ? html` <span class="muted">+ ${L.running.length - 1} more in parallel</span>` : ''}</div>
          <div class="activity" aria-hidden="true"></div>
        </div>
        <div class="live__stats">
          <div><span class="subtle">Findings so far</span><b class="num">${L.found.toLocaleString()}</b></div>
          <div><span class="subtle">Scanners finished</span><b class="num">${L.done.length}</b></div>
          <div><span class="subtle">Elapsed</span><b class="num">${fmt.duration(elapsed)}</b></div>
        </div>
        ${L.mode === 'full-system' ? html`<div class="live__disc"><div class="eyebrow">Storage map</div>${liveDiscovery(S.intelLive, { task: 'scan', paused: S.intelPaused })}</div>` : ''}
        <div class="live__actions">
          <button class="btn btn--secondary" data-action="cancel-scan" ${L.cancelling ? raw('disabled') : ''}>${raw(icon('stop', 'icon icon--sm'))} ${L.cancelling ? 'Stopping…' : 'Stop scan'}</button>
          <span class="subtle">Stopping keeps whatever was found so far.</span>
        </div>
      </div>
    </section>
    <section class="card">
      <div class="card-head card-head--pad"><h3>Scanner log</h3><span class="subtle">Live from the scan engine</span></div>
      <div class="list scan-log">
        ${L.done.length || L.running.length ? '' : html`<div class="row subtle">Waiting for the first scanner…</div>`}
        ${L.running.map((n) => html`
          <div class="row scan-log__row"><span class="spinner"></span><span>${n}</span><span class="subtle">reading…</span></div>`)}
        ${[...L.done].reverse().map((d) => html`
          <div class="row scan-log__row">${raw(icon('check', 'icon icon--sm scan-log__ok'))}<span>${d.name}</span><span class="subtle num">${fmt.count(d.found, 'finding')}</span></div>`)}
      </div>
    </section>`;
}

// ─── Results ──────────────────────────────────────────────────────
export function results(S) {
  const r = S.report;
  if (!r) return noResults();
  const tot = { 'safe-to-clean': 0, review: 0, protected: 0 };
  const cnt = { 'safe-to-clean': 0, review: 0, protected: 0 };
  for (const i of r.items) { tot[i.risk] += onDisk(i); cnt[i.risk]++; }
  const shown = visibleItems(S);
  const f = S.resFilter;
  const filtering = f.q || f.risk || f.scanner || f.minSize || f.age;
  const selectable = shown.filter((i) => i.risk !== 'protected');
  const protectedItems = shown.filter((i) => i.risk === 'protected');
  const safeShown = selectable.filter((i) => i.risk === 'safe-to-clean' && canSelect(i));
  const groups = {};
  for (const i of selectable) (groups[i.category] ||= []).push(i);
  const order = Object.entries(groups).sort((a, b) => sum(b[1]) - sum(a[1]));
  const selItems = r.items.filter((i) => S.selection.has(i.id));
  const selBytes = sum(selItems);

  return html`
    ${pageHead({
      eyebrow: `${modeLabel(r.mode)} · ${fmt.dateTime(r.finished_at)}${r.coverage?.scanners_cancelled ? ' · stopped early' : ''}`,
      title: r.items.length ? 'Here’s what MacBot found' : 'Nothing to clean',
      sub: r.items.length ? 'Nothing is selected for you. Tick what you want gone — protected items can’t be selected at all.' : 'No cleanable items turned up in this scan.',
      actions: html`<button class="btn btn--secondary" data-action="go" data-route="scan-new">${raw(icon('refresh', 'icon icon--sm'))} New scan</button>`,
    })}

    <div class="summary-3">
      ${summaryTile('safe', 'Safe to clean', tot['safe-to-clean'], cnt['safe-to-clean'], 'Caches and temp files that rebuild themselves.')}
      ${summaryTile('review', 'Review', tot.review, cnt.review, 'Probably fine to remove. Check first.')}
      ${summaryTile('protected', 'Protected', tot.protected, cnt.protected, 'Personal data. Shown, never cleaned.')}
    </div>

    ${r.items.length ? html`
      <section class="card card--pad toolbar">
        ${search('res-q', f.q, 'Filter these results')}
        ${select('Risk', 'res-risk', f.risk, [['', 'Any risk'], ['safe-to-clean', 'Safe'], ['review', 'Review'], ['protected', 'Protected']])}
        ${select('Size', 'res-minSize', f.minSize, [['0', 'Any size'], [String(10 * 1024 ** 2), 'Over 10 MB'], [String(100 * 1024 ** 2), 'Over 100 MB'], [String(1024 ** 3), 'Over 1 GB']])}
        ${select('Age', 'res-age', f.age, [['0', 'Any age'], ['30', 'Older than 30 days'], ['180', 'Older than 6 months']])}
        ${select('Scanner', 'res-scanner', f.scanner, [['', 'Any scanner'], ...options(r.items, 'scanner').map((x) => [x, x])])}
        ${filtering ? html`<button class="btn btn--ghost btn--sm" data-action="res-clear">Clear filters</button>` : ''}
      </section>
      ${filtering && !shown.length ? html`<div class="card empty"><div class="empty__title">No results match</div><div>Clear a filter to see more.</div></div>` : ''}` : ''}

    ${order.length ? html`
      <div class="results-tools">
        <button class="btn btn--secondary btn--sm" data-action="select-safe" ${safeShown.length ? '' : raw('disabled')}>${filtering ? 'Select the safe ones shown' : 'Select all “safe”'}</button>
        ${S.selection.size ? html`<button class="btn btn--ghost btn--sm" data-action="clear-selection">Clear selection</button>` : ''}
        <span class="subtle">Review items are never bulk-selected.</span>
      </div>
      <div class="groups">
        ${order.map(([cat, items]) => group(S, cat, items))}
      </div>` : ''}

    ${protectedItems.length ? html`
      <section class="card protected-card">
        <div class="card-head card-head--pad">
          <h3>${raw(icon('shield'))} Protected — ${fmt.bytes(tot.protected)}</h3>
          <span class="subtle">${fmt.count(protectedItems.length, 'item')} · read-only</span>
        </div>
        <p class="protected-card__lead subtle">Chats, photo libraries, large personal files and anything MacBot isn’t sure about. Mac Cleaner never deletes these; open them in Finder if you want to manage them yourself.</p>
        <div class="list">
          ${protectedItems.sort((a, b) => onDisk(b) - onDisk(a)).slice(0, S.showAllProtected ? 500 : 6).map((i) => itemRow(S, i, false))}
        </div>
        ${protectedItems.length > 6 && !S.showAllProtected ? html`<div class="card-foot"><button class="btn btn--ghost btn--sm" data-action="show-all-protected">Show all ${protectedItems.length}</button></div>` : ''}
      </section>` : ''}

    ${r.errors.length ? html`
      <details class="card skipped">
        <summary>${raw(icon('info', 'icon icon--sm'))} ${fmt.count(r.errors.length, 'location')} couldn’t be read <span class="subtle">— listed, not guessed</span></summary>
        <div class="list">
          ${r.errors.slice(0, 200).map((e) => html`<div class="row skipped__row"><span class="mono">${fmt.shortPath(e.path, S.meta?.home, 70)}</span><span class="subtle">${e.reason}</span></div>`)}
        </div>
      </details>` : ''}

    <div class="selection-bar ${S.selection.size ? 'is-on' : ''}" role="region" aria-label="Selection">
      <div><b class="num">${fmt.count(S.selection.size, 'item')}</b> selected <span class="subtle">· ${fmt.bytes(selBytes)}</span></div>
      <button class="btn btn--primary" data-action="go" data-route="review" ${S.selection.size ? '' : raw('disabled')}>Review selection ${raw(icon('arrowRight', 'icon icon--sm'))}</button>
    </div>`;
}

/** Scan items that pass the results filter. */
export function visibleItems(S) {
  if (!S.report) return [];
  const only = { report: S.report, sets: {}, data: {} };
  const ids = new Set(filter(collect(only), { ...S.resFilter, minSize: Number(S.resFilter.minSize), age: Number(S.resFilter.age) }).map((e) => e.id));
  return S.report.items.filter((i) => ids.has(i.id));
}

function noResults() {
  return html`
    ${pageHead({ eyebrow: 'Smart Scan', title: 'No results yet' })}
    <div class="card empty">
      <div class="empty__title">Run a scan to see results</div>
      <div>Results stay in memory until you quit the app.</div>
      <button class="btn btn--primary" data-action="go" data-route="scan-new">Choose a scan</button>
    </div>`;
}

const sum = total;

function summaryTile(kind, label, bytes, n, hint) {
  const [num, unit] = fmt.bytesParts(bytes);
  return html`
    <div class="card card--pad tile tile--${kind}">
      <span class="badge badge--${kind}">${label}</span>
      <div class="tile__value"><span class="num">${num}</span><span class="tile__unit">${unit}</span></div>
      <div class="subtle tile__hint">${fmt.count(n, 'item')} · ${hint}</div>
    </div>`;
}

function group(S, cat, items) {
  const c = fmt.CATEGORY[cat] || { label: cat, icon: 'file' };
  const open = S.expanded.has(cat);
  const nSel = items.filter((i) => S.selection.has(i.id)).length;
  const can = items.filter(canSelect).length;
  const allSel = can > 0 && nSel === can;
  items = [...items].sort((a, b) => onDisk(b) - onDisk(a));
  return html`
    <section class="card group ${open ? 'is-open' : ''}">
      <div class="group__head">
        <input type="checkbox" class="check" aria-label="Select all ${c.label}" data-action="toggle-group" data-cat="${cat}" ${can ? '' : raw('disabled')}
          ${allSel ? raw('checked') : ''} ${nSel && !allSel ? raw('data-indeterminate="1"') : ''}>
        <button class="group__toggle" data-action="toggle-expand" data-cat="${cat}" aria-expanded="${open}">
          <span class="group__icon">${raw(icon(c.icon))}</span>
          <span class="group__title">${c.label}</span>
          <span class="subtle group__count">${fmt.count(items.length, 'item')}${nSel ? ` · ${nSel} selected` : ''}</span>
          <span class="group__size num">${fmt.bytes(sum(items))}</span>
          ${raw(icon('chevronDown', 'icon icon--sm group__chev'))}
        </button>
      </div>
      ${open ? html`<div class="list group__list">${items.map((i) => itemRow(S, i, true))}</div>` : ''}
    </section>`;
}

export function itemRow(S, i, selectable, setKey = 'scan') {
  const risk = fmt.RISK[i.risk] || { label: i.risk, badge: 'protected' };
  const ok = selectable && canSelect(i);
  const checked = ok && getSet(S, setKey).sel.has(i.id);
  const why = i.skip_reason || (i.risk === 'protected' ? 'Protected' : 'It could not be identified well enough to move safely.');
  const facts = [i.app, i.scanner && `Found by ${i.scanner}${i.also_found_by?.length ? ` and ${i.also_found_by.length} more` : ''}`, i.modified && `changed ${fmt.agoSecs(i.modified)}`,
    i.allocated != null && Math.abs(i.allocated - i.size) > 1024 ** 2 && `${fmt.bytes(i.size)} of content`].filter(Boolean);
  return html`
    <div class="row item ${checked ? 'is-selected' : ''}">
      ${ok
        ? html`<input type="checkbox" class="check" data-action="toggle-item" data-set="${setKey}" data-id="${i.id}" aria-label="Select ${i.display_name}" ${checked ? raw('checked') : ''}>`
        : html`<span class="item__lock" title="${why}">${raw(icon('lock', 'icon icon--sm'))}</span>`}
      <div class="item__main">
        <div class="item__name">${i.display_name}
          ${i.requires_app_closed ? html`<span class="badge badge--review badge--plain">Quit ${i.requires_app_closed} first</span>` : ''}
          ${i.incomplete ? html`<span class="badge badge--review badge--plain">Partly read, real size is larger</span>` : ''}
        </div>
        <div class="item__path mono" title="${i.path}">${fmt.shortPath(i.path, S.meta?.home, 78)}</div>
        ${i.explanation ? html`<div class="item__why subtle">${i.explanation}</div>` : ''}
        ${selectable && !ok ? html`<div class="item__why subtle">Can’t be selected: ${why}</div>` : ''}
        ${facts.length ? html`<div class="item__facts subtle">${facts.join(' · ')}</div>` : ''}
      </div>
      <span class="badge badge--${risk.badge}">${risk.label}</span>
      <span class="item__size num">${fmt.bytes(onDisk(i))}</span>
      <button class="btn btn--ghost btn--icon btn--sm" data-action="reveal" data-path="${i.path}" title="Show in Finder" aria-label="Show ${i.display_name} in Finder">${raw(icon('external', 'icon icon--sm'))}</button>
    </div>`;
}

// ─── Review ───────────────────────────────────────────────────────
export function review(S) {
  const set = active(S);
  const items = selected(set);
  if (!items.length) return noSelection(set.back);
  const bytes = sum(items);
  const running = items.filter((i) => i.requires_app_closed && S.appsRunning[i.requires_app_closed]);
  const pf = S.preflight;
  const pfMap = new Map((pf?.verdicts || []).map((v) => [v.item.id, v]));

  return html`
    ${pageHead({
      eyebrow: set.key === 'scan' ? 'Review' : `Review · ${set.title}`,
      title: `Move ${fmt.count(items.length, 'item')} to the Trash?`,
      sub: 'Check the list. Each item is re-verified on disk right before it moves; anything that changed since the scan is skipped.',
      actions: html`<button class="btn btn--ghost" data-action="go" data-route="${set.back}">${raw(icon('arrowLeft', 'icon icon--sm'))} Back</button>`,
    })}

    <section class="review-top card">
      <div class="review-top__robot" data-robot-slot data-robot-state="awaiting"></div>
      <div class="review-top__body">
        <div class="stat-big"><span class="num">${fmt.bytesParts(bytes)[0]}</span><span class="stat-big__unit">${fmt.bytesParts(bytes)[1]} selected</span></div>
        <ul class="review-facts">
          <li>${raw(icon('restore', 'icon icon--sm'))} Items go to the Trash. History can put them back until you empty it.</li>
          <li>${raw(icon('shieldCheck', 'icon icon--sm'))} Protected paths are checked again at the moment of moving.</li>
          ${running.length ? html`<li class="warn">${raw(icon('alert', 'icon icon--sm'))} Quit ${[...new Set(running.map((i) => i.requires_app_closed))].join(', ')} first — ${fmt.count(running.length, 'item')} belong to a running app.</li>` : ''}
        </ul>
        <div class="review-actions">
          <button class="btn btn--secondary" data-action="preflight" ${pf?.busy ? raw('disabled') : ''}>${raw(icon('eye', 'icon icon--sm'))} ${pf?.busy ? 'Checking…' : 'Dry run'}</button>
          <button class="btn btn--primary" data-action="confirm-cleanup">${raw(icon('trash', 'icon icon--sm'))} Move to Trash</button>
        </div>
        ${pf?.verdicts ? html`
          <div class="preflight-sum ${pf.refused ? 'has-refused' : ''}" role="status">
            ${raw(icon(pf.refused ? 'info' : 'checkCircle', 'icon icon--sm'))}
            Dry run: <b>${pf.pass}</b> would move${pf.refused ? html`, <b>${pf.refused}</b> would be skipped (reasons below)` : ''}. Nothing was changed.
          </div>` : ''}
      </div>
    </section>

    <section class="card">
      <div class="list">
        ${items.sort((a, b) => onDisk(b) - onDisk(a)).map((i) => {
          const v = pfMap.get(i.id);
          return html`
            <div class="row item item--review">
              <span class="item__icon">${raw(icon(fmt.CATEGORY[i.category]?.icon || 'file', 'icon icon--sm'))}</span>
              <div class="item__main">
                <div class="item__name">${i.display_name} <span class="badge badge--${fmt.RISK[i.risk]?.badge}">${fmt.RISK[i.risk]?.label}</span></div>
                <div class="item__path mono" title="${i.path}">${fmt.shortPath(i.path, S.meta?.home, 78)}</div>
                <div class="item__why subtle">${i.recovery || i.explanation}</div>
                ${v ? html`<div class="verdict ${v.would_move ? 'verdict--ok' : 'verdict--no'}">${raw(icon(v.would_move ? 'check' : 'x', 'icon icon--sm'))} ${v.would_move ? 'Passes every safety check' : v.reason}</div>` : ''}
              </div>
              <span class="item__size num">${fmt.bytes(onDisk(i))}</span>
              <button class="btn btn--ghost btn--icon btn--sm" data-action="deselect" data-id="${i.id}" title="Remove from selection" aria-label="Remove ${i.display_name} from selection">${raw(icon('x', 'icon icon--sm'))}</button>
            </div>`;
        })}
      </div>
    </section>`;
}

function noSelection(back = 'results') {
  return html`
    ${pageHead({ eyebrow: 'Review', title: 'Nothing selected' })}
    <div class="card empty"><div class="empty__title">Pick some items first</div>
      <button class="btn btn--secondary" data-action="go" data-route="${back}">Go back</button></div>`;
}

export function confirmModal(S) {
  const items = selected(active(S));
  return html`
    <div class="scrim" data-action="close-modal" data-self="1">
      <div class="modal" role="dialog" aria-modal="true" aria-labelledby="confirm-title">
        <div class="modal__icon">${raw(icon('trash', 'icon icon--lg'))}</div>
        <h2 class="modal__title" id="confirm-title">Move ${fmt.count(items.length, 'item')} to the Trash?</h2>
        <div class="modal__body">
          <p><b class="num">${fmt.bytes(sum(items))}</b> will move to the Trash. Nothing is permanently deleted: you can put items back from History until you empty the Trash, and the space is only free after that.</p>
          <ul class="modal__list">${items.slice(0, 5).map((i) => html`<li>${i.display_name} <span class="subtle num">${fmt.bytes(onDisk(i))}</span></li>`)}${items.length > 5 ? html`<li class="subtle">and ${items.length - 5} more</li>` : ''}</ul>
        </div>
        <div class="modal__actions">
          <button class="btn btn--secondary" data-action="close-modal" autofocus>Cancel</button>
          <button class="btn btn--primary" data-action="do-cleanup">Move to Trash</button>
        </div>
      </div>
    </div>`;
}

// ─── Cleaning (waiting on the backend) ────────────────────────────
export function cleaning(S) {
  return html`
    ${pageHead({ eyebrow: 'Cleanup', title: 'Moving items to the Trash…', sub: 'Each item is re-checked on disk first. This usually takes a few seconds.' })}
    <section class="live card">
      <div class="live__robot" data-robot-slot data-robot-roam data-robot-state="cleaning"></div>
      <div class="live__body">
        <div class="live__now"><span class="eyebrow">Working</span><div class="live__scanner">${S.cleanLive ? `${S.cleanLive.done} of ${S.cleaningCount}` : fmt.count(S.cleaningCount, 'item')} ${S.cleanLive ? 'processed' : 'queued'}</div><div class="activity" aria-hidden="true"></div></div>
        ${S.cleanLive ? html`<div class="meter"><span class="meter__fill" data-css="width:${fmt.pct(S.cleanLive.done, S.cleaningCount || 1).toFixed(1)}%"></span></div>
        <div class="subtle">${fmt.bytes(S.cleanLive.bytes)} moved to the Trash so far${S.cleanLive.skipped ? ` · ${S.cleanLive.skipped} skipped` : ''}${S.cleanLive.failed ? ` · ${S.cleanLive.failed} failed` : ''}</div>` : ''}
        <p class="subtle">Each line below appears only after the Trash confirms the move.</p>
        ${S.cleanLive?.log?.length ? html`<div class="list scan-log">${[...S.cleanLive.log].reverse().slice(0, 8).map((e) => html`<div class="row scan-log__row">${raw(icon(e.outcome === 'moved-to-trash' ? 'check' : 'info', 'icon icon--sm'))}<span>${e.name}</span><span class="subtle num">${e.outcome === 'moved-to-trash' ? fmt.bytes(e.bytes) : e.outcome}</span></div>`)}</div>` : ''}
      </div>
    </section>`;
}

// ─── Done (only reached after the backend returns) ────────────────
export function done(S) {
  const s = S.cleanup;
  if (!s) return noSelection();
  const moved = s.results.filter((r) => r.outcome.outcome === 'moved-to-trash');
  const skipped = s.results.filter((r) => r.outcome.outcome === 'skipped');
  const failed = s.results.filter((r) => r.outcome.outcome === 'failed');
  const ok = moved.length > 0;
  const [num, unit] = fmt.bytesParts(s.total_reclaimed);
  return html`
    <section class="done card">
      <div class="done__robot" data-robot-slot data-robot-state="${ok ? 'happy' : failed.length ? 'error' : 'idle'}"></div>
      <div class="done__body">
        <div class="eyebrow">${ok ? 'Cleanup complete' : 'Nothing was moved'}</div>
        <div class="done__big"><span class="num">${num}</span><span>${unit}</span></div>
        <p class="muted">${ok
          ? html`moved to the Trash. The space is free once you empty it; right now your disk has <b>${fmt.bytes(s.volume_free_after)}</b> free.`
          : 'Every item was skipped or failed a safety check. Your files are untouched.'}</p>
        <div class="done__counts">
          <span class="badge badge--safe">${moved.length} moved</span>
          ${skipped.length ? html`<span class="badge badge--review">${skipped.length} skipped</span>` : ''}
          ${failed.length ? html`<span class="badge badge--danger">${failed.length} failed</span>` : ''}
        </div>
        <div class="done__actions">
          ${ok ? html`<button class="btn btn--secondary" data-action="open-trash">${raw(icon('trash', 'icon icon--sm'))} Open Trash</button><button class="btn btn--ghost" data-action="go" data-route="history">See in History</button>` : ''}
          <button class="btn btn--primary" data-action="go" data-route="dashboard">Done</button>
        </div>
      </div>
    </section>
    ${[['Moved to Trash', moved, 'check'], ['Skipped for safety', skipped, 'shield'], ['Failed', failed, 'alert']].filter(([, l]) => l.length).map(([title, list, ic]) => html`
      <section class="card">
        <div class="card-head card-head--pad"><h3>${raw(icon(ic))} ${title}</h3><span class="subtle">${list.length}</span></div>
        <div class="list">${list.map((r) => html`
          <div class="row item">
            <div class="item__main"><div class="item__name">${r.item.display_name}</div>
              <div class="item__path mono">${fmt.shortPath(r.item.path, S.meta?.home, 80)}</div>
              ${r.outcome.detail?.reason ? html`<div class="item__why subtle">${r.outcome.detail.reason}</div>` : ''}</div>
            <span class="item__size num">${r.outcome.outcome === 'moved-to-trash' ? fmt.bytes(r.bytes_reclaimed) : ''}</span>
          </div>`)}</div>
      </section>`)}`;
}
