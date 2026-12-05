// Everything the frontend knows about the backend lives here: the types from
// docs/contract.md and one thin wrapper per Tauri command. In a plain browser
// (no Tauri) the same calls go to the in-memory mock in mock.ts.

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open, save } from '@tauri-apps/plugin-dialog';

// ---------- types (docs/contract.md) ----------

export type Preset = 'maximum' | 'featherweight' | 'balanced' | 'off' | 'custom';
export type Renderer = 'auto' | 'd3d11' | 'vulkan' | 'opengl';
export type Corner = 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right';
/** 0 means no limit. */
export type FrameCap = 0 | 60 | 120 | 144 | 240;

export interface Resolution {
  width: number;
  height: number;
}

export interface Config {
  channel: string;
  preset: Preset;
  graphics: {
    lowTextures: boolean;
    noMsaa: boolean;
    hideGrass: boolean;
    simplifyDistant: boolean;
    pauseVoxelizer: boolean;
    renderer: Renderer;
    qualityLevel: number;
    frameCap: FrameCap;
  };
  session: {
    highPriority: boolean;
    powerMode: boolean;
    ecoApps: string[];
    pauseApps: string[];           // process names frozen while Roblox runs
    disableFso: boolean;
    lowerResolution: Resolution | null;
    cleanLogs: boolean;
    gameMode: boolean;             // Windows Game Mode on for the session
  };
  customFlags: Record<string, string>;
  flagsEnabled: boolean; // false = write no flag file at all
  multiInstance: boolean;
  overlay: { enabled: boolean; corner: Corner };
  motionBlur: { enabled: boolean; strength: number };
  /** Leaving a game closes Roblox and reopens Featherstrap on Home. */
  returnHome: boolean;
  /** The texture pack (look): a pack id from `packsList`. */
  pack: string;
}

export interface Pack {
  id: string;
  name: string;
  tier: number; // 0 (most potato) .. 10 (max quality)
  cost: 'free' | 'light' | 'medium' | 'heavy';
  description: string;
}

export interface InstallInfo {
  installedVersion: string | null;
  latestVersion: string | null;
  upToDate: boolean;
  error: string | null;
}

export interface PcInfo {
  cpu: string;
  gpu: string;
  ramGb: number;
  onBattery: boolean;
  screen: { width: number; height: number; refresh: number };
}

export interface FlagInfo {
  name: string;
  kind: 'bool' | 'int';
  group: 'Geometry' | 'Rendering' | 'Interface';
  description: string;
}

/** What Roblox's own log said about the flags written at the last launch. */
export interface FlagReport {
  written: string[];
  denied: string[];
  checked: boolean; // false until that launch's log has been read
}

/** A flag list that was pasted or picked, parsed but not saved yet. */
export interface FlagImport {
  flags: Record<string, string>;
  skipped: string[]; // "name: reason"
}

export interface AppState {
  config: Config;
  install: InstallInfo;
  pc: PcInfo;
  allowlist: FlagInfo[];
  effectiveFlags: Record<string, string>;
  ignoredFlags: string[];
  flagReport: FlagReport;
  protocolRegistered: boolean;
  appVersion: string;
}

export interface ModFile {
  path: string;
  sizeKb: number;
}

export interface ModsInfo {
  files: ModFile[];
  font: string | null;
  /** The cursor preset in use, "custom" for a picked file, or null for Roblox's own. */
  cursor: string | null;
}

export interface FontEntry {
  id: string;       // "figtree"
  family: string;   // "Figtree"
  category: string; // "sans-serif" | "serif" | "display" | "handwriting" | "monospace" | other
}

export interface CursorPreset {
  id: string;
  name: string;
  description: string;
  preview: string;  // data: URL of the cursor picture, 64 x 64
}

export interface UpdateStatus {
  state: 'checking' | 'none' | 'downloading' | 'installing' | 'error';
  version: string | null;
  message: string | null;
}

export interface LaunchProgress {
  stage: 'checking' | 'downloading' | 'installing' | 'applying' | 'starting' | 'done' | 'error';
  message: string;
  fraction: number | null;
}

export interface ProcessInfo {
  name: string;
  memoryMb: number;
  count: number;
}

export type FolderKind = 'mods' | 'logs' | 'install';

// ---------- Home (the custom front page) ----------

export interface Game {
  universeId: number;
  placeId: number;            // the place to launch
  name: string;               // already cleaned by the backend
  playing: number | null;     // players online now
  likePercent: number | null; // 0..100
  icon: string | null;        // square thumbnail URL
  pinned: boolean;
}

export interface GameDetail extends Game {
  description: string;        // plain text, may hold line breaks
  creator: string;
  visits: number | null;
  favorites: number | null;
  maxPlayers: number | null;
  genre: string | null;
  wide: string | null;        // 16:9 thumbnail URL
  updated: string | null;     // ISO date of the last update
}

export interface GameSort {
  id: string;
  title: string;
  games: Game[];
}

export interface Account {
  userId: number;
  name: string;               // username
  displayName: string;
  avatar: string | null;      // headshot URL
}

export interface Friend {
  userId: number;
  name: string;
  displayName: string;
  avatar: string | null;
  status: 'offline' | 'online' | 'in-game' | 'in-studio';
  location: string | null;    // what Roblox says they are doing, e.g. a game name
  placeId: number | null;     // set when they are in a game that can be joined
  serverId: string | null;    // the server they are in, when Roblox shares it
}

export interface HomeFeed {
  recent: Game[];             // newest first; see recentSource
  pinned: Game[];
  sorts: GameSort[];
  error: string | null;       // set when Roblox could not be reached
  account: Account | null;    // null = not signed in
  friends: Friend[];          // in a game first, then online, then offline
  favorites: Game[];          // the account's favorite games
  /** "account": Roblox's own recently played list. "local": games launched through Featherstrap. */
  recentSource: 'account' | 'local';
}

/** What home_pin needs to remember a game. */
export type PinTarget = Pick<Game, 'universeId' | 'placeId' | 'name' | 'icon'>;

// Preset mod target paths, relative to the Modifications folder.
export const DEATH_SOUND_PATH = 'content\\sounds\\ouch.ogg';
export const CURSOR_PATHS = [
  'content\\textures\\Cursors\\KeyboardMouse\\ArrowCursor.png',
  'content\\textures\\Cursors\\KeyboardMouse\\ArrowFarCursor.png',
] as const;

// ---------- transport ----------

export const isTauri = '__TAURI_INTERNALS__' in window;

// The mock is a separate chunk, fetched only in a plain browser.
const mock = isTauri ? null : import('./mock');

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (mock) return (await mock).invoke(command, args) as Promise<T>;
  return invoke<T>(command, args);
}

// ---------- commands ----------

export const getState = () => call<AppState>('get_state');

export const saveConfig = (config: Config) => call<AppState>('save_config', { config });

export const applyPreset = (preset: Preset) => call<AppState>('apply_preset', { preset });

export const checkUpdate = () => call<InstallInfo>('check_update');

export const launch = () => call<void>('launch');

export const flagsParse = (text: string) => call<FlagImport>('flags_parse', { text });

export const flagsReadFile = (path: string) => call<FlagImport>('flags_read_file', { path });

export const flagsExportText = (includePresets: boolean) => call<string>('flags_export_text', { includePresets });

export const flagsExportFile = (path: string, includePresets: boolean) =>
  call<void>('flags_export_file', { path, includePresets });

export const listProcesses = () => call<ProcessInfo[]>('list_processes');

export const listDisplayModes = () => call<Resolution[]>('list_display_modes');

export const modsList = () => call<ModsInfo>('mods_list');

export const modsImport = (sourcePath: string, targetRelPath: string) =>
  call<ModsInfo>('mods_import', { sourcePath, targetRelPath });

export const modsRemove = (relPath: string) => call<ModsInfo>('mods_remove', { relPath });

export const modsSetFont = (sourcePath: string | null) =>
  call<ModsInfo>('mods_set_font', { sourcePath });

export const setProtocol = (enabled: boolean) => call<AppState>('set_protocol', { enabled });

export const cleanCache = () => call<{ freedMb: number }>('clean_cache');

export const openFolder = (which: FolderKind) => call<void>('open_folder', { which });

export const homeFeed = (refresh: boolean) => call<HomeFeed>('home_feed', { refresh });

export const homeSearch = (query: string) => call<Game[]>('home_search', { query });

export const homeGame = (universeId: number) => call<GameDetail>('home_game', { universeId });

export const homePin = (game: PinTarget, pinned: boolean) => call<Game[]>('home_pin', { game, pinned });

export const homeForget = (universeId: number) => call<Game[]>('home_forget', { universeId });

/** Starts Roblox straight into a game. Progress arrives as launch-progress events. */
export const launchPlace = (placeId: number) => call<void>('launch_place', { placeId });

/** Opens Roblox's own sign-in page in a separate window. `account-changed` fires when it is done. */
export const accountSignIn = () => call<void>('account_sign_in');

export const accountSignOut = () => call<void>('account_sign_out');

/** Starts Roblox into a friend's server, or just their game when the server is not shared. */
export const joinFriend = (placeId: number, serverId: string | null) =>
  call<void>('join_friend', { placeId, serverId });

export const fontsList = () => call<FontEntry[]>('fonts_list');

/** Downloads a font from the library and makes it Roblox's font. */
export const fontsUse = (id: string) => call<ModsInfo>('fonts_use', { id });

/** Where a library font can be loaded from for a preview (docs/contract.md). */
export const fontPreviewUrl = (id: string) =>
  `https://cdn.jsdelivr.net/fontsource/fonts/${encodeURIComponent(id)}@latest/latin-400-normal.woff2`;

export const cursorsList = () => call<CursorPreset[]>('cursors_list');

/** Sets a cursor preset, or goes back to Roblox's own cursor with null. */
export const cursorsUse = (id: string | null) => call<ModsInfo>('cursors_use', { id });

export const packsList = () => call<Pack[]>('packs_list');

// ---------- events ----------

export async function onLaunchProgress(handler: (p: LaunchProgress) => void): Promise<() => void> {
  if (mock) return (await mock).onLaunchProgress(handler);
  return listen<LaunchProgress>('launch-progress', (event) => handler(event.payload));
}

/** Fires when the user has signed in or out. Reload Home with a fresh feed. */
export async function onAccountChanged(handler: () => void): Promise<() => void> {
  if (mock) return (await mock).onAccountChanged(handler);
  return listen('account-changed', () => handler());
}

/** What the app's own updater is doing. */
export async function onUpdateStatus(handler: (status: UpdateStatus) => void): Promise<() => void> {
  if (mock) return (await mock).onUpdateStatus(handler);
  return listen<UpdateStatus>('update-status', (event) => handler(event.payload));
}

// ---------- file picking ----------

/** Opens the system file picker. Resolves to the chosen path, or null if cancelled. */
export async function pickFile(label: string, extensions: string[]): Promise<string | null> {
  if (mock) return (await mock).pickFile(extensions);
  const picked = await open({
    multiple: false,
    directory: false,
    filters: [{ name: label, extensions }],
  });
  return typeof picked === 'string' ? picked : null;
}

/** Opens the system save dialog. Resolves to the chosen path, or null if cancelled. */
export async function pickSaveFile(label: string, defaultName: string, extension: string): Promise<string | null> {
  if (mock) return (await mock).pickSaveFile(defaultName);
  const picked = await save({ defaultPath: defaultName, filters: [{ name: label, extensions: [extension] }] });
  return typeof picked === 'string' ? picked : null;
}

// ---------- window ----------

export function minimizeWindow(): void {
  if (isTauri) void getCurrentWindow().minimize();
}

export function closeWindow(): void {
  if (isTauri) void getCurrentWindow().close();
}

/** Turns whatever a rejected command gave us into a sentence we can show. */
export function errorText(error: unknown): string {
  if (typeof error === 'string') return error;
  if (error instanceof Error) return error.message;
  if (error && typeof error === 'object' && 'message' in error) {
    const message = (error as { message: unknown }).message;
    if (typeof message === 'string') return message;
  }
  return 'Something went wrong.';
}
