// MacBot visor faces — the amber LED expressions drawn on the black glass
// visor. One drawing routine feeds both the live 3D robot (as a canvas
// texture) and the PNG textures baked into macbot.glb, so the two can
// never drift apart.
//
// drawFace(ctx, w, h, expression, t, opts)
//   expression  one of EXPRESSIONS
//   t           seconds (drives blink / sweep / floating z's)
//   opts.blink  0..1 eyelid closure override (0 = open)
//   opts.look   {x, y} in -1..1, small gaze offset

export const EXPRESSIONS = [
  'happy', 'excited', 'focused', 'scanning', 'thinking',
  'surprised', 'success', 'warning', 'error', 'sleeping',
];

const SCREEN = '#0B0B0F';
const AMBER = '#FF8A00';
const GLOW = '#FFC67A';

function glowStroke(ctx, w, fn) {
  // Two passes: a soft amber halo, then a crisp warm core.
  ctx.save();
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.strokeStyle = AMBER;
  ctx.fillStyle = AMBER;
  ctx.shadowColor = 'rgba(255,138,0,0.85)';
  ctx.shadowBlur = w * 0.045;
  fn();
  ctx.shadowBlur = w * 0.012;
  ctx.strokeStyle = GLOW;
  ctx.fillStyle = GLOW;
  ctx.globalAlpha = 0.55;
  fn(true);
  ctx.restore();
}

function eyeArc(ctx, cx, cy, r, lw, open) {
  // Happy "∩" arc. `open` squashes it for blinks.
  ctx.lineWidth = lw;
  ctx.beginPath();
  ctx.ellipse(cx, cy + r * 0.35, r, r * Math.max(0.08, open), 0, Math.PI * 1.08, Math.PI * 1.92);
  ctx.stroke();
}

export function drawFace(ctx, w, h, expression = 'happy', t = 0, opts = {}) {
  const look = opts.look || { x: 0, y: 0 };
  // Natural blink every ~4.2 s unless the caller overrides it.
  let blink = opts.blink;
  if (blink == null) {
    const p = (t % 4.2) / 4.2;
    blink = p > 0.955 ? Math.sin(((p - 0.955) / 0.045) * Math.PI) : 0;
  }
  const open = 1 - blink * 0.92;

  ctx.save();
  ctx.fillStyle = SCREEN;
  ctx.fillRect(0, 0, w, h);
  // Faint inner vignette so the glass reads as depth, not a flat fill.
  const g = ctx.createRadialGradient(w * 0.5, h * 0.42, h * 0.1, w * 0.5, h * 0.5, w * 0.62);
  g.addColorStop(0, 'rgba(40,40,48,0.35)');
  g.addColorStop(1, 'rgba(0,0,0,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, w, h);
  ctx.restore();

  const lx = w * 0.33 + look.x * w * 0.025;
  const rx = w * 0.67 + look.x * w * 0.025;
  const cy = h * 0.5 + look.y * h * 0.04;
  const r = w * 0.085;
  const lw = w * 0.034;

  switch (expression) {
    case 'happy':
    default:
      glowStroke(ctx, w, () => { eyeArc(ctx, lx, cy, r, lw, open); eyeArc(ctx, rx, cy, r, lw, open); });
      break;

    case 'excited': {
      // > <  — squeezed, delighted
      const s = r * 0.8;
      const bounce = Math.sin(t * 9) * h * 0.012;
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw;
        ctx.beginPath();
        ctx.moveTo(lx - s * 0.7, cy - s * 0.75 + bounce); ctx.lineTo(lx + s * 0.7, cy + bounce); ctx.lineTo(lx - s * 0.7, cy + s * 0.75 + bounce);
        ctx.moveTo(rx + s * 0.7, cy - s * 0.75 + bounce); ctx.lineTo(rx - s * 0.7, cy + bounce); ctx.lineTo(rx + s * 0.7, cy + s * 0.75 + bounce);
        ctx.stroke();
      });
      break;
    }

    case 'focused': {
      // Narrowed eyes with a slanted lid — concentrating.
      const ew = r * 1.05, eh = r * 0.62 * open;
      glowStroke(ctx, w, () => {
        for (const [x, dir] of [[lx, 1], [rx, -1]]) {
          ctx.beginPath();
          ctx.moveTo(x - ew, cy - eh * (dir > 0 ? 0.2 : 1));
          ctx.lineTo(x + ew, cy - eh * (dir > 0 ? 1 : 0.2));
          ctx.quadraticCurveTo(x + ew, cy + eh, x, cy + eh);
          ctx.quadraticCurveTo(x - ew, cy + eh, x - ew, cy - eh * (dir > 0 ? 0.2 : 1));
          ctx.closePath();
          ctx.fill();
        }
      });
      break;
    }

    case 'scanning': {
      // Single reticle with a sweeping line — "reading the disk".
      const R = h * 0.26;
      const a = t * 2.4;
      glowStroke(ctx, w, (core) => {
        ctx.lineWidth = lw * 0.55;
        ctx.beginPath(); ctx.arc(w / 2, cy, R, 0, Math.PI * 2); ctx.stroke();
        ctx.lineWidth = lw * 0.4;
        ctx.beginPath(); ctx.arc(w / 2, cy, R * 0.55, 0, Math.PI * 2); ctx.stroke();
        ctx.beginPath(); ctx.arc(w / 2, cy, R * 0.16, 0, Math.PI * 2); ctx.fill();
        ctx.lineWidth = lw * 0.35;
        ctx.beginPath();
        for (const ang of [0, Math.PI / 2, Math.PI, Math.PI * 1.5]) {
          ctx.moveTo(w / 2 + Math.cos(ang) * R * 1.12, cy + Math.sin(ang) * R * 1.12);
          ctx.lineTo(w / 2 + Math.cos(ang) * R * 1.4, cy + Math.sin(ang) * R * 1.4);
        }
        ctx.stroke();
        if (!core) {
          ctx.lineWidth = lw * 0.5;
          ctx.beginPath();
          ctx.moveTo(w / 2, cy);
          ctx.lineTo(w / 2 + Math.cos(a) * R, cy + Math.sin(a) * R);
          ctx.stroke();
        }
      });
      break;
    }

    case 'thinking': {
      // A drawn "?" (no font dependency) plus a small side-eye.
      const qx = w * 0.5, qy = h * 0.42, qr = h * 0.15;
      const bob = Math.sin(t * 2.2) * h * 0.015;
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw * 1.05;
        ctx.beginPath();
        ctx.arc(qx, qy + bob, qr, Math.PI * 1.1, Math.PI * 2.35);
        ctx.quadraticCurveTo(qx, qy + qr * 1.25 + bob, qx, qy + qr * 1.75 + bob);
        ctx.stroke();
        ctx.beginPath(); ctx.arc(qx, qy + qr * 2.45 + bob, lw * 0.62, 0, Math.PI * 2); ctx.fill();
      });
      break;
    }

    case 'surprised': {
      const rr = r * 0.62;
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw * 0.95;
        for (const x of [lx, rx]) {
          ctx.beginPath(); ctx.ellipse(x, cy, rr, rr * Math.max(0.1, open), 0, 0, Math.PI * 2); ctx.stroke();
        }
      });
      break;
    }

    case 'success': {
      // Downward chevrons, like two small check marks.
      const s = r * 0.85;
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw;
        ctx.beginPath();
        for (const x of [lx, rx]) {
          ctx.moveTo(x - s, cy - s * 0.45); ctx.lineTo(x, cy + s * 0.5); ctx.lineTo(x + s, cy - s * 0.45);
        }
        ctx.stroke();
      });
      break;
    }

    case 'warning': {
      const tw = h * 0.36, th = h * 0.32, tx = w / 2, ty = h * 0.5;
      const pulse = 0.75 + 0.25 * Math.sin(t * 4);
      glowStroke(ctx, w, () => {
        ctx.globalAlpha *= pulse;
        ctx.lineWidth = lw * 0.75;
        ctx.beginPath();
        ctx.moveTo(tx, ty - th); ctx.lineTo(tx + tw * 0.62, ty + th * 0.72); ctx.lineTo(tx - tw * 0.62, ty + th * 0.72); ctx.closePath();
        ctx.stroke();
        ctx.lineWidth = lw * 0.7;
        ctx.beginPath(); ctx.moveTo(tx, ty - th * 0.42); ctx.lineTo(tx, ty + th * 0.18); ctx.stroke();
        ctx.beginPath(); ctx.arc(tx, ty + th * 0.45, lw * 0.4, 0, Math.PI * 2); ctx.fill();
      });
      break;
    }

    case 'error': {
      const s = r * 0.62;
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw;
        ctx.beginPath();
        for (const x of [lx, rx]) {
          ctx.moveTo(x - s, cy - s); ctx.lineTo(x + s, cy + s);
          ctx.moveTo(x + s, cy - s); ctx.lineTo(x - s, cy + s);
        }
        ctx.stroke();
      });
      break;
    }

    case 'sleeping': {
      glowStroke(ctx, w, () => {
        ctx.lineWidth = lw * 0.85;
        ctx.beginPath();
        for (const x of [lx, rx]) {
          ctx.moveTo(x - r * 0.75, cy + h * 0.04);
          ctx.quadraticCurveTo(x, cy + h * 0.1, x + r * 0.75, cy + h * 0.04);
        }
        ctx.stroke();
        // Rising z's, drawn as strokes.
        ctx.lineWidth = lw * 0.45;
        for (let i = 0; i < 2; i++) {
          const ph = ((t * 0.35 + i * 0.5) % 1);
          const zs = h * (0.07 + i * 0.03);
          const zx = w * (0.8 + i * 0.06), zy = h * (0.42 - i * 0.12) - ph * h * 0.08;
          ctx.globalAlpha = Math.sin(ph * Math.PI) * 0.9;
          ctx.beginPath();
          ctx.moveTo(zx - zs / 2, zy - zs / 2); ctx.lineTo(zx + zs / 2, zy - zs / 2);
          ctx.lineTo(zx - zs / 2, zy + zs / 2); ctx.lineTo(zx + zs / 2, zy + zs / 2);
          ctx.stroke();
        }
      });
      break;
    }
  }
}
