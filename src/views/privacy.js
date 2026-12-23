// Privacy & Security Center: what macOS reports, what starts by itself and
// what MacBot keeps. Everything here is read-only; switches stay in macOS.
import { html } from '../lib/html.js';
import * as fmt from '../lib/fmt.js';
import { pageHead, loadState } from './shell.js';
import { ico, empty, note, reload, reveal } from './parts.js';

const STATE = { on: ['safe', 'On'], off: ['review', 'Off'], unknown: ['protected', 'Not reported'] };
const SCOPE = { you: 'Starts when you log in', 'all-users': 'Starts for everyone who logs in', system: 'Starts with the Mac, with full rights' };
const open = (id, label = 'Open System Settings') => html`<button class="btn btn--secondary btn--sm" data-action="security-open" data-id="${id}">${ico('external')} ${label}</button>`;
const link = (route, title, text) => html`<button class="row two linkrow" data-action="go" data-route="${route}"><span><b>${title}</b><span class="subtle">${text}</span></span>${ico('chevronRight')}</button>`;

export function privacy(S) {
  const slot = S.data.security;
  const head = pageHead({ eyebrow: 'Privacy & Security', title: 'How this Mac is protected', sub: 'Shows what macOS reports. MacBot never changes these settings and does not look for viruses.', actions: reload('security', 'Check again') });
  const st = loadState(slot, { what: 'security settings' });
  if (st) return html`${head}${st}`;
  const r = slot.data;
  const off = r.checks.filter((c) => c.state === 'off').length;
  return html`${head}
    ${r.supported ? html`${off ? note(`${fmt.count(off, 'protection')} ${off === 1 ? 'is' : 'are'} off. That can be on purpose; you decide.`, true) : ''}
      <section class="card"><div class="card-head card-head--pad"><h3>Protections</h3></div><div class="list">${r.checks.map((c) => html`<div class="row two sec-check"><div><b>${c.title}</b><div class="subtle">${c.what}</div></div><div class="two"><span class="badge badge--${STATE[c.state][0]}">${STATE[c.state][1]}</span>${c.id === 'sip' ? '' : open(c.id, 'Open')}</div></div>`)}</div></section>
      <section class="card"><div class="card-head card-head--pad"><h3>Programs that start by themselves</h3>${open('startup')}</div>
        ${r.startup_unread.length ? html`<div class="card-body subtle">Couldn’t read ${r.startup_unread.join(', ')}.</div>` : ''}
        ${r.startup.length ? html`<div class="list">${r.startup.map((i) => html`<div class="row two sec-check"><div class="item__main"><div class="item__name">${i.app || i.label}${i.program_missing ? html` <span class="badge badge--review">Program is gone</span>` : ''}</div>
          <div class="item__path mono" title="${i.program || i.path}">${i.program || i.path}</div><div class="subtle">${i.readable ? SCOPE[i.scope] : 'This file could not be read'}${i.app ? ` · ${i.label}` : ''}${i.modified ? ` · added or changed ${fmt.agoSecs(i.modified)}` : ''}</div></div>${reveal(i.path, i.label)}</div>`)}</div>
          <div class="card-foot subtle">To stop one, use the app’s own settings or Login Items in System Settings. “Program is gone” usually means the app was removed. Apps can also start through Login Items, which macOS doesn’t let other apps list.</div>`
          : html`<div class="card-body subtle">No program has added a start-up file here. Login Items are listed in System Settings.</div>`}</section>`
      : empty('Only on macOS', 'This system doesn’t report these settings to MacBot.')}
    <section class="card"><div class="card-head card-head--pad"><h3>Your data</h3></div><div class="list">
      ${link('browsers', 'Browser data', 'How much space caches, cookies and site data use')}
      ${link('permissions', 'What MacBot may read', 'Full Disk Access and other permissions')}
      ${link('settings', 'What MacBot must never touch', 'Your protected folders and apps')}
      ${link('history', 'What MacBot remembers', 'Names and places of items it moved, stored only on this Mac')}</div></section>`;
}
