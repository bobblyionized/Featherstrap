// One copy of AppState for the whole window. Pages read it, change the config
// through updateConfig, and are told when it changes.

import * as api from './api';
import type { AppState, Config, InstallInfo, Preset } from './api';

type Listener = (state: AppState) => void;

let state: AppState | null = null;
const listeners = new Set<Listener>();
let errorHandler: (message: string) => void = (message) => console.error(message);

// The result of the last check_update. get_state does no network, so a state
// that arrives later may not know the latest version yet.
let checked: InstallInfo | null = null;

const SAVE_DELAY = 250;
let saveTimer: number | undefined;
let saving: Promise<void> | null = null;
let edits = 0; // counts local config edits, to spot stale save replies

export function getState(): AppState {
  if (!state) throw new Error('State was read before it loaded.');
  return state;
}

export function subscribe(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function onError(handler: (message: string) => void): void {
  errorHandler = handler;
}

export function reportError(error: unknown): void {
  errorHandler(api.errorText(error));
}

function publish(next: AppState): void {
  if (checked && next.install.latestVersion === null && next.install.error === null) {
    next = { ...next, install: checked };
  }
  state = next;
  for (const listener of listeners) listener(next);
}

export async function load(): Promise<AppState> {
  publish(await api.getState());
  return getState();
}

/**
 * Changes the config and saves it shortly after. `manual` marks a hand edit to
 * graphics or session settings, which moves the preset to "custom".
 */
export function updateConfig(change: (config: Config) => void, options: { manual?: boolean } = {}): void {
  const current = getState();
  const config = structuredClone(current.config);
  change(config);
  if (options.manual) config.preset = 'custom';
  edits += 1;

  // Keep the list of ignored flags honest while the save is on its way.
  const allowed = new Set(current.allowlist.map((flag) => flag.name));
  const ignoredFlags = Object.keys(config.customFlags).filter((name) => !allowed.has(name));

  publish({ ...current, config, ignoredFlags });

  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => void save(), SAVE_DELAY);
}

async function save(): Promise<void> {
  window.clearTimeout(saveTimer);
  saveTimer = undefined;
  if (saving) await saving;
  const sentAt = edits;
  const run = (async () => {
    try {
      const fresh = await api.saveConfig(getState().config);
      // If the user changed something else meanwhile, a newer save is queued
      // and its reply is the one to show.
      if (sentAt === edits) publish(fresh);
    } catch (error) {
      reportError(error);
    }
  })();
  saving = run;
  await run;
  if (saving === run) saving = null;
}

/** Sends any change that is still waiting, and waits for it to land. */
export async function flush(): Promise<void> {
  if (saveTimer !== undefined) await save();
  else if (saving) await saving;
}

export async function applyPreset(preset: Preset): Promise<void> {
  try {
    await flush();
    publish(await api.applyPreset(preset));
  } catch (error) {
    reportError(error);
  }
}

export async function setProtocol(enabled: boolean): Promise<void> {
  try {
    await flush();
    publish(await api.setProtocol(enabled));
  } catch (error) {
    reportError(error);
  }
}

let checking = false;

/** True while the version check is on its way. */
export function isChecking(): boolean {
  return checking;
}

/** Asks Roblox which version is current. Never throws. */
export async function checkUpdate(): Promise<void> {
  checking = true;
  publish(getState());
  try {
    checked = await api.checkUpdate();
  } catch (error) {
    checked = { ...getState().install, latestVersion: null, error: api.errorText(error) };
  }
  checking = false;
  publish({ ...getState(), install: checked });
}
