// Small pieces shared by the v4 screens.
import { html, raw } from '../lib/html.js';
import { icon } from '../brand/icons.js';

export const ico = (n, c = 'icon icon--sm') => raw(icon(n, c));
export const stat = (label, value, hint) => html`<div class="card card--pad mini-stat"><span class="subtle">${label}</span><b class="num">${value}</b>${hint ? html`<span class="subtle">${hint}</span>` : ''}</div>`;
export const note = (body, warn) => html`<div class="note ${warn ? 'note--warn' : ''}">${ico('info')}<div>${body}</div></div>`;
export const empty = (title, body, action = '') => html`<div class="card empty"><div class="empty__title">${title}</div><div>${body}</div>${action}</div>`;
export const seg = (label, name, value, opts) => html`<div class="seg" role="group" aria-label="${label}">${opts.map(([v, l]) => html`<button class="seg__btn" aria-pressed="${String(value) === String(v)}" data-action="${name}" data-v="${v}">${l}</button>`)}</div>`;
export const select = (label, name, value, opts) => html`<label class="pick"><span class="sr-only">${label}</span><select class="input input--sm" data-input="${name}" aria-label="${label}">${opts.map(([v, l]) => html`<option value="${v}" ${String(value ?? '') === String(v) ? raw('selected') : ''}>${l}</option>`)}</select></label>`;
export const search = (name, value, placeholder) => html`<label class="search">${ico('search')}<input class="input input--sm" type="search" data-input="${name}" value="${value || ''}" placeholder="${placeholder}" aria-label="${placeholder}" spellcheck="false" autocomplete="off"></label>`;
export const reveal = (path, label = '') => html`<button class="btn btn--ghost btn--icon btn--sm" data-action="reveal" data-path="${path}" title="Show in Finder" aria-label="Show ${label} in Finder">${ico('external')}</button>`;
export const reload = (key, label = 'Refresh') => html`<button class="btn btn--secondary" data-action="reload" data-key="${key}">${ico('refresh')} ${label}</button>`;
export const toggle = (name, on, label, extra = '') => html`<input type="checkbox" class="switch" data-action="${name}" ${raw(extra)} aria-label="${label}" ${on ? raw('checked') : ''}>`;
