// Mac Cleanup — v0.2 (motherboard build)
// Entry point. Loads app state, mounts the phase-driven router.
// Uses Tauri's IPC via `window.__TAURI__.core.invoke` (requires
// `withGlobalTauri: true` in tauri.conf.json).

function invokeSafe(cmd, args) {
  if (!window.__TAURI__ || !window.__TAURI__.core || typeof window.__TAURI__.core.invoke !== 'function') {
    const err = new Error('Tauri IPC bridge not available. Try quitting and reopening Mac Cleanup.');
    console.error(err);
    return Promise.reject(err);
  }
  return window.__TAURI__.core.invoke(cmd, args);
}
const invoke = invokeSafe;

// ─── State ────────────────────────────────────────────────────────
const state = {
  phase: 'onboarding',   // onboarding | idle | scanning | results | review | confirming | cleaning | done
  scanProgress: 'Preparing…',
  scanMode: 'deep',      // 'quick' | 'deep' | 'full-system' | 'custom-folder' | 'external-drive'
  scanRoot: null,        // required for custom-folder / external-drive
  scanLive: null,        // { scanner, items_found_so_far, elapsed_ms, finished }
  report: null,
  selection: new Set(),  // explicit user-ticked ids ONLY
  plan: null,
  cleanupSummary: null,
  volume: { total: 0, free: 0, used: 0 },
  meta: null,
  dryRun: false,
  permissions: null,     // Phase 3: last fetched PermissionReport
};

// Phase 2: live progress events from the Rust scan command.
// The backend emits `mc:scan-progress` with { session_id, current_scanner,
// items_found_so_far, elapsed_ms, finished }. We surface the latest one
// in the scanning view so the UI doesn't look frozen for 30-60 s.
function wireScanProgress() {
  if (!window.__TAURI__ || !window.__TAURI__.event || typeof window.__TAURI__.event.listen !== 'function') {
    return; // no Tauri yet — gracefully skip
  }
  window.__TAURI__.event.listen('mc:scan-progress', (ev) => {
    const p = ev.payload || {};
    state.scanLive = p;
    if (state.phase === 'scanning') {
      state.scanProgress = p.finished
        ? `Finished ${p.current_scanner} — ${p.items_found_so_far} finding${p.items_found_so_far === 1 ? '' : 's'}`
        : `Scanning ${p.current_scanner}…`;
      render();
    }
  }).catch(() => { /* listener failures are non-fatal */ });
}
wireScanProgress();
const KEY_ONBOARDED = 'mc.onboarding.seen';
const KEY_THEME     = 'mc.theme';
const KEY_SFX       = 'mc.sfx';
try {
  if (localStorage.getItem(KEY_ONBOARDED) === '1') state.phase = 'idle';
  const t = localStorage.getItem(KEY_THEME);
  if (t === 'light' || t === 'dark') document.documentElement.setAttribute('data-theme', t);
  const s = localStorage.getItem(KEY_SFX);
  state.sfxOn = s !== '0';   // ON by default
} catch { state.sfxOn = true; }

// ═════════════════════════════════════════════════════════════════
// Sound effects — procedurally generated via Web Audio.
// No asset files, no CDN. Each sound evokes the motherboard theme:
// relay-snaps, power-up ramps, data clicks, electric chimes.
// Browsers block audio until the first user gesture, so we lazy-init.
// ═════════════════════════════════════════════════════════════════
let AC = null;
function getAC() {
  if (AC) return AC;
  try {
    AC = new (window.AudioContext || window.webkitAudioContext)();
  } catch { AC = null; }
  return AC;
}
function tone({ freq = 440, dur = 0.08, type = 'sine', gain = 0.08, slide = null, delay = 0 }) {
  if (!state.sfxOn) return;
  const ac = getAC(); if (!ac) return;
  const t0 = ac.currentTime + delay;
  const osc = ac.createOscillator();
  const g = ac.createGain();
  osc.type = type;
  osc.frequency.setValueAtTime(freq, t0);
  if (slide != null) osc.frequency.exponentialRampToValueAtTime(Math.max(1, slide), t0 + dur);
  g.gain.setValueAtTime(0.0001, t0);
  g.gain.exponentialRampToValueAtTime(gain, t0 + 0.005);
  g.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);
  osc.connect(g).connect(ac.destination);
  osc.start(t0);
  osc.stop(t0 + dur + 0.02);
}
function noise({ dur = 0.08, gain = 0.04, filterHz = 1000, delay = 0 }) {
  if (!state.sfxOn) return;
  const ac = getAC(); if (!ac) return;
  const t0 = ac.currentTime + delay;
  const buf = ac.createBuffer(1, Math.max(1, ac.sampleRate * dur), ac.sampleRate);
  const d = buf.getChannelData(0);
  for (let i = 0; i < d.length; i++) d[i] = (Math.random() * 2 - 1) * (1 - i / d.length);
  const src = ac.createBufferSource(); src.buffer = buf;
  const filt = ac.createBiquadFilter(); filt.type = 'bandpass'; filt.frequency.value = filterHz; filt.Q.value = 2;
  const g = ac.createGain(); g.gain.value = gain;
  src.connect(filt).connect(g).connect(ac.destination);
  src.start(t0);
}
// Continuous ambient "reading disk" soundscape: soft low hum + rhythmic data ticks.
// Starts on scan/cleanup begin, stops when the phase leaves.
let _ambient = null;
function startAmbientReading() {
  stopAmbientReading();
  if (!state.sfxOn) return;
  const ac = getAC(); if (!ac) return;
  // Low hum
  const osc = ac.createOscillator();
  const g = ac.createGain();
  osc.type = 'triangle';
  osc.frequency.value = 55;
  g.gain.value = 0.013;
  osc.connect(g).connect(ac.destination);
  osc.start();
  // Rhythmic data ticks that vary in pitch — reads like a disk head seeking
  let i = 0;
  const timer = setInterval(() => {
    if (!state.sfxOn) return;
    const f = 1100 + Math.sin(i * 0.37) * 500 + (i % 7 === 0 ? 400 : 0);
    tone({ freq: f, dur: 0.028, type: 'triangle', gain: 0.028 });
    i++;
  }, 170);
  _ambient = { osc, timer };
}
function stopAmbientReading() {
  if (!_ambient) return;
  try { _ambient.osc.stop(); } catch {}
  clearInterval(_ambient.timer);
  _ambient = null;
}

const SFX = {
  hover:   () => tone({ freq: 1800, dur: 0.025, type: 'triangle', gain: 0.03 }),
  tap:     () => { tone({ freq: 180, dur: 0.05, type: 'square', gain: 0.09, slide: 90 }); noise({ dur: 0.04, gain: 0.03, filterHz: 2200 }); },
  switch:  () => { tone({ freq: 100, dur: 0.09, type: 'square', gain: 0.11, slide: 60 }); tone({ freq: 220, dur: 0.08, type: 'square', gain: 0.06, delay: 0.03 }); },
  tick:    () => tone({ freq: 2400, dur: 0.03, type: 'triangle', gain: 0.05 }),
  select:  () => { tone({ freq: 880, dur: 0.04, type: 'triangle', gain: 0.07 }); tone({ freq: 1320, dur: 0.05, type: 'triangle', gain: 0.05, delay: 0.025 }); },
  deselect:() => tone({ freq: 440, dur: 0.045, type: 'triangle', gain: 0.06, slide: 220 }),
  powerUp: () => {
    tone({ freq: 100, dur: 0.4, type: 'sawtooth', gain: 0.1, slide: 600 });
    tone({ freq: 200, dur: 0.4, type: 'sine',     gain: 0.06, slide: 1200, delay: 0.05 });
    noise({ dur: 0.18, gain: 0.05, filterHz: 1800, delay: 0.1 });
  },
  scanning: () => tone({ freq: 220, dur: 0.5, type: 'sine', gain: 0.05, slide: 440 }),
  complete: () => {
    // C-E-G major chord arpeggio
    tone({ freq: 523, dur: 0.14, type: 'triangle', gain: 0.09 });
    tone({ freq: 659, dur: 0.14, type: 'triangle', gain: 0.09, delay: 0.08 });
    tone({ freq: 784, dur: 0.22, type: 'triangle', gain: 0.10, delay: 0.16 });
  },
  cleanup: () => {
    // Hard mechanical switch ker-chunk + electric zap
    tone({ freq: 80, dur: 0.1, type: 'square', gain: 0.12 });
    noise({ dur: 0.15, gain: 0.06, filterHz: 600, delay: 0.04 });
    tone({ freq: 1600, dur: 0.08, type: 'sawtooth', gain: 0.05, slide: 400, delay: 0.12 });
  },
  bomb: () => {
    // Falling whistle (bomb drop) → sub thump → mid-bass boom → crackle tail
    // Fired when items physically go to Trash.
    tone({ freq: 1800, dur: 0.55, type: 'sine',     gain: 0.07,  slide: 90 });
    tone({ freq: 2200, dur: 0.55, type: 'triangle', gain: 0.05,  slide: 110, delay: 0.02 });
    // Impact
    tone({ freq: 90,   dur: 0.5,  type: 'sine',     gain: 0.22, slide: 25,  delay: 0.55 });
    tone({ freq: 140,  dur: 0.45, type: 'triangle', gain: 0.14, slide: 40,  delay: 0.56 });
    tone({ freq: 55,   dur: 0.75, type: 'sine',     gain: 0.14, slide: 20,  delay: 0.55 });
    // Explosion noise burst + rumble tail
    noise({ dur: 0.6,  gain: 0.18, filterHz: 420, delay: 0.56 });
    noise({ dur: 1.2,  gain: 0.08, filterHz: 180, delay: 0.75 });
    // Crackle debris
    for (let i = 0; i < 5; i++) {
      noise({ dur: 0.04, gain: 0.05, filterHz: 2400 + i * 300, delay: 0.9 + i * 0.08 });
    }
  },
  done: () => {
    // Celebratory 4-note arpeggio
    tone({ freq: 523, dur: 0.12, type: 'triangle', gain: 0.10 });
    tone({ freq: 659, dur: 0.12, type: 'triangle', gain: 0.10, delay: 0.09 });
    tone({ freq: 784, dur: 0.12, type: 'triangle', gain: 0.10, delay: 0.18 });
    tone({ freq: 1047, dur: 0.25, type: 'triangle', gain: 0.12, delay: 0.27 });
  },
  error:   () => {
    tone({ freq: 200, dur: 0.08, type: 'square', gain: 0.09, slide: 110 });
    tone({ freq: 110, dur: 0.1, type: 'square', gain: 0.07, delay: 0.08 });
  },
  back:    () => tone({ freq: 400, dur: 0.08, type: 'triangle', gain: 0.06, slide: 240 }),
  toggle:  () => tone({ freq: 660, dur: 0.06, type: 'triangle', gain: 0.07 }),
  modal:   () => { tone({ freq: 440, dur: 0.08, type: 'sine', gain: 0.06 }); tone({ freq: 660, dur: 0.08, type: 'sine', gain: 0.05, delay: 0.04 }); },
};

// ─── Utilities ────────────────────────────────────────────────────
function fmtBytes(n) {
  if (n == null || n < 0) return '—';
  const abs = Math.abs(n);
  if (abs < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024, i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  const num = v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2);
  return `${num} ${units[i]}`;
}
function fmtGB(n) {
  if (n == null) return '—';
  return (n / (1024 ** 3)).toFixed(1);
}
function html(strings, ...values) {
  let out = '';
  strings.forEach((s, i) => {
    out += s;
    if (i < values.length) {
      const v = values[i];
      if (Array.isArray(v)) out += v.join('');
      else if (v == null) out += '';
      else out += String(v);
    }
  });
  return out;
}
function esc(str) {
  return String(str ?? '').replace(/[&<>"']/g, m => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'
  }[m]));
}

// ─── Short labels for DIMM slot headers (U1 · DIMM A1 · uv) ──────
const SLOT_LETTERS = ['A1','A2','B1','B2','C1','C2','D1','D2','E1','E2','F1','F2','G1','G2','H1','H2'];
function dimmLabel(index, categoryShort) {
  const slot = SLOT_LETTERS[index % SLOT_LETTERS.length];
  return `U${index + 2} · DIMM ${slot} · ${categoryShort}`;
}

const CATEGORY_SHORT = {
  'browser-cache':     'browser',
  'application-cache': 'app',
  'developer-cache':   'dev',
  'package-manager':   'pkg',
  'logs':              'logs',
  'temp':              'temp',
  'large-file':        'files',
  'duplicate':         'dup',
  'xcode':             'xcode',
  'homebrew':          'brew',
  'docker':            'docker',
  'snapshots':         'snap',
  'system-managed':    'sys',
  'protected':         'protected',
  'other':             'misc',
};
const CATEGORY_LONG = {
  'browser-cache':     'Browser caches',
  'application-cache': 'Application caches',
  'developer-cache':   'Developer caches',
  'package-manager':   'Package managers',
  'logs':              'Logs',
  'temp':              'Temporary files',
  'large-file':        'Large files',
  'duplicate':         'Duplicates',
  'xcode':             'Xcode',
  'homebrew':          'Homebrew',
  'docker':            'Docker',
  'snapshots':         'System snapshots',
  'system-managed':    'System managed',
  'protected':         'Protected',
  'other':             'Other',
};

// ─── Router ───────────────────────────────────────────────────────
function render() {
  const root = document.getElementById('app');
  root.innerHTML = viewForPhase();
  wireHandlers();
}
function viewForPhase() {
  switch (state.phase) {
    case 'onboarding':  return viewOnboarding();
    case 'idle':        return viewIdle();
    case 'scanning':    return viewScanning();
    case 'results':     return viewResults();
    case 'review':      return viewReview();
    case 'confirming':  return viewReview() + viewConfirmModal();
    case 'cleaning':    return viewCleaning();
    case 'done':        return viewDone();
    default:            return `<p>Unknown phase.</p>`;
  }
}

// ═════════════════════════════════════════════════════════════════
// Shared pieces
// ═════════════════════════════════════════════════════════════════
function renderRail(opts = {}) {
  const { dryRunToggle = true } = opts;
  const themeNow = document.documentElement.getAttribute('data-theme') || 'dark';
  return html`
    <div class="titlebar"></div>
    <div class="rail">
      <div class="rail-left">
        <div class="brand-chip">MC</div>
        <div>
          <div class="brand-name">Mac Cleanup</div>
          <div class="brand-sub">v${esc(state.meta?.version || '0.2.0')} · local only · board build</div>
        </div>
      </div>
      <div class="rail-right">
        <div class="chase" aria-hidden="true">
          <span class="led"></span><span class="led"></span><span class="led"></span><span class="led"></span>
          <span class="led"></span><span class="led"></span><span class="led"></span><span class="led"></span>
        </div>
        ${dryRunToggle ? html`<button class="btn ${state.dryRun ? 'on' : ''}" data-action="toggle-dryrun">${state.dryRun ? 'Dry-run · ON' : 'Dry-run'}</button>` : ''}
        <button class="btn ${state.sfxOn ? 'on' : ''}" data-action="toggle-sfx" title="Toggle sound effects">${state.sfxOn ? 'Sound · ON' : 'Sound'}</button>
        <button class="btn ${themeNow === 'light' ? 'on' : ''}" data-action="toggle-theme">Theme</button>
      </div>
    </div>`;
}

// The dense SVG motherboard (used as hero background in every phase)
function renderHeroBoard() {
  return html`
    <svg class="hero-board" viewBox="0 0 1600 540" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
      <defs>
        <pattern id="pcbGrain" width="4" height="4" patternUnits="userSpaceOnUse">
          <rect width="4" height="4" fill="var(--pcb)"/>
          <rect x="0" y="0" width="1" height="1" fill="var(--pcb-mask)" opacity="0.5"/>
          <rect x="2" y="2" width="1" height="1" fill="var(--pcb-raised)" opacity="0.4"/>
        </pattern>
        <pattern id="weave" width="60" height="60" patternUnits="userSpaceOnUse">
          <path d="M0,0 L60,60 M0,60 L60,0" stroke="var(--pcb-raised)" stroke-width="0.3" opacity="0.45"/>
        </pattern>
        <pattern id="vias" width="40" height="40" patternUnits="userSpaceOnUse">
          <circle cx="8" cy="8"   r="1.2" fill="var(--gold-dim)" opacity="0.5"/>
          <circle cx="28" cy="20" r="1"   fill="var(--gold-dim)" opacity="0.4"/>
          <circle cx="12" cy="32" r="1.3" fill="var(--gold-dim)" opacity="0.55"/>
          <circle cx="34" cy="4"  r="0.9" fill="var(--gold-dim)" opacity="0.4"/>
        </pattern>
        <pattern id="smd" width="80" height="80" patternUnits="userSpaceOnUse">
          <rect x="10" y="20" width="12" height="4" rx="0.5" fill="#3a3f4a" opacity="0.6"/>
          <rect x="10" y="26" width="12" height="4" rx="0.5" fill="#3a3f4a" opacity="0.6"/>
          <rect x="55" y="55" width="4" height="12" rx="0.5" fill="#3a3f4a" opacity="0.6"/>
          <rect x="61" y="55" width="4" height="12" rx="0.5" fill="#3a3f4a" opacity="0.6"/>
          <rect x="40" y="12" width="6" height="6" rx="1" fill="var(--mosfet)" opacity="0.65"/>
          <rect x="48" y="12" width="6" height="6" rx="1" fill="var(--mosfet)" opacity="0.65"/>
        </pattern>
        <linearGradient id="ihsGrad" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%"  stop-color="var(--metal-hi)"/>
          <stop offset="20%" stop-color="var(--metal-hi)"/>
          <stop offset="55%" stop-color="var(--metal)"/>
          <stop offset="100%" stop-color="var(--metal-lo)"/>
        </linearGradient>
        <radialGradient id="capTop" cx="35%" cy="30%" r="70%">
          <stop offset="0%"   stop-color="#4a5260"/>
          <stop offset="40%"  stop-color="var(--cap-top)"/>
          <stop offset="100%" stop-color="var(--cap-side)"/>
        </radialGradient>
        <radialGradient id="socketGlow" cx="50%" cy="50%" r="60%">
          <stop offset="0%"   stop-color="var(--amber-glow)" stop-opacity="0.55"/>
          <stop offset="40%"  stop-color="var(--amber)"      stop-opacity="0.25"/>
          <stop offset="100%" stop-color="var(--amber)"      stop-opacity="0"/>
        </radialGradient>
        <radialGradient id="coolGlow" cx="50%" cy="50%" r="60%">
          <stop offset="0%"   stop-color="var(--cool)" stop-opacity="0.35"/>
          <stop offset="100%" stop-color="var(--cool)" stop-opacity="0"/>
        </radialGradient>
      </defs>

      <rect width="1600" height="540" fill="url(#pcbGrain)"/>
      <rect width="1600" height="540" fill="url(#weave)" opacity="0.5"/>
      <rect width="1600" height="540" fill="url(#vias)" opacity="0.7"/>
      <rect width="1600" height="540" fill="url(#smd)" opacity="0.55"/>
      <ellipse cx="280" cy="60" rx="500" ry="200" fill="url(#coolGlow)"/>

      <g stroke-linecap="round" stroke-linejoin="round" fill="none">
        <path id="pwr1" d="M 60,80 L 380,80 L 420,120 L 420,280 L 480,340 L 740,340"
              stroke="var(--copper-fill)" stroke-width="6" opacity="0.9"/>
        <path d="M 60,80 L 380,80 L 420,120 L 420,280 L 480,340 L 740,340"
              stroke="var(--gold-dim)" stroke-width="1.2" opacity="0.9"/>

        <path id="pwr2" d="M 60,110 L 360,110 L 400,150 L 400,310 L 460,370 L 740,370"
              stroke="var(--copper-fill)" stroke-width="4" opacity="0.85"/>
        <path d="M 60,110 L 360,110 L 400,150 L 400,310 L 460,370 L 740,370"
              stroke="var(--gold-dim)" stroke-width="1" opacity="0.9"/>

        <path id="dimm1" d="M 1000,320 L 1200,320 L 1240,280 L 1420,280"
              stroke="var(--copper-fill)" stroke-width="3" opacity="0.85"/>
        <path d="M 1000,320 L 1200,320 L 1240,280 L 1420,280"
              stroke="var(--gold-dim)" stroke-width="0.8" opacity="0.9"/>
        <path id="dimm2" d="M 1000,340 L 1200,340 L 1240,380 L 1420,380"
              stroke="var(--copper-fill)" stroke-width="3" opacity="0.85"/>
        <path d="M 1000,340 L 1200,340 L 1240,380 L 1420,380"
              stroke="var(--gold-dim)" stroke-width="0.8" opacity="0.9"/>

        <path id="pcie1" d="M 820,460 L 820,500 L 480,500 L 80,500"
              stroke="var(--copper-fill)" stroke-width="3" opacity="0.8"/>
        <path d="M 820,460 L 820,500 L 480,500 L 80,500"
              stroke="var(--gold-dim)" stroke-width="0.8" opacity="0.9"/>
        <path id="m2" d="M 920,460 L 920,520 L 1400,520"
              stroke="var(--copper-fill)" stroke-width="2.5" opacity="0.8"/>
        <path d="M 920,460 L 920,520 L 1400,520"
              stroke="var(--gold-dim)" stroke-width="0.7" opacity="0.9"/>

        <path id="sig1" d="M 740,400 L 540,400 L 500,440 L 180,440"
              stroke="var(--gold-dim)" stroke-width="1.5" opacity="0.75"/>
        <path id="sig2" d="M 1000,400 L 1200,400 L 1240,440 L 1540,440"
              stroke="var(--gold-dim)" stroke-width="1.5" opacity="0.75"/>
      </g>

      <!-- 24-pin ATX -->
      <g transform="translate(30,55)">
        <rect x="0" y="0" width="110" height="60" rx="3" fill="#1a1f28" stroke="#060a0f"/>
        <g fill="var(--gold-bright)">
          <rect x="6"  y="8"  width="4" height="10" rx="0.5"/><rect x="14" y="8"  width="4" height="10" rx="0.5"/><rect x="22" y="8"  width="4" height="10" rx="0.5"/><rect x="30" y="8"  width="4" height="10" rx="0.5"/><rect x="38" y="8"  width="4" height="10" rx="0.5"/><rect x="46" y="8"  width="4" height="10" rx="0.5"/><rect x="54" y="8"  width="4" height="10" rx="0.5"/><rect x="62" y="8"  width="4" height="10" rx="0.5"/><rect x="70" y="8"  width="4" height="10" rx="0.5"/><rect x="78" y="8"  width="4" height="10" rx="0.5"/><rect x="86" y="8"  width="4" height="10" rx="0.5"/><rect x="94" y="8"  width="4" height="10" rx="0.5"/>
          <rect x="6"  y="42" width="4" height="10" rx="0.5"/><rect x="14" y="42" width="4" height="10" rx="0.5"/><rect x="22" y="42" width="4" height="10" rx="0.5"/><rect x="30" y="42" width="4" height="10" rx="0.5"/><rect x="38" y="42" width="4" height="10" rx="0.5"/><rect x="46" y="42" width="4" height="10" rx="0.5"/><rect x="54" y="42" width="4" height="10" rx="0.5"/><rect x="62" y="42" width="4" height="10" rx="0.5"/><rect x="70" y="42" width="4" height="10" rx="0.5"/><rect x="78" y="42" width="4" height="10" rx="0.5"/><rect x="86" y="42" width="4" height="10" rx="0.5"/><rect x="94" y="42" width="4" height="10" rx="0.5"/>
        </g>
      </g>

      <!-- Left VRM heatsink -->
      <g transform="translate(230,55)">
        <rect x="0" y="0" width="60" height="300" rx="4" fill="url(#ihsGrad)" stroke="#060a0f"/>
        <g stroke="#0a0d14" stroke-width="0.8" opacity="0.6">
          <line x1="4"  y1="0" x2="4"  y2="300"/><line x1="10" y1="0" x2="10" y2="300"/><line x1="16" y1="0" x2="16" y2="300"/><line x1="22" y1="0" x2="22" y2="300"/><line x1="28" y1="0" x2="28" y2="300"/><line x1="34" y1="0" x2="34" y2="300"/><line x1="40" y1="0" x2="40" y2="300"/><line x1="46" y1="0" x2="46" y2="300"/><line x1="52" y1="0" x2="52" y2="300"/><line x1="58" y1="0" x2="58" y2="300"/>
        </g>
        <circle cx="30" cy="12"  r="5" fill="var(--gold)" stroke="#060a0f"/><circle cx="30" cy="12"  r="1.5" fill="#060a0f"/>
        <circle cx="30" cy="288" r="5" fill="var(--gold)" stroke="#060a0f"/><circle cx="30" cy="288" r="1.5" fill="#060a0f"/>
      </g>

      <!-- VRM chokes column -->
      <g transform="translate(310,100)">
        <g><rect x="0" y="0"  width="46" height="26" rx="2" fill="var(--choke)" stroke="#060a0f"/><rect x="-3" y="8"  width="6" height="10" fill="var(--copper-fill)"/><rect x="43" y="8"  width="6" height="10" fill="var(--copper-fill)"/></g>
        <g transform="translate(0,38)"><rect x="0" y="0"  width="46" height="26" rx="2" fill="var(--choke)" stroke="#060a0f"/><rect x="-3" y="8"  width="6" height="10" fill="var(--copper-fill)"/><rect x="43" y="8"  width="6" height="10" fill="var(--copper-fill)"/></g>
        <g transform="translate(0,76)"><rect x="0" y="0"  width="46" height="26" rx="2" fill="var(--choke)" stroke="#060a0f"/><rect x="-3" y="8"  width="6" height="10" fill="var(--copper-fill)"/><rect x="43" y="8"  width="6" height="10" fill="var(--copper-fill)"/></g>
        <g transform="translate(0,114)"><rect x="0" y="0"  width="46" height="26" rx="2" fill="var(--choke)" stroke="#060a0f"/><rect x="-3" y="8"  width="6" height="10" fill="var(--copper-fill)"/><rect x="43" y="8"  width="6" height="10" fill="var(--copper-fill)"/></g>
      </g>

      <!-- Capacitors -->
      <g transform="translate(540,100)">
        <circle cx="0"  cy="0" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="38" cy="0" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="76" cy="0" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="114" cy="0" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="19" cy="38" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="57" cy="38" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
        <circle cx="95" cy="38" r="16" fill="url(#capTop)" stroke="var(--cap-rim)" stroke-width="0.8"/>
      </g>

      <!-- CPU SOCKET -->
      <g transform="translate(720,140)">
        <ellipse cx="140" cy="140" rx="240" ry="180" fill="url(#socketGlow)"/>
        <rect x="0" y="0" width="280" height="280" rx="8" fill="#0a0d14" stroke="var(--gold)" stroke-width="2"/>
        <rect x="-10" y="-10" width="300" height="18" fill="url(#ihsGrad)" stroke="#060a0f" rx="2"/>
        <rect x="-10" y="272" width="300" height="18" fill="url(#ihsGrad)" stroke="#060a0f" rx="2"/>
        <circle cx="-6" cy="-1"  r="6" fill="var(--gold)" stroke="#060a0f"/><circle cx="286" cy="-1" r="6" fill="var(--gold)" stroke="#060a0f"/>
        <circle cx="-6" cy="281" r="6" fill="var(--gold)" stroke="#060a0f"/><circle cx="286" cy="281" r="6" fill="var(--gold)" stroke="#060a0f"/>
        <rect x="34" y="30" width="212" height="130" rx="4" fill="url(#ihsGrad)" stroke="#060a0f" stroke-width="1"/>
        <text x="140" y="95" text-anchor="middle" font-family="Space Grotesk" font-size="18" font-weight="700" fill="#e4e7d8" opacity="0.5" letter-spacing="4">MC-01</text>
        <text x="140" y="125" text-anchor="middle" font-family="JetBrains Mono" font-size="8" fill="#e4e7d8" opacity="0.4" letter-spacing="2">LGA·1700</text>
        <g id="cpu-pins"></g>
      </g>

      <!-- RAM slot stubs on right -->
      <g transform="translate(1430,240)">
        <rect x="0"  y="0"  width="140" height="18" fill="#1a1f28" rx="2" stroke="#060a0f"/><rect x="2"  y="4"  width="136" height="2" fill="var(--gold-bright)"/>
        <rect x="0"  y="26" width="140" height="18" fill="#1a1f28" rx="2" stroke="#060a0f"/><rect x="2"  y="30" width="136" height="2" fill="var(--gold-bright)"/>
        <rect x="0"  y="52" width="140" height="18" fill="#1a1f28" rx="2" stroke="#060a0f"/><rect x="2"  y="56" width="136" height="2" fill="var(--gold-bright)"/>
        <rect x="0"  y="78" width="140" height="18" fill="#1a1f28" rx="2" stroke="#060a0f"/><rect x="2"  y="82" width="136" height="2" fill="var(--gold-bright)"/>
      </g>

      <!-- Chipset -->
      <g transform="translate(820,460)">
        <rect x="-55" y="-55" width="110" height="80" fill="url(#ihsGrad)" stroke="#060a0f" rx="4"/>
        <circle cx="-45" cy="-45" r="4" fill="var(--gold)"/><circle cx="45" cy="-45" r="4" fill="var(--gold)"/>
        <circle cx="-45" cy="15"  r="4" fill="var(--gold)"/><circle cx="45" cy="15"  r="4" fill="var(--gold)"/>
        <text x="0" y="-10" text-anchor="middle" font-family="Space Grotesk" font-size="14" font-weight="700" fill="#e4e7d8" opacity="0.5" letter-spacing="2">CHIP</text>
      </g>

      <!-- Standoff screw holes -->
      <circle cx="20"   cy="20"  r="9" fill="#060a0f" stroke="var(--metal)" stroke-width="1.2"/><circle cx="20"   cy="20"  r="6" fill="var(--metal-lo)"/>
      <circle cx="1580" cy="20"  r="9" fill="#060a0f" stroke="var(--metal)" stroke-width="1.2"/><circle cx="1580" cy="20"  r="6" fill="var(--metal-lo)"/>
      <circle cx="20"   cy="520" r="9" fill="#060a0f" stroke="var(--metal)" stroke-width="1.2"/><circle cx="20"   cy="520" r="6" fill="var(--metal-lo)"/>
      <circle cx="1580" cy="520" r="9" fill="#060a0f" stroke="var(--metal)" stroke-width="1.2"/><circle cx="1580" cy="520" r="6" fill="var(--metal-lo)"/>

      <!-- Silkscreen labels -->
      <g font-family="JetBrains Mono" font-size="8" fill="#e4e7d8" opacity="0.4" letter-spacing="1.5">
        <text x="30"   y="140">CPU_PWR</text>
        <text x="310"  y="86">VRM 12+1</text>
        <text x="540"  y="90">CPU CAPS</text>
        <text x="1430" y="238">DIMM A1</text>
        <text x="1430" y="264">DIMM A2</text>
        <text x="1430" y="290">DIMM B1</text>
        <text x="1430" y="316">DIMM B2</text>
      </g>

      <!-- Current orbs animating along the trace paths -->
      <g>
        <circle class="orb" r="3.2"><animateMotion dur="4s" repeatCount="indefinite" rotate="auto"><mpath href="#pwr1"/></animateMotion></circle>
        <circle class="orb" r="3"  ><animateMotion dur="4s" begin="2s" repeatCount="indefinite" rotate="auto"><mpath href="#pwr1"/></animateMotion></circle>
        <circle class="orb" r="2.8"><animateMotion dur="5s" begin="1s" repeatCount="indefinite" rotate="auto"><mpath href="#pwr2"/></animateMotion></circle>
        <circle class="orb cool" r="2.8"><animateMotion dur="5s" repeatCount="indefinite" rotate="auto"><mpath href="#dimm1"/></animateMotion></circle>
        <circle class="orb cool" r="2.6"><animateMotion dur="5.5s" begin="1.5s" repeatCount="indefinite" rotate="auto"><mpath href="#dimm2"/></animateMotion></circle>
        <circle class="orb gold" r="2.5"><animateMotion dur="7s" repeatCount="indefinite" rotate="auto"><mpath href="#pcie1"/></animateMotion></circle>
        <circle class="orb cool" r="2.2"><animateMotion dur="6s" repeatCount="indefinite" rotate="auto"><mpath href="#m2"/></animateMotion></circle>
        <circle class="orb gold" r="2.2"><animateMotion dur="8s" repeatCount="indefinite" rotate="auto"><mpath href="#sig1"/></animateMotion></circle>
        <circle class="orb gold" r="2.2"><animateMotion dur="8s" begin="3s" repeatCount="indefinite" rotate="auto"><mpath href="#sig2"/></animateMotion></circle>
      </g>
    </svg>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: onboarding
// ═════════════════════════════════════════════════════════════════
function viewOnboarding() {
  return html`
    ${renderRail({ dryRunToggle: false })}
    <section class="onboarding">
      <div class="brand-chip">MC</div>
      <h1>Your Mac. Your choice.</h1>
      <p>
        Mac Cleanup runs <b>entirely on this computer</b>. Your files and scan results
        never leave this Mac. Nothing is ever auto-deleted — <b>you tick each item
        yourself</b>, review every path, and confirm the move before anything is sent
        to Trash.
      </p>
      <div class="power-well">
        <button class="btn-power" data-action="onboard" aria-label="Continue"></button>
        <div class="power-label">Continue</div>
      </div>
      <div class="tiny">All cleanup is reviewable. Nothing bypasses your approval.</div>
    </section>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: idle (home)
// ═════════════════════════════════════════════════════════════════
function viewIdle() {
  const v = state.volume;
  const usedGB = fmtGB(v.used);
  const totalGB = fmtGB(v.total);
  const freeGB = fmtGB(v.free);
  return html`
    ${renderRail()}
    <div class="section-head">
      <h2>Storage</h2>
      <span class="code">U1 · APFS · Macintosh HD · Data</span>
    </div>
    <div class="hero">
      ${renderHeroBoard()}
      <div class="hero-hud">
        <div class="hud-top">
          <div class="left">
            <div class="eye">▌ Primary Volume</div>
            <div class="hud-title">${esc(usedGB)}<span class="u">GB used of ${esc(totalGB)} GB</span></div>
            <div class="hud-sub">${esc(freeGB)} GB free · nothing has been scanned yet</div>
          </div>
          <span class="badge-safe">● Local only</span>
        </div>
        <div class="hud-mid">
          <div class="power-well">
            <button class="btn-power" data-action="scan" aria-label="Deep scan"></button>
            <div class="power-label">Deep Scan</div>
          </div>
        </div>
        <div class="hud-bot">
          <div class="metric-row">
            <div class="metric"><div class="metric-lbl">Scanners</div><div class="metric-val">${esc(state.meta?.scanner_count || '14')}</div></div>
            <div class="metric"><div class="metric-lbl">Writes</div><div class="metric-val">0</div></div>
            <div class="metric"><div class="metric-lbl">Mode</div><div class="metric-val" style="font-size:14px">${state.dryRun ? 'Dry-run' : 'Live'}</div></div>
          </div>
        </div>
      </div>
    </div>
    <div class="tiny" style="margin-top:16px;text-align:center">
      Scanning only reads your disk. Nothing is deleted during scan.
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: scanning
// ═════════════════════════════════════════════════════════════════
function viewScanning() {
  return html`
    ${renderRail()}
    <div class="section-head">
      <h2>Deep scan in progress</h2>
      <span class="code">read-only · indexing</span>
    </div>
    <div class="hero">
      ${renderHeroBoard()}
      <div class="hero-hud">
        <div class="hud-top">
          <div class="left">
            <div class="eye">▌ Scanning</div>
            <div class="hud-title">Reading your disk<span class="u">· nothing is being deleted</span></div>
            <div class="hud-sub mono">${esc(state.scanProgress)}</div>
          </div>
          <span class="badge-safe">● Read-only</span>
        </div>
        <div class="hud-mid"><div class="spinner" role="status" aria-label="Scanning"></div></div>
        <div class="hud-bot">
          <div class="metric-row">
            <div class="metric"><div class="metric-lbl">Mode</div><div class="metric-val" style="font-size:14px">${state.dryRun ? 'Dry-run' : 'Live'}</div></div>
          </div>
        </div>
      </div>
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: results
// ═════════════════════════════════════════════════════════════════
function viewResults() {
  const r = state.report || { items: [], errors: [] };
  const safeSum       = sumBy(r.items, 'safe-to-clean');
  const reviewSum     = sumBy(r.items, 'review');
  const protectedSum  = sumBy(r.items, 'protected');

  const selectedTotal = r.items
    .filter(i => state.selection.has(i.id))
    .reduce((a, i) => a + i.size, 0);

  // Group non-protected items by category for the DIMM grid.
  // Protected items (WhatsApp etc.) ONLY appear in the shield below — never in
  // the clickable DIMM grid, so there's no risk of a mis-click.
  const CATEGORY_ORDER = [
    'package-manager', 'developer-cache', 'xcode', 'docker', 'homebrew',
    'browser-cache', 'application-cache', 'logs', 'temp', 'large-file',
    'duplicate', 'ios-backups', 'snapshots', 'system-managed', 'other',
  ];
  const byCat = {};
  r.items
    .filter(i => i.risk !== 'protected')
    .forEach(i => { (byCat[i.category] ||= []).push(i); });

  // WhatsApp detection for the shield (any protected item whose path mentions whatsapp)
  const whatsappItems = r.items.filter(i =>
    i.risk === 'protected' && /whatsapp/i.test(i.path || '')
  );
  const whatsappSize = whatsappItems.reduce((a, i) => a + i.size, 0);

  let catIndex = 0;
  const catSections = CATEGORY_ORDER
    .filter(c => byCat[c] && byCat[c].length)
    .map(c => {
      const long = CATEGORY_LONG[c] || c;
      const short = CATEGORY_SHORT[c] || c;
      const header = html`<div class="cat-title">${esc(long)}</div>`;
      // Chunk items into rows of 4 (DIMM slots)
      const rows = [];
      for (let i = 0; i < byCat[c].length; i += 4) {
        rows.push(byCat[c].slice(i, i + 4));
      }
      const dimmHtml = rows.map(row => html`
        <div class="dimm-row">
          ${row.map(item => renderDimm(item, short, catIndex++)).join('')}
          ${padRow(row.length)}
        </div>`).join('');
      return header + dimmHtml;
    }).join('');

  const empty = r.items.length === 0
    ? `<p class="muted" style="text-align:center;margin-top:30px">Nothing to clean right now — your Mac is tidy.</p>`
    : '';

  const errorsBlock = (r.errors && r.errors.length) ? html`
    <details style="margin-top:18px;font-size:12px;color:var(--silk-dim)">
      <summary>${r.errors.length} location${r.errors.length === 1 ? '' : 's'} were skipped (details)</summary>
      <div style="margin-top:8px">${r.errors.map(e => html`
        <div class="mono" style="font-size:11px">• ${esc(e.path)} — ${esc(e.reason)}</div>
      `).join('')}</div>
    </details>` : '';

  const whatsappShield = whatsappSize > 0 ? renderWhatsAppShield(whatsappSize, whatsappItems) : '';

  return html`
    ${renderRail()}
    <div class="section-head">
      <h2>Scan complete</h2>
      <span class="code">${esc(r.items.length)} items · you select what to clean</span>
    </div>

    <div class="hero">
      ${renderHeroBoard()}
      <div class="hero-hud">
        <div class="hud-top">
          <div class="left">
            <div class="eye">▌ Scan complete</div>
            <div class="hud-title">${esc(fmtBytes(safeSum))}<span class="u">potentially reclaimable</span></div>
            <div class="hud-sub">tick the modules you want removed · nothing is auto-selected</div>
          </div>
          <span class="badge-safe">● Local only</span>
        </div>
        <div class="hud-bot">
          <div class="metric-row">
            <div class="metric reclaim"><div class="metric-lbl">Safe candidates</div><div class="metric-val">${esc(fmtBytes(safeSum))}</div></div>
            <div class="metric"><div class="metric-lbl">Review items</div><div class="metric-val">${esc(fmtBytes(reviewSum))}</div></div>
            <div class="metric purge"><div class="metric-lbl">Protected</div><div class="metric-val">${esc(fmtBytes(protectedSum))}</div></div>
          </div>
        </div>
      </div>
    </div>

    <div class="summary-row">
      <div class="summary-tile safe"><div class="label">Safe to clean</div><div class="value">${esc(fmtBytes(safeSum))}</div></div>
      <div class="summary-tile review"><div class="label">Review</div><div class="value">${esc(fmtBytes(reviewSum))}</div></div>
      <div class="summary-tile protect"><div class="label">Protected</div><div class="value">${esc(fmtBytes(protectedSum))}</div></div>
    </div>

    <div class="select-actions">
      <button class="btn" data-action="back-home">← Home</button>
      <button class="btn" data-action="rescan">Re-scan</button>
      <button class="btn" data-action="select-safe" title="Tick every item marked Safe. Review & Protected are never auto-selected.">Select all safe</button>
      ${state.selection.size ? html`<button class="btn danger" data-action="clear-selection">Clear my selection (${state.selection.size})</button>` : ''}
      ${state.selection.size ? html`<div class="sel-total">${state.selection.size} selected · ${esc(fmtBytes(selectedTotal))}</div>` : ''}
    </div>

    <div class="dimm-wrap">
      ${catSections}
      ${empty}
    </div>

    ${whatsappShield}
    ${errorsBlock}

    <div class="section-head">
      <h2>Review and clean</h2>
      <span class="code">approval required · never auto</span>
    </div>
    <div class="pcie-stack">
      <div class="pcie">
        <div class="pcie-slot">PCIe x16</div>
        <div><div class="pcie-title">Review ${state.selection.size} item${state.selection.size === 1 ? '' : 's'}</div><div class="pcie-path">${esc(fmtBytes(selectedTotal))} marked for removal · ${state.dryRun ? 'DRY-RUN (nothing moves)' : 'moves to Trash on your approval'}</div></div>
        <div class="pcie-size">${esc(fmtBytes(selectedTotal))}</div>
        <button class="btn primary" data-action="review" ${state.selection.size === 0 ? 'disabled' : ''}>Review →</button>
      </div>
    </div>`;
}

function padRow(n) {
  // DIMM row grids are 4 columns — leave empty slots when the row has fewer
  if (n >= 4) return '';
  const empties = [];
  for (let i = n; i < 4; i++) empties.push('<div></div>');
  return empties.join('');
}

function renderDimm(item, catShort, slotIndex) {
  const selectable = item.risk !== 'protected';
  const isSelected = state.selection.has(item.id);
  const dimmClass =
    item.risk === 'protected' ? 'protected-item' :
    item.risk === 'review' ? 'review' : '';
  const selClass = isSelected ? 'selected' : '';
  const verdict =
    item.risk === 'safe-to-clean' ? 'safe' :
    item.risk === 'review'        ? 'review-v' : 'protected-v';
  const verdictLbl =
    item.risk === 'safe-to-clean' ? (item.recovery || 'Safe · regenerable') :
    item.risk === 'review'        ? 'Review · preview first' :
                                    'Protected · never touched';
  const warn = item.requires_app_closed ? html`
    <div class="dimm-sub" style="color:var(--amber-glow);margin-top:-6px">
      ${esc(item.requires_app_closed)} should be closed
    </div>` : '';
  return html`
    <div class="dimm ${selClass} ${dimmClass}" data-id="${esc(item.id)}" ${selectable ? 'data-selectable="1"' : 'aria-disabled="true"'}>
      <div class="dram"><span></span><span></span><span></span><span></span><span></span><span></span><span></span><span></span></div>
      <div class="dimm-slot-lbl">${esc(dimmLabel(slotIndex, catShort))}</div>
      <h4 class="dimm-name">${esc(item.display_name)}</h4>
      <div class="dimm-sub">${esc(truncatePath(item.path))}</div>
      ${warn}
      <div class="dimm-size">${esc(fmtBytes(item.size))}</div>
      <div class="dimm-foot">
        <span class="verdict ${verdict}">${esc(verdictLbl)}</span>
        <span class="mini-led"></span>
      </div>
    </div>`;
}
function truncatePath(p) {
  if (!p) return '';
  const s = String(p);
  const home = state.meta?.home || '';
  const short = home && s.startsWith(home) ? '~' + s.slice(home.length) : s;
  return short.length > 44 ? '…' + short.slice(-43) : short;
}
function sumBy(items, risk) {
  return items.filter(i => i.risk === risk).reduce((a, i) => a + i.size, 0);
}
function renderWhatsAppShield(size, items) {
  return html`
    <div class="shield">
      <div class="shield-icon">⛨</div>
      <div>
        <h3>Protected WhatsApp data (${esc(fmtBytes(size))})</h3>
        <p>
          <b>${esc(fmtBytes(size))}</b> across <code>Group Containers/group.net.whatsapp.WhatsApp.shared</code>,
          <code>Containers/net.whatsapp.WhatsApp</code> and iCloud backup archives
          (<code>Media.tar</code>, <code>Video.tar</code>, <code>Document.tar</code>).
          Chats, databases, media and backups are <b>never selected, previewed for deletion, or operated on</b> —
          even in dry-run mode.
        </p>
      </div>
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: review (list of selected items)
// ═════════════════════════════════════════════════════════════════
function viewReview() {
  const plan = state.plan;
  const total = plan.items.reduce((a, i) => a + i.size, 0);
  return html`
    ${renderRail()}
    <div class="section-head">
      <h2>Review before cleanup</h2>
      <span class="code">${esc(plan.items.length)} item${plan.items.length === 1 ? '' : 's'} · ${esc(fmtBytes(total))}</span>
    </div>

    <div class="select-actions">
      <button class="btn" data-action="back-to-results">← Go back</button>
      <div class="sel-total">Total to move to Trash: ${esc(fmtBytes(total))}</div>
    </div>

    <div class="pcie-stack">
      ${plan.items.map((item, i) => html`
        <div class="pcie">
          <div class="pcie-slot">${esc(dimmLabel(i, CATEGORY_SHORT[item.category] || 'item'))}</div>
          <div>
            <div class="pcie-title">${esc(item.display_name)}</div>
            <div class="pcie-path">${esc(item.path)}</div>
          </div>
          <div class="pcie-size">${esc(fmtBytes(item.size))}</div>
          <span class="pcie-status" title="Queued"></span>
        </div>`).join('')}
    </div>

    <div class="section-head">
      <h2>Confirm</h2>
      <span class="code">${state.dryRun ? 'DRY-RUN · nothing will be moved' : 'moves to Trash · restorable until Trash is emptied'}</span>
    </div>
    <div class="pcie-stack">
      <div class="pcie">
        <div class="pcie-slot">PCIe x16</div>
        <div>
          <div class="pcie-title">${state.dryRun ? 'Simulate cleanup (dry-run)' : 'Move selected items to Trash'}</div>
          <div class="pcie-path">You can restore from Trash anytime until you empty it.</div>
        </div>
        <div class="pcie-size">${esc(fmtBytes(total))}</div>
        <button class="btn ${state.dryRun ? 'primary' : 'danger'}" data-action="request-confirm">
          ${state.dryRun ? 'Simulate' : 'Move to Trash'} →
        </button>
      </div>
    </div>`;
}

function viewConfirmModal() {
  const plan = state.plan;
  const total = plan.items.reduce((a, i) => a + i.size, 0);
  return html`
    <div class="overlay">
      <div class="modal">
        <div class="icon">${state.dryRun ? '◉' : '🗑'}</div>
        <h2>${state.dryRun ? `Simulate removing ${plan.items.length} item${plan.items.length === 1 ? '' : 's'}?` : `Move ${plan.items.length} item${plan.items.length === 1 ? '' : 's'} to Trash?`}</h2>
        <div class="total">${esc(fmtBytes(total))}</div>
        <div class="subtle">${state.dryRun ? 'Nothing on disk changes. This only verifies what would be removed.' : 'Items go to Trash. You can restore them until you empty Trash.'}</div>
        <div class="actions">
          <button class="btn" data-action="cancel-confirm">Cancel</button>
          <button class="btn ${state.dryRun ? 'primary' : 'danger'}" data-action="do-cleanup">${state.dryRun ? 'Simulate' : 'Move to Trash'}</button>
        </div>
      </div>
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: cleaning (electric animation)
// ═════════════════════════════════════════════════════════════════
function viewCleaning() {
  return html`
    ${renderRail()}
    <div class="section-head">
      <h2>${state.dryRun ? 'Simulating…' : 'Moving items to Trash…'}</h2>
      <span class="code">${state.dryRun ? 'dry-run' : 'live'}</span>
    </div>
    <div class="hero">
      ${renderHeroBoard()}
      <div class="hero-hud">
        <div class="hud-top">
          <div class="left">
            <div class="eye">▌ Working</div>
            <div class="hud-title">Current flowing<span class="u">· ${state.dryRun ? 'no files are being touched' : 'items are being moved to Trash'}</span></div>
            <div class="hud-sub mono">Please wait — this usually takes a few seconds.</div>
          </div>
        </div>
        <div class="hud-mid"><div class="spinner" role="status" aria-label="Cleaning"></div></div>
      </div>
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Phase: done
// ═════════════════════════════════════════════════════════════════
function viewDone() {
  const s = state.cleanupSummary;
  const moved   = s.results.filter(r => r.outcome.outcome === 'moved-to-trash');
  const skipped = s.results.filter(r => r.outcome.outcome === 'skipped');
  const failed  = s.results.filter(r => r.outcome.outcome === 'failed');

  return html`
    ${renderRail()}
    <section class="done-screen">
      <div class="mark">▌ ${state.dryRun ? 'Simulation complete' : 'Cleanup complete'}</div>
      <div class="big">${esc(fmtBytes(s.total_reclaimed))}</div>
      <div class="caption">${state.dryRun ? 'that would have been reclaimed' : `recovered · your Mac now has ${esc(fmtBytes(s.volume_free_after))} free`}</div>

      <div style="max-width:720px;margin:0 auto;text-align:left">
        ${moved.length ? html`
          <div class="result-section">${state.dryRun ? 'Would be moved to Trash' : 'Moved to Trash'}</div>
          ${moved.map(r => resultRow('moved', r.item.display_name, fmtBytes(r.bytes_reclaimed)))}
        ` : ''}
        ${skipped.length ? html`
          <div class="result-section">Skipped for safety</div>
          ${skipped.map(r => resultRow('skipped', r.item.display_name, r.outcome.detail?.reason || ''))}
        ` : ''}
        ${failed.length ? html`
          <div class="result-section">Failed</div>
          ${failed.map(r => resultRow('failed', r.item.display_name, r.outcome.detail?.reason || ''))}
        ` : ''}
      </div>

      <div class="row gap-3" style="margin-top:28px;justify-content:center">
        ${state.dryRun ? '' : html`<button class="btn" data-action="open-trash">Open Trash</button>`}
        <button class="btn primary" data-action="back-home">Done</button>
      </div>
    </section>`;
}
function resultRow(kind, name, meta) {
  return html`
    <div class="result-row ${kind}">
      <div class="icon-dot"></div>
      <div class="name">${esc(name)}</div>
      <div class="meta">${esc(meta)}</div>
    </div>`;
}

// ═════════════════════════════════════════════════════════════════
// Handlers
// ═════════════════════════════════════════════════════════════════
function wireHandlers() {
  document.querySelectorAll('[data-action]').forEach(el => {
    el.addEventListener('click', () => onAction(el.dataset.action));
  });

  // Clicking anywhere on a DIMM toggles its selection — except for
  // protected items (which never become selectable).
  document.querySelectorAll('.dimm[data-selectable="1"]').forEach(el => {
    el.addEventListener('click', () => {
      const id = el.dataset.id;
      if (state.selection.has(id)) { state.selection.delete(id); SFX.deselect(); }
      else                         { state.selection.add(id);    SFX.select();   }
      render();
    });
  });

  // Physical tap feedback + relay-snap sound on every button
  document.querySelectorAll('.btn, .btn-power').forEach(b => {
    b.addEventListener('pointerenter', () => SFX.hover());
    b.addEventListener('pointerdown',  () => { b.classList.add('tap'); SFX.tap(); });
    b.addEventListener('pointerup',    () => setTimeout(() => b.classList.remove('tap'), 120));
    b.addEventListener('pointerleave', () => b.classList.remove('tap'));
  });

  // Inject CPU pin dots into the SVG board (if present)
  const pinGroup = document.getElementById('cpu-pins');
  if (pinGroup && !pinGroup.hasChildNodes()) {
    const COLS = 20, ROWS = 10;
    const cellW = 212 / (COLS + 1), cellH = 130 / (ROWS + 1);
    const originX = 34 + cellW, originY = 30 + cellH;
    const svgNS = 'http://www.w3.org/2000/svg';
    for (let r = 0; r < ROWS; r++) {
      for (let c = 0; c < COLS; c++) {
        const d = document.createElementNS(svgNS, 'circle');
        d.setAttribute('cx', originX + c * cellW);
        d.setAttribute('cy', originY + r * cellH);
        d.setAttribute('r', 1.3);
        d.setAttribute('fill', getComputedStyle(document.documentElement).getPropertyValue('--gold') || '#c89730');
        d.setAttribute('opacity', (0.72 + (c * r % 5) * 0.03).toFixed(2));
        pinGroup.appendChild(d);
      }
    }
  }
}

async function onAction(action) {
  // Phase 3: composite action "open-permission-settings:<id>" handled
  // ahead of the switch. Stop-gap until the Phase 11 frontend rewrite
  // introduces structured actions with payloads.
  if (typeof action === 'string' && action.startsWith('open-permission-settings:')) {
    const permId = action.slice('open-permission-settings:'.length);
    try {
      await invoke('permission_open_settings', { id: permId });
    } catch (e) {
      alert('Could not open settings: ' + e);
    }
    return render();
  }

  switch (action) {
    case 'onboard':
      try { localStorage.setItem(KEY_ONBOARDED, '1'); } catch {}
      state.phase = 'idle';
      await refreshVolume();
      return render();

    case 'toggle-theme': {
      SFX.toggle();
      const cur = document.documentElement.getAttribute('data-theme') || 'dark';
      const next = cur === 'dark' ? 'light' : 'dark';
      document.documentElement.setAttribute('data-theme', next);
      try { localStorage.setItem(KEY_THEME, next); } catch {}
      return render();
    }

    case 'toggle-dryrun':
      SFX.toggle();
      state.dryRun = !state.dryRun;
      return render();

    case 'toggle-sfx':
      state.sfxOn = !state.sfxOn;
      try { localStorage.setItem(KEY_SFX, state.sfxOn ? '1' : '0'); } catch {}
      if (state.sfxOn) SFX.toggle();  // confirm turn-on; silent on turn-off
      return render();

    case 'scan':
    case 'rescan':
      SFX.powerUp();
      state.phase = 'scanning';
      state.scanProgress = 'Preparing…';
      state.scanMode = state.scanMode || 'deep';
      render();
      SFX.scanning();
      startAmbientReading();  // continuous disk-reading soundscape until phase changes
      try {
        // Phase 2: mode-aware scan. `req` is the single arg name declared
        // in the Rust `scan(..., req: Option<ScanRequest>)` command.
        const report = await invoke('scan', {
          req: { mode: state.scanMode, root: state.scanRoot || null },
        });
        state.report = report;
        state.selection = new Set();  // start empty — user ticks what they want
        state.volume = { total: report.volume_total, free: report.volume_free, used: report.volume_used };
        state.phase = 'results';
        stopAmbientReading();
        SFX.complete();
      } catch (e) {
        stopAmbientReading();
        SFX.error();
        alert('Scan failed: ' + e);
        state.phase = 'idle';
      }
      return render();

    case 'cancel-scan':
      // Flip the backend cancel token. The in-flight scan returns whatever
      // it has so far; the phase transitions to 'results' normally.
      try { await invoke('cancel_scan'); } catch { /* best-effort */ }
      state.scanProgress = 'Cancelling…';
      return render();

    case 'check-permissions':
      // Phase 3: fetch the OS permission report and cache it on state.
      // The full permission UI lands in Phase 11; this action makes the
      // data available to any component that wants to render it.
      try {
        state.permissions = await invoke('permission_report');
      } catch (e) {
        console.error('permission_report failed', e);
        state.permissions = null;
      }
      return render();


    case 'back-home':
    case 'home':
      SFX.back();
      state.phase = 'idle';
      state.selection = new Set();
      state.cleanupSummary = null;
      await refreshVolume();
      return render();

    case 'clear-selection':
      state.selection = new Set();
      return render();

    case 'select-safe':
      // Opt-in bulk: tick every safe-to-clean item; never Review, never Protected.
      if (state.report) {
        state.report.items
          .filter(i => i.risk === 'safe-to-clean')
          .forEach(i => state.selection.add(i.id));
      }
      return render();

    case 'review': {
      if (!state.report) return;
      const items = state.report.items.filter(i => state.selection.has(i.id));
      if (!items.length) return;
      state.plan = { items };
      state.phase = 'review';
      return render();
    }

    case 'back-to-results':
      state.phase = 'results';
      return render();

    case 'request-confirm':
      SFX.modal();
      state.phase = 'confirming';
      return render();

    case 'cancel-confirm':
      SFX.back();
      state.phase = 'review';
      return render();

    case 'do-cleanup':
      // Dry-run → just a mechanical click. Real cleanup → the big bomb drop.
      if (state.dryRun) SFX.cleanup();
      else              SFX.bomb();
      if (state.dryRun) {
        // Simulate locally — report what *would* happen, without calling the Rust cleanup command.
        const results = state.plan.items.map(item => ({
          item,
          outcome: { outcome: 'moved-to-trash' },  // "would be moved"
          bytes_reclaimed: item.size,
        }));
        const total = results.reduce((a, r) => a + r.bytes_reclaimed, 0);
        state.cleanupSummary = {
          results,
          total_reclaimed: total,
          volume_free_after: state.volume.free,
          volume_used_after: state.volume.used,
        };
        state.phase = 'done';
        SFX.done();
        return render();
      }
      state.phase = 'cleaning';
      render();
      startAmbientReading();
      try {
        const summary = await invoke('cleanup', {
          req: {
            session_id: state.report?.session_id || '',
            item_ids: state.plan.items.map(i => i.id),
          },
        });
        state.cleanupSummary = summary;
        state.volume = {
          total: state.volume.total,
          free: summary.volume_free_after,
          used: summary.volume_used_after,
        };
        state.phase = 'done';
        stopAmbientReading();
        SFX.done();
      } catch (e) {
        stopAmbientReading();
        SFX.error();
        alert('Cleanup failed: ' + e);
        state.phase = 'review';
      }
      return render();

    case 'open-trash':
      try { await invoke('open_trash'); } catch {}
      return;
  }
}

async function refreshVolume() {
  try { state.volume = await invoke('volume_stats'); } catch {}
}

// ─── Fatal-error surface ──────────────────────────────────────────
function showFatal(msg) {
  const root = document.getElementById('app');
  if (!root) return;
  root.innerHTML = `
    <div class="scanning-screen">
      <h1 class="serif" style="font-size:24px;color:var(--red)">Something went wrong.</h1>
      <p class="muted" style="max-width:52ch;text-align:center">${esc(msg)}</p>
      <p class="mono muted" style="font-size:11px">
        Quit and reopen Mac Cleanup — or open an issue on GitHub.
      </p>
    </div>`;
}
window.addEventListener('error', (e) => { console.error(e); showFatal(e.message || 'Unexpected error.'); });
window.addEventListener('unhandledrejection', (e) => {
  console.error(e);
  showFatal((e.reason && (e.reason.message || String(e.reason))) || 'Unexpected error.');
});

// ─── Boot ─────────────────────────────────────────────────────────
(async function boot() {
  try { state.meta = await invoke('app_meta'); } catch (e) { console.warn('app_meta failed:', e); }
  try { await refreshVolume(); } catch (e) { console.warn('volume_stats failed:', e); }
  render();
})();
