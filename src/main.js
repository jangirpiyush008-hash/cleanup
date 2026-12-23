// Mac Cleaner — desktop app entry (Phase 11 redesign).
//
// Plain ES modules, no framework. One state object, one render function
// per screen, one delegated action dispatcher. Every number shown comes
// from the Rust core over Tauri IPC (lib/ipc.js); nothing is simulated.

import { api, listen, emit, pickFolder, reveal, hasTauri } from './lib/ipc.js';
import { html, raw } from './lib/html.js';
import * as fmt from './lib/fmt.js';
import * as activity from './lib/activity.js';
import { icon } from './brand/icons.js';
import { shell, nav } from './views/shell.js';
import * as home from './views/home.js';
import * as scanV from './views/scan.js';
import * as data from './views/data.js';
import * as sys from './views/system.js';
import * as intelV from './views/intel.js';
import * as manage from './views/manage.js';
import * as liveV from './views/live.js';
import * as records from './views/records.js';
import { privacy } from './views/privacy.js';
import { active, getSet, selected, canSelect, putSet, dropMoved, leavesNoCopy, leavesNoPeer } from './lib/sets.js';
import { collect, filter } from './lib/search.js';
import { createRobotHost } from './lib/robot-host.js';
import * as sfx from './lib/sfx.js';

// ─── State ────────────────────────────────────────────────────────
const KEY = { onboarded: 'mc.onboarding.seen', theme: 'mc.theme', sound: 'mc.sound', motion: 'mc.robotMotion', roam: 'mc.robotRoam', threshold: 'mc.largeThreshold',
  companion: 'mc.companion', companionTop: 'mc.companion.top', companionSpaces: 'mc.companion.spaces', autoUpdate: 'mc.update.auto', updateChecked: 'mc.update.lastCheck', updatePending: 'mc.update.pending', perf: 'mc.performance' };
const pref = (k, d) => { try { return localStorage.getItem(k) ?? d; } catch { return d; } };
const setPref = (k, v) => { try { localStorage.setItem(k, v); } catch { /* ignore */ } };

const S = {
  route: pref(KEY.onboarded, '0') === '1' ? 'dashboard' : 'onboarding',
  onboardStep: 0,
  meta: null,
  volume: null,
  permissions: null,
  presets: [],
  scanOpts: { mode: 'deep', root: null, threshold: Number(pref(KEY.threshold, 0)) || null, performance: pref(KEY.perf, 'balanced'), includeExternal: false },
  scanning: false,
  live: null,
  report: null,
  selection: new Set(),
  expanded: new Set(),
  showAllProtected: false,
  appsRunning: {},
  preflight: null,
  modal: null,
  cleaningCount: 0,
  cleanup: null,
  activity: [],
  lastScan: null,
  progress: null,    // MacBot level/XP/achievements from the SQLite store
  data: {},          // per-screen backend reports: { status, data, error }
  ui: { theme: pref(KEY.theme, 'system'), sound: pref(KEY.sound, '0') === '1', motion: pref(KEY.motion, 'full'), roam: pref(KEY.roam, '1') !== '0',
    companion: pref(KEY.companion, '0') === '1', companionTop: pref(KEY.companionTop, '1') !== '0', companionSpaces: pref(KEY.companionSpaces, '0') === '1',
    autoUpdate: pref(KEY.autoUpdate, '1') !== '0' },
  // v3.1: storage intelligence (discovery engine)
  intelOpts: { scope: 'deep', root: null, performance: pref(KEY.perf, 'balanced'), include_external: false },
  intelLive: null,       // last mc:discovery-progress payload
  intelPaused: false,
  intelEvents: [],       // last mc:discovery-event payloads (live log)
  intelCat: null,
  folderOpts: { sort: 'size', type: 'all', hidden: true },
  hiddenFilter: 'all',
  appTab: 'apps',
  ccTab: 'safe',
  recheck: {},           // path -> { ok, text } from a targeted re-check
  cleanLive: null,       // per-item cleanup progress from mc:cleanup-item
  installLoc: null,      // { needs_move, translocated, on_volume, destination }
  upd: { phase: 'idle', status: '', version: null, date: null, notes: '', minOs: null, compatible: null, size: null, total: 0, seen: 0, verified: false, checkedAt: Number(pref(KEY.updateChecked, 0)) || null },
  appSel: null,
  storageRoot: null,
  dupTab: 'exact',
  dupRoot: null, // Phase 13: null = personal folders
  mediaRoot: null,
  // v4: every reviewable set besides the scan (uninstall, artifacts, dup).
  // The backend keeps the real items; see lib/sets.js.
  sets: {},
  flow: 'scan',
  resFilter: { q: '', risk: '', scanner: '', minSize: 0, age: 0 },
  find: { q: '', kind: 'all', minSize: 0, age: 0, risk: '', scanner: '', app: '', volume: '', type: '', sort: 'size' },
  intelFind: { q: '', type: '', sort: 'size' },
  appOpts: { q: '', filter: 'all', sort: 'size' },
  dupShown: 40,
  nearLevel: 6,
  devTab: 'storage',
  taskAsk: null, taskBusy: null, taskResults: {},
  perfSort: 'cpu',
  chat: [], chatText: '',
  histTab: 'cleanups', histOpen: null, clearArmed: null,
  ruleApp: '',
  open: new Set(), // <details data-key> kept open across renders
};
window.__mc = S; // handy in devtools; holds nothing that isn't already on screen

applyTheme();
sfx.setEnabled(S.ui.sound);
const robot = createRobotHost({ reducedMotion: () => S.ui.motion === 'reduced', roamEnabled: () => S.ui.roam });

// ─── Rendering ────────────────────────────────────────────────────
const VIEWS = {
  onboarding: home.onboarding,
  dashboard: home.dashboard,
  scan: (s) => (s.scanning ? scanV.scanning(s) : scanV.scanSetup(s)),
  results: scanV.results,
  review: scanV.review,
  cleaning: scanV.cleaning,
  done: scanV.done,
  storage: data.storage,
  large: data.large,
  duplicates: data.duplicates,
  media: data.media,
  apps: manage.appManager,
  app: manage.appInfo,
  'app-data': data.appDetail,
  uninstall: manage.uninstall,
  whatsapp: data.whatsapp,
  messaging: data.messaging,
  browsers: data.browsers,
  developer: manage.developerCenter,
  maintenance: manage.maintenance,
  performance: liveV.performance,
  assistant: liveV.assistant,
  automation: liveV.automation,
  growth: records.growth,
  search: records.searchView,
  permissions: sys.permissions,
  privacy,
  coverage: sys.coverage,
  history: records.history,
  settings: sys.settings,
  robot: sys.robotProfile,
  intel: intelV.intel,
  'intel-cat': intelV.intelCategory,
  folder: intelV.folder,
  'system-data': intelV.systemData,
  hidden: intelV.hidden,
  'app-storage': intelV.appStorage,
  drives: intelV.drives,
  'cleanup-center': intelV.cleanupCenter,
};

// Phase 14: the app's CSP allows no inline style attributes. Views write
// dynamic sizes (bar widths, treemap tiles) as data-css="…", and this
// applies them through the CSSOM, which the CSP permits. Values come only
// from numbers the views compute, never from file names.
function applyInlineCss(root) {
  root.querySelectorAll('[data-css]').forEach((el) => {
    el.style.cssText = el.dataset.css;
    el.removeAttribute('data-css');
  });
}

let mounted = false;
function render() {
  const app = document.getElementById('app');
  if (!mounted) { app.innerHTML = String(shell()); mounted = true; }
  document.body.dataset.route = S.route;
  app.classList.toggle('is-onboarding', S.route === 'onboarding');

  const focus = focusKey(document.activeElement);
  const lvl = S.progress?.level || null;
  const fresh = (S.data.automation?.data?.notices || []).filter((x) => !x.seen).length;
  const n = nav(S.route, { scanning: S.scanning, level: lvl, notices: fresh });
  document.getElementById('nav').innerHTML = String(html`${n.nav}`);
  document.getElementById('nav-foot').innerHTML = String(n.foot);

  const view = document.getElementById('view');
  const fn = VIEWS[S.route] || home.dashboard;
  view.innerHTML = String(fn(S));
  document.getElementById('modal-root').innerHTML = S.modal === 'confirm' ? String(scanV.confirmModal(S)) : S.modal === 'task' ? String(manage.taskModal(S)) : '';
  view.querySelectorAll('details[data-key]').forEach((el) => { el.open = S.open.has(el.dataset.key); });

  // indeterminate checkboxes can only be set from JS
  view.querySelectorAll('[data-indeterminate]').forEach((el) => { el.indeterminate = true; });
  applyInlineCss(document.getElementById('app'));
  robot.attach(view);
  hydratePreviews(view);
  if (S.modal) {
    if (!document.querySelector('#modal-root').contains(document.activeElement)) document.querySelector('#modal-root [autofocus]')?.focus();
  } else restoreFocus(focus);
}

// Rendering replaces the page, so remember which control had focus and give
// it back. Without this, keyboard users would start over after every click.
function focusKey(el) {
  if (!el || !el.dataset || !(el.dataset.action || el.dataset.input || el.dataset.chart)) return null;
  return { tag: el.tagName, data: { ...el.dataset }, value: el.dataset.input ? el.value : null, at: el.selectionStart ?? null };
}
function restoreFocus(f) {
  if (!f || (document.activeElement && document.activeElement !== document.body)) return;
  const attrs = Object.entries(f.data).filter(([k]) => k !== 'indeterminate');
  const el = [...document.getElementsByTagName(f.tag)].find((x) => attrs.every(([k, v]) => x.dataset[k] === v));
  if (!el || el.disabled) return;
  el.focus({ preventScroll: true });
  if (f.at != null && el.setSelectionRange) { try { el.setSelectionRange(f.at, f.at); } catch { /* not a text field */ } }
}

// Thumbnails come from the backend as bytes, only for files it listed in a
// duplicate report. They are shown through blob: URLs and never written out.
const previews = new Map();
function hydratePreviews(view) {
  view.querySelectorAll('[data-preview]').forEach((el) => {
    const path = el.dataset.preview;
    const show = (url) => { if (url && el.isConnected) { const im = new Image(); im.src = url; im.alt = ''; el.replaceChildren(im); } };
    if (previews.has(path)) return show(previews.get(path));
    previewSeen.observe(el);
  });
}
const previewSeen = new IntersectionObserver((es) => es.filter((e) => e.isIntersecting).forEach(({ target }) => {
  previewSeen.unobserve(target);
  const path = target.dataset.preview;
  if (previews.has(path)) return;
  previews.set(path, null);
  api.imagePreview(path).then((b) => {
    const url = URL.createObjectURL(new Blob([b instanceof ArrayBuffer ? b : new Uint8Array(b)], { type: 'image/jpeg' }));
    previews.set(path, url);
    if (previews.size > 600) { const [k, u] = previews.entries().next().value; previews.delete(k); if (u) URL.revokeObjectURL(u); }
    document.querySelectorAll('[data-preview]').forEach((el) => { if (el.dataset.preview === path) { const im = new Image(); im.src = url; im.alt = ''; el.replaceChildren(im); } });
  }).catch(() => { /* no preview: the empty frame stays */ });
}), { rootMargin: '200px' });

function go(route, { keepScroll = false } = {}) {
  if (route === 'scan-new') { route = 'scan'; }
  const changed = S.route !== route;
  S.route = route;
  S.modal = null;
  onEnter(route);
  render();
  if (changed && !keepScroll) {
    const main = document.getElementById('main');
    main.scrollTop = 0;
    main.focus({ preventScroll: true });
  }
}

// Lazy-load each data screen's report the first time it is opened.
const LOADERS = {
  apps: ['appList', () => api.appList()],
  app: ['appList', () => api.appList()],
  'app-data': ['apps', () => api.apps()],
  maintenance: ['maintenance', () => api.maintenanceCatalog()],
  settings: ['settings', () => api.settings()],
  search: ['volumes', () => api.volumes()],
  dashboard: ['status', () => api.performanceSample()],
  whatsapp: ['whatsapp', () => api.whatsapp()],
  messaging: ['messaging', () => api.messaging()],
  browsers: ['browsers', () => api.browsers()],
  media: ['media', () => api.media(S.mediaRoot)],
  permissions: ['permissions', () => api.permissions()],
  privacy: ['security', () => api.security()],
  performance: ['drive', () => api.driveHealth()],
  drives: ['volumes', () => api.volumes()],
};
function onEnter(route) {
  if (!S.scanning) {
    const st = { review: 'awaiting', results: 'happy', permissions: 'idle', coverage: 'happy' }[route];
    robot.setState(st || 'idle');
  }
  const l = LOADERS[route];
  if (l && !S.data[l[0]]) load(l[0], l[1]);
  if (route === 'review') { S.preflight = null; checkRunningApps(); }
  if (!hasTauri()) return;
  if (route === 'performance') pollPerformance();
  if (route === 'developer') loadDev();
  if (route === 'history') loadHistory();
  if (route === 'growth') load('growth', () => api.storageGrowth(1));
  if (route === 'automation') load('automation', () => api.automation(), (d) => { if (d.notices.some((x) => !x.seen)) api.automationSeen().catch(() => {}); });
  if (route === 'dashboard' && !S.data.automation) load('automation', () => api.automation());
  if (route === 'coverage' && S.lastScan) recordUi('coverage_viewed');
  if (route === 'scan' && !S.presets.length) api.largeFilePresets().then((p) => { S.presets = p; render(); }).catch(() => {});
  if (route === 'duplicates' && !S.data.duplicates) loadDuplicates();
  if (route === 'storage' && !S.data.storage) loadStorage(null);
}

// While a screen's data loads MacBot is "inspecting" (it roams the window in
// companion mode); when the real result lands it settles back down.
// Phase 13: every report runs as a named backend task, so the loading card
// can stop it (cancel_task) and "Try again" re-runs exactly the same call.
const QUIET_LOADS = new Set(['permissions', 'security', 'drive', 'volumes', 'status', 'automation', 'settings', 'histSessions', 'histTotals', 'histItems', 'growth', 'signature', 'maintenance']);
const STOPPABLE = new Set(['apps', 'whatsapp', 'messaging', 'browsers', 'media', 'duplicates', 'near', 'storage']);
// Slots whose backend task has another name.
const TASK_NAME = { appList: 'apps', uninstall: 'uninstall', devUsage: 'developer', artifacts: 'artifacts' };
const RUNS = {};
let loadSeq = 0;
async function load(key, fn, after) {
  const visible = !QUIET_LOADS.has(key);
  const token = ++loadSeq;
  RUNS[key] = { fn, after };
  S.data[key] = { status: 'loading', key, task: STOPPABLE.has(key) ? key : TASK_NAME[key] || null, token };
  if (visible && !S.scanning) robot.setState('inspecting');
  render();
  let d;
  try {
    d = await fn();
  } catch (e) {
    if (S.data[key]?.token !== token) return; // stopped or superseded
    const msg = e?.message || String(e);
    S.data[key] = msg === 'cancelled' ? { status: 'stopped', key } : { status: 'error', key, error: msg };
    if (visible && !S.scanning) robot.setState('idle');
    render();
    return;
  }
  if (S.data[key]?.token !== token) return; // a late result after Stop is dropped
  S.data[key] = { status: 'ready', key, data: d };
  if (key === 'permissions') S.permissions = d;
  if (visible && !S.scanning) robot.setState('happy');
  after?.(d);
  render();
}

function stopTask(key) {
  if (key === 'intel') {
    // The discovery engine stops between folders and returns a partial
    // report flagged `cancelled`, which is kept and shown as partial.
    if (S.data.intel?.status === 'loading') api.cancelTask('intelligence').catch(() => {});
    return;
  }
  const slot = S.data[key];
  if (!slot || slot.status !== 'loading' || !slot.task) return;
  S.data[key] = { status: 'stopped', key };
  if (!S.scanning) robot.setState('idle');
  render();
  const stop = slot.task === 'scan' ? api.cancelScan() : api.cancelTask(slot.task);
  if (key === 'volumes') return;
  stop.catch(() => { /* the result is dropped either way */ });
}

function retryTask(key) {
  if (key === 'large') return runLargeScan();
  const r = RUNS[key];
  if (r) load(key, r.fn, r.after);
}

function onDuplicates(d) {
  if ((d.report || d).groups?.length && S.route === 'duplicates') robot.react('duplicates');
}
function loadDuplicates() { const root = S.dupRoot; S.dupShown = 40; delete S.sets.dup; load('duplicates', () => api.duplicateReview(null, root), (d) => { putSet(S, 'dup', d.set, 'duplicates'); onDuplicates(d); }); }
function loadNear() { const root = S.dupRoot, level = S.nearLevel; S.dupShown = 40; delete S.sets.near; load('near', () => api.similarReview(level, root), (d) => { putSet(S, 'near', d.set, 'duplicates', { peers: d.peers }); onDuplicates(d); }); }

// ─── v4 loads ─────────────────────────────────────────────────────
function loadDev(force) {
  const [key, fn, after] = {
    storage: ['devUsage', () => api.developerUsage()],
    artifacts: ['artifacts', () => api.developerArtifacts(), (d) => putSet(S, 'artifacts', d.set, 'developer')],
    services: ['devServices', () => api.developerServices()],
  }[S.devTab] || [];
  if (key && (force || !S.data[key])) load(key, fn, after);
}
function loadHistory() {
  if (S.histTab === 'totals') load('histTotals', () => api.historyTotals());
  else if (S.histTab === 'cleanups') { S.histOpen = null; load('histSessions', () => api.historySessions(200)); }
}
function openUninstall(path) {
  S.appSel = path;
  delete S.sets.uninstall;
  load('uninstall', () => api.uninstallPlan(path), (v) => putSet(S, 'uninstall', v, 'uninstall'));
  go('uninstall');
}
// Sampling stops as soon as the screen is left or the window is hidden.
let polling = false;
async function pollPerformance() {
  if (polling) return;
  polling = true;
  if (!S.data.perf) S.data.perf = { status: 'loading', key: 'perf' };
  while (S.route === 'performance') {
    if (!document.hidden) {
      try { S.data.perf = { status: 'ready', key: 'perf', data: await api.performanceSample() }; }
      catch (e) { S.data.perf = { status: 'error', key: 'perf', error: e?.message || String(e) }; }
      if (S.route !== 'performance') break;
      if (!S.modal) render();
      redrawCursor();
      if (S.data.perf.status === 'error') break;
    }
    await new Promise((r) => setTimeout(r, S.data.perf.data?.warmed_up ? 2000 : 900));
  }
  polling = false;
}
listen('mc:notice', async (n) => {
  toast(n.title);
  try { S.data.automation = { status: 'ready', key: 'automation', data: await api.automation() }; render(); } catch { /* shown on the next visit */ }
});

// Chart readout: pointer or arrow keys.
let cursor = null; // { key, i }
function redrawCursor() {
  document.querySelectorAll('[data-chart]').forEach((el) => {
    const on = cursor?.key === el.dataset.chart, h = S.data.perf?.data?.history || [];
    const [line, tip] = el.querySelectorAll('.chart__cursor, .chart__tip');
    line.hidden = tip.hidden = !on || !h.length;
    if (!on || !h.length) return;
    cursor.i = Math.max(0, Math.min(h.length - 1, cursor.i));
    const x = h.length < 2 ? 100 : (cursor.i / (h.length - 1)) * 100;
    line.style.left = `${x}%`; tip.style.left = `${Math.max(12, Math.min(88, x))}%`;
    tip.textContent = `${new Date(h[cursor.i].at_ms).toLocaleTimeString()} · ${liveV.CHARTS[cursor.key][1](h[cursor.i][cursor.key])}`;
  });
}
document.addEventListener('pointermove', (ev) => {
  const el = ev.target.closest?.('[data-chart]');
  if (!el) { if (cursor && !document.activeElement?.dataset?.chart) { cursor = null; redrawCursor(); } return; }
  const b = el.getBoundingClientRect(), n = S.data.perf?.data?.history.length || 1;
  cursor = { key: el.dataset.chart, i: Math.round(((ev.clientX - b.left) / b.width) * (n - 1)) };
  redrawCursor();
});

async function ask(q) {
  const text = String(q || '').trim();
  if (!text) return;
  const m = { q: text, a: null };
  S.chat.push(m); S.chatText = '';
  if (S.chat.length > 30) S.chat.shift();
  await answer(m);
}
async function answer(m) {
  render();
  try { m.a = await api.ask(m.q, S.selection.size); }
  catch (e) { m.a = { text: `That didn’t work: ${e?.message || e}`, rows: [], actions: [] }; }
  render();
  const main = document.getElementById('main');
  if (S.route === 'assistant') main.scrollTop = main.scrollHeight;
}
/** Buttons under an answer. The backend sends one of four kinds; nothing
 *  here can move a file, only open the review where the person confirms. */
async function chatAction(m, a) {
  if (a.kind === 'open') return go(a.route);
  if (a.kind === 'preview' || a.kind === 'confirm-selection') {
    if (a.kind === 'preview') {
      if (S.report?.session_id !== a.session_id) return toast('That scan is no longer in memory. Ask again after a new scan.');
      const ids = new Set(a.item_ids);
      S.selection = new Set(S.report.items.filter((i) => ids.has(i.id) && canSelect(i)).map((i) => i.id));
    }
    S.flow = 'scan';
    go('review');
    if (S.selection.size) await runPreflight();
    return;
  }
  if (a.kind !== 'need') return;
  m.busy = true; render();
  try {
    if (a.what === 'scan') { S.scanOpts.mode = 'deep'; S.scanOpts.root = null; await startScan(); }
    else if (a.what === 'storage') await runIntel();
    else if (a.what === 'apps') await load('appList', () => api.appList());
    else if (a.what === 'developer') await load('devUsage', () => api.developerUsage());
  } finally { m.busy = false; }
  go('assistant');
  await answer(m);
}

const armClear = (what) => { S.clearArmed = what; render(); setTimeout(() => { if (S.clearArmed === what) { S.clearArmed = null; render(); } }, 4000); };
async function saveSettings(change) {
  const c = structuredClone(S.data.settings?.data || await api.settings());
  change(c);
  try { S.data.settings = { status: 'ready', key: 'settings', data: await api.saveSettings(c) }; }
  catch (e) { toast(e?.message || String(e), 'error'); return false; }
  // A new rule may cover something already listed or ticked. Lists built
  // before it are dropped; the backend re-checks every item regardless.
  if (S.report) { S.report = null; S.selection.clear(); toast('Saved. Run a new scan to see results with these settings.'); }
  S.sets = {};
  ['duplicates', 'near', 'artifacts', 'uninstall', 'appList'].forEach((k) => delete S.data[k]);
  render();
  return true;
}
async function saveAutomation(change) {
  const c = { ...S.data.automation.data.settings };
  change(c);
  S.data.automation = { status: 'ready', key: 'automation', data: await api.saveAutomation(c) };
  render();
}

// Phase 13: duplicates and media can look at one chosen folder instead of
// the personal folders. Changing it drops the old results and re-reads.
function setDupRoot(root) {
  S.dupRoot = root;
  delete S.data.duplicates; delete S.data.near;
  if (S.dupTab === 'similar') loadNear(); else loadDuplicates();
}
function setMediaRoot(root) {
  S.mediaRoot = root;
  const r = root;
  load('media', () => api.media(r));
}

function loadStorage(root, depth) {
  S.storageRoot = root;
  load('storage', () => api.storage(root, depth || 3, 12), () => robot.setState('happy'));
  robot.setState('scanning');
}

// ─── Toasts ───────────────────────────────────────────────────────
function toast(msg, kind = 'info') {
  const el = document.createElement('div');
  el.className = `toast ${kind === 'error' ? 'toast--error' : ''}`;
  el.innerHTML = String(html`${raw(icon(kind === 'error' ? 'alert' : kind === 'success' ? 'trophy' : 'info', 'icon icon--sm'))}<div>${msg}</div>`);
  document.getElementById('toasts').appendChild(el);
  setTimeout(() => el.remove(), kind === 'error' ? 8000 : 4500);
}

// ─── MacBot progress (Phase 12) ───────────────────────────────────
// The backend awards XP when it finishes real work and announces it here.
// Level-ups and achievements are cosmetic: nothing is ever locked.
async function refreshActivity() {
  const [list, prog] = await Promise.all([activity.load(), activity.loadProgress()]);
  S.activity = list;
  S.lastScan = activity.lastScan(list);
  S.progress = prog;
}

function recordUi(kind) {
  api.progressRecord(kind).catch(() => { /* progress is optional */ });
}

listen('mc:progress', async (r) => {
  S.progress = await activity.loadProgress();
  const lines = [];
  if (r.level_up) lines.push(`MacBot reached level ${r.level_up} · ${S.progress?.level_name || ''}`.trim());
  for (const a of r.unlocked || []) lines.push(`Achievement unlocked: ${a.title}`);
  // Let the work's own reaction (e.g. the cleanup celebration) play first.
  lines.forEach((msg, i) => setTimeout(() => toast(msg, 'success'), 1200 + i * 900));
  if (lines.length) setTimeout(() => robot.react('discovering'), 2600);
  render();
});

// ─── Live scan progress (real events only) ────────────────────────
let lastReact = 0;
listen('mc:scan-progress', (p) => {
  if (!S.scanning || !S.live) return;
  if (S.live.sessionId && p.session_id !== S.live.sessionId) return;
  S.live.sessionId = p.session_id;
  S.live.lastElapsed = p.elapsed_ms;
  const name = p.current_scanner || '';
  if (p.finished) {
    // Scanners run in parallel: each reports a start and a finish.
    S.live.running = S.live.running.filter((n) => n !== name);
    S.live.done.push({ name, found: p.items_found_so_far });
    S.live.found += p.items_found_so_far;
    S.live.current = S.live.running[S.live.running.length - 1] || null;
    const now = performance.now();
    if (p.items_found_so_far > 0 && now - lastReact > 3500) { lastReact = now; robot.react('discovering'); }
  } else {
    if (!S.live.running.includes(name)) S.live.running.push(name);
    S.live.current = name;
    if (/large/i.test(name)) robot.setState('inspecting');
    else if (/whatsapp/i.test(name)) robot.react('protected');
    else robot.setState('scanning');
  }
  if (S.route === 'scan') render();
});

// ─── v3.1: discovery engine progress + events (real events only) ──
let lastDiscRender = 0;
listen('mc:discovery-progress', (p) => {
  const mine = (p.task === 'intelligence' && S.data.intel?.status === 'loading') || (p.task === 'scan' && S.scanning);
  if (!mine) return;
  S.intelLive = p;
  S.intelPaused = !!p.paused;
  const now = performance.now();
  const visible = (p.task === 'intelligence' && S.route === 'intel') || (p.task === 'scan' && S.route === 'scan');
  if (visible && now - lastDiscRender > 250) { lastDiscRender = now; render(); }
});

// Each event maps to a MacBot reaction. Reactions only animate: nothing
// here can change a file.
const EVENT_REACTION = {
  large_file_discovered: 'inspecting', cache_discovered: 'discovering', protected_item_discovered: 'protected',
  permission_denied: 'thinking', folder_discovered: 'discovering', scan_completed: 'celebrating',
};
let lastEvReact = 0;
listen('mc:discovery-event', (e) => {
  S.intelEvents.push(e);
  if (S.intelEvents.length > 40) S.intelEvents.shift();
  const now = performance.now();
  const r = EVENT_REACTION[e.kind];
  if (r && now - lastEvReact > 2500) { lastEvReact = now; robot.react(r); }
});

// Cleanup: one event per item, sent only after the Trash answered.
listen('mc:cleanup-started', (p) => {
  S.cleanLive = { total: p.count || 0, done: 0, bytes: 0, skipped: 0, failed: 0, log: [] };
  if (S.route === 'cleaning') render();
});
listen('mc:cleanup-item', (p) => {
  const L = S.cleanLive;
  if (!L) return;
  L.done++;
  if (p.outcome === 'moved-to-trash') { L.bytes += p.bytes || 0; robot.react('cleaning'); }
  else if (p.outcome === 'skipped') L.skipped++;
  else L.failed++;
  const item = active(S).items.find((i) => i.id === p.id);
  L.log.push({ name: item?.display_name || 'item', outcome: p.outcome, bytes: p.bytes || 0 });
  if (L.log.length > 30) L.log.shift();
  if (S.route === 'cleaning') render();
});

async function runIntel(req) {
  if (S.data.intel?.status === 'loading') return go('intel');
  const r = req || {
    scope: S.intelOpts.scope,
    root: S.intelOpts.scope === 'custom' ? S.intelOpts.root : null,
    performance: S.intelOpts.performance,
    include_external: !!S.intelOpts.include_external,
  };
  S.intelLive = null; S.intelPaused = false; S.intelEvents = [];
  S.data.intel = { status: 'loading', key: 'intel', task: 'intelligence' };
  emit('mc:companion', { kind: 'busy', state: 'scanning' });
  go('intel');
  robot.setState('scanning');
  try {
    const rep = await api.storageIntelligence(r);
    S.data.intel = { status: 'ready', key: 'intel', data: rep };
    S.recheck = {};
    robot.setState('happy');
    if (!rep.cancelled) robot.react('celebrating');
    sfx.play('complete');
    if (S.route !== 'intel') toast(rep.cancelled ? 'Storage scan stopped — partial map kept.' : 'Storage map ready.');
  } catch (e) {
    S.data.intel = { status: 'error', key: 'intel', error: e?.message || String(e) };
    robot.setState('error');
  }
  emit('mc:companion', { kind: 'idle' });
  render();
}

function openFolder(path) {
  S.data.folder = { status: 'loading' };
  go('folder');
  api.listFolder(path)
    .then((l) => { S.data.folder = { status: 'ready', data: l }; if (S.route === 'folder') render(); })
    .catch((e) => { S.data.folder = { status: 'error', error: e?.message || String(e) }; if (S.route === 'folder') render(); });
}

function companionSync() {
  if (!hasTauri()) return;
  if (S.ui.companion) api.companionShow(S.ui.companionTop, S.ui.companionSpaces).catch((e) => toast(`Couldn’t show MacBot on the desktop: ${e?.message || e}`, 'error'));
  else api.companionHide().catch(() => {});
}

// ─── Actions ──────────────────────────────────────────────────────
const ACTIONS = {
  go: (d) => { if (d.route === 'review') S.flow = 'scan'; go(d.route); },
  'review-set': (d) => { S.flow = d.set; go('review'); },
  'clear-set': (d) => { getSet(S, d.set).sel.clear(); render(); },
  'res-clear': () => { S.resFilter = { q: '', risk: '', scanner: '', minSize: 0, age: 0 }; render(); },
  'find-select': () => {
    const f = { ...S.find, minSize: Number(S.find.minSize), age: Number(S.find.age) };
    filter(collect(S), f).filter((e) => e.set === 'scan' && e.selectable && e.risk === 'safe-to-clean').forEach((e) => S.selection.add(e.id));
    render();
  },

  'app-open': (d) => {
    S.appSel = d.path; go('app');
    S.data.signature = { status: 'loading', key: d.path };
    api.appSignature(d.path).then((x) => ({ status: 'ready', key: d.path, data: x }), (e) => ({ status: 'error', key: d.path, error: e?.message || String(e) }))
      .then((x) => { if (S.data.signature?.key === d.path) { S.data.signature = x; if (S.route === 'app') render(); } });
  },
  'uninstall-open': (d) => openUninstall(d.path),
  'brew-outdated': () => load('brew', () => api.homebrewOutdated()),
  'dup-more': () => { S.dupShown += 40; render(); },
  'near-level': (d) => { S.nearLevel = Number(d.v); loadNear(); },
  'dev-tab': (d) => { S.devTab = d.v; loadDev(); render(); },
  'task-ask': (d) => { S.taskAsk = d.id; S.modal = 'task'; render(); },
  'task-run': async (d) => {
    S.modal = null; S.taskBusy = d.id; delete S.taskResults[d.id]; render();
    try { S.taskResults[d.id] = await api.maintenanceRun(d.id); }
    catch (e) { S.taskResults[d.id] = { ok: false, message: e?.message || String(e) }; }
    S.taskBusy = null;
    // Measure again: the task list says what is true after the run.
    try { S.data.maintenance = { status: 'ready', key: 'maintenance', data: await api.maintenanceCatalog() }; } catch { /* the old list stays */ }
    render();
  },
  'perf-sort': (d) => { S.perfSort = d.v; render(); },
  ask: (d) => ask(d.q || S.chatText),
  'chat-act': (d) => { const m = S.chat[d.n]; return chatAction(m, m.a.actions[d.k]); },
  'chat-clear': () => { S.chat = []; render(); },
  'auto-toggle': (d, el) => saveAutomation((c) => { c[d.k] = el.checked; }),
  'background-toggle': async (d, el) => {
    try { S.data.automation = { status: 'ready', key: 'automation', data: await api.setBackground(el.checked) }; } catch (e) { toast(String(e?.message || e), 'error'); }
    render();
  },
  'security-open': (d) => api.securityOpen(d.id).catch((e) => toast(String(e), 'error')),
  'auto-set': (d) => saveAutomation((c) => { c[d.k] = Number(d.v); }),
  'hist-tab': (d) => { S.histTab = d.v; loadHistory(); render(); },
  'hist-open': (d) => {
    if (S.histOpen === d.id) { S.histOpen = null; return render(); }
    S.histOpen = d.id;
    return load('histItems', () => api.historyItems(d.id));
  },
  'hist-restore': async (d) => {
    const i = await api.historyRestore(Number(d.id));
    toast(`${i.name} is back in its original place.`, 'success');
    await load('histItems', () => api.historyItems(S.histOpen));
  },
  'hist-clear': async (d) => {
    if (S.clearArmed !== d.what) return armClear(d.what);
    S.clearArmed = null;
    await api.historyClear(d.what);
    if (d.what === 'snapshots') load('growth', () => api.storageGrowth(1)); else loadHistory();
  },
  'rule-pick': async (d) => {
    const p = await pickFolder('Choose a folder').catch(() => null);
    const path = Array.isArray(p) ? p[0] : p;
    if (path) await saveSettings((c) => { const l = d.k === 'paths' ? c.rules.paths : c[d.k]; if (!l.includes(path)) l.push(path); });
  },
  'rule-add-app': async () => {
    const name = S.ruleApp.trim();
    if (name.length > 1 && await saveSettings((c) => { if (!c.rules.apps.includes(name)) c.rules.apps.push(name); })) { S.ruleApp = ''; render(); }
  },
  'rule-remove': (d) => saveSettings((c) => {
    if (d.k === 'paths' || d.k === 'apps') c.rules[d.k] = c.rules[d.k].filter((x) => x !== d.v);
    else c[d.k] = c[d.k].filter((x) => x !== d.v);
  }),


  'onboard-next': async () => {
    S.onboardStep = 1;
    render();
    if (!S.permissions) { try { S.permissions = await api.permissions(); } catch { /* shown as unknown */ } render(); }
  },
  'onboard-back': () => { S.onboardStep = 0; render(); },
  'onboard-done': () => { setPref(KEY.onboarded, '1'); go('dashboard'); robot.react('greeting'); },

  'open-permission': async (d) => {
    try { await api.openPermission(d.id); toast('System Settings opened. Come back here after you change it — MacBot re-checks automatically.'); }
    catch (e) { toast(`Couldn’t open settings: ${e}`, 'error'); }
  },
  'refresh-permissions': () => load('permissions', () => api.permissions()),

  'set-mode': (d) => { S.scanOpts.mode = d.mode; if (!['custom-folder', 'external-drive'].includes(d.mode)) S.scanOpts.root = null; render(); },
  'set-threshold': (d) => { S.scanOpts.threshold = Number(d.bytes); setPref(KEY.threshold, d.bytes); render(); },
  'pick-root': async () => {
    try {
      const p = await pickFolder(S.scanOpts.mode === 'external-drive' ? 'Choose an external drive' : 'Choose a folder to scan');
      if (p) { S.scanOpts.root = Array.isArray(p) ? p[0] : p; render(); }
    } catch (e) { toast(`Couldn’t open the folder picker: ${e}`, 'error'); }
  },
  'quick-start': (d) => { S.scanOpts.mode = d.mode || 'deep'; S.scanOpts.root = null; startScan(); },
  'start-scan': () => startScan(),
  'cancel-scan': async () => {
    if (!S.live) return;
    S.live.cancelling = true; render();
    try { await api.cancelScan(); } catch { /* best effort */ }
  },

  'toggle-item': (d, el) => {
    const set = getSet(S, d.set);
    const item = set.items.find((i) => i.id === d.id);
    if (el.checked && item && canSelect(item)) {
      const g = d.set === 'dup' && S.data.duplicates?.data?.report.groups.find((x) => x.files.some((f) => f.path === item.path));
      if (g && leavesNoCopy(set, g, item.path)) toast('One copy always stays.');
      else if (d.set === 'near' && leavesNoPeer(set, d.id)) toast('A photo that looks like this one has to stay.');
      else set.sel.add(d.id);
    } else set.sel.delete(d.id);
    sfx.play('tick');
    render();
  },
  deselect: (d) => { active(S).sel.delete(d.id); S.preflight = null; render(); recordUi('review_trimmed'); },
  'toggle-group': (d, el) => {
    const items = scanV.visibleItems(S).filter((i) => i.category === d.cat && canSelect(i));
    items.forEach((i) => (el.checked ? S.selection.add(i.id) : S.selection.delete(i.id)));
    render();
  },
  'toggle-expand': (d) => { S.expanded.has(d.cat) ? S.expanded.delete(d.cat) : S.expanded.add(d.cat); render(); },
  'select-safe': () => {
    // Opt-in bulk select: safe-to-clean only. Never Review, never Protected.
    const from = S.route === 'results' ? scanV.visibleItems(S) : S.report.items;
    from.filter((i) => i.risk === 'safe-to-clean' && canSelect(i)).forEach((i) => S.selection.add(i.id));
    render();
  },
  'clear-selection': () => { S.selection.clear(); render(); },
  'show-all-protected': () => { S.showAllProtected = true; render(); },
  reveal: async (d) => { try { await reveal(d.path); } catch (e) { toast(`Couldn’t show it in Finder: ${e}`, 'error'); } },

  preflight: () => runPreflight(),
  'confirm-cleanup': () => {
    const blocked = selected(active(S)).filter((i) => i.requires_app_closed && S.appsRunning[i.requires_app_closed]);
    if (blocked.length) toast(`Quit ${[...new Set(blocked.map((i) => i.requires_app_closed))].join(', ')} first, or those items will be skipped.`);
    S.modal = 'confirm'; render();
  },
  'close-modal': (d, el, ev) => {
    if (d.self && ev.target !== el) return;     // clicks inside the dialog don't close it
    S.modal = null; render();
  },
  'do-cleanup': () => runCleanup(),
  'open-trash': async () => { try { await api.openTrash(); } catch (e) { toast(String(e), 'error'); } },

  // data screens
  'reload': (d) => retryTask(d.key),
  'retry': (d) => retryTask(d.key),
  'stop-task': (d) => stopTask(d.key),
  'open-app': (d) => { S.appSel = d.path; go('app-data'); },
  'storage-open': (d) => loadStorage(d.path),
  'storage-up': () => {
    const r = S.data.storage?.data?.root;
    if (!r) return;
    const parent = r.replace(/[\\/][^\\/]+[\\/]?$/, '') || '/';
    loadStorage(parent === r ? null : parent);
  },
  'storage-home': () => loadStorage(null),
  'storage-pick': async () => { const p = await pickFolder('Choose a folder to map').catch(() => null); if (p) loadStorage(Array.isArray(p) ? p[0] : p); },
  'dup-tab': (d) => {
    S.dupTab = d.tab;
    if (d.tab === 'similar' && !S.data.near) loadNear();
    render();
  },
  'large-pick': async () => { const p = await pickFolder('Choose a folder').catch(() => null); if (p) { S.largeRoot = Array.isArray(p) ? p[0] : p; render(); } },
  'large-run': () => runLargeScan(),
  'dup-pick': async () => { const p = await pickFolder('Choose a folder to check for duplicates').catch(() => null); if (p) setDupRoot(Array.isArray(p) ? p[0] : p); },
  'dup-default': () => setDupRoot(null),
  'media-pick': async () => { const p = await pickFolder('Choose a folder of photos or videos').catch(() => null); if (p) setMediaRoot(Array.isArray(p) ? p[0] : p); },
  'media-default': () => setMediaRoot(null),
  'large-threshold': (d) => { S.scanOpts.threshold = Number(d.bytes); setPref(KEY.threshold, d.bytes); if (!S.presets.length) api.largeFilePresets().then((p) => { S.presets = p; render(); }); render(); },

  // settings
  'set-theme': (d) => { S.ui.theme = d.theme; setPref(KEY.theme, d.theme); applyTheme(); render(); },
  'toggle-sound': (d, el) => { S.ui.sound = el.checked; setPref(KEY.sound, el.checked ? '1' : '0'); sfx.setEnabled(el.checked); sfx.play('tick'); render(); },
  'toggle-roam': (d, el) => { S.ui.roam = el.checked; setPref(KEY.roam, el.checked ? '1' : '0'); render(); },
  'toggle-motion': (d, el) => { S.ui.motion = el.checked ? 'full' : 'reduced'; setPref(KEY.motion, S.ui.motion); robot.refreshMotion(); render(); },
  'clear-history': async () => {
    try { await api.activityClear(); } catch (e) { toast(`Couldn’t clear the log: ${e?.message || e}`, 'error'); return; }
    S.activity = []; S.lastScan = null; toast('Activity log cleared.'); render();
  },
  'reset-progress': async (d, el) => {
    // Two clicks: the first arms the button for a few seconds.
    if (!S.resetArmed) {
      S.resetArmed = true; render();
      setTimeout(() => { if (S.resetArmed) { S.resetArmed = false; render(); } }, 4000);
      return;
    }
    S.resetArmed = false;
    try { await api.progressReset(); } catch (e) { toast(`Couldn’t reset: ${e?.message || e}`, 'error'); return; }
    S.progress = await activity.loadProgress(); toast('MacBot’s progress was reset. Your activity log is kept.'); render();
  },
  'reset-onboarding': () => { setPref(KEY.onboarded, '0'); S.onboardStep = 0; go('onboarding'); },
  'robot-preview': (d) => robot.react(d.state),

  // v3.1: storage intelligence
  'intel-scope': (d) => { S.intelOpts.scope = d.scope; render(); },
  'intel-perf': (d) => { S.intelOpts.performance = d.perf; S.scanOpts.performance = d.perf; setPref(KEY.perf, d.perf); render(); },
  'intel-ext': (d, el) => { S.intelOpts.include_external = el.checked; render(); },
  'intel-pick': async () => { const p = await pickFolder('Choose a folder or drive to map').catch(() => null); if (p) { S.intelOpts.root = Array.isArray(p) ? p[0] : p; render(); } },
  'intel-run': () => runIntel(),
  'intel-volume': (d) => { S.intelOpts.scope = 'custom'; S.intelOpts.root = d.path; runIntel(); },
  'intel-cat': (d) => { S.intelCat = d.cat; go('intel-cat'); },
  'disc-pause': async (d) => { await api.pauseTask(d.task); S.intelPaused = true; robot.setState('sleeping'); render(); },
  'disc-resume': async (d) => { await api.resumeTask(d.task); S.intelPaused = false; robot.setState('scanning'); render(); },
  'folder-open': (d) => openFolder(d.path),
  'folder-up': () => { const p = S.data.folder?.data?.parent; if (p) openFolder(p); },
  'folder-sort': (d) => { S.folderOpts.sort = d.v; render(); },
  'folder-type': (d) => { S.folderOpts.type = d.v; render(); },
  'folder-hidden': (d, el) => { S.folderOpts.hidden = el.checked; render(); },
  'hidden-filter': (d) => { S.hiddenFilter = d.v; render(); },
  'app-tab': (d) => { S.appTab = d.v; render(); },
  'cc-tab': (d) => { S.ccTab = d.v; render(); },
  recheck: async (d) => {
    // Targeted re-check: one stat-only listing of that folder, right now.
    S.recheck[d.path] = { ok: false, text: 'checking…' }; render();
    try {
      const l = await api.listFolder(d.path);
      S.recheck[d.path] = l.permission_denied
        ? { ok: false, text: 'still blocked by macOS.' }
        : l.content_private
          ? { ok: true, text: 'readable now (private content is measured, never listed). Scan again to measure it.' }
          : { ok: true, text: `readable now — ${l.entries.length.toLocaleString()} entries. Scan again to measure it.` };
    } catch (e) { S.recheck[d.path] = { ok: false, text: e?.message || String(e) }; }
    render();
  },
  'set-perf': (d) => { S.scanOpts.performance = d.perf; S.intelOpts.performance = d.perf; setPref(KEY.perf, d.perf); render(); },
  'set-external': (d, el) => { S.scanOpts.includeExternal = el.checked; render(); },
  'toggle-companion': (d, el) => { S.ui.companion = el.checked; setPref(KEY.companion, el.checked ? '1' : '0'); companionSync(); render(); },
  'toggle-companion-top': (d, el) => { S.ui.companionTop = el.checked; setPref(KEY.companionTop, el.checked ? '1' : '0'); companionSync(); render(); },
  'toggle-companion-spaces': (d, el) => { S.ui.companionSpaces = el.checked; setPref(KEY.companionSpaces, el.checked ? '1' : '0'); companionSync(); render(); },
  'toggle-autoupdate': (d, el) => { S.ui.autoUpdate = el.checked; setPref(KEY.autoUpdate, el.checked ? '1' : '0'); render(); },
  'check-updates': () => checkUpdates(false),
  'install-update': () => installUpdate(),
  'move-to-apps': async () => {
    S.upd.status = 'Copying Mac Cleaner to Applications…'; S.upd.moving = true; render();
    try {
      const dest = await api.moveToApplications();
      S.upd.status = `Copied to ${dest}. Reopening from there…`;
    } catch (e) {
      S.upd.moving = false;
      S.upd.status = `Couldn’t move it: ${e?.message || e}. Quit Mac Cleaner, drag it into Applications in Finder, and open it from there.`;
      toast(S.upd.status, 'error');
    }
    render();
  },
  'restart-app': async () => {
    const proc = window.__TAURI__?.process;
    try {
      if (proc?.relaunch) await proc.relaunch();
      else await window.__TAURI__.core.invoke('plugin:process|restart');
    } catch (e) { toast(`Couldn’t restart: ${e?.message || e}. Quit and reopen Mac Cleaner to finish.`, 'error'); }
  },

};

document.addEventListener('click', (ev) => {
  const el = ev.target.closest('[data-action]');
  if (!el || el.disabled) return;
  const fn = ACTIONS[el.dataset.action];
  if (!fn) return;
  if (el.tagName !== 'INPUT') ev.preventDefault();
  robot.poke();
  Promise.resolve(fn({ ...el.dataset }, el, ev)).catch((e) => toast(e?.message || String(e), 'error'));
});

// Text fields and menus: `data-input="group-field"` writes one state value.
const INPUTS = {
  'chat-text': (v) => { S.chatText = v; }, 'rule-app': (v) => { S.ruleApp = v; },
  'app-q': (v) => { S.appOpts.q = v; }, 'app-filter': (v) => { S.appOpts.filter = v; }, 'app-sort': (v) => { S.appOpts.sort = v; },
};
for (const [prefix, slot] of [['res', 'resFilter'], ['find', 'find'], ['intel', 'intelFind']]) {
  for (const k of Object.keys(S[slot])) INPUTS[`${prefix}-${k}`] = (v) => { S[slot][k] = ['minSize', 'age'].includes(k) ? Number(v) : v; };
}
let composing = false;
document.addEventListener('compositionstart', () => { composing = true; });
document.addEventListener('compositionend', (ev) => { composing = false; onInput(ev); });
document.addEventListener('input', onInput);
function onInput(ev) {
  const el = ev.target.closest?.('[data-input]');
  if (!el || composing || !INPUTS[el.dataset.input]) return;
  INPUTS[el.dataset.input](el.value);
  render();
}
document.addEventListener('submit', (ev) => {
  const f = ev.target.closest('[data-form]');
  if (!f) return;
  ev.preventDefault();
  f.querySelector('button[data-action]:not([disabled])')?.click();
});
document.addEventListener('toggle', (ev) => {
  const k = ev.target.dataset?.key;
  if (k) { if (ev.target.open) S.open.add(k); else S.open.delete(k); }
}, true);

document.addEventListener('keydown', (ev) => {
  if ((ev.metaKey || ev.ctrlKey) && ev.key.toLowerCase() === 'k' && S.route !== 'onboarding') { ev.preventDefault(); go('search'); document.querySelector('[data-input="find-q"]')?.focus(); return; }
  const plot = ev.target.closest?.('[data-chart]');
  if (plot && (ev.key === 'ArrowLeft' || ev.key === 'ArrowRight')) {
    ev.preventDefault();
    const n = S.data.perf?.data?.history.length || 1;
    cursor = { key: plot.dataset.chart, i: (cursor?.key === plot.dataset.chart ? cursor.i : n - 1) + (ev.key === 'ArrowLeft' ? -1 : 1) };
    redrawCursor(); return;
  }
  if (S.modal && ev.key === 'Tab') {
    // Keep focus inside the open dialog.
    const f = [...document.querySelectorAll('#modal-root button:not([disabled])')];
    const at = f.indexOf(document.activeElement);
    if (f.length) { ev.preventDefault(); f[(at + (ev.shiftKey ? -1 : 1) + f.length) % f.length].focus(); }
    return;
  }
  if (ev.key === 'Escape' && S.modal) { S.modal = null; render(); }
});

// ─── Flows ────────────────────────────────────────────────────────
async function startScan() {
  if (S.scanning) return go('scan');
  const opts = S.scanOpts;
  S.scanning = true;
  S.live = { mode: opts.mode, current: null, running: [], found: 0, done: [], cancelling: false, lastElapsed: 0, sessionId: null };
  S.intelLive = null; S.intelPaused = false;
  emit('mc:companion', { kind: 'busy', state: 'scanning' });
  S.selection.clear();
  S.flow = 'scan';
  S.resFilter = { q: '', risk: '', scanner: '', minSize: 0, age: 0 };
  S.expanded.clear();
  S.showAllProtected = false;
  go('scan');
  robot.setState('scanning');
  sfx.play('start');
  try {
    const report = await api.scan({
      mode: opts.mode, root: opts.root || null, large_file_threshold: opts.threshold || null,
      performance: opts.mode === 'full-system' ? (opts.performance || 'balanced') : null,
      include_external: opts.mode === 'full-system' ? !!opts.includeExternal : null,
    });
    S.report = report;
    // A Full system scan also carries a storage map: it feeds every
    // intelligence screen, the Cleanup Center and coverage.
    if (report.intelligence) { S.data.intel = { status: 'ready', key: 'intel', data: report.intelligence }; S.recheck = {}; }
    emit('mc:companion', { kind: 'idle' });
    S.volume = { total: report.volume_total, free: report.volume_free, used: report.volume_used };
    await refreshActivity();
    // Expand the two biggest selectable groups so results aren't a wall of folders.
    const by = {};
    report.items.filter((i) => i.risk !== 'protected').forEach((i) => { by[i.category] = (by[i.category] || 0) + i.size; });
    Object.entries(by).sort((a, b) => b[1] - a[1]).slice(0, 2).forEach(([c]) => S.expanded.add(c));
    S.scanning = false;
    robot.setState('happy');
    if (report.items.some((i) => i.risk === 'protected')) setTimeout(() => robot.react('protected'), 900);
    sfx.play('complete');
    if (S.route === 'scan') go('results');
    else { toast(`Scan finished: ${fmt.count(report.items.length, 'item')} found.`); render(); }
  } catch (e) {
    S.scanning = false;
    emit('mc:companion', { kind: 'idle' });
    robot.setState('error');
    sfx.play('error');
    toast(`Scan failed: ${e?.message || e}`, 'error');
    render();
  }
}

async function checkRunningApps() {
  const names = [...new Set(selected(active(S)).filter((i) => i.requires_app_closed).map((i) => i.requires_app_closed))];
  for (const n of names) {
    try { S.appsRunning[n] = await api.isAppRunning(n); } catch { S.appsRunning[n] = false; }
  }
  if (names.length && S.route === 'review') render();
}

async function runPreflight() {
  const set = active(S);
  const req = { session_id: set.session_id, item_ids: [...set.sel] };
  S.preflight = { busy: true };
  robot.setState('inspecting');
  render();
  try {
    const verdicts = await api.preflight(req);
    const pass = verdicts.filter((v) => v.would_move).length;
    S.preflight = { verdicts, pass, refused: verdicts.length - pass };
    refreshActivity();
    robot.setState('awaiting');
    if (pass) robot.react('happy'); else robot.react('protected');
  } catch (e) {
    S.preflight = null;
    robot.setState('awaiting');
    toast(`Dry run failed: ${e?.message || e}`, 'error');
  }
  render();
}

async function runCleanup() {
  const set = active(S);
  const req = { session_id: set.session_id, item_ids: [...set.sel] };
  S.modal = null;
  S.cleaningCount = req.item_ids.length;
  S.cleanLive = { total: req.item_ids.length, done: 0, bytes: 0, skipped: 0, failed: 0, log: [] };
  go('cleaning');
  robot.setState('cleaning');
  emit('mc:companion', { kind: 'busy', state: 'cleaning' });
  try {
    const summary = await api.cleanup(req);
    // Give the desktop MacBot's laser animations (one per confirmed move,
    // reacting to mc:cleanup-item) a moment to finish before the result
    // screen. Purely cosmetic: the work is already done.
    if (S.ui.companion && S.ui.motion !== 'reduced') await new Promise((r) => setTimeout(r, Math.min(2500, 350 * summary.results.length)));
    emit('mc:companion', { kind: 'idle' });
    // Only now — after the backend has answered — show the outcome.
    S.cleanup = summary;
    S.volume = { ...(S.volume || {}), free: summary.volume_free_after, used: summary.volume_used_after };
    await refreshActivity();
    const moved = new Set(summary.results.filter((r) => r.outcome.outcome === 'moved-to-trash').map((r) => r.item.id));
    if (moved.size) dropMoved(S, set.key, moved);
    // Sizes on these screens are now out of date.
    if (moved.size) ['appList', 'apps', 'devUsage', 'histSessions', 'histTotals'].forEach((k) => delete S.data[k]);
    go('done');
    if (moved.size) { robot.setState('happy'); robot.react('celebrating'); sfx.play('done'); }
    else { robot.setState(summary.results.some((r) => r.outcome.outcome === 'failed') ? 'error' : 'idle'); robot.react('protected'); }
  } catch (e) {
    emit('mc:companion', { kind: 'idle' });
    robot.setState('error');
    sfx.play('error');
    toast(`Cleanup didn’t run: ${e?.message || e}`, 'error');
    go('review');
  }
}

async function runLargeScan() {
  // Large files run as a custom-folder scan: the Rust core runs only the
  // large-file scanner for that mode. Results are review-only (Protected).
  // The core keeps one scan session, so this replaces any Smart Scan
  // results held in memory (the page says so before you run it).
  const root = S.largeRoot || S.meta?.home;
  if (!root || S.scanning) return;
  S.report = null;
  S.selection.clear();
  const token = ++loadSeq;
  S.data.large = { status: 'loading', key: 'large', task: 'scan', token };
  robot.setState('inspecting');
  render();
  try {
    const report = await api.scan({ mode: 'custom-folder', root, large_file_threshold: S.scanOpts.threshold || null });
    if (S.data.large?.token !== token) return; // stopped
    S.data.large = report.coverage?.scanners_cancelled
      ? { status: 'stopped', key: 'large' }
      : { status: 'ready', key: 'large', data: report, root };
    robot.setState('happy');
  } catch (e) {
    if (S.data.large?.token !== token) return;
    S.data.large = { status: 'error', key: 'large', error: e?.message || String(e) };
    robot.setState('error');
  }
  render();
}

// ─── Updates (v3.1) ───────────────────────────────────────────────
// tauri-plugin-updater fetches latest.json from GitHub, and verifies the
// download against the public key built into the app before installing.
const cmpVer = (a, b) => {
  const pa = String(a || '0').split('.').map((n) => parseInt(n, 10) || 0), pb = String(b || '0').split('.').map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) { const d = (pa[i] || 0) - (pb[i] || 0); if (d) return d; }
  return 0;
};
async function checkUpdates(silent) {
  const u = window.__TAURI__?.updater;
  const U = S.upd;
  if (!u || typeof u.check !== 'function') { if (!silent) toast('Update check is not available in this build.', 'error'); return; }
  Object.assign(U, { phase: 'checking', status: 'Checking for a newer version…' }); if (!silent) render();
  try {
    const update = await u.check();
    U.checkedAt = Date.now(); setPref(KEY.updateChecked, String(U.checkedAt));
    if (!update) {
      Object.assign(U, { phase: 'current', version: null, status: `You’re on the latest version (v${S.meta?.version || 'current'}).` });
      if (!silent) toast('You’re on the latest version.');
    } else {
      const raw = update.rawJson || {};
      const minOs = raw.minimum_macos || null;
      const osv = S.meta?.os_version;
      const compatible = minOs && osv ? cmpVer(osv, minOs) >= 0 : null;
      const key = `darwin-${S.meta?.arch === 'x86_64' ? 'x86_64' : 'aarch64'}`;
      updHandle = update;
      Object.assign(U, {
        phase: 'available', version: update.version, date: update.date || raw.pub_date || null, notes: update.body || raw.notes || '',
        minOs, compatible, size: raw.sizes?.[key] || null, verified: false,
        status: compatible === false ? `v${update.version} needs macOS ${minOs} or later.` : `v${update.version} is available.`,
      });
      toast(`Mac Cleaner v${update.version} is available — see Settings.`);
    }
  } catch (e) {
    Object.assign(U, { phase: 'error', status: `Couldn’t check: ${e?.message || e}. Try again later.` });
    if (!silent) toast(`Update check failed: ${e?.message || e}`, 'error');
  }
  render();
}
let updHandle = null;
async function installUpdate() {
  const U = S.upd;
  if (!updHandle) { toast('Check for updates first.', 'error'); return; }
  if (U.compatible === false) { toast(`This update needs macOS ${U.minOs} or later.`, 'error'); return; }
  if (S.installLoc?.needs_move) { toast('Move Mac Cleaner to Applications first — updates can’t install where it runs now.', 'error'); return; }
  Object.assign(U, { phase: 'downloading', total: 0, seen: 0, status: 'Downloading…' }); render();
  let lastPaint = 0;
  try {
    await updHandle.downloadAndInstall((ev) => {
      if (ev.event === 'Started') U.total = ev.data?.contentLength || 0;
      else if (ev.event === 'Progress') {
        U.seen += ev.data?.chunkLength || 0;
        U.status = U.total ? `Downloading… ${fmt.bytes(U.seen)} of ${fmt.bytes(U.total)}` : `Downloading… ${fmt.bytes(U.seen)}`;
        const now = performance.now(); if (now - lastPaint > 200) { lastPaint = now; render(); }
      } else if (ev.event === 'Finished') { Object.assign(U, { phase: 'installing', status: 'Verifying the signature and installing…' }); render(); }
    });
    // downloadAndInstall only resolves after the signature verified and the
    // new app bundle replaced the old one.
    setPref(KEY.updatePending, U.version);
    Object.assign(U, { phase: 'installed', verified: true, status: `v${U.version} is installed. Restart Mac Cleaner to start using it.` });
    toast('Update installed. Restart to complete.', 'success');
  } catch (e) {
    const msg = e?.message || String(e);
    if (/read-only file system|os error 30/i.test(msg)) {
      S.installLoc = { ...(S.installLoc || {}), needs_move: true };
      Object.assign(U, { phase: 'available', status: 'The update downloaded and verified, but macOS is running Mac Cleaner from a read-only copy, so it can’t be replaced. Move it to Applications, then install again.' });
      toast(U.status, 'error');
      render();
      return;
    }
    Object.assign(U, { phase: 'error', status: /signature/i.test(msg) ? `The download did not pass signature verification and was not installed (${msg}).` : `Install failed: ${msg}. Nothing was changed; try again later.` });
    toast(U.status, 'error');
  }
  render();
}
function verifyPostUpdate() {
  // After "Restart to complete": confirm the running version is the one we installed.
  const pending = pref(KEY.updatePending, '');
  if (!pending || !S.meta?.version) return;
  setPref(KEY.updatePending, '');
  if (cmpVer(S.meta.version, pending) >= 0) toast(`Updated to Mac Cleaner v${S.meta.version}.`, 'success');
  else toast(`The update to v${pending} didn’t take effect — you’re still on v${S.meta.version}. Try installing it again from Settings.`, 'error');
}

// ─── Theme ────────────────────────────────────────────────────────
function applyTheme() {
  const t = S.ui.theme;
  if (t === 'light' || t === 'dark') document.documentElement.dataset.theme = t;
  else delete document.documentElement.dataset.theme;
}

// Re-check permissions when the window regains focus (after System Settings).
window.addEventListener('focus', () => {
  if (S.route === 'permissions' || (S.route === 'onboarding' && S.onboardStep === 1)) {
    api.permissions().then((p) => { S.permissions = p; S.data.permissions = { status: 'ready', data: p }; render(); }).catch(() => {});
  }
});

// ─── Fatal errors stay visible, never silent ──────────────────────
window.addEventListener('unhandledrejection', (e) => {
  console.error(e.reason);
  toast(e.reason?.message || String(e.reason), 'error');
});

// ─── Boot ─────────────────────────────────────────────────────────
(async function boot() {
  render();
  if (!hasTauri()) {
    toast('This page needs the Mac Cleaner app to run — the scan engine lives in the app, not the browser.', 'error');
    return;
  }
  const [meta, volume, perms, presets] = await Promise.allSettled([api.meta(), api.volume(), api.permissions(), api.largeFilePresets()]);
  if (meta.status === 'fulfilled') S.meta = meta.value;
  if (volume.status === 'fulfilled') S.volume = volume.value;
  if (perms.status === 'fulfilled') { S.permissions = perms.value; S.data.permissions = { status: 'ready', data: perms.value }; }
  if (presets.status === 'fulfilled') S.presets = presets.value;
  await refreshActivity();
  render();
  onEnter(S.route);
  if (S.route === 'dashboard') robot.react('greeting');
  verifyPostUpdate();
  api.installLocation().then((l) => { S.installLoc = l; if (l?.needs_move && S.route === 'settings') render(); }).catch(() => {});
  if (S.ui.companion) companionSync();
  if (S.ui.autoUpdate && (!S.upd.checkedAt || Date.now() - S.upd.checkedAt > 24 * 3600 * 1000)) setTimeout(() => checkUpdates(true), 4000);
})();
