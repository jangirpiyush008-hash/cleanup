// Formatting helpers. Sizes use binary units (what Finder calls GB is
// decimal, but the backend reports bytes and we label honestly).

export function bytes(n, { compact = false } = {}) {
  if (n == null || n < 0 || Number.isNaN(n)) return '—';
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB', 'PB'];
  let v = n / 1024, i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  const num = v >= 100 || compact ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2);
  return `${num} ${units[i]}`;
}

/** Split into number + unit for big display figures. */
export function bytesParts(n) {
  const s = bytes(n);
  const i = s.lastIndexOf(' ');
  return i < 0 ? [s, ''] : [s.slice(0, i), s.slice(i + 1)];
}

export function count(n, one, many = one + 's') {
  const v = Number(n || 0);
  return `${v.toLocaleString()} ${v === 1 ? one : many}`;
}

export function pct(part, whole) {
  if (!whole) return 0;
  return Math.max(0, Math.min(100, (part / whole) * 100));
}

export function duration(ms) {
  if (ms == null) return '—';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)} s`;
  const m = Math.floor(s / 60);
  return `${m} min ${Math.round(s % 60)} s`;
}

export function ago(ts) {
  if (!ts) return 'never';
  const d = (Date.now() - new Date(ts).getTime()) / 1000;
  if (d < 45) return 'just now';
  if (d < 3600) return `${Math.round(d / 60)} min ago`;
  if (d < 86400) return `${Math.round(d / 3600)} h ago`;
  const days = Math.round(d / 86400);
  if (days < 30) return `${days} day${days === 1 ? '' : 's'} ago`;
  return new Date(ts).toLocaleDateString();
}

export function dateTime(ts) {
  if (!ts) return '—';
  return new Date(ts).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

/** Replace the home directory with ~ and middle-truncate long paths. */
export function shortPath(p, home = '', max = 64) {
  if (!p) return '';
  let s = String(p);
  if (home && s.startsWith(home)) s = '~' + s.slice(home.length);
  if (s.length <= max) return s;
  const keep = max - 1;
  return s.slice(0, Math.ceil(keep * 0.35)) + '…' + s.slice(s.length - Math.floor(keep * 0.65));
}

export const RISK = {
  'safe-to-clean': { label: 'Safe to clean', badge: 'safe' },
  review: { label: 'Review', badge: 'review' },
  protected: { label: 'Protected', badge: 'protected' },
  safe: { label: 'Safe', badge: 'safe' },
};

export const CATEGORY = {
  'browser-cache': { label: 'Browser caches', icon: 'globe' },
  'application-cache': { label: 'Application caches', icon: 'apps' },
  'developer-cache': { label: 'Developer caches', icon: 'code' },
  'package-manager': { label: 'Package managers', icon: 'layers' },
  logs: { label: 'Logs', icon: 'file' },
  temp: { label: 'Temporary files', icon: 'clock' },
  'large-file': { label: 'Large files', icon: 'fileBig' },
  duplicate: { label: 'Duplicates', icon: 'copy' },
  xcode: { label: 'Xcode', icon: 'code' },
  homebrew: { label: 'Homebrew', icon: 'layers' },
  docker: { label: 'Docker', icon: 'layers' },
  snapshots: { label: 'System snapshots', icon: 'history' },
  'system-managed': { label: 'System managed', icon: 'settings' },
  installer: { label: 'Installers', icon: 'download' },
  'crash-report': { label: 'Crash reports', icon: 'alert' },
  'build-artifact': { label: 'Build output', icon: 'code' },
  'app-leftover': { label: 'App leftovers', icon: 'trash' },
  application: { label: 'Applications', icon: 'apps' },
  other: { label: 'Other', icon: 'file' },
};

export const DEV_CATEGORIES = ['developer-cache', 'package-manager', 'xcode', 'docker', 'homebrew'];

/** Bytes per second; null means the system did not report it. */
export const rate = (n) => (n == null ? 'Unavailable' : `${bytes(Math.round(n))}/s`);
export const percent = (n, d = 0) => (n == null ? 'Unavailable' : `${Number(n).toFixed(d)}%`);
/** Unix seconds → relative time. */
export const agoSecs = (s) => (s == null ? null : ago(s * 1000));
