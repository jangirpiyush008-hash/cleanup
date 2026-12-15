// App chrome: draggable title strip + sidebar navigation.
import { html, raw } from '../lib/html.js';
import { icon, logoMark } from '../brand/icons.js';

export const NAV = [
  { group: 'Overview', items: [
    { route: 'dashboard', label: 'Dashboard', icon: 'dashboard' },
    { route: 'scan', label: 'Smart Scan', icon: 'scan', match: ['scan', 'results', 'review', 'cleaning', 'done'] },
  ] },
  { group: 'Storage', items: [
    { route: 'storage', label: 'Storage map', icon: 'treemap' },
    { route: 'large', label: 'Large files', icon: 'fileBig' },
    { route: 'duplicates', label: 'Duplicates', icon: 'copy' },
    { route: 'media', label: 'Photos & media', icon: 'photo' },
  ] },
  { group: 'Apps & data', items: [
    { route: 'apps', label: 'Applications', icon: 'apps', match: ['apps', 'app'] },
    { route: 'whatsapp', label: 'WhatsApp', icon: 'chat' },
    { route: 'messaging', label: 'Messaging', icon: 'messages' },
    { route: 'browsers', label: 'Browsers', icon: 'globe' },
    { route: 'developer', label: 'Developer', icon: 'code' },
  ] },
  { group: 'Safety', items: [
    { route: 'permissions', label: 'Permissions', icon: 'key' },
    { route: 'coverage', label: 'Scan coverage', icon: 'eye' },
    { route: 'history', label: 'Activity', icon: 'history' },
  ] },
];

export function shell() {
  return html`
    <div class="titlebar" data-tauri-drag-region></div>
    <aside class="sidebar" aria-label="Main navigation">
      <div class="sidebar__brand" data-tauri-drag-region>
        ${raw(logoMark(26))}
        <div>
          <div class="sidebar__name">Mac Cleaner</div>
          <div class="sidebar__tag">Local · read-only scan</div>
        </div>
      </div>
      <nav class="sidebar__nav" id="nav"></nav>
      <div class="sidebar__foot" id="nav-foot"></div>
    </aside>
    <main class="main" id="main" tabindex="-1">
      <div class="view" id="view"></div>
    </main>
    <div class="toast-stack" id="toasts" aria-live="polite"></div>
    <div id="modal-root"></div>
    <div id="robot-park" hidden></div>`;
}

export function nav(route, ctx) {
  const active = (it) => (it.match || [it.route]).includes(route);
  const link = (it, extra = '') => html`
    <button class="nav-item ${active(it) ? 'is-active' : ''}" data-action="go" data-route="${it.route}"
      ${active(it) ? raw('aria-current="page"') : ''}>
      ${raw(icon(it.icon))}<span>${it.label}</span>${extra}
    </button>`;
  const scanBadge = ctx.scanning
    ? html`<span class="nav-item__live" title="Scan running"></span>`
    : '';
  return {
    nav: NAV.map((g) => html`
      <div class="nav-group">
        <div class="nav-group__label">${g.group}</div>
        ${g.items.map((it) => link(it, it.route === 'scan' ? scanBadge : ''))}
      </div>`),
    foot: html`
      ${link({ route: 'robot', label: 'MacBot', icon: 'robot' }, ctx.level ? html`<span class="nav-item__meta">Lv ${ctx.level}</span>` : '')}
      ${link({ route: 'settings', label: 'Settings', icon: 'settings' })}`,
  };
}

/** Standard page header. */
export function pageHead({ eyebrow, title, sub, actions }) {
  return html`
    <header class="page-head">
      <div class="page-head__text">
        ${eyebrow ? html`<div class="eyebrow">${eyebrow}</div>` : ''}
        <h1 class="page-title">${title}</h1>
        ${sub ? html`<p class="page-sub">${sub}</p>` : ''}
      </div>
      ${actions ? html`<div class="page-actions">${actions}</div>` : ''}
    </header>`;
}

/** Loading / error / empty states for data screens. Never fake content. */
export function loadState(slot, { what, onRetry }) {
  if (!slot || slot.status === 'loading') {
    return html`
      <div class="card card--pad state-card" role="status">
        <div class="spinner"></div>
        <div><div class="state-card__title">Reading ${what}…</div>
        <div class="subtle">Read-only. Nothing is changed while this runs.</div></div>
      </div>`;
  }
  if (slot.status === 'error') {
    return html`
      <div class="card card--pad state-card state-card--error" role="alert">
        ${raw(icon('alert', 'icon icon--lg'))}
        <div style="flex:1"><div class="state-card__title">Couldn’t read ${what}</div>
        <div class="subtle">${String(slot.error)}</div></div>
        ${onRetry ? html`<button class="btn btn--secondary btn--sm" data-action="${onRetry}">Try again</button>` : ''}
      </div>`;
  }
  return null;
}
