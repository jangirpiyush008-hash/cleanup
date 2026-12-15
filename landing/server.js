// Minimal static file server for the landing page. Zero dependencies,
// runs on Node 20+. Railway will `node landing/server.js`.

import { createServer } from 'node:http';
import { readdir, stat } from 'node:fs/promises';
import { createReadStream } from 'node:fs';
import { extname, join, resolve, dirname, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// Directory of THIS file. `fileURLToPath` handles spaces / unicode in the
// path correctly (import.meta.url returns URL-encoded characters otherwise).
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)));
const PORT = Number(process.env.PORT) || 3000;

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.css':  'text/css; charset=utf-8',
  '.js':   'application/javascript; charset=utf-8',
  '.svg':  'image/svg+xml',
  '.png':  'image/png',
  '.jpg':  'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.ico':  'image/x-icon',
  '.txt':  'text/plain; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.woff2': 'font/woff2',
  '.glb':  'model/gltf-binary',
  '.mjs':  'application/javascript; charset=utf-8',
  '.dmg':  'application/x-apple-diskimage',
  '.exe':  'application/vnd.microsoft.portable-executable',
  '.msi':  'application/x-msi',
  '.zip':  'application/zip',
};

// Extensions that should always download (never render inline).
const DOWNLOAD_EXTS = new Set(['.dmg', '.exe', '.msi', '.zip']);

// Phase 14: only these top-level entries are public. Everything else in
// landing/ (server.js, dotfiles, anything added later) is never served.
const PUBLIC_DIRS = new Set(['assets', 'brand', 'downloads']);
const PUBLIC_FILES = new Set(['index.html']);

// Sent with every response. The page loads only its own files; three.js
// turns the embedded model textures into blob: URLs.
const SECURITY_HEADERS = {
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'X-Frame-Options': 'DENY',
  'Strict-Transport-Security': 'max-age=31536000',
  'Permissions-Policy': 'camera=(), microphone=(), geolocation=()',
  'Content-Security-Policy': "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' data: blob:; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
};

function send(res, code, headers, body) {
  res.writeHead(code, { ...SECURITY_HEADERS, ...headers });
  res.end(body);
}

/** Is this resolved path one we may serve? */
function isPublic(filePath) {
  if (filePath !== ROOT && !filePath.startsWith(ROOT + sep)) return false;
  const parts = filePath.slice(ROOT.length + 1).split(sep);
  if (parts.some((p) => p.startsWith('.'))) return false; // dotfiles / dot-dirs
  return parts.length === 1 ? PUBLIC_FILES.has(parts[0]) : PUBLIC_DIRS.has(parts[0]);
}

const server = createServer(async (req, res) => {
  try {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      send(res, 405, { Allow: 'GET, HEAD' }, 'Method not allowed');
      return;
    }
    // Strip query string, normalize, and prevent path escapes.
    let urlPath;
    try {
      urlPath = decodeURIComponent((req.url || '/').split('?')[0]);
    } catch {
      send(res, 400, {}, 'Bad request');
      return;
    }
    if (urlPath.includes('\0')) { send(res, 400, {}, 'Bad request'); return; }

    // Manifest of installer files currently available in landing/downloads/.
    // The landing page uses this to know which platform buttons to enable —
    // Mac / Windows / Android all light up automatically the moment the
    // matching file is dropped into that directory by the Docker build.
    if (urlPath === '/api/downloads') {
      const dir = join(ROOT, 'downloads');
      const entries = await readdir(dir).catch(() => []);
      const list = [];
      for (const name of entries) {
        try {
          const s = await stat(join(dir, name));
          if (s.isFile()) list.push({ name, size: s.size });
        } catch {}
      }
      send(res, 200, {
        'Content-Type': 'application/json; charset=utf-8',
        'Cache-Control': 'no-cache',
      }, JSON.stringify({ files: list }));
      return;
    }

    // Direct download: /download/mac streams the newest .dmg bundled into
    // landing/downloads/ as an attachment, so the download starts on click
    // from this site (no redirect to GitHub). Works without JavaScript.
    if (urlPath === '/download/mac' || urlPath === '/download/mac/') {
      const dir = join(ROOT, 'downloads');
      const dmgs = (await readdir(dir).catch(() => []))
        .filter((n) => n.toLowerCase().endsWith('.dmg'))
        .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
      if (!dmgs.length) {
        send(res, 503, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-cache', 'Retry-After': '3600' }, '<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Download unavailable</title>'
          + '<body style="font:16px/1.5 system-ui,sans-serif;max-width:520px;margin:15vh auto;padding:0 20px;color:#1F1F23;background:#F4F3EF">'
          + '<h1 style="font-size:24px">The Mac download is being updated.</h1><p>Please try again in a little while.</p><p><a href="/" style="color:#B85E00">Back to Mac Cleaner</a></p>');
        return;
      }
      const name = dmgs[0];
      const file = join(dir, name);
      const s = await stat(file);
      res.writeHead(200, {
        ...SECURITY_HEADERS,
        'Content-Type': 'application/x-apple-diskimage',
        'Content-Length': s.size,
        'Content-Disposition': `attachment; filename="${name.replace(/["\\\r\n]/g, '_')}"`,
        'Cache-Control': 'no-cache',
      });
      if (req.method === 'HEAD') { res.end(); return; }
      createReadStream(file).pipe(res);
      return;
    }

    let rel = urlPath === '/' ? 'index.html' : urlPath.replace(/^\/+/, '');
    // A page route like /features (no extension, not a public folder)
    // is the single page itself.
    const first = rel.split('/')[0];
    if (!extname(rel) && !PUBLIC_DIRS.has(first) && !rel.startsWith('.')) rel = 'index.html';
    const filePath = resolve(join(ROOT, rel));

    // Sandbox: refuse anything outside the public part of ROOT.
    if (!isPublic(filePath)) {
      send(res, 404, { 'Content-Type': 'text/plain; charset=utf-8' }, 'Not found');
      return;
    }

    // Unknown page routes (no extension) fall back to index.html; a missing
    // file is a real 404.
    let target = filePath;
    let s;
    try {
      s = await stat(target);
      if (s.isDirectory()) { target = join(target, 'index.html'); s = await stat(target); }
    } catch {
      if (extname(filePath)) {
        send(res, 404, { 'Content-Type': 'text/plain; charset=utf-8' }, 'Not found');
        return;
      }
      target = join(ROOT, 'index.html');
      s = await stat(target);
    }

    const ext = extname(target).toLowerCase();
    const filename = (target.split(sep).pop() || 'download').replace(/["\\\r\n]/g, '_');
    const headers = {
      ...SECURITY_HEADERS,
      'Content-Type': MIME[ext] || 'application/octet-stream',
      'Content-Length': s.size,
      'Cache-Control': ext === '.html' ? 'no-cache' : 'public, max-age=3600',
    };
    if (DOWNLOAD_EXTS.has(ext)) {
      // Force download regardless of browser previewing behavior.
      headers['Content-Disposition'] = `attachment; filename="${filename}"`;
    }

    // Stream, never buffer: installers are ~100 MB each.
    res.writeHead(200, headers);
    if (req.method === 'HEAD') { res.end(); return; }
    const stream = createReadStream(target);
    stream.on('error', () => res.destroy());
    stream.pipe(res);
  } catch (err) {
    if (res.headersSent) { res.destroy(); return; }
    send(res, 500, {}, 'Internal error');
    console.error(err);
  }
});

server.listen(PORT, '0.0.0.0', () => {
  console.log(`Mac Cleanup landing → http://0.0.0.0:${PORT}`);
});
