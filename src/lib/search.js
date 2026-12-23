// Search over what has already been measured. It never reads the disk, so a
// result can only be something a scan or report really found.
import { canSelect, onDisk } from './sets.js';
import * as fmt from './fmt.js';

export const KINDS = [
  ['all', 'Everything'], ['finding', 'Cleanup findings'], ['app', 'Apps'], ['folder', 'Folders'],
  ['file', 'Files'], ['category', 'Categories'], ['duplicate', 'Duplicates'], ['dev', 'Developer'],
];
export const TYPES = [
  ['', 'Any type'], ['image', 'Images'], ['video', 'Videos'], ['audio', 'Audio'], ['document', 'Documents'], ['archive', 'Archives'],
  ['installer', 'Installers and disk images'], ['code', 'Code and text'], ['app', 'Apps'], ['folder', 'Folders'], ['other', 'Other files'],
];
const EXT = {
  image: 'jpg jpeg png gif heic heif webp avif tif tiff bmp svg psd raw cr2 cr3 nef arw dng', video: 'mov mp4 m4v mkv avi webm wmv mpg mpeg', audio: 'mp3 m4a aac wav aif aiff flac ogg',
  document: 'pdf doc docx xls xlsx ppt pptx pages numbers key rtf txt md csv odt epub', archive: 'zip tar gz tgz bz2 xz 7z rar zst', installer: 'dmg pkg iso exe msi',
  code: 'js mjs ts tsx jsx py rs go java kt swift c h cpp cs rb php sh json yml yaml toml xml html css sql log',
};
const TYPE_OF = new Map(Object.entries(EXT).flatMap(([t, l]) => l.split(' ').map((e) => [e, t])));
/** From the name alone. Items a scan offers as a whole folder are folders;
 *  one without a file ending stays "folder" only when the source says so. */
export function typeOf(e) {
  if (e.kind === 'app') return 'app';
  if (e.kind === 'folder') return 'folder';
  if (e.kind === 'category' || !e.path) return null;
  const m = /[^.]\.([a-z0-9]{1,8})$/i.exec(base(e.path));
  const ext = m && m[1].toLowerCase();
  if (ext === 'app') return 'app';
  if (ext && TYPE_OF.has(ext)) return TYPE_OF.get(ext);
  return e.kind === 'file' || e.kind === 'duplicate' ? 'other' : 'folder';
}
const DAY = 86400;
const base = (p) => String(p || '').split(/[\\/]/).pop();

export function collect(S) {
  const out = [];
  const add = (e) => out.push({ name: '', path: '', bytes: null, modified: null, app: null, category: null, risk: null, scanner: null, ...e });
  const fromSet = (kind, set, items) => (items || []).forEach((i) => add({
    kind, set, id: i.id, name: i.display_name, path: i.path, bytes: onDisk(i), modified: i.modified, app: i.app,
    category: i.category, risk: i.risk, scanner: i.scanner, selectable: canSelect(i),
  }));
  fromSet('finding', 'scan', S.report?.items);
  fromSet('dev', 'artifacts', S.sets.artifacts?.items);
  fromSet('duplicate', 'dup', S.sets.dup?.items);
  (S.data.appList?.data?.apps || []).forEach((a) => add({ kind: 'app', name: a.name, path: a.path, bytes: a.total_bytes, modified: a.modified, app: a.name, scanner: 'App Manager' }));
  const intel = S.data.intel?.data;
  (intel?.largest_dirs || []).forEach((d) => add({ kind: 'folder', name: d.name, path: d.path, bytes: d.allocated_bytes, modified: d.modified, app: d.owner_app, category: d.category, risk: d.safety, scanner: 'Storage Explorer' }));
  (intel?.largest_files || []).forEach((f) => add({ kind: 'file', name: f.name, path: f.path, bytes: f.allocated_bytes, modified: f.modified, category: f.category, risk: f.safety, scanner: 'Storage Explorer' }));
  (intel?.categories || []).forEach((c) => add({ kind: 'category', name: c.label, bytes: c.allocated_bytes, category: c.category, scanner: 'Storage Explorer' }));
  (S.data.devUsage?.data || []).forEach((t) => t.parts.forEach((p) => add({ kind: 'dev', name: `${t.tool} · ${p.label}`, path: p.path, bytes: p.bytes, category: 'developer-cache', scanner: 'Developer Center' })));
  return out;
}

const RISK_OF = { safe: 'safe-to-clean' };
export function filter(entries, f, now = Date.now() / 1000) {
  const words = String(f.q || '').toLowerCase().split(/\s+/).filter(Boolean);
  return entries.filter((e) => {
    if (f.kind && f.kind !== 'all' && e.kind !== f.kind) return false;
    if (f.type && typeOf(e) !== f.type) return false;
    if (f.minSize && !(e.bytes >= f.minSize)) return false;
    // An unknown date never passes an age filter: "old" must be measured.
    if (f.age && !(e.modified != null && now - e.modified >= f.age * DAY)) return false;
    if (f.risk && (RISK_OF[e.risk] || e.risk) !== f.risk) return false;
    if (f.scanner && e.scanner !== f.scanner) return false;
    if (f.app && e.app !== f.app) return false;
    if (f.volume && !(f.volume === '/' ? e.path && !e.path.startsWith('/Volumes/') : e.path.startsWith(`${f.volume}/`))) return false;
    if (!words.length) return true;
    const hay = [e.name, e.path, e.app, fmt.CATEGORY[e.category]?.label || e.category, e.scanner].filter(Boolean).join(' ').toLowerCase();
    return words.every((w) => hay.includes(w));
  });
}
export function sortBy(entries, key) {
  const v = [...entries];
  if (key === 'name') return v.sort((a, b) => a.name.localeCompare(b.name));
  if (key === 'oldest') return v.sort((a, b) => (a.modified ?? Infinity) - (b.modified ?? Infinity));
  return v.sort((a, b) => (b.bytes || 0) - (a.bytes || 0));
}
export const options = (entries, key) => [...new Set(entries.map((e) => e[key]).filter(Boolean))].sort();
export const fileName = base;
