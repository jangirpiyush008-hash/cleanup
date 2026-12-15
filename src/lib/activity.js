// Local activity log — a record of real scans and cleanups, kept in this
// webview's localStorage on this computer only (Phase 12 moves it into the
// SQLite store). Summaries only: counts, sizes and categories, never paths.

const KEY = 'mc.activity.v1';
const MAX = 200;

export function all() {
  try { return JSON.parse(localStorage.getItem(KEY) || '[]'); } catch { return []; }
}

function save(list) {
  try { localStorage.setItem(KEY, JSON.stringify(list.slice(0, MAX))); } catch { /* storage full or disabled */ }
}

export function record(entry) {
  const list = all();
  list.unshift({ id: `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, at: new Date().toISOString(), ...entry });
  save(list);
  return list[0];
}

export function clear() { save([]); }

export const lastScan = () => all().find((e) => e.type === 'scan') || null;

/** Summarise a ScanReport for the log. */
export function scanSummary(report) {
  const by = {};
  const risk = { 'safe-to-clean': 0, review: 0, protected: 0 };
  for (const i of report.items) {
    by[i.category] = (by[i.category] || 0) + i.size;
    risk[i.risk] = (risk[i.risk] || 0) + i.size;
  }
  return {
    type: 'scan',
    mode: report.mode,
    items: report.items.length,
    safe: risk['safe-to-clean'],
    review: risk.review,
    protected: risk.protected,
    byCategory: by,
    errors: report.errors.length,
    cancelled: !!report.coverage?.scanners_cancelled,
    coverage: {
      inspected: report.coverage?.paths_inspected || 0,
      discovered: report.coverage?.paths_discovered || 0,
      skippedPermission: report.coverage?.paths_skipped_permission || 0,
      skippedOther: report.coverage?.paths_skipped_other || 0,
      elapsedMs: report.coverage?.elapsed_ms || 0,
      scanners: report.coverage?.scanners_run?.length || 0,
    },
  };
}

export function cleanupSummary(summary) {
  const n = (o) => summary.results.filter((r) => r.outcome.outcome === o).length;
  return {
    type: 'cleanup',
    moved: n('moved-to-trash'),
    skipped: n('skipped'),
    failed: n('failed'),
    reclaimed: summary.total_reclaimed,
  };
}

/** Lifetime totals that drive MacBot's level and achievements. */
export function stats(list = all()) {
  const scans = list.filter((e) => e.type === 'scan');
  const cleanups = list.filter((e) => e.type === 'cleanup');
  return {
    scans: scans.length,
    deepScans: scans.filter((e) => e.mode === 'deep' || e.mode === 'full-system').length,
    cleanups: cleanups.length,
    dryRuns: list.filter((e) => e.type === 'dry-run').length,
    itemsMoved: cleanups.reduce((a, e) => a + (e.moved || 0), 0),
    reclaimed: cleanups.reduce((a, e) => a + (e.reclaimed || 0), 0),
    protectedSeen: scans.reduce((a, e) => Math.max(a, e.protected || 0), 0),
    firstAt: list.length ? list[list.length - 1].at : null,
  };
}

const GB = 1024 ** 3;
export const ACHIEVEMENTS = [
  { id: 'first-scan', title: 'First look', detail: 'Run your first scan.', test: (s) => s.scans >= 1 },
  { id: 'deep-diver', title: 'Deep diver', detail: 'Complete a Deep or Full system scan.', test: (s) => s.deepScans >= 1 },
  { id: 'careful', title: 'Measure twice', detail: 'Use a dry run before cleaning.', test: (s) => s.dryRuns >= 1 },
  { id: 'first-clean', title: 'Fresh start', detail: 'Move your first items to Trash.', test: (s) => s.itemsMoved >= 1 },
  { id: 'guardian', title: 'Guardian', detail: 'Find protected data during a scan — and leave it alone.', test: (s) => s.protectedSeen > 0 },
  { id: 'gigabyte', title: 'Gigabyte club', detail: 'Reclaim 1 GB in total.', test: (s) => s.reclaimed >= GB },
  { id: 'ten-scans', title: 'Regular check-up', detail: 'Run 10 scans.', test: (s) => s.scans >= 10 },
  { id: 'ten-gb', title: 'Spring clean', detail: 'Reclaim 10 GB in total.', test: (s) => s.reclaimed >= 10 * GB },
];

/** Level from real activity: scans and reclaimed space earn points. */
export function level(s) {
  const points = s.scans * 10 + s.cleanups * 15 + s.dryRuns * 5 + Math.floor(s.reclaimed / (256 * 1024 ** 2)) * 5;
  let lvl = 1, need = 30, acc = 0;
  while (points >= acc + need) { acc += need; lvl++; need = Math.round(need * 1.45); }
  return { level: lvl, points, into: points - acc, need };
}
