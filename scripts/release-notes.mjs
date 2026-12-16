// Prints the RELEASE_NOTES.md section for $VERSION (the "## <version>"
// heading up to the next "## "), plus the standard install note. Used for
// the GitHub release body and the in-app updater's "What's new".
import { readFileSync } from 'node:fs';

export function notesFor(version, { install = true } = {}) {
  const md = readFileSync(new URL('../RELEASE_NOTES.md', import.meta.url), 'utf8');
  const lines = md.split('\n');
  const start = lines.findIndex((l) => l.trim().startsWith(`## ${version}`));
  let body = '';
  if (start >= 0) {
    const rest = lines.slice(start + 1);
    const end = rest.findIndex((l) => l.startsWith('## '));
    body = (end >= 0 ? rest.slice(0, end) : rest).join('\n').trim();
  }
  if (!body) body = `Mac Cleaner ${version}.`;
  if (install) body += '\n\nUniversal build (Apple Silicon and Intel), macOS 12 or later. Not notarized yet: the first time, right-click the app and choose Open.';
  return body;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const v = process.env.VERSION;
  if (!v) { console.error('VERSION is required'); process.exit(1); }
  process.stdout.write(notesFor(v) + '\n');
}
