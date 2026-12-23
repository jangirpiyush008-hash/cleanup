import test from 'node:test';
import assert from 'node:assert/strict';
import { html, raw, esc } from '../src/lib/html.js';
import * as fmt from '../src/lib/fmt.js';

test('file names can never inject markup', () => {
  const evil = '<img src=x onerror=alert(1)>"\'';
  const out = String(html`<b title="${evil}">${evil}</b>`);
  assert.ok(!out.includes('<img'));
  assert.ok(!/title="[^"]*"[^>]/.test(out.replace(/title="[^"]*">/, '')));
  assert.equal(String(raw('<i></i>')), '<i></i>');
  assert.equal(esc('&'), '&amp;');
});

test('unknown sizes are shown as unknown, not as zero', () => {
  assert.equal(fmt.bytes(null), '—');
  assert.equal(fmt.bytes(0), '0 B');
  assert.equal(fmt.bytes(1536), '1.50 KB');
});
