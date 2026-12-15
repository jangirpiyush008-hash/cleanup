// Mac Cleaner website. No framework, no third-party requests: icons, fonts,
// the 3D robot and every image are served from this site.
import { icon, logoMark } from '/brand/icons.js';
import { MacBot } from '/brand/robot/robot.js';

const reduced = matchMedia('(prefers-reduced-motion: reduce)');
const canHover = matchMedia('(hover: hover) and (pointer: fine)');

// ─── Icons ────────────────────────────────────────────────────────
document.querySelectorAll('[data-icon]').forEach((el) => {
  el.innerHTML = icon(el.dataset.icon, 'icon');
  el.setAttribute('aria-hidden', 'true');
});
document.querySelectorAll('[data-logo]').forEach((el) => { el.innerHTML = logoMark(26); el.setAttribute('aria-hidden', 'true'); });

// ─── Downloads ────────────────────────────────────────────────────
// The server lists the installers actually present in landing/downloads/
// (bundled by the Docker build). Only the Mac build is offered; Windows is
// shown as "coming soon" until it is ready, whatever files exist.
(async function downloads() {
  const ua = navigator.userAgent || '';
  const isIOS = /iphone|ipad|ipod/i.test(ua);
  const isAndroid = /android/i.test(ua);
  const isWin = /windows/i.test(ua);
  const soon = document.querySelector('.hero__soon');
  if (soon && (isIOS || isAndroid)) soon.lastChild.textContent = ' Mac Cleaner runs on a Mac. Open this page on your Mac to download it.';
  else if (soon && isWin) soon.lastChild.textContent = ' The Windows version is coming soon. The download here is for Mac.';

  let files = [];
  try {
    const r = await fetch('/api/downloads', { cache: 'no-store' });
    if (r.ok) files = (await r.json()).files || [];
  } catch { /* offline preview: keep the GitHub Releases links */ }

  // Same choice as the server's /download/mac: the newest .dmg by name.
  const dmg = files
    .filter((f) => f.name.toLowerCase().endsWith('.dmg'))
    .sort((a, b) => b.name.localeCompare(a.name, undefined, { numeric: true }))[0];
  // Buttons always point at /download/mac, which streams the installer from
  // this site. The manifest only adds the version and size.
  if (!dmg) {
    document.querySelectorAll('[data-download-meta]').forEach((el) => { el.textContent = 'The Mac download is being updated. Please check back shortly.'; });
    return;
  }
  const version = (dmg.name.match(/\d+\.\d+\.\d+/) || [])[0];
  const mb = `${(dmg.size / 1024 ** 2).toFixed(1)} MB`;
  document.querySelectorAll('a[data-download="mac"][href="/download/mac"]').forEach((a) => a.setAttribute('download', dmg.name));
  document.querySelectorAll('[data-download-meta]').forEach((el) => {
    el.textContent = [version && `v${version}`, mb, 'macOS 12 or later', 'Apple Silicon & Intel'].filter(Boolean).join(' · ');
  });
  if (version) document.querySelectorAll('[data-download-version]').forEach((el) => { el.textContent = `v${version}`; });
  // The "coming soon" strip only makes sense while the bundled installer is
  // still the pre-3.0 build (the Docker build falls back to it until the 3.0
  // DMG is uploaded). Once a 3.x DMG is served, the page matches the app.
  if (version && Number(version.split('.')[0]) >= 3) document.querySelectorAll('[data-release-status]').forEach((el) => { el.hidden = true; });
})();

// ─── Screenshot tabs ──────────────────────────────────────────────
document.querySelectorAll('[data-tabs]').forEach((root) => {
  const tabs = [...root.querySelectorAll('[role="tab"]')];
  const select = (tab) => {
    tabs.forEach((t) => {
      const on = t === tab;
      t.setAttribute('aria-selected', on);
      t.setAttribute('aria-pressed', on);
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute('aria-controls')).hidden = !on;
    });
  };
  tabs.forEach((t, i) => {
    t.addEventListener('click', () => select(t));
    t.addEventListener('keydown', (e) => {
      const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
      if (!d) return;
      const next = tabs[(i + d + tabs.length) % tabs.length];
      next.focus(); select(next);
    });
  });
});

// ─── MacBot companion ─────────────────────────────────────────────
// One robot for the whole page. It rests in "docks" (hero, download) when
// they are on screen; otherwise it flies alongside you as you scroll. Hover
// anything marked data-bot="state" and it flies over to it and reacts:
// download buttons → wave, features → inspect, safety → protect pose,
// screenshots → excited, steps/FAQ → thinking. Its head follows the pointer.
// With reduced motion it simply stays in the hero.
const BW = 280, BH = 320;                 // render box (scaled with transform)
const ONCE = new Set(['greeting', 'discovering', 'protected', 'duplicates']);
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

async function companion() {
  const heroDock = document.querySelector('[data-bot-dock="hero"]');
  if (!heroDock) return;

  if (reduced.matches) {
    const bot = await MacBot.mount(heroDock, { state: 'idle' });
    bot.react('greeting');
    return;
  }

  const layer = document.createElement('div');
  layer.className = 'site-bot';
  layer.setAttribute('aria-hidden', 'true');
  const stage = document.createElement('div');
  stage.className = 'site-bot__stage';
  layer.appendChild(stage);
  document.body.appendChild(layer);

  const bot = await MacBot.mount(stage, { state: 'idle', sleepAfterMs: 90000 });
  bot.react('greeting');

  const docks = [...document.querySelectorAll('[data-bot-dock]')];
  let hovered = null, lastReact = new WeakMap(), lastDock = 'hero';
  const pos = { x: 0, y: 0, s: 1 }, vel = { x: 0, y: 0 };
  let wander = { side: 1, y: 0.55, until: 0 };
  let first = true, lastT = 0, raf = 0;

  function onEnter(el) {
    hovered = el;
    const st = el.dataset.bot;
    const now = performance.now();
    if (ONCE.has(st)) {
      if (now - (lastReact.get(el) || 0) > 1500) { lastReact.set(el, now); bot.react(st); }
    } else bot.setState(st);
    kick();
  }
  function onLeave(el) {
    if (hovered !== el) return;
    hovered = null;
    bot.setState('idle');
    kick();
  }
  document.querySelectorAll('[data-bot]').forEach((el) => {
    el.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse' || canHover.matches) onEnter(el); });
    el.addEventListener('pointerleave', () => onLeave(el));
    el.addEventListener('focusin', () => onEnter(el));
    el.addEventListener('focusout', () => onLeave(el));
  });

  function visibleDock(vw, vh) {
    let best = null, bestRatio = 0;
    for (const d of docks) {
      const r = d.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const vis = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0)) / r.height;
      if (vis > bestRatio) { best = { el: d, r }; bestRatio = vis; }
    }
    return bestRatio >= 0.45 ? best : null;
  }

  function target(now) {
    const vw = innerWidth, vh = innerHeight;
    const small = vw < 720;
    if (hovered) {
      const r = hovered.getBoundingClientRect();
      const s = small ? 0.34 : 0.46;
      const w = BW * s, h = BH * s;
      if (r.height < 64) {
        // Buttons: hover beside them.
        let x = r.right + 10;
        if (x + w > vw - 8) x = r.left - w - 10;
        if (x < 8) x = clamp(r.right - w * 0.9, 8, vw - w - 8);
        return { x, y: clamp(r.top + r.height / 2 - h / 2, 70, vh - h - 8), s };
      }
      // Cards, screenshots, rows: sit on the element's top-right corner,
      // which is empty in every card, so no neighbouring text is covered.
      const sc = small ? 0.3 : 0.36, cw = BW * sc, ch = BH * sc;
      return { x: clamp(r.right - cw * 0.92, 8, vw - cw - 8), y: clamp(r.top - ch * 0.34, 66, vh - ch - 8), s: sc };
    }
    const dock = visibleDock(vw, vh);
    if (dock) {
      const r = dock.r;
      const s = Math.min(r.width / BW, r.height / BH);
      if (dock.el.dataset.botDock !== lastDock) {
        lastDock = dock.el.dataset.botDock;
        if (lastDock === 'download') bot.react('greeting');
      }
      return { x: r.left + (r.width - BW * s) / 2, y: r.top + (r.height - BH * s) / 2, s };
    }
    lastDock = null;
    // Roaming: drift down the page beside the content, switching sides now
    // and then. On phones it waits small in the bottom corner instead.
    if (small) {
      // Phones: no floating over text. Ride along with the nearest dock
      // (it scrolls off-screen with it).
      let near = null, best = Infinity;
      for (const d of docks) {
        const r = d.getBoundingClientRect();
        const dist = Math.abs(r.top + r.height / 2 - vh / 2);
        if (r.width && dist < best) { best = dist; near = r; }
      }
      if (near) { const s = Math.min(near.width / BW, near.height / BH); return { x: near.left + (near.width - BW * s) / 2, y: near.top + (near.height - BH * s) / 2, s }; }
    }
    if (now > wander.until) wander = { side: -wander.side, y: 0.3 + Math.random() * 0.4, until: now + 7000 + Math.random() * 6000 };
    const s = 0.4, w = BW * s, h = BH * s;
    const x = wander.side > 0 ? vw - w - 18 : 18;
    const y = clamp(vh * wander.y - h / 2 + Math.sin(now / 1400) * 14, 76, vh - h - 12);
    return { x, y, s };
  }

  function frame(t) {
    raf = 0;
    const dt = Math.min(0.05, (t - (lastT || t)) / 1000);
    lastT = t;
    const tg = target(t);
    if (first) { Object.assign(pos, tg); first = false; }
    const k = 26, c = 9.5;
    vel.x += ((tg.x - pos.x) * k - vel.x * c) * dt;
    vel.y += ((tg.y - pos.y) * k - vel.y * c) * dt;
    pos.x += vel.x * dt;
    pos.y += vel.y * dt;
    pos.s += (tg.s - pos.s) * Math.min(1, dt * 7);
    const bank = clamp(vel.x * 0.012, -12, 12);
    layer.style.transform = `translate3d(${pos.x.toFixed(1)}px, ${pos.y.toFixed(1)}px, 0) rotate(${bank.toFixed(2)}deg) scale(${pos.s.toFixed(4)})`;
    const moving = Math.abs(vel.x) + Math.abs(vel.y) > 0.5 || Math.abs(tg.s - pos.s) > 0.002;
    // Roaming bobs continuously; otherwise stop once settled (scroll/hover restart it).
    if (!document.hidden && (moving || (!hovered && !visibleDock(innerWidth, innerHeight)))) raf = requestAnimationFrame(frame);
  }
  function kick() { if (!raf && !document.hidden) { lastT = 0; raf = requestAnimationFrame(frame); } }

  addEventListener('scroll', kick, { passive: true });
  addEventListener('resize', kick);
  document.addEventListener('visibilitychange', kick);
  reduced.addEventListener?.('change', () => location.reload());
  kick();
}
companion().catch((e) => console.warn('MacBot companion unavailable', e));
