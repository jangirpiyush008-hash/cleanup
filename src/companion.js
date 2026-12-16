// Desktop MacBot companion (v3.1).
//
// Safety: its capability file grants only events and moving/dragging its
// own window, and the Rust cleanup commands refuse any window but "main".
// Everything it does is a reaction to events the Rust core emits after real
// work: `mc:discovery-progress`, `mc:discovery-event`, `mc:cleanup-item`
// (sent after the Trash confirmed a move) and `mc:companion` from the main
// window. It never reads the screen or other apps.
import { MacBot } from './brand/robot/robot.js';

const T = window.__TAURI__;
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches || localStorage.getItem('mc.robotMotion') === 'reduced';
const roamAllowed = () => !reduced() && localStorage.getItem('mc.robotRoam') !== '0';

let bot = null;
MacBot.mount(document.getElementById('bot'), { state: 'idle', interactive: false })
  .then((b) => { bot = b; bot.reduced = bot.reduced || reduced(); })
  .catch((e) => console.warn('MacBot failed to mount', e));

const setState = (s) => bot?.setState(s);
const react = (s) => bot?.react(s);

// ─── Speech bubble ────────────────────────────────────────────────
const bubble = document.getElementById('bubble');
let bubbleTimer = 0;
function say(text, ms = 2600) {
  bubble.textContent = text;
  bubble.hidden = false;
  clearTimeout(bubbleTimer);
  bubbleTimer = setTimeout(() => { bubble.hidden = true; }, ms);
}
const fmtBytes = (n) => {
  if (!n) return '0 B';
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.min(u.length - 1, Math.floor(Math.log(n) / Math.log(1000)));
  return `${(n / 1000 ** i).toFixed(i ? 1 : 0)} ${u[i]}`;
};

// ─── Lasers (animation only) ──────────────────────────────────────
const fx = document.getElementById('fx');
const fxQueue = [];
let fxBusy = false;
function laser() {
  if (reduced()) return;
  fxQueue.push(1);
  if (fxQueue.length > 6) fxQueue.splice(0, fxQueue.length - 6); // never fall far behind reality
  if (!fxBusy) drain();
}
function drain() {
  if (!fxQueue.length) { fxBusy = false; return; }
  fxBusy = true;
  fxQueue.shift();
  const W = innerWidth, H = innerHeight;
  const eyes = [[W / 2 - 12, H - 112], [W / 2 + 12, H - 112]];
  const tx = Math.random() < 0.5 ? 14 + Math.random() * 30 : W - 14 - Math.random() * 30;
  const ty = H - 30 - Math.random() * 40;
  for (const [ex, ey] of eyes) {
    const dx = tx - ex, dy = ty - ey;
    const beam = document.createElement('div');
    beam.className = 'laser';
    beam.style.left = `${ex}px`; beam.style.top = `${ey}px`;
    beam.style.width = `${Math.hypot(dx, dy)}px`;
    beam.style.setProperty('--a', `${Math.atan2(dy, dx)}rad`);
    fx.appendChild(beam);
    setTimeout(() => beam.remove(), 450);
  }
  const spark = document.createElement('div');
  spark.className = 'spark';
  spark.style.left = `${tx - 4}px`; spark.style.top = `${ty - 4}px`;
  fx.appendChild(spark);
  setTimeout(() => spark.remove(), 540);
  for (let i = 0; i < 7; i++) {
    const b = document.createElement('div');
    b.className = 'bit';
    b.style.left = `${tx}px`; b.style.top = `${ty}px`;
    b.style.setProperty('--dx', `${(Math.random() - 0.5) * 50}px`);
    b.style.setProperty('--dy', `${-10 - Math.random() * 30}px`);
    fx.appendChild(b);
    setTimeout(() => b.remove(), 720);
  }
  setTimeout(drain, 330);
}

// ─── Roaming across the desktop (only while the app is busy) ──────
const win = T?.window?.getCurrentWindow?.();
const PhysicalPosition = T?.dpi?.PhysicalPosition;
let busy = false, home = null, roamTimer = 0, anim = 0;

async function area() {
  const m = await T.window.currentMonitor();
  if (!m) return null;
  const wa = m.workArea || { position: m.position, size: m.size };
  const size = await win.outerSize();
  return { x0: wa.position.x, y0: wa.position.y, x1: wa.position.x + wa.size.width - size.width, y1: wa.position.y + wa.size.height - size.height };
}
function glide(to, ms = 1400) {
  cancelAnimationFrame(anim);
  return win.outerPosition().then((from) => new Promise((resolve) => {
    const t0 = performance.now();
    const step = (now) => {
      const k = Math.min(1, (now - t0) / ms);
      const e = k < 0.5 ? 2 * k * k : 1 - (-2 * k + 2) ** 2 / 2;
      const x = Math.round(from.x + (to.x - from.x) * e), y = Math.round(from.y + (to.y - from.y) * e);
      win.setPosition(new PhysicalPosition(x, y)).catch(() => {});
      if (k < 1) anim = requestAnimationFrame(step); else resolve();
    };
    anim = requestAnimationFrame(step);
  }));
}
async function roamOnce() {
  if (!busy || !roamAllowed() || !win || !PhysicalPosition) return;
  try {
    const a = await area();
    if (a) await glide({ x: a.x0 + Math.random() * Math.max(0, a.x1 - a.x0), y: a.y0 + Math.random() * Math.max(0, a.y1 - a.y0) }, 1600 + Math.random() * 900);
  } catch { /* moving is cosmetic */ }
  if (busy) roamTimer = setTimeout(roamOnce, 2500 + Math.random() * 2500);
}
async function startBusy(state) {
  setState(state || 'scanning');
  if (busy) return;
  busy = true;
  try { home = win ? await win.outerPosition() : null; } catch { home = null; }
  clearTimeout(roamTimer);
  roamTimer = setTimeout(roamOnce, 1200);
}
async function stopBusy() {
  if (!busy) return;
  busy = false;
  clearTimeout(roamTimer);
  if (home && win && PhysicalPosition && roamAllowed()) { try { await glide(home, 1200); } catch { /* ignore */ } }
  setState('idle');
}

// ─── Events from the core and the main window ─────────────────────
const on = (name, fn) => T?.event?.listen?.(name, (ev) => fn(ev.payload || {}));
on('mc:companion', (p) => {
  if (p.kind === 'busy') startBusy(p.state);
  else if (p.kind === 'idle') stopBusy();
});
let lastProgressSay = 0;
on('mc:discovery-progress', (p) => {
  if (p.finished) return;
  if (!busy) startBusy('scanning');
  const now = performance.now();
  if (now - lastProgressSay > 9000 && p.counters) {
    lastProgressSay = now;
    say(p.paused ? 'Paused' : `${(p.counters.files || 0).toLocaleString()} files · ${fmtBytes(p.counters.allocated_bytes)}`);
  }
});
const SAY = {
  large_file_discovered: (e) => `Big file: ${fmtBytes(e.bytes)}`,
  cache_discovered: (e) => `Cache found · ${fmtBytes(e.bytes)}`,
  protected_item_discovered: () => 'Protected — hands off',
  permission_denied: () => 'macOS kept a folder private',
  scan_completed: () => 'All mapped!',
};
const REACT = { large_file_discovered: 'inspecting', cache_discovered: 'discovering', protected_item_discovered: 'protected', permission_denied: 'thinking', scan_completed: 'celebrating' };
let lastEv = 0;
on('mc:discovery-event', (e) => {
  const now = performance.now();
  if (now - lastEv < 2200) return;
  lastEv = now;
  if (REACT[e.kind]) react(REACT[e.kind]);
  if (SAY[e.kind]) say(SAY[e.kind](e));
});
let cleaned = 0;
on('mc:cleanup-started', (p) => { cleaned = 0; startBusy('cleaning'); say(`Cleaning ${p.count} item${p.count === 1 ? '' : 's'}…`); });
on('mc:cleanup-item', (p) => {
  // Fired only after the Trash confirmed (or refused) this item.
  if (p.outcome === 'moved-to-trash') { cleaned += p.bytes || 0; laser(); react('cleaning'); }
  else react('protected');
});
on('mc:cleanup-finished', (p) => {
  setTimeout(() => {
    if (p.moved) { react('celebrating'); say(`${fmtBytes(cleaned)} moved to the Trash`, 4000); }
    else say('Nothing was moved');
  }, Math.min(2000, fxQueue.length * 330 + 300));
});
