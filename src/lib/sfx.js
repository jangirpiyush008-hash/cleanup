// Optional interface sounds, synthesised with Web Audio (no audio files).
// Off by default; Settings → Sounds turns them on. Short and quiet.
let enabled = false;
let ac = null;

export const setEnabled = (v) => { enabled = !!v; };

function ctx() {
  if (!ac) { try { ac = new (window.AudioContext || window.webkitAudioContext)(); } catch { ac = null; } }
  return ac;
}

function tone(freq, dur, { delay = 0, gain = 0.045, type = 'sine' } = {}) {
  const a = ctx(); if (!a) return;
  const t0 = a.currentTime + delay;
  const o = a.createOscillator(); const g = a.createGain();
  o.type = type; o.frequency.setValueAtTime(freq, t0);
  g.gain.setValueAtTime(0.0001, t0);
  g.gain.exponentialRampToValueAtTime(gain, t0 + 0.012);
  g.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);
  o.connect(g).connect(a.destination);
  o.start(t0); o.stop(t0 + dur + 0.02);
}

const SOUNDS = {
  tick: () => tone(1320, 0.05, { gain: 0.02, type: 'triangle' }),
  start: () => { tone(523, 0.12); tone(784, 0.16, { delay: 0.08 }); },
  complete: () => { tone(659, 0.14); tone(988, 0.22, { delay: 0.1 }); },
  done: () => { tone(523, 0.12); tone(659, 0.12, { delay: 0.09 }); tone(1047, 0.28, { delay: 0.18 }); },
  error: () => { tone(330, 0.16, { type: 'triangle' }); tone(247, 0.22, { delay: 0.12, type: 'triangle' }); },
};

export function play(name) {
  if (!enabled) return;
  try { SOUNDS[name]?.(); } catch { /* audio is best-effort */ }
}
