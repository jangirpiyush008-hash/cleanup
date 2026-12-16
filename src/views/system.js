// Permissions, scan coverage, activity, settings and the MacBot profile.
import { html, raw } from '../lib/html.js';
import { icon } from '../brand/icons.js';
import * as fmt from '../lib/fmt.js';
import * as activity from '../lib/activity.js';
import { EXPRESSIONS } from '../brand/robot/robot.js';
import { pageHead, loadState } from './shell.js';
import { permBadge, activityList, modeLabel, categoryBars } from './home.js';
import { locationCoverage } from './intel.js';

// ─── Permissions ──────────────────────────────────────────────────
export function permissions(S) {
  const slot = S.data.permissions;
  const head = pageHead({ eyebrow: 'Safety', title: 'Permissions', sub: 'What Mac Cleaner can read, why, and how to change it. MacBot never changes permissions for you.',
    actions: html`<button class="btn btn--secondary" data-action="refresh-permissions">${raw(icon('refresh', 'icon icon--sm'))} Check again</button>` });
  const st = loadState(slot, { what: 'permissions' });
  if (st) return html`${head}${st}`;
  const r = slot.data;
  return html`
    ${head}
    <div class="note">${raw(icon('info', 'icon icon--sm'))}<div>${r.overall_summary}</div></div>
    ${r.permissions.length ? r.permissions.map((p) => html`
      <section class="card card--pad perm">
        <div class="perm__head">
          <span class="perm__icon">${raw(icon(p.status === 'granted' ? 'shieldCheck' : 'key'))}</span>
          <div class="perm__title"><h3>${p.name}</h3><div class="subtle">${p.why}</div></div>
          ${permBadge(p.status)}
        </div>
        ${p.unlocks.length ? html`<div class="perm__unlocks"><div class="eyebrow">With this, MacBot can read</div><ul>${p.unlocks.map((u) => html`<li>${u}</li>`)}</ul></div>` : ''}
        <div class="perm__how">
          <div><div class="eyebrow">To allow</div><p>${p.how_to_enable}</p></div>
          <div><div class="eyebrow">To revoke</div><p>${p.how_to_revoke}</p></div>
        </div>
        <div class="perm__actions">
          ${p.deep_link ? html`<button class="btn btn--secondary btn--sm" data-action="open-permission" data-id="${p.id}">${raw(icon('external', 'icon icon--sm'))} Open System Settings</button>` : ''}
          ${p.requires_relaunch ? html`<span class="subtle">Takes effect after you reopen Mac Cleaner.</span>` : ''}
        </div>
      </section>`) : html`<div class="card empty"><div class="empty__title">Nothing to grant</div><div>This system doesn’t need extra permissions.</div></div>`}`;
}

// ─── Coverage ─────────────────────────────────────────────────────
export function coverage(S) {
  const r = S.report;
  const head = pageHead({ eyebrow: 'Safety', title: 'Scan coverage', sub: 'An honest account of what the last scan read, what it skipped, and why. Unread places are never treated as empty.' });
  if (!r) {
    const last = S.lastScan;
    return html`${head}
      ${last ? html`<div class="note">${raw(icon('info', 'icon icon--sm'))}<div>Detailed coverage is kept only for the scan in memory. Last scan (${fmt.ago(last.at)}): ${last.coverage.inspected.toLocaleString()} paths read, ${last.coverage.skippedPermission.toLocaleString()} blocked by permissions.</div></div>` : ''}
      ${S.data.intel?.status === 'ready' ? locationCoverage(S) : html`<div class="card empty"><div class="empty__title">No scan in memory</div><button class="btn btn--primary" data-action="go" data-route="scan">Run a scan</button></div>`}`;
  }
  const c = r.coverage;
  const total = c.paths_inspected + c.paths_skipped_permission + c.paths_skipped_other;
  const seg = (v, cls, label) => (v > 0 ? html`<span class="stack__seg stack__seg--${cls}" data-css="width:${fmt.pct(v, total).toFixed(2)}%" title="${label}: ${v.toLocaleString()}"></span>` : '');
  const byScanner = {};
  for (const e of r.errors) (byScanner[e.scanner] ||= []).push(e);
  return html`
    ${head}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Paths read</span><b class="num">${c.paths_inspected.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">No permission</span><b class="num">${c.paths_skipped_permission.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Skipped, other</span><b class="num">${c.paths_skipped_other.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Time</span><b class="num">${fmt.duration(c.elapsed_ms)}</b></div>
    </div>
    <section class="card card--pad">
      <div class="card-head"><h3>What was read</h3><span class="subtle">${modeLabel(r.mode)}${c.scanners_cancelled ? ' · stopped early' : ''}</span></div>
      <div class="stack stack--lg" role="img" aria-label="${c.paths_inspected} read, ${c.paths_skipped_permission} no permission, ${c.paths_skipped_other} skipped">
        ${seg(c.paths_inspected, 'safe', 'Read')}${seg(c.paths_skipped_permission, 'review', 'No permission')}${seg(c.paths_skipped_other, 'protected', 'Skipped')}
      </div>
      <div class="legend-row">
        <span><i class="key key--safe"></i>Read</span><span><i class="key key--review"></i>No permission</span><span><i class="key key--protected"></i>Skipped (other)</span>
      </div>
    </section>
    <section class="card">
      <div class="card-head card-head--pad"><h3>Scanners</h3><span class="subtle">${c.scanners_run.length} ran</span></div>
      <div class="list">${c.scanners_run.map((name) => {
        const errs = byScanner[name] || [];
        return html`<div class="row cov-row">${raw(icon(errs.length ? 'info' : 'check', `icon icon--sm ${errs.length ? 'cov-row--warn' : 'scan-log__ok'}`))}<span>${name}</span><span class="subtle">${errs.length ? `${errs.length} location${errs.length === 1 ? '' : 's'} not read` : 'complete'}</span></div>`;
      })}</div>
    </section>
    ${r.errors.length ? html`
      <section class="card">
        <div class="card-head card-head--pad"><h3>Locations not read</h3><span class="subtle">${r.errors.length}</span></div>
        <div class="list">${r.errors.slice(0, 300).map((e) => html`<div class="row skipped__row"><span class="mono">${fmt.shortPath(e.path, S.meta?.home, 70)}</span><span class="subtle">${e.scanner} — ${e.reason}</span></div>`)}</div>
      </section>` : ''}
    ${locationCoverage(S)}`;
}

// ─── History ──────────────────────────────────────────────────────
export function history(S) {
  const s = activity.stats(S.activity);
  return html`
    ${pageHead({ eyebrow: 'Activity', title: 'History', sub: 'Every scan, dry run and cleanup on this Mac. Stored locally; never sent anywhere.',
      actions: S.activity.length ? html`<button class="btn btn--ghost" data-action="clear-history">Clear log</button>` : '' })}
    <div class="storage-stats">
      <div class="card card--pad mini-stat"><span class="subtle">Scans</span><b class="num">${s.scans}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Cleanups</span><b class="num">${s.cleanups}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Items moved to Trash</span><b class="num">${s.itemsMoved.toLocaleString()}</b></div>
      <div class="card card--pad mini-stat"><span class="subtle">Space reclaimed</span><b class="num">${fmt.bytes(s.reclaimed)}</b></div>
    </div>
    <section class="card card--pad">${activityList(S.activity)}</section>
    ${S.lastScan?.byCategory && Object.keys(S.lastScan.byCategory).length ? html`
      <section class="card card--pad"><div class="card-head"><h3>Last scan by category</h3><span class="subtle">${fmt.dateTime(S.lastScan.at)}</span></div>${categoryBars(S.lastScan.byCategory, 10)}</section>` : ''}`;
}

// ─── Settings ─────────────────────────────────────────────────────
export function settings(S) {
  const m = S.meta || {};
  return html`
    ${pageHead({ eyebrow: 'Settings', title: 'Settings' })}
    <section class="card settings">
      <div class="setting">
        <div><div class="setting__title">Appearance</div><div class="subtle">Follow the system, or pick one.</div></div>
        <div class="seg" role="group" aria-label="Appearance">
          ${[['system', 'System', 'monitor'], ['light', 'Light', 'sun'], ['dark', 'Dark', 'moon']].map(([v, l, ic]) => html`
            <button class="seg__btn" aria-pressed="${S.ui.theme === v}" data-action="set-theme" data-theme="${v}">${raw(icon(ic, 'icon icon--sm'))} ${l}</button>`)}
        </div>
      </div>
      <div class="setting">
        <div><div class="setting__title">MacBot animation</div><div class="subtle">Off keeps MacBot still (faces still change). Your system’s Reduce Motion setting is always respected.</div></div>
        <input type="checkbox" class="switch" data-action="toggle-motion" aria-label="MacBot animation" ${S.ui.motion !== 'reduced' ? raw('checked') : ''}>
      </div>
      <div class="setting">
        <div><div class="setting__title">MacBot roams while it works</div><div class="subtle">During scans, cleanups and loading, MacBot flies around the window; when nothing is happening it rests in the corner. It never blocks clicks.</div></div>
        <input type="checkbox" class="switch" data-action="toggle-roam" aria-label="MacBot roams while it works" ${S.ui.roam ? raw('checked') : ''} ${S.ui.motion === 'reduced' ? raw('disabled') : ''}>
      </div>
      <div class="setting">
        <div><div class="setting__title">Sounds</div><div class="subtle">Soft chimes when a scan or cleanup finishes.</div></div>
        <input type="checkbox" class="switch" data-action="toggle-sound" aria-label="Sounds" ${S.ui.sound ? raw('checked') : ''}>
      </div>
      <div class="setting">
        <div><div class="setting__title">MacBot on the desktop</div><div class="subtle">A small transparent MacBot window that floats over your desktop and reacts to real scan and cleanup events. It does not record the screen and needs no extra permissions. Its lasers are only an animation — every move to the Trash is done by the cleanup engine after you confirm.</div></div>
        <input type="checkbox" class="switch" data-action="toggle-companion" aria-label="MacBot on the desktop" ${S.ui.companion ? raw('checked') : ''}>
      </div>
      ${S.ui.companion ? html`
      <div class="setting setting--sub">
        <div><div class="setting__title">Keep MacBot above other windows</div></div>
        <input type="checkbox" class="switch" data-action="toggle-companion-top" aria-label="Keep MacBot above other windows" ${S.ui.companionTop ? raw('checked') : ''}>
      </div>
      <div class="setting setting--sub">
        <div><div class="setting__title">Show MacBot on every desktop (Space)</div></div>
        <input type="checkbox" class="switch" data-action="toggle-companion-spaces" aria-label="Show MacBot on every desktop" ${S.ui.companionSpaces ? raw('checked') : ''}>
      </div>` : ''}
      <div class="setting">
        <div><div class="setting__title">Default large-file size</div><div class="subtle">Used by Smart Scan and Large files.</div></div>
        <div class="seg" role="group" aria-label="Default large-file size">
          ${(S.presets || []).map((p) => html`<button class="seg__btn" aria-pressed="${(S.scanOpts.threshold || 500 * 1024 ** 2) === p.bytes}" data-action="set-threshold" data-bytes="${p.bytes}">${p.label}</button>`)}
        </div>
      </div>
    </section>
    <section class="card settings">
      <div class="setting">
        <div><div class="setting__title">Activity log</div><div class="subtle">${S.activity.length} entries kept on this Mac.</div></div>
        <button class="btn btn--secondary btn--sm" data-action="clear-history" ${S.activity.length ? '' : raw('disabled')}>Clear</button>
      </div>
      <div class="setting">
        <div><div class="setting__title">MacBot progress</div><div class="subtle">${S.progress ? `Level ${S.progress.level} · ${S.progress.xp_total} XP · stored on this Mac.` : 'Not available.'}</div></div>
        <button class="btn ${S.resetArmed ? 'btn--danger' : 'btn--secondary'} btn--sm" data-action="reset-progress" ${S.progress?.xp_total ? '' : raw('disabled')}>${S.resetArmed ? 'Click again to reset' : 'Reset'}</button>
      </div>
      <div class="setting">
        <div><div class="setting__title">Welcome screens</div><div class="subtle">Show the introduction again.</div></div>
        <button class="btn btn--secondary btn--sm" data-action="reset-onboarding">Show</button>
      </div>
    </section>
    <section class="card card--pad about">
      <div class="eyebrow">About</div>
      <p><b>Mac Cleaner</b> ${m.version ? `v${m.version}` : ''} · ${m.platform || ''} ${m.arch || ''} · ${m.scanner_count || '—'} scanners</p>
      <ul class="about__promises">
        <li>${raw(icon('wifiOff', 'icon icon--sm'))} No network access except for update checks and download. No account, no telemetry.</li>
        <li>${raw(icon('eye', 'icon icon--sm'))} Scans are read-only.</li>
        <li>${raw(icon('trash', 'icon icon--sm'))} Cleanup only moves to the Trash, after you confirm.</li>
        <li>${raw(icon('lock', 'icon icon--sm'))} No administrator password, ever.</li>
      </ul>
    </section>
    ${updateCenter(S)}
`;
}

// ─── MacBot profile ───────────────────────────────────────────────
const FACE_STATE = { happy: 'happy', excited: 'discovering', focused: 'inspecting', scanning: 'scanning', thinking: 'thinking', surprised: 'duplicates', success: 'celebrating', warning: 'protected', error: 'error', sleeping: 'sleeping' };

export function robotProfile(S) {
  const p = S.progress;
  const head = pageHead({ eyebrow: 'MacBot', title: 'Your cleanup companion', sub: 'MacBot levels up when you clean carefully: scanning, running a dry run, reviewing your picks and leaving protected data alone. It never depends on how much you delete, and nothing in the app is ever locked behind a level.' });
  if (!p) {
    return html`${head}
      <section class="card profile-hero">
        <div class="profile-hero__robot" data-robot-slot data-robot-state="greeting"></div>
        <div class="profile-hero__body"><div class="empty"><h3>Progress isn’t available</h3><p class="subtle">Mac Cleaner couldn’t open its progress file. Everything else works as usual.</p></div></div>
      </section>${expressions()}`;
  }
  const c = p.counts;
  const got = p.achievements.filter((a) => a.unlocked_at).length;
  const top = p.level >= p.max_level;
  return html`
    ${head}
    <section class="card profile-hero">
      <div class="profile-hero__robot" data-robot-slot data-robot-state="greeting"></div>
      <div class="profile-hero__body">
        <div class="eyebrow">Level ${p.level} of ${p.max_level}</div>
        <div class="level"><span class="level__n num">${p.level}</span>
          <div class="level__bar">
            <div class="level__name">${p.level_name}</div>
            <div class="meter" role="progressbar" aria-label="Progress to the next level" aria-valuemin="0" aria-valuemax="${p.xp_for_level || 1}" aria-valuenow="${top ? 1 : p.xp_into_level}"><span class="meter__fill" data-css="width:${top ? 100 : fmt.pct(p.xp_into_level, p.xp_for_level).toFixed(1)}%"></span></div>
            <div class="subtle num">${top ? `${p.xp_total} XP · top level` : `${p.xp_into_level} / ${p.xp_for_level} XP to level ${p.level + 1}`}</div>
          </div></div>
        <div class="profile-stats">
          <div><b class="num">${c.scans}</b><span class="subtle">scans finished</span></div>
          <div><b class="num">${c.dry_runs}</b><span class="subtle">dry runs</span></div>
          <div><b class="num">${c.careful_cleanups}</b><span class="subtle">careful cleanups</span></div>
        </div>
        <p class="subtle">XP: finished scan 10 (+5 Deep), dry run 15, confirmed cleanup 20 (+10 after a dry run), taking an item back out during review 5. A few per day count.</p>
      </div>
    </section>
    <section class="card card--pad">
      <div class="card-head"><h3>${raw(icon('trophy'))} Achievements</h3><span class="subtle">${got} of ${p.achievements.length}</span></div>
      <div class="achievements">
        ${p.achievements.map((a) => html`<div class="ach ${a.unlocked_at ? 'ach--got' : ''}"><span class="ach__icon">${raw(icon(a.unlocked_at ? 'trophy' : 'lock', 'icon icon--sm'))}</span><div><b>${a.title}</b><div class="subtle">${a.detail}${a.unlocked_at ? html` · ${fmt.ago(a.unlocked_at)}` : ''}</div></div></div>`)}
      </div>
    </section>
    ${expressions()}`;
}

function expressions() {
  return html`
    <section class="card card--pad">
      <div class="card-head"><h3>${raw(icon('robot'))} Expressions</h3><span class="subtle">Tap to preview</span></div>
      <div class="faces">
        ${EXPRESSIONS.map((e) => html`<button class="face-chip" data-action="robot-preview" data-state="${FACE_STATE[e]}"><img src="./brand/robot/faces/face-${e}.png" alt="" width="72" height="48" loading="lazy"><span>${e[0].toUpperCase() + e.slice(1)}</span></button>`)}
      </div>
    </section>`;
}

// ─── Update center (v3.1) ─────────────────────────────────────────
function updateCenter(S) {
  const U = S.upd;
  const m = S.meta || {};
  const pct = U.total ? Math.min(100, Math.round((U.seen / U.total) * 100)) : null;
  const busy = U.phase === 'checking' || U.phase === 'downloading' || U.phase === 'installing';
  let button;
  if (U.phase === 'installed') button = html`<button class="btn btn--primary btn--sm" data-action="restart-app">${raw(icon('refresh', 'icon icon--sm'))} Restart to complete</button>`;
  else if (U.phase === 'available' && U.compatible !== false && S.installLoc?.needs_move) button = html`<button class="btn btn--secondary btn--sm" disabled>Install v${U.version}</button>`;
  else if (U.phase === 'available' && U.compatible !== false) button = html`<button class="btn btn--primary btn--sm" data-action="install-update">${raw(icon('download', 'icon icon--sm'))} Download and install v${U.version}</button>`;
  else button = html`<button class="btn btn--secondary btn--sm" data-action="check-updates" ${busy ? raw('disabled') : ''}>${U.phase === 'checking' ? 'Checking…' : 'Check now'}</button>`;
  return html`
    <section class="card card--pad update-center" aria-labelledby="upd-title">
      <div class="card-head"><h3 id="upd-title">Updates</h3><span class="subtle">Channel: Stable</span></div>
      <dl class="kv">
        <dt>Installed</dt><dd class="num">v${m.version || '—'} · ${m.arch || ''}${m.os_version ? ` · macOS ${m.os_version}` : ''}</dd>
        <dt>Latest</dt><dd class="num">${U.version ? `v${U.version}` : U.phase === 'current' ? `v${m.version} (up to date)` : '—'}${U.date ? ` · released ${fmt.dateTime(Date.parse(U.date))}` : ''}</dd>
        ${U.minOs ? html`<dt>Requires</dt><dd>macOS ${U.minOs} or later${U.compatible === false ? html` — <b>this Mac runs ${m.os_version}; the update can't be installed here</b>` : ''}</dd>` : ''}
        ${U.size ? html`<dt>Download</dt><dd class="num">${fmt.bytes(U.size)}</dd>` : ''}
        <dt>Last check</dt><dd>${U.checkedAt ? fmt.ago(U.checkedAt) : 'never'}</dd>
      </dl>
      ${S.installLoc?.needs_move ? html`<div class="note note--warn">${raw(icon('alert', 'icon icon--sm'))}<div>
        <b>Updates can’t install from here.</b> ${S.installLoc.on_volume ? 'Mac Cleaner is running from the disk image.' : 'macOS is running Mac Cleaner from a temporary, read-only copy because it was opened straight from a download.'}
        Move it to ${S.installLoc.destination ? html`<span class="mono">${S.installLoc.destination.replace(/\/[^/]+$/, '')}</span>` : 'Applications'} — the same as dragging it there in Finder. Your settings and history are kept.
        <div class="update-move"><button class="btn btn--primary btn--sm" data-action="move-to-apps" ${U.moving ? raw('disabled') : ''}>${raw(icon('download', 'icon icon--sm'))} ${U.moving ? 'Moving…' : 'Move to Applications and reopen'}</button></div>
      </div></div>` : ''}
      ${U.notes ? html`<details class="update-notes"><summary>What's new in v${U.version}</summary><pre class="update-notes__body">${U.notes}</pre></details>` : ''}
      ${U.phase === 'downloading' || U.phase === 'installing' ? html`<div class="meter" role="progressbar" aria-valuemin="0" aria-valuemax="100" ${pct != null ? raw(`aria-valuenow="${pct}"`) : ''}><span class="meter__fill ${pct == null ? 'meter__fill--indeterminate' : ''}" data-css="width:${pct ?? 30}%"></span></div>` : ''}
      <div class="setting">
        <div><div class="subtle" aria-live="polite">${U.status || 'Updates are signed. Mac Cleaner checks the signature before installing and refuses anything that does not verify.'}</div>
          ${U.verified ? html`<div class="subtle">${raw(icon('shieldCheck', 'icon icon--sm'))} Signature verified.</div>` : ''}</div>
        ${button}
      </div>
      <div class="setting">
        <div><div class="setting__title">Check automatically</div><div class="subtle">At most once a day, when Mac Cleaner opens. Only the update manifest is fetched; nothing about your Mac is sent.</div></div>
        <input type="checkbox" class="switch" data-action="toggle-autoupdate" aria-label="Check for updates automatically" ${S.ui.autoUpdate ? raw('checked') : ''}>
      </div>
    </section>`;
}
