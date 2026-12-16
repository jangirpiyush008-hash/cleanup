// Mac Cleaner — desktop app entry (Phase 11 redesign).
//
// Plain ES modules, no framework. One state object, one render function
// per screen, one delegated action dispatcher. Every number shown comes
// from the Rust core over Tauri IPC (lib/ipc.js); nothing is simulated.

import { api, listen, pickFolder, reveal, hasTauri } from './lib/ipc.js';
import { html, raw } from './lib/html.js';
import * as fmt from './lib/fmt.js';
import * as activity from './lib/activity.js';
import { icon } from './brand/icons.js';
import { shell, nav } from './views/shell.js';
import * as home from './views/home.js';
import * as scanV from './views/scan.js';
import * as data from './views/data.js';
import * as sys from './views/system.js';
import { createRobotHost } from './lib/robot-host.js';
import * as sfx from './lib/sfx.js';

// ─── State ────────────────────────────────────────────────────────
const KEY = { onboarded: 'mc.onboarding.seen', theme: 'mc.theme', sound: 'mc.sound', motion: 'mc.robotMotion', roam: 'mc.robotRoam', threshold: 'mc.largeThreshold' };
const pref = (k, d) => { try { return localStorage.getItem(k) ?? d; } catch { return d; } };
const setPref = (k, v) => { try { localStorage.setItem(k, v); } catch { /* ignore */ } };

const S = {
  route: pref(KEY.onboarded, '0') === '1' ? 'dashboard' : 'onboarding',
  onboardStep: 0,
  meta: null,
  volume: null,
  permissions: null,
  presets: [],
  scanOpts: { mode: 'deep', root: null, threshold: Number(pref(KEY.threshold, 0)) || null },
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
  ui: { theme: pref(KEY.theme, 'system'), sound: pref(KEY.sound, '0') === '1', motion: pref(KEY.motion, 'full'), roam: pref(KEY.roam, '1') !== '0' },
  appSel: null,
  storageRoot: null,
  dupTab: 'exact',
  dupRoot: null, // Phase 13: null = personal folders
  mediaRoot: null,
  // v3.0.2: in-app updater
  updateChecking: false,
  updateReady: false,
  updateVersion: null,
  updateStatus: '',
  updateHandle: null,  // tauri-plugin-updater Update object once check() resolves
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
  apps: data.apps,
  app: data.appDetail,
  whatsapp: data.whatsapp,
  messaging: data.messaging,
  browsers: data.browsers,
  developer: data.developer,
  permissions: sys.permissions,
  coverage: sys.coverage,
  history: sys.history,
  settings: sys.settings,
  robot: sys.robotProfile,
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

  const lvl = S.progress?.level || null;
  const n = nav(S.route, { scanning: S.scanning, level: lvl });
  document.getElementById('nav').innerHTML = String(html`${n.nav}`);
  document.getElementById('nav-foot').innerHTML = String(n.foot);

  const view = document.getElementById('view');
  const fn = VIEWS[S.route] || home.dashboard;
  view.innerHTML = String(fn(S));
  document.getElementById('modal-root').innerHTML = S.modal === 'confirm' ? String(scanV.confirmModal(S)) : '';

  // indeterminate checkboxes can only be set from JS
  view.querySelectorAll('[data-indeterminate]').forEach((el) => { el.indeterminate = true; });
  applyInlineCss(document.getElementById('app'));
  robot.attach(view);
  if (S.modal) document.querySelector('#modal-root [autofocus]')?.focus();
}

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
  apps: ['apps', () => api.apps()],
  app: ['apps', () => api.apps()],
  whatsapp: ['whatsapp', () => api.whatsapp()],
  messaging: ['messaging', () => api.messaging()],
  browsers: ['browsers', () => api.browsers()],
  media: ['media', () => api.media(S.mediaRoot)],
  permissions: ['permissions', () => api.permissions()],
};
function onEnter(route) {
  if (!S.scanning) {
    const st = { review: 'awaiting', results: 'happy', permissions: 'idle', coverage: 'happy' }[route];
    robot.setState(st || 'idle');
  }
  const l = LOADERS[route];
  if (l && !S.data[l[0]]) load(l[0], l[1]);
  if (route === 'review') { S.preflight = null; checkRunningApps(); }
  if (route === 'coverage' && S.lastScan) recordUi('coverage_viewed');
  if (route === 'scan' && !S.presets.length) api.largeFilePresets().then((p) => { S.presets = p; render(); }).catch(() => {});
  if (route === 'duplicates' && !S.data.duplicates) loadDuplicates();
  if (route === 'storage' && !S.data.storage) loadStorage(null);
}

// While a screen's data loads MacBot is "inspecting" (it roams the window in
// companion mode); when the real result lands it settles back down.
// Phase 13: every report runs as a named backend task, so the loading card
// can stop it (cancel_task) and "Try again" re-runs exactly the same call.
const QUIET_LOADS = new Set(['permissions']);
const STOPPABLE = new Set(['apps', 'whatsapp', 'messaging', 'browsers', 'media', 'duplicates', 'near', 'storage']);
const RUNS = {};
let loadSeq = 0;
async function load(key, fn, after) {
  const visible = !QUIET_LOADS.has(key);
  const token = ++loadSeq;
  RUNS[key] = { fn, after };
  S.data[key] = { status: 'loading', key, task: STOPPABLE.has(key) ? key : null, token };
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
  const slot = S.data[key];
  if (!slot || slot.status !== 'loading' || !slot.task) return;
  S.data[key] = { status: 'stopped', key };
  if (!S.scanning) robot.setState('idle');
  render();
  const stop = slot.task === 'scan' ? api.cancelScan() : api.cancelTask(slot.task);
  stop.catch(() => { /* the result is dropped either way */ });
}

function retryTask(key) {
  if (key === 'large') return runLargeScan();
  const r = RUNS[key];
  if (r) load(key, r.fn, r.after);
}

function onDuplicates(d) {
  if (d.groups?.length && S.route === 'duplicates') robot.react('duplicates');
}
function loadDuplicates() { const root = S.dupRoot; load('duplicates', () => api.duplicates(null, root), onDuplicates); }
function loadNear() { const root = S.dupRoot; load('near', () => api.nearDuplicates(null, root), onDuplicates); }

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

// ─── Actions ──────────────────────────────────────────────────────
const ACTIONS = {
  go: (d) => go(d.route),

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
    if (el.checked) S.selection.add(d.id); else S.selection.delete(d.id);
    sfx.play('tick');
    render();
  },
  deselect: (d) => { S.selection.delete(d.id); S.preflight = null; render(); recordUi('review_trimmed'); },
  'toggle-group': (d, el) => {
    const items = S.report.items.filter((i) => i.category === d.cat && i.risk !== 'protected');
    items.forEach((i) => (el.checked ? S.selection.add(i.id) : S.selection.delete(i.id)));
    render();
  },
  'toggle-expand': (d) => { S.expanded.has(d.cat) ? S.expanded.delete(d.cat) : S.expanded.add(d.cat); render(); },
  'select-safe': () => {
    // Opt-in bulk select: safe-to-clean only. Never Review, never Protected.
    S.report.items.filter((i) => i.risk === 'safe-to-clean').forEach((i) => S.selection.add(i.id));
    render();
  },
  'clear-selection': () => { S.selection.clear(); render(); },
  'show-all-protected': () => { S.showAllProtected = true; render(); },
  reveal: async (d) => { try { await reveal(d.path); } catch (e) { toast(`Couldn’t show it in Finder: ${e}`, 'error'); } },

  preflight: () => runPreflight(),
  'confirm-cleanup': () => {
    const blocked = S.report.items.filter((i) => S.selection.has(i.id) && i.requires_app_closed && S.appsRunning[i.requires_app_closed]);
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
  'open-app': (d) => { S.appSel = d.path; go('app'); },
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

  // v3.0.2: in-app updater. Calls tauri-plugin-updater via the global
  // window.__TAURI__.updater bridge (withGlobalTauri: true).
  'check-updates': async () => {
    const u = window.__TAURI__?.updater;
    if (!u || typeof u.check !== 'function') {
      toast('Update check is not available in this build.', 'error');
      return;
    }
    S.updateChecking = true; S.updateStatus = 'Checking GitHub for a newer version…'; render();
    try {
      const update = await u.check();
      if (!update) {
        S.updateChecking = false; S.updateReady = false;
        S.updateStatus = `You’re on the latest version (v${S.meta?.version || 'current'}).`;
        toast('You’re on the latest version.');
      } else {
        S.updateChecking = false; S.updateReady = true;
        S.updateHandle = update; S.updateVersion = update.version;
        S.updateStatus = `v${update.version} is available. Click Install to download and relaunch.`;
        toast(`Mac Cleaner v${update.version} is available.`);
      }
    } catch (e) {
      S.updateChecking = false;
      S.updateStatus = `Couldn’t check: ${e?.message || e}. Try again in a minute.`;
      toast(`Update check failed: ${e?.message || e}`, 'error');
    }
    render();
  },

  'install-update': async () => {
    const update = S.updateHandle;
    if (!update) { toast('Check for updates first.', 'error'); return; }
    S.updateStatus = 'Downloading the new version…'; render();
    try {
      let total = 0; let seen = 0;
      await update.downloadAndInstall((event) => {
        if (event.event === 'Started') { total = event.data?.contentLength || 0; }
        else if (event.event === 'Progress') {
          seen += event.data?.chunkLength || 0;
          const pct = total > 0 ? Math.round((seen / total) * 100) : null;
          S.updateStatus = pct != null ? `Downloading… ${pct}%` : 'Downloading…';
          render();
        } else if (event.event === 'Finished') {
          S.updateStatus = 'Installing and relaunching…'; render();
        }
      });
      // tauri-plugin-updater schedules the installer; relaunch to apply.
      const proc = window.__TAURI__?.process;
      if (proc?.relaunch) { await proc.relaunch(); }
    } catch (e) {
      S.updateStatus = `Install failed: ${e?.message || e}`;
      toast(`Couldn’t install the update: ${e?.message || e}`, 'error');
      render();
    }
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

document.addEventListener('keydown', (ev) => {
  if (ev.key === 'Escape' && S.modal) { S.modal = null; render(); }
});

// ─── Flows ────────────────────────────────────────────────────────
async function startScan() {
  if (S.scanning) return go('scan');
  const opts = S.scanOpts;
  S.scanning = true;
  S.live = { mode: opts.mode, current: null, running: [], found: 0, done: [], cancelling: false, lastElapsed: 0, sessionId: null };
  S.selection.clear();
  S.expanded.clear();
  S.showAllProtected = false;
  go('scan');
  robot.setState('scanning');
  sfx.play('start');
  try {
    const report = await api.scan({ mode: opts.mode, root: opts.root || null, large_file_threshold: opts.threshold || null });
    S.report = report;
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
    robot.setState('error');
    sfx.play('error');
    toast(`Scan failed: ${e?.message || e}`, 'error');
    render();
  }
}

async function checkRunningApps() {
  if (!S.report) return;
  const names = [...new Set(S.report.items.filter((i) => S.selection.has(i.id) && i.requires_app_closed).map((i) => i.requires_app_closed))];
  for (const n of names) {
    try { S.appsRunning[n] = await api.isAppRunning(n); } catch { S.appsRunning[n] = false; }
  }
  if (names.length && S.route === 'review') render();
}

async function runPreflight() {
  const req = { session_id: S.report.session_id, item_ids: [...S.selection] };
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
  const req = { session_id: S.report.session_id, item_ids: [...S.selection] };
  S.modal = null;
  S.cleaningCount = req.item_ids.length;
  go('cleaning');
  robot.setState('cleaning');
  try {
    const summary = await api.cleanup(req);
    // Only now — after the backend has answered — show the outcome.
    S.cleanup = summary;
    S.volume = { ...(S.volume || {}), free: summary.volume_free_after, used: summary.volume_used_after };
    await refreshActivity();
    const moved = new Set(summary.results.filter((r) => r.outcome.outcome === 'moved-to-trash').map((r) => r.item.id));
    if (moved.size) {
      S.report.items = S.report.items.filter((i) => !moved.has(i.id));
      moved.forEach((id) => S.selection.delete(id));
    }
    go('done');
    if (moved.size) { robot.setState('happy'); robot.react('celebrating'); sfx.play('done'); }
    else { robot.setState(summary.results.some((r) => r.outcome.outcome === 'failed') ? 'error' : 'idle'); robot.react('protected'); }
  } catch (e) {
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
  if (S.route === 'dashboard') robot.react('greeting');
})();
