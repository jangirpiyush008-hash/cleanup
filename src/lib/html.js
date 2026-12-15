// Tiny templating helper. `html` escapes every interpolated value unless
// it is itself an `html` result (or wrapped in `raw`), so paths and names
// from the filesystem can never inject markup.

class Safe {
  constructor(s) { this.s = s; }
  toString() { return this.s; }
}

const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
export const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (m) => ESC[m]);

function part(v) {
  if (v == null || v === false) return '';
  if (v instanceof Safe) return v.s;
  if (Array.isArray(v)) return v.map(part).join('');
  return esc(v);
}

export function html(strings, ...values) {
  let out = strings[0];
  for (let i = 0; i < values.length; i++) out += part(values[i]) + strings[i + 1];
  return new Safe(out);
}

/** Trusted markup (icons, already-built fragments). */
export const raw = (s) => new Safe(String(s ?? ''));

/** `when(cond, () => html`…`)` — lazy conditional fragment. */
export const when = (cond, fn) => (cond ? fn() : '');
