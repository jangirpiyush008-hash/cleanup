import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

const at = (p) => new URL(`../${p}`, import.meta.url);
const rust = ['commands.rs', 'commands_v4.rs', ...readdirSync(at('src-tauri/src')).filter((f) => f.endsWith('.rs') && !f.startsWith('commands'))]
  .map((f) => readFileSync(at(`src-tauri/src/${f}`), 'utf8')).join('\n');
const registered = readFileSync(at('src-tauri/src/lib.rs'), 'utf8').split('generate_handler![')[1].split(']')[0];
const camel = (s) => s.replace(/_([a-z])/g, (_, c) => c.toUpperCase());

test('every call the page makes exists in the backend, with the same argument names', () => {
  const ipc = readFileSync(at('src/lib/ipc.js'), 'utf8');
  const calls = [...ipc.matchAll(/invoke\('([a-z_]+)'(?:, \{([^}]*)\})?/g)];
  assert.ok(calls.length > 40);
  for (const [, name, args = ''] of calls) {
    assert.match(registered, new RegExp(`\\b${name}\\b`), `${name} is not registered`);
    const params = rust.match(new RegExp(`fn ${name}(?:<[^>]*>)?\\(([\\s\\S]*?)\\)\\s*(?:->|\\{)`))?.[1] ?? '';
    const known = [...params.matchAll(/(\w+):/g)].map((m) => camel(m[1]));
    for (const a of args.split(',').map((x) => x.split(':')[0].trim()).filter(Boolean)) assert.ok(known.includes(a), `${name} has no argument "${a}" (has ${known})`);
  }
});
