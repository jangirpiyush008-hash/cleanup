// Writes the in-app updater manifest (latest.json) to stdout.
//
// tauri-plugin-updater on macOS can only install a gzip'd tar of the .app
// bundle (Tauri's ".app.tar.gz" updater artifact) — not a DMG. One
// universal archive serves both Apple Silicon and Intel.
//
// Extra fields the app reads from `rawJson` (the plugin ignores them):
//   minimum_macos — the app refuses to offer an update this Mac can't run
//   sizes         — download size per platform key, shown before download
// Env: VERSION, UPD (the archive file name; its .sig must sit next to it).
import { readFileSync, statSync } from 'node:fs';
import { notesFor } from './release-notes.mjs';

const { VERSION, UPD } = process.env;
if (!VERSION || !UPD) { console.error('VERSION and UPD are required'); process.exit(1); }
const conf = JSON.parse(readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
const signature = readFileSync(`${UPD}.sig`, 'utf8').trim();
const size = statSync(UPD).size;
const url = `https://github.com/jangirpiyush008-hash/cleanup/releases/download/v${VERSION}/${UPD}`;
const keys = ['darwin-aarch64', 'darwin-x86_64', 'darwin-universal'];
const manifest = {
  version: VERSION,
  notes: notesFor(VERSION, { install: false }),
  pub_date: new Date().toISOString().replace(/\.\d{3}Z$/, 'Z'),
  minimum_macos: conf.bundle.macOS.minimumSystemVersion,
  platforms: Object.fromEntries(keys.map((k) => [k, { signature, url }])),
  sizes: Object.fromEntries(keys.map((k) => [k, size])),
};
process.stdout.write(JSON.stringify(manifest, null, 2) + '\n');
