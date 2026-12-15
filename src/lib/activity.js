// Activity log + MacBot progress. Since Phase 12 both live in the app's
// SQLite store and are written by the backend commands that did the work
// (scan, dry run, cleanup) — the webview can't add entries or XP for those.
// Summaries only: counts, sizes and categories, never paths.
import { api } from './ipc.js';

/** Backend rows `{ id, kind, at, summary }` → the flat shape the views use. */
export function normalize(row) {
  return { id: row.id, type: row.kind, at: row.at, ...(row.summary || {}) };
}

export async function load(limit = 200) {
  try { return (await api.activity(limit)).map(normalize); } catch { return []; }
}

export async function loadProgress() {
  try { return await api.progress(); } catch { return null; }
}

export const lastScan = (list) => list.find((e) => e.type === 'scan') || null;

/** Lifetime totals for the Activity screen (display only; XP is separate). */
export function stats(list) {
  const scans = list.filter((e) => e.type === 'scan');
  const cleanups = list.filter((e) => e.type === 'cleanup');
  return {
    scans: scans.length,
    cleanups: cleanups.length,
    dryRuns: list.filter((e) => e.type === 'dry-run').length,
    itemsMoved: cleanups.reduce((a, e) => a + (e.moved || 0), 0),
    reclaimed: cleanups.reduce((a, e) => a + (e.reclaimed || 0), 0),
    firstAt: list.length ? list[list.length - 1].at : null,
  };
}

// The Phase 11 builds kept a log in localStorage; it's superseded by the
// SQLite store (3.0 was never released, so there's nothing to migrate).
try { localStorage.removeItem('mc.activity.v1'); } catch { /* ignore */ }
