// Onboarding + dashboard.
import { html, raw } from '../lib/html.js';
import { icon, logoMark } from '../brand/icons.js';
import * as fmt from '../lib/fmt.js';
import { pageHead } from './shell.js';

// ─── Welcome / onboarding ─────────────────────────────────────────
export function onboarding(S) {
  const step = S.onboardStep || 0;
  if (step === 1) return onboardingPermissions(S);
  return html`
    <section class="onboard">
      <div class="onboard__robot" data-robot-slot data-robot-state="greeting"></div>
      <div class="onboard__copy">
        <div class="onboard__mark">${raw(logoMark(34))}<span>Mac Cleaner</span></div>
        <h1 class="onboard__title">Meet MacBot.<br><span class="muted">A careful way to free up space.</span></h1>
        <ul class="promise">
          <li>${raw(icon('lock'))}<div><b>Stays on this computer.</b> No account, no network calls, no telemetry. Scan results never leave your Mac.</div></li>
          <li>${raw(icon('eye'))}<div><b>Scanning only reads.</b> Nothing is changed, moved or deleted while MacBot looks around.</div></li>
          <li>${raw(icon('shieldCheck'))}<div><b>You approve every item.</b> Nothing is pre-selected. Chosen items go to the Trash, so you can put them back.</div></li>
        </ul>
        <div class="onboard__actions">
          <button class="btn btn--primary btn--lg" data-action="onboard-next">Continue ${raw(icon('arrowRight', 'icon icon--sm'))}</button>
        </div>
      </div>
    </section>`;
}

function onboardingPermissions(S) {
  const perms = S.permissions?.permissions || [];
  return html`
    <section class="onboard onboard--perm">
      <div class="onboard__robot" data-robot-slot data-robot-state="thinking"></div>
      <div class="onboard__copy">
        <div class="eyebrow">Optional · step 2 of 2</div>
        <h1 class="onboard__title">See more of your disk.</h1>
        <p class="muted onboard__lead">${S.permissions?.overall_summary || 'Checking what this app is allowed to read…'}</p>
        <div class="perm-mini">
          ${perms.length ? perms.map((p) => html`
            <div class="perm-mini__row">
              <div><div class="perm-mini__name">${p.name}</div><div class="subtle perm-mini__why">${p.why}</div></div>
              ${permBadge(p.status)}
              ${p.status !== 'granted' && p.deep_link ? html`<button class="btn btn--secondary btn--sm" data-action="open-permission" data-id="${p.id}">Open Settings</button>` : ''}
            </div>`) : ''}
        </div>
        <p class="subtle onboard__note">You can skip this. Without access, MacBot lists what it couldn’t read instead of guessing.</p>
        <div class="onboard__actions">
          <button class="btn btn--ghost" data-action="onboard-back">${raw(icon('arrowLeft', 'icon icon--sm'))} Back</button>
          <button class="btn btn--primary btn--lg" data-action="onboard-done">Go to dashboard ${raw(icon('arrowRight', 'icon icon--sm'))}</button>
        </div>
      </div>
    </section>`;
}

export function permBadge(status) {
  const m = { granted: ['safe', 'Granted'], denied: ['review', 'Not granted'], 'not-applicable': ['protected', 'Not needed'], unknown: ['protected', 'Unknown'] }[status] || ['protected', status];
  return html`<span class="badge badge--${m[0]}">${m[1]}</span>`;
}

// ─── Dashboard ────────────────────────────────────────────────────
function greeting() {
  const h = new Date().getHours();
  return h < 5 ? 'Working late' : h < 12 ? 'Good morning' : h < 18 ? 'Good afternoon' : 'Good evening';
}

export function dashboard(S) {
  const v = S.volume || {};
  const last = S.lastScan;
  const usedPct = fmt.pct(v.used, v.total);
  const [usedN, usedU] = fmt.bytesParts(v.used);
  const recs = recommendations(S);

  return html`
    ${pageHead({ eyebrow: new Date().toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' }), title: greeting() })}

    <section class="hero card">
      <div class="hero__robot" data-robot-slot data-robot-state="${S.scanning ? 'scanning' : 'idle'}"></div>
      <div class="hero__body">
        <div class="hero__status">
          <span class="status-dot ${last ? 'status-dot--ok' : ''}"></span>
          ${S.scanning ? 'A scan is running.' : last ? `Last scanned ${fmt.ago(last.at)}` : 'No scan yet on this Mac.'}
        </div>
        <h2 class="hero__title">${last
          ? html`${fmt.bytes(last.safe)} <span class="muted">safe to clean was found last time.</span>`
          : html`Let’s see what’s taking up space. <span class="muted">MacBot only reads — nothing changes until you approve it.</span>`}</h2>
        <div class="hero__actions">
          ${S.scanning
            ? html`<button class="btn btn--primary btn--lg" data-action="go" data-route="scan">View live scan ${raw(icon('arrowRight', 'icon icon--sm'))}</button>`
            : html`<button class="btn btn--primary btn--lg" data-action="quick-start" data-mode="deep">${raw(icon('scan', 'icon icon--sm'))} Start Smart Scan</button>
                   <button class="btn btn--secondary btn--lg" data-action="go" data-route="scan">Scan options</button>`}
          ${S.report && !S.scanning ? html`<button class="btn btn--ghost btn--lg" data-action="go" data-route="results">Open results</button>` : ''}
        </div>
      </div>
    </section>

    <div class="grid-2">
      <section class="card card--pad disk" aria-label="Disk capacity">
        <div class="card-head"><h3>${raw(icon('drive'))} Startup disk</h3><span class="subtle num">${fmt.bytes(v.total)}</span></div>
        <div class="stat-big"><span class="num">${usedN}</span><span class="stat-big__unit">${usedU} used</span></div>
        <div class="meter meter--lg" role="img" aria-label="${Math.round(usedPct)}% used" title="${fmt.bytes(v.used)} used of ${fmt.bytes(v.total)}">
          <span class="meter__fill" data-css="width:${usedPct.toFixed(1)}%"></span>
        </div>
        <div class="legend-row">
          <span><i class="key key--used"></i>Used <b class="num">${Math.round(usedPct)}%</b></span>
          <span><i class="key key--free"></i>Free <b class="num">${fmt.bytes(v.free)}</b></span>
        </div>
      </section>

      <section class="card card--pad" aria-label="Recoverable space">
        <div class="card-head"><h3>${raw(icon('sparkle'))} Recoverable space</h3>${last ? html`<span class="subtle">${modeLabel(last.mode)}</span>` : ''}</div>
        ${last ? html`
          <div class="stat-big"><span class="num">${fmt.bytesParts(last.safe)[0]}</span><span class="stat-big__unit">${fmt.bytesParts(last.safe)[1]} safe to clean</span></div>
          <div class="risk-split">
            ${riskRow('safe', 'Safe to clean', 'Regenerable caches and temp files', last.safe)}
            ${riskRow('review', 'Review', 'Worth a look before removing', last.review)}
            ${riskRow('protected', 'Protected', 'Never cleaned by Mac Cleaner', last.protected)}
          </div>` : html`
          <div class="empty empty--inline">
            <div class="empty__title">Nothing measured yet</div>
            <div>Run a scan to see what can be safely cleaned.</div>
          </div>`}
      </section>
    </div>

    <div class="grid-2">
      <section class="card card--pad" aria-label="Space by category">
        <div class="card-head"><h3>${raw(icon('layers'))} Space by category</h3><span class="subtle">${last ? 'from last scan' : ''}</span></div>
        ${last && Object.keys(last.byCategory || {}).length ? categoryBars(last.byCategory) : html`<p class="subtle">Categories appear after your first scan.</p>`}
      </section>

      <section class="card card--pad" aria-label="Recommendations">
        <div class="card-head"><h3>${raw(icon('robot'))} MacBot suggests</h3></div>
        <div class="recs">
          ${recs.map((r) => html`
            <button class="rec" data-action="${r.action}" ${r.route ? raw(`data-route="${r.route}"`) : ''} ${r.mode ? raw(`data-mode="${r.mode}"`) : ''}>
              <span class="rec__icon rec__icon--${r.tone || 'neutral'}">${raw(icon(r.icon))}</span>
              <span class="rec__text"><b>${r.title}</b><span class="subtle">${r.detail}</span></span>
              ${raw(icon('chevronRight', 'icon icon--sm rec__chev'))}
            </button>`)}
        </div>
      </section>
    </div>

    <div class="grid-2">
      ${systemStatus(S)}
      ${reports(S)}
    </div>

    <div class="grid-2">
      <section class="card card--pad" aria-label="Recent activity">
        <div class="card-head"><h3>${raw(icon('history'))} Recent activity</h3><button class="btn btn--ghost btn--sm" data-action="go" data-route="history">View all</button></div>
        ${activityList(S.activity.slice(0, 4))}
      </section>
      <section class="card card--pad" aria-label="Scan coverage">
        <div class="card-head"><h3>${raw(icon('eye'))} Scan coverage</h3><button class="btn btn--ghost btn--sm" data-action="go" data-route="coverage">Details</button></div>
        ${coverageMini(S)}
      </section>
    </div>`;
}

export function modeLabel(m) {
  return { quick: 'Quick scan', deep: 'Deep scan', 'full-system': 'Full system scan', 'custom-folder': 'Folder scan', 'external-drive': 'External drive scan' }[m] || m || '';
}

// One real reading, taken when this screen opens. Performance has the live view.
function systemStatus(S) {
  const slot = S.data.status;
  const p = slot?.data;
  const word = { normal: 'Normal', nominal: 'Normal', warning: 'High', fair: 'Slightly warm', serious: 'Hot', critical: 'Critical' };
  const line = (l, v) => html`<div><span class="subtle">${l}</span><b class="num">${v}</b></div>`;
  return html`<section class="card card--pad" aria-label="System status">
    <div class="card-head"><h3>${raw(icon('bolt'))} System status</h3><button class="btn btn--ghost btn--sm" data-action="go" data-route="performance">Live view</button></div>
    ${p ? html`<div class="cov-grid">${line('Memory in use', fmt.percent(fmt.pct(p.memory_used, p.memory_total)))}${line('Memory pressure', word[p.memory_pressure] || 'Unavailable')}${line('Heat', word[p.thermal] || 'Unavailable')}</div>`
      : html`<p class="subtle">${slot?.status === 'error' ? 'Unavailable right now.' : 'Reading…'}</p>`}
  </section>`;
}

function reports(S) {
  const a = S.data.automation?.data;
  const fresh = (a?.notices || []).slice(0, 3);
  const on = (a?.tasks || []).filter((t) => t.enabled).length;
  return html`<section class="card card--pad" aria-label="Reports">
    <div class="card-head"><h3>${raw(icon('clock'))} Scheduled checks</h3><button class="btn btn--ghost btn--sm" data-action="go" data-route="automation">${on ? 'Manage' : 'Set up'}</button></div>
    ${fresh.length ? html`<div class="activity-list">${fresh.map((n) => html`<div class="activity-item"><span class="activity-item__icon">${raw(icon(n.severity === 'warning' ? 'alert' : 'info', 'icon icon--sm'))}</span><div class="activity-item__text"><b>${n.title}</b><span class="subtle">${n.detail}</span></div><span class="subtle activity-item__when">${fmt.ago(n.at)}</span></div>`)}</div>`
      : html`<p class="subtle">${on ? `${fmt.count(on, 'check')} on. Reports appear here.` : 'All off. MacBot can watch free space and remind you to scan; it never cleans on its own.'}</p>`}
  </section>`;
}

function riskRow(kind, label, hint, bytes) {
  return html`
    <div class="risk-row">
      <span class="badge badge--${kind}">${label}</span>
      <span class="subtle risk-row__hint">${hint}</span>
      <b class="num">${fmt.bytes(bytes)}</b>
    </div>`;
}

export function categoryBars(byCategory, max = 6, sort = true) {
  const rows = Object.entries(byCategory);
  if (sort) rows.sort((a, b) => b[1] - a[1]);
  const shown = rows.slice(0, max);
  const rest = rows.slice(max).reduce((a, [, v]) => a + v, 0);
  if (rest > 0) shown.push(['__other', rest]);
  const top = shown.reduce((a, [, v]) => Math.max(a, v), 0) || 1;
  return html`
    <div class="bars">
      ${shown.map(([k, v]) => {
        const label = k === '__other' ? 'Everything else' : fmt.CATEGORY[k]?.label || k;
        return html`
          <div class="bar" title="${label}: ${fmt.bytes(v)}">
            <span class="bar__label">${label}</span>
            <span class="bar__track"><span class="bar__fill" data-css="width:${Math.max(1.5, (v / top) * 100).toFixed(1)}%"></span></span>
            <span class="bar__value num">${fmt.bytes(v)}</span>
          </div>`;
      })}
    </div>`;
}

export function activityList(list) {
  if (!list.length) return html`<p class="subtle">Scans and cleanups you run will be listed here. The log stays on this Mac.</p>`;
  return html`
    <div class="activity-list">
      ${list.map((e) => {
        const [ic, title, detail] =
          e.type === 'scan' ? ['scan', `${modeLabel(e.mode)}${e.cancelled ? ' (stopped)' : ''}`, `${fmt.count(e.items, 'item')} · ${fmt.bytes(e.safe)} safe to clean`]
          : e.type === 'cleanup' ? ['trash', 'Moved to Trash', `${fmt.count(e.moved, 'item')} · ${fmt.bytes(e.reclaimed)} reclaimed${e.skipped ? ` · ${e.skipped} skipped` : ''}${e.failed ? ` · ${e.failed} failed` : ''}`]
          : ['eye', 'Dry run', `${e.pass} would move · ${e.refused} would be skipped`];
        return html`
          <div class="activity-item">
            <span class="activity-item__icon">${raw(icon(ic, 'icon icon--sm'))}</span>
            <div class="activity-item__text"><b>${title}</b><span class="subtle">${detail}</span></div>
            <span class="subtle activity-item__when">${fmt.ago(e.at)}</span>
          </div>`;
      })}
    </div>`;
}

function coverageMini(S) {
  const last = S.lastScan;
  const fda = S.permissions?.permissions?.find((p) => p.id === 'full-disk-access');
  if (!last) {
    return html`<p class="subtle">After a scan, this shows how much MacBot could actually read, and what it had to skip.</p>
      ${fda ? html`<div class="cov-line">${raw(icon('key', 'icon icon--sm'))} Full Disk Access ${permBadge(fda.status)}</div>` : ''}`;
  }
  const c = last.coverage || {};
  const total = c.inspected + c.skippedPermission + c.skippedOther;
  const p = fmt.pct(c.inspected, total || 1);
  return html`
    <div class="stat-big stat-big--sm"><span class="num">${total ? Math.round(p) : 100}%</span><span class="stat-big__unit">of discovered paths read</span></div>
    <div class="meter" title="${c.inspected} read, ${c.skippedPermission} blocked by permissions, ${c.skippedOther} skipped">
      <span class="meter__fill meter__fill--ok" data-css="width:${(total ? p : 100).toFixed(1)}%"></span>
    </div>
    <div class="cov-grid">
      <div><span class="subtle">Read</span><b class="num">${c.inspected.toLocaleString()}</b></div>
      <div><span class="subtle">No permission</span><b class="num">${c.skippedPermission.toLocaleString()}</b></div>
      <div><span class="subtle">Took</span><b class="num">${fmt.duration(c.elapsedMs)}</b></div>
    </div>
    ${fda ? html`<div class="cov-line">${raw(icon('key', 'icon icon--sm'))} Full Disk Access ${permBadge(fda.status)}</div>` : ''}`;
}

function recommendations(S) {
  const out = [];
  const last = S.lastScan;
  const fda = S.permissions?.permissions?.find((p) => p.id === 'full-disk-access');
  const GB = 1024 ** 3;
  if (!last) out.push({ action: 'quick-start', mode: 'deep', icon: 'scan', tone: 'accent', title: 'Run your first scan', detail: 'Deep scan reads caches, logs and developer files. About a minute.' });
  if (fda && fda.status !== 'granted') out.push({ action: 'go', route: 'permissions', icon: 'key', tone: 'warn', title: 'Full Disk Access is off', detail: 'Some app data can’t be read. Scans will list what was skipped.' });
  if (last && (Date.now() - new Date(last.at)) > 7 * 86400000) out.push({ action: 'quick-start', mode: 'deep', icon: 'refresh', tone: 'accent', title: `Last scan was ${fmt.ago(last.at)}`, detail: 'Caches grow back. A fresh scan shows the current picture.' });
  if (last && last.safe > GB) out.push({ action: S.report ? 'go' : 'quick-start', route: 'results', mode: 'deep', icon: 'sparkle', tone: 'accent', title: `${fmt.bytes(last.safe)} can be cleaned safely`, detail: 'Regenerable caches and temporary files. You still pick each one.' });
  if (last && (last.byCategory?.['developer-cache'] || 0) + (last.byCategory?.['package-manager'] || 0) > 512 * 1024 ** 2) out.push({ action: 'go', route: 'developer', icon: 'code', title: 'Developer caches are large', detail: 'Package-manager and build caches re-download when needed.' });
  if ((S.volume?.free || Infinity) < 0.1 * (S.volume?.total || 0)) out.push({ action: 'go', route: 'storage', icon: 'treemap', tone: 'warn', title: 'Disk is over 90% full', detail: 'See which folders are biggest on the storage map.' });
  out.push({ action: 'go', route: 'duplicates', icon: 'copy', title: 'Look for duplicate files', detail: 'Byte-for-byte matches in Downloads, Desktop, Documents, Pictures, Movies and Music.' });
  out.push({ action: 'go', route: 'large', icon: 'fileBig', title: 'Find large files', detail: 'Files over a size you choose, anywhere in a folder you pick.' });
  return out.slice(0, 4);
}
