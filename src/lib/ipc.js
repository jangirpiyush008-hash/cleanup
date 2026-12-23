// The only bridge to the Rust core. Every call goes through Tauri IPC
// (window.__TAURI__ — `withGlobalTauri: true`). No fetch(), no network.

function tauri() {
  const t = window.__TAURI__;
  if (!t || !t.core || typeof t.core.invoke !== 'function') {
    throw new Error('The Mac Cleaner core is not reachable. Quit and reopen the app.');
  }
  return t;
}

export const hasTauri = () => !!(window.__TAURI__ && window.__TAURI__.core);

export function invoke(cmd, args) {
  try { return tauri().core.invoke(cmd, args); } catch (e) { return Promise.reject(e); }
}

export async function listen(event, fn) {
  const t = window.__TAURI__;
  if (!t?.event?.listen) return () => {};
  try { return await t.event.listen(event, (ev) => fn(ev.payload || {})); } catch { return () => {}; }
}

/** Native folder picker (tauri-plugin-dialog). Resolves to a path or null. */
export async function pickFolder(title = 'Choose a folder') {
  const t = window.__TAURI__;
  if (t?.dialog?.open) return t.dialog.open({ directory: true, multiple: false, title });
  return invoke('plugin:dialog|open', { options: { directory: true, multiple: false, title } });
}

/** Show a file or folder in Finder / Explorer (tauri-plugin-opener). */
export async function reveal(path) {
  const t = window.__TAURI__;
  if (t?.opener?.revealItemInDir) return t.opener.revealItemInDir(path);
  return invoke('plugin:opener|reveal_item_in_dir', { paths: [path] });
}

export const api = {
  meta: () => invoke('app_meta'),
  volume: () => invoke('volume_stats'),
  scan: (req) => invoke('scan', { req }),
  cancelScan: () => invoke('cancel_scan'),
  cancelTask: (task) => invoke('cancel_task', { task }),
  cleanup: (req) => invoke('cleanup', { req }),
  preflight: (req) => invoke('cleanup_preflight', { req }),
  // Phase 12: MacBot progress + activity log (SQLite, written by the backend)
  progress: () => invoke('progress_status'),
  progressRecord: (kind) => invoke('progress_record', { kind }),
  progressReset: () => invoke('progress_reset'),
  activity: (limit) => invoke('activity_list', { limit }),
  activityClear: () => invoke('activity_clear'),
  openTrash: () => invoke('open_trash'),
  isAppRunning: (name) => invoke('is_app_running', { name }),
  permissions: () => invoke('permission_report'),
  openPermission: (id) => invoke('permission_open_settings', { id }),
  apps: () => invoke('app_inventory'),
  whatsapp: () => invoke('whatsapp_report'),
  messaging: () => invoke('messaging_report'),
  browsers: () => invoke('browser_data_report'),
  media: (root) => invoke('media_report', { root: root || null }),
  duplicates: (minSizeBytes, root) => invoke('duplicate_report', { minSizeBytes, root: root || null }),
  nearDuplicates: (threshold, root) => invoke('near_duplicate_report', { threshold, root: root || null }),
  storage: (root, maxDepth, topChildren) => invoke('storage_explorer', { root, maxDepth, topChildren }),
  largeFilePresets: () => invoke('large_file_presets'),
  // v3.1: universal discovery engine, drill-down, volumes, companion window
  storageIntelligence: (req) => invoke('storage_intelligence', { req }),
  pauseTask: (task) => invoke('pause_task', { task }),
  resumeTask: (task) => invoke('resume_task', { task }),
  taskPaused: (task) => invoke('task_paused', { task }),
  volumes: () => invoke('volumes_report'),
  listFolder: (path) => invoke('list_folder', { path }),
  companionShow: (alwaysOnTop, allSpaces) => invoke('companion_show', { alwaysOnTop, allSpaces }),
  companionHide: () => invoke('companion_hide'),
  // v3.1.1: updates can't install into macOS's read-only App Translocation copy
  installLocation: () => invoke('install_location'),
  moveToApplications: () => invoke('move_to_applications'),
  // v4: history and recovery, settings, apps, developer, performance, assistant
  historySessions: (limit) => invoke('history_sessions', { limit }),
  historyItems: (session) => invoke('history_items', { session }),
  historyRestore: (item) => invoke('history_restore', { item }),
  historyTotals: () => invoke('history_totals'),
  historyClear: (what) => invoke('history_clear', { what }),
  storageGrowth: (minDays) => invoke('storage_growth', { minDays }),
  settings: () => invoke('settings_get'),
  saveSettings: (settings) => invoke('settings_set', { settings }),
  appList: () => invoke('app_list'),
  appSignature: (path) => invoke('app_details', { path }),
  uninstallPlan: (path) => invoke('uninstall_plan', { path }),
  homebrewOutdated: () => invoke('homebrew_outdated'),
  duplicateReview: (minSizeBytes, root) => invoke('duplicate_review', { minSizeBytes, root: root || null }),
  imagePreview: (path) => invoke('image_preview', { path }),
  developerUsage: () => invoke('developer_usage'),
  developerArtifacts: () => invoke('developer_artifacts'),
  developerServices: () => invoke('developer_services'),
  performanceSample: () => invoke('performance_sample'),
  maintenanceCatalog: () => invoke('maintenance_catalog'),
  // The id is sent twice: the backend refuses unless the confirmation names the same task.
  maintenanceRun: (id) => invoke('maintenance_run', { id, confirmed: id }),
  similarReview: (threshold, root) => invoke('similar_review', { threshold, root: root || null }),
  security: () => invoke('security_report'),
  securityOpen: (id) => invoke('security_open_settings', { id }),
  driveHealth: () => invoke('drive_health'),
  setBackground: (on) => invoke('background_set', { on }),
  automation: () => invoke('automation_status'),
  saveAutomation: (settings) => invoke('automation_set', { settings }),
  automationSeen: () => invoke('automation_seen'),
  ask: (text, selected) => invoke('assistant_ask', { text, selected }),
};

/** Broadcast to every window (the MacBot companion listens). */
export async function emit(event, payload) {
  const t = window.__TAURI__;
  if (!t?.event?.emit) return;
  try { await t.event.emit(event, payload); } catch { /* companion is optional */ }
}
