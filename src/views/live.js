// Performance Center, MacBot Assistant and Automation.
import { html, raw } from '../lib/html.js';
import * as fmt from '../lib/fmt.js';
import { pageHead, loadState } from './shell.js';
import { ico, stat, note, seg, toggle } from './parts.js';

// ─── Performance ──────────────────────────────────────────────────
// One measure per chart, each with its own scale. No second axis.
const W = 600, H = 120;
export const CHARTS = {
  cpu: ['Processor', (n) => fmt.percent(n), 100], memory: ['Memory in use', (n) => fmt.percent(n), 100],
  down: ['Download', fmt.rate], up: ['Upload', fmt.rate], read: ['Disk reads', fmt.rate], write: ['Disk writes', fmt.rate],
};
/** Points → SVG paths. Missing readings break the line instead of reading as 0. */
export function linePaths(values, max, w = W, h = H) {
  const n = values.length;
  const x = (i) => (n < 2 ? w : (i / (n - 1)) * w);
  const y = (v) => h - (Math.min(v, max) / (max || 1)) * (h - 4);
  const runs = [];
  let cur = null;
  values.forEach((v, i) => { if (v == null) { cur = null; return; } if (!cur) runs.push(cur = []); cur.push([x(i).toFixed(1), y(v).toFixed(1)]); });
  return {
    line: runs.map((r) => `M${r.map((p) => p.join(' ')).join('L')}`).join(''),
    area: runs.map((r) => `M${r[0][0]} ${h}L${r.map((p) => p.join(' ')).join('L')}L${r[r.length - 1][0]} ${h}Z`).join(''),
  };
}
function chart(S, p, key) {
  const [label, show, fixed] = CHARTS[key];
  const vals = p.history.map((h) => h[key]);
  const known = vals.filter((v) => v != null);
  const now = known.length ? vals[vals.length - 1] : null;
  if (!known.length) return html`<section class="card card--pad chart"><div class="card-head"><h3>${label}</h3></div><p class="subtle">Unavailable on this system.</p></section>`;
  const max = fixed || Math.max(...known, 1024);
  const { line, area } = linePaths(vals, max);
  const secs = p.history.length > 1 ? Math.round((p.history[p.history.length - 1].at_ms - p.history[0].at_ms) / 1000) : 0;
  return html`<section class="card card--pad chart"><div class="card-head"><h3>${label}</h3><b class="num">${show(now)}</b></div>
    <div class="chart__plot" data-chart="${key}" tabindex="0" role="img" aria-label="${label}: now ${show(now)}, highest ${show(Math.max(...known))} in the last ${secs} seconds">
      <svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none" aria-hidden="true"><path class="chart__area" d="${area}"/><path class="chart__line" d="${line}"/></svg>
      <span class="chart__cursor" hidden></span><span class="chart__tip" hidden></span></div>
    <div class="chart__axis subtle num"><span>${secs ? `${secs} s ago` : 'Collecting readings…'}</span><span>top ${show(max)}</span><span>now</span></div></section>`;
}
const LEVEL = { normal: 'Normal', warning: 'High', critical: 'Critical', nominal: 'Normal', fair: 'Slightly warm', serious: 'Hot, slowed down', critical_t: 'Very hot' };
const yes = (v, a, b) => (v == null ? 'Unavailable' : v ? a : b);
export function performance(S) {
  const slot = S.data.perf;
  const head = pageHead({ eyebrow: 'Performance', title: 'What your Mac is doing now', sub: 'Read from macOS every two seconds while this screen is open. MacBot never quits an app for you.' });
  const st = loadState(slot, { what: 'system activity' });
  if (st) return html`${head}${st}`;
  const p = slot.data;
  const b = p.battery;
  const up = p.uptime_secs, days = Math.floor(up / 86400), hours = Math.floor((up % 86400) / 3600);
  const programs = p[S.perfSort === 'memory' ? 'by_memory' : 'by_cpu'];
  return html`
    ${head}
    ${p.warmed_up ? '' : note('Taking a first reading. Processor and speed figures need two.')}
    <div class="storage-stats">
      ${stat('Processor', p.warmed_up ? fmt.percent(p.cpu_total) : 'Measuring…', p.cpu_name)}
      ${stat('Memory', fmt.bytes(p.memory_used), `of ${fmt.bytes(p.memory_total)}`)}
      ${stat('Memory pressure', p.memory_pressure ? LEVEL[p.memory_pressure] : 'Unavailable', p.swap_total ? `${fmt.bytes(p.swap_used)} swapped to disk` : 'no swap in use')}
      ${stat('Heat', p.thermal ? (p.thermal === 'critical' ? LEVEL.critical_t : LEVEL[p.thermal]) : 'Unavailable', 'as macOS reports it')}
      ${stat('Time since start', `${days ? `${days} d ` : ''}${hours} h`, fmt.count(p.process_count, 'process', 'processes'))}
    </div>
    <div class="grid-2">${Object.keys(CHARTS).map((k) => chart(S, p, k))}</div>
    <details class="card tool" data-key="perf-table"><summary class="tool__sum tool__sum--plain"><b>Readings as a table</b></summary><div class="table-wrap"><table class="table"><thead><tr><th>Time</th>${Object.values(CHARTS).map((c) => html`<th>${c[0]}</th>`)}</tr></thead>
      <tbody>${p.history.slice(-15).reverse().map((h) => html`<tr><td class="num">${new Date(h.at_ms).toLocaleTimeString()}</td>${Object.entries(CHARTS).map(([k, c]) => html`<td class="num">${c[1](h[k])}</td>`)}</tr>`)}</tbody></table></div></details>
    <section class="card"><div class="card-head card-head--pad"><h3>Apps and processes</h3>${seg('Sort by', 'perf-sort', S.perfSort, [['cpu', 'Processor'], ['memory', 'Memory']])}</div>
      <div class="table-wrap"><table class="table"><thead><tr><th>Name</th><th>Processes</th><th>Processor</th><th>Memory</th></tr></thead><tbody>${programs.map((x) => html`<tr><td>${x.name}${x.is_app ? '' : html` <span class="subtle">background</span>`}</td><td class="num">${x.processes}</td><td class="num">${p.warmed_up ? fmt.percent(x.cpu, 1) : '…'}</td><td class="num">${fmt.bytes(x.memory)}</td></tr>`)}</tbody></table></div>
      <div class="card-foot subtle">Processor share is of one core, so a busy app can pass 100%. To quit one, use the app itself or Activity Monitor.${p.suspended?.length ? ` Suspended right now: ${p.suspended.join(', ')}.` : ''} macOS doesn’t tell other apps which ones aren’t responding; Activity Monitor shows that.</div></section>
    <div class="grid-2">
      <section class="card card--pad"><div class="card-head"><h3>Battery</h3></div>${b ? html`<dl class="kv"><dt>Charge</dt><dd>${fmt.percent(b.percent)}</dd><dt>Power</dt><dd>${yes(b.on_ac, 'Plugged in', 'On battery')}${b.charging ? ', charging' : ''}</dd><dt>Health</dt><dd>${fmt.percent(b.health_percent)}</dd><dt>Cycles</dt><dd>${b.cycles ?? 'Unavailable'}</dd><dt>Temperature</dt><dd>${b.temperature_c == null ? 'Unavailable' : `${b.temperature_c.toFixed(1)} °C`}</dd></dl>` : html`<p class="subtle">No battery was reported.</p>`}</section>
      <section class="card card--pad"><div class="card-head"><h3>Disks</h3></div>${p.volumes.map((v) => volume(v))}${drive(S.data.drive)}</section>
    </div>`;
}
function drive(slot) {
  if (!slot || slot.status === 'loading') return '';
  const d = slot.data;
  const smart = { verified: 'No problem reported', failing: 'The drive reports it is failing. Back up now.' }[d?.smart] || 'Unavailable';
  return html`<dl class="kv"><dt>Drive health</dt><dd>${d?.smart === 'failing' ? html`<b class="text-warn">${smart}</b>` : smart}</dd>${d?.name ? html`<dt>Startup drive</dt><dd>${d.name}${d.solid_state == null ? '' : d.solid_state ? ', solid state' : ', hard disk'}</dd>` : ''}</dl>`;
}
function volume(v) {
  const totalB = v.total_bytes, free = v.available_bytes;
  if (!totalB) return html`<p class="subtle">${v.name || v.mount_point}: Unavailable</p>`;
  const used = totalB - free;
  return html`<div class="vol-line"><div class="two"><b>${v.name || v.mount_point || 'Disk'}</b><span class="subtle num">${fmt.bytes(free)} free of ${fmt.bytes(totalB)}</span></div><div class="meter"><span class="meter__fill" data-css="width:${fmt.pct(used, totalB).toFixed(1)}%"></span></div></div>`;
}

// ─── Assistant ────────────────────────────────────────────────────
const TRY = ['Why is my storage full?', 'How much can I safely clean?', 'Show my largest applications', 'Find duplicate photos', 'Which folders are growing?', 'Show Xcode files', 'Why is my Mac slow?', 'Which apps use the most memory?'];
const val = (r) => (r.value == null ? '' : r.unit === 'bytes' ? fmt.bytes(r.value) : r.unit === 'percent' ? `${r.value}%` : r.value.toLocaleString());
export function assistant(S) {
  return html`
    ${pageHead({ eyebrow: 'MacBot Assistant', title: 'Ask about this Mac', sub: 'Works on this Mac with a fixed list of questions, not an online AI. It can only look things up; moving anything still needs your review.',
      actions: S.chat.length ? html`<button class="btn btn--ghost" data-action="chat-clear">Clear</button>` : '' })}
    <section class="chat" aria-live="polite">
      ${S.chat.length ? '' : html`<div class="card chat-hello"><div class="chat-hello__robot" data-robot-slot data-robot-state="greeting"></div><div><h3>Try one of these</h3><div class="chips">${TRY.map((q) => html`<button class="chip" data-action="ask" data-q="${q}">${q}</button>`)}</div></div></div>`}
      ${S.chat.map((m, n) => html`<div class="bubble bubble--me">${m.q}</div><div class="card card--pad answer">${m.a ? reply(m, n) : html`<div class="spinner"></div>`}</div>`)}
    </section>
    <form class="ask" data-form="ask"><input class="input" data-input="chat-text" value="${S.chatText}" placeholder="Ask MacBot something" aria-label="Ask MacBot something" maxlength="300" autocomplete="off"><button class="btn btn--primary" data-action="ask" ${S.chatText.trim() ? '' : raw('disabled')}>Ask</button></form>`;
}
function reply(m, n) {
  const a = m.a;
  return html`<p>${a.text}</p>
    ${a.rows.length ? html`<div class="list answer__rows">${a.rows.map((r) => html`<div class="row two"><span><b>${r.label}</b>${r.note ? html`<span class="subtle"> ${r.note}</span>` : ''}</span><span class="num">${val(r)}</span></div>`)}</div>` : ''}
    ${a.actions.length ? html`<div class="answer__actions">${a.actions.map((x, k) => html`<button class="btn ${k ? 'btn--ghost' : 'btn--secondary'} btn--sm" data-action="chat-act" data-n="${n}" data-k="${k}" ${m.busy ? raw('disabled') : ''}>${x.label}</button>`)}</div>` : ''}
    ${a.source ? html`<p class="subtle answer__source">${a.source}</p>` : ''}`;
}

// ─── Automation ───────────────────────────────────────────────────
const AUTO = [
  ['disk-space', 'disk_space', 'Low disk space', 'Checks free space every hour.', 'disk_percent', [[5, 'Under 5%'], [10, 'Under 10%'], [20, 'Under 20%']]],
  ['reminder', 'reminder', 'Scan reminder', 'Reminds you to run a scan at the interval you choose.', 'reminder_days', [[7, '7 days'], [14, '14 days'], [30, '30 days']]],
  ['storage', 'storage', 'Storage review', 'Measures storage, then reports growing folders and large files.', 'storage_days', [[7, 'Weekly'], [30, 'Monthly']]],
  ['developer', 'developer', 'Developer review', 'Measures developer caches and build output.', 'developer_days', [[7, 'Weekly'], [30, 'Monthly']]],
];
export function automation(S) {
  const slot = S.data.automation;
  const head = pageHead({ eyebrow: 'Automation', title: 'Checks that run for you', sub: 'They only look and report. Nothing is ever cleaned on a schedule.' });
  const st = loadState(slot, { what: 'your schedule' });
  if (st) return html`${head}${st}`;
  const { settings: s, tasks, notices, background: bg } = slot.data;
  return html`${head}
    ${note(bg?.enabled ? 'Checks also run while MacBot is closed: macOS starts them once an hour, and you see a small notice if there is something to report.' : 'Checks run while MacBot is open. If one is due while it’s closed, it runs the next time you open it.')}
    <section class="card settings">${AUTO.map(([id, k, t, d, unit, opts]) => {
      const x = tasks.find((y) => y.id === id) || {};
      return html`<div class="setting"><div><div class="setting__title">${t}</div><div class="subtle">${d} ${x.last_run ? `Last ran ${fmt.agoSecs(x.last_run)}.` : ''} ${s[k] && x.next_run ? `Next: ${x.next_run * 1000 <= Date.now() ? 'within a few minutes' : fmt.dateTime(x.next_run * 1000)}.` : ''}</div></div>
        <div class="setting__side">${s[k] ? html`<div class="seg" role="group" aria-label="${t}">${opts.map(([v, l]) => html`<button class="seg__btn" aria-pressed="${s[unit] === v}" data-action="auto-set" data-k="${unit}" data-v="${v}">${l}</button>`)}</div>` : ''}${toggle('auto-toggle', s[k], t, `data-k="${k}"`)}</div></div>`;
    })}
      ${bg?.supported ? html`<div class="setting"><div><div class="setting__title">Also check while MacBot is closed</div><div class="subtle">${bg.reason && !bg.enabled ? bg.reason : 'Adds one small schedule file for macOS. Turning this off removes it.'}</div></div>${bg.reason && !bg.enabled ? '' : toggle('background-toggle', bg.enabled, 'Also check while MacBot is closed')}</div>` : ''}
      <div class="setting"><div><div class="setting__title">App updates</div><div class="subtle">Checks once a day for a new version of this app.</div></div>${toggle('toggle-autoupdate', S.ui.autoUpdate, 'Check for app updates')}</div>
    </section>
    <section class="card"><div class="card-head card-head--pad"><h3>Reports</h3><span class="subtle">${notices.length}</span></div>
      ${notices.length ? html`<div class="list">${notices.map((n) => html`<div class="row notice"><span class="item__icon">${ico(n.severity === 'warning' ? 'alert' : 'info')}</span><div class="item__main"><div class="item__name">${n.title}${n.seen ? '' : html` <span class="badge badge--accent badge--plain">New</span>`}</div><div class="subtle">${n.detail}</div></div><span class="subtle">${fmt.ago(n.at)}</span></div>`)}</div>` : html`<div class="card-body subtle">Reports from your checks appear here.</div>`}</section>`;
}
