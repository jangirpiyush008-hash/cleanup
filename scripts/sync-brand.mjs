// Copies the shared brand kit (/brand) into the two places that serve it:
//   src/brand      → bundled into the desktop app (Tauri frontendDist)
//   landing/brand  → served by the website (the Docker image copies landing/)
// `node scripts/sync-brand.mjs --check` exits 1 if either copy has drifted.
import { readdirSync, readFileSync, mkdirSync, copyFileSync, statSync, rmSync, existsSync } from 'node:fs';
import { join, dirname, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const src = join(root, 'brand');
const targets = [join(root, 'src', 'brand'), join(root, 'landing', 'brand')];
const check = process.argv.includes('--check');

function walk(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

const files = walk(src).map((p) => relative(src, p));
let drift = 0;
for (const t of targets) {
  if (!check && existsSync(t)) rmSync(t, { recursive: true });
  for (const f of files) {
    const from = join(src, f), to = join(t, f);
    if (check) {
      if (!existsSync(to) || !readFileSync(from).equals(readFileSync(to))) { console.error('drift:', relative(root, to)); drift++; }
    } else {
      mkdirSync(dirname(to), { recursive: true });
      copyFileSync(from, to);
    }
  }
  if (check && existsSync(t)) {
    for (const f of walk(t).map((p) => relative(t, p))) {
      if (!files.includes(f)) { console.error('extra:', relative(root, join(t, f))); drift++; }
    }
  }
}
if (check) {
  if (drift) { console.error(`${drift} brand file(s) out of sync — run: npm run brand:sync`); process.exit(1); }
  console.log('brand kit in sync');
} else {
  console.log(`synced ${files.length} files → ${targets.map((t) => relative(root, t)).join(', ')}`);
}
