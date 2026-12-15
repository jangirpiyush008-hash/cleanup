// One MacBot for the whole app. Screens mark where it should appear with
// `<div data-robot-slot data-robot-state="…">`; the host moves its single
// canvas into that slot on every render (one WebGL context, no reloads).
//
// Companion mode ("roam"): on screens without a docking slot, and on slots
// marked `data-robot-roam` (live scan, cleanup), MacBot leaves the layout and
// flies around the whole window in a fixed, click-through layer. It wanders
// only while the app is actually busy (scan running, cleanup running, a screen
// loading); when nothing is happening it settles on a perch in the corner so it
// never distracts from reading results. Roaming is off when the user turns off
// MacBot animation or the system asks for reduced motion.
import { MacBot, STATES } from '../brand/robot/robot.js';

const BUSY = new Set(['scanning', 'inspecting', 'cleaning', 'thinking', 'discovering', 'duplicates']);
const SIZE = { w: 118, h: 138 };
const MARGIN = 14;
const TOP = 46;            // below the titlebar drag region
const MAX_SPEED = 170;     // px/s
const rand = (a, b) => a + Math.random() * (b - a);

export function createRobotHost({ reducedMotion, roamEnabled = () => true }) {
  const el = document.createElement('div');
  el.className = 'robot-host';

  const layer = document.createElement('div');
  layer.className = 'robot-roam';
  layer.setAttribute('aria-hidden', 'true');
  layer.hidden = true;
  document.body.appendChild(layer);

  let bot = null;
  let mounting = null;
  let pending = { state: 'idle', reactions: [] };
  let lastSlotState = null;
  let state = 'idle';
  let roaming = false;
  let awaySlot = null;

  // Flight model: a damped spring toward a target, with speed cap and bank.
  const pos = { x: 0, y: 0, s: 1 }, vel = { x: 0, y: 0 };
  let target = null, dwellUntil = 0, raf = 0, lastT = 0;

  function ensure() {
    if (bot || mounting) return;
    mounting = MacBot.mount(el, { state: pending.state, interactive: true }).then((b) => {
      bot = b;
      bot.reduced = bot.reduced || reducedMotion();
      pending.reactions.forEach((r) => bot.react(r));
      pending.reactions = [];
    }).catch((e) => console.warn('MacBot failed to mount', e));
  }

  const systemReduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
  const canRoam = () => roamEnabled() && !reducedMotion() && !systemReduced();

  function bounds() {
    return {
      x0: MARGIN, y0: TOP,
      x1: Math.max(MARGIN, innerWidth - SIZE.w - MARGIN),
      y1: Math.max(TOP, innerHeight - SIZE.h - MARGIN),
    };
  }

  // Resting spot: small, in the top-right corner of the titlebar strip. Every
  // screen leaves that area empty, so a resting MacBot never covers content.
  const PERCH_SCALE = 0.58;
  function perch() {
    return { x: innerWidth - SIZE.w * PERCH_SCALE - 16, y: 8, s: PERCH_SCALE };
  }

  function wanderTarget() {
    const b = bounds();
    for (let i = 0; i < 8; i++) {
      const t = { x: rand(b.x0, b.x1), y: rand(b.y0, b.y1) };
      t.s = 1;
      if (Math.hypot(t.x - pos.x, t.y - pos.y) > 180) return t;
    }
    return { x: rand(b.x0, b.x1), y: rand(b.y0, b.y1), s: 1 };
  }

  function place() {
    const bank = Math.max(-14, Math.min(14, vel.x * 0.06));
    layer.style.transform = `translate3d(${pos.x.toFixed(1)}px, ${pos.y.toFixed(1)}px, 0) rotate(${bank.toFixed(2)}deg) scale(${pos.s.toFixed(3)})`;
  }

  function tick(t) {
    raf = 0;
    if (!roaming) return;
    const dt = Math.min(0.05, (t - (lastT || t)) / 1000);
    lastT = t;
    const busy = BUSY.has(state);
    const now = performance.now();

    if (!busy) target = perch();
    else if (!target || (dwellUntil && now > dwellUntil)) { target = wanderTarget(); dwellUntil = 0; }

    pos.s += ((target.s ?? 1) - pos.s) * Math.min(1, dt * 4);
    const dx = target.x - pos.x, dy = target.y - pos.y;
    const dist = Math.hypot(dx, dy);
    if (dist < 4 && Math.hypot(vel.x, vel.y) < 8) {
      vel.x = vel.y = 0;
      if (busy && !dwellUntil) dwellUntil = now + rand(900, 2600);
    } else {
      const k = 9, c = 5.2;
      vel.x += (dx * k - vel.x * c) * dt;
      vel.y += (dy * k - vel.y * c) * dt;
      const sp = Math.hypot(vel.x, vel.y);
      if (sp > MAX_SPEED) { vel.x *= MAX_SPEED / sp; vel.y *= MAX_SPEED / sp; }
      pos.x += vel.x * dt;
      pos.y += vel.y * dt;
    }
    place();
    // Keep flying while there is somewhere to go; idle frames stop the loop.
    const settled = dist < 4 && !busy && Math.abs((target.s ?? 1) - pos.s) < 0.005;
    if (!document.hidden && !settled) raf = requestAnimationFrame(tick);
  }

  function kickFlight() {
    if (roaming && !raf && !document.hidden) { lastT = 0; raf = requestAnimationFrame(tick); }
  }

  function startRoam(fromRect) {
    if (!roaming) {
      roaming = true;
      layer.hidden = false;
      const b = bounds();
      if (fromRect && fromRect.width) {
        // Take off from where MacBot was standing.
        pos.x = Math.min(b.x1, Math.max(b.x0, fromRect.left + fromRect.width / 2 - SIZE.w / 2));
        pos.y = Math.min(b.y1, Math.max(b.y0, fromRect.top + fromRect.height / 2 - SIZE.h / 2));
        pos.s = 1;
      } else if (!pos.x && !pos.y) {
        Object.assign(pos, perch());
      }
      vel.x = vel.y = 0;
      target = null; dwellUntil = 0;
      place();
    }
    if (el.parentNode !== layer) layer.appendChild(el);
    ensure();
    kickFlight();
  }

  function stopRoam() {
    if (!roaming) return;
    roaming = false;
    layer.hidden = true;
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
  }

  function setAway(slot) {
    if (awaySlot && awaySlot !== slot) awaySlot.closest('.card, section')?.classList.remove('robot-away');
    awaySlot = slot;
    slot?.closest('.card, section')?.classList.add('robot-away');
  }

  document.addEventListener('visibilitychange', kickFlight);
  addEventListener('resize', () => { if (roaming) { target = null; kickFlight(); } });

  return {
    attach(view) {
      const slot = view.querySelector('[data-robot-slot]');
      const wantsRoam = !slot || slot.hasAttribute('data-robot-roam');
      const rect = el.isConnected && !roaming ? el.getBoundingClientRect() : null;

      if (wantsRoam && canRoam()) {
        setAway(slot);
        startRoam(rect);
      } else if (slot) {
        stopRoam();
        setAway(null);
        slot.appendChild(el);
        ensure();
      } else {
        stopRoam();
        setAway(null);
        document.getElementById('robot-park')?.appendChild(el);
        lastSlotState = null;
        return;
      }
      // A slot's declared state applies when the screen first shows it;
      // later events (scan progress, cleanup results) override it.
      const st = slot?.dataset.robotState;
      if (st && st !== lastSlotState) {
        lastSlotState = st;
        if (STATES[st]?.once) this.react(st); else this.setState(st);
      } else if (!slot) {
        lastSlotState = null;
      }
    },
    setState(name) {
      state = name;
      pending.state = name;
      bot?.setState(name);
      kickFlight();
    },
    react(name) {
      if (bot) bot.react(name); else pending.reactions.push(name);
    },
    poke() { bot?.poke(); },
    refreshMotion() {
      if (bot) {
        bot.reduced = reducedMotion() || systemReduced();
        bot._kick?.();
      }
    },
    get roaming() { return roaming; },
    get bot() { return bot; },
  };
}
