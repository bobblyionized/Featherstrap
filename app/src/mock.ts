// In-memory stand-in for the Rust backend, used when the page is opened in a
// plain browser. It answers every command in docs/contract.md so the whole UI
// can be clicked through without Tauri.
//
// Add ?mock=a,b to the URL to preview other situations:
//   battery       the PC is on battery
//   unregistered  roblox.com is not handed to Featherstrap
//   update        a Roblox update is waiting
//   offline       the update check fails
//   fresh         Roblox is not installed yet
//   faillaunch    the launch stops with an error
//   nomods        the mods folder is empty
//   homeerror     Roblox cannot be reached: Home has no game lists, only recent and pinned
//   homefresh     a first-time user: nothing recent, nothing pinned
//   gamefail      a game's details fail to load
//   placefail     starting a game from Home (or joining a friend) is refused
//   signedin      a Roblox account is signed in: friends, favorites, Roblox's own recent list
//   fontfail      a font from the library fails to download
//   updating      the app finds an update and installs it
//   updatefail    the app finds an update and fails to download it

import type {
  Account,
  AppState,
  Config,
  CursorPreset,
  FlagInfo,
  FontEntry,
  Friend,
  Game,
  GameDetail,
  HomeFeed,
  InstallInfo,
  LaunchProgress,
  ModsInfo,
  Preset,
  ProcessInfo,
  Resolution,
  UpdateStatus,
} from './api';

const scenario = new Set(
  (new URLSearchParams(location.search).get('mock') ?? '')
    .split(',')
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean),
);

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

// ---------- the 18 flags Roblox still reads ----------

const allowlist: FlagInfo[] = [
  {
    name: 'DFIntCSGLevelOfDetailSwitchingDistance',
    kind: 'int',
    group: 'Geometry',
    description: 'Distance at which solid-modelled parts drop from full detail to their first simpler version.',
  },
  {
    name: 'DFIntCSGLevelOfDetailSwitchingDistanceL12',
    kind: 'int',
    group: 'Geometry',
    description: 'Distance at which those parts drop from the first simpler version to the second.',
  },
  {
    name: 'DFIntCSGLevelOfDetailSwitchingDistanceL23',
    kind: 'int',
    group: 'Geometry',
    description: 'Distance at which those parts drop from the second simpler version to the third.',
  },
  {
    name: 'DFIntCSGLevelOfDetailSwitchingDistanceL34',
    kind: 'int',
    group: 'Geometry',
    description: 'Distance at which those parts drop to their simplest version.',
  },
  {
    name: 'FFlagHandleAltEnterFullscreenManually',
    kind: 'bool',
    group: 'Rendering',
    description: 'Lets Roblox handle Alt+Enter itself instead of leaving it to Windows.',
  },
  {
    name: 'DFFlagTextureQualityOverrideEnabled',
    kind: 'bool',
    group: 'Rendering',
    description: 'Turns on the texture quality override below.',
  },
  {
    name: 'DFIntTextureQualityOverride',
    kind: 'int',
    group: 'Rendering',
    description: 'Texture quality from 0 (lowest) to 3 (highest), used when the override is on.',
  },
  {
    name: 'FIntDebugForceMSAASamples',
    kind: 'int',
    group: 'Rendering',
    description: 'Number of anti-aliasing samples per pixel. 0 turns anti-aliasing off.',
  },
  {
    name: 'DFFlagDisableDPIScale',
    kind: 'bool',
    group: 'Rendering',
    description: 'Stops Roblox scaling its window to match the Windows display scale.',
  },
  {
    name: 'FFlagDebugGraphicsPreferD3D11',
    kind: 'bool',
    group: 'Rendering',
    description: 'Asks Roblox to draw with Direct3D 11.',
  },
  {
    name: 'FFlagDebugGraphicsPreferVulkan',
    kind: 'bool',
    group: 'Rendering',
    description: 'Asks Roblox to draw with Vulkan.',
  },
  {
    name: 'FFlagDebugGraphicsPreferOpenGL',
    kind: 'bool',
    group: 'Rendering',
    description: 'Asks Roblox to draw with OpenGL.',
  },
  {
    name: 'FFlagDebugSkyGray',
    kind: 'bool',
    group: 'Rendering',
    description: 'Replaces the sky with flat gray.',
  },
  {
    name: 'DFFlagDebugPauseVoxelizer',
    kind: 'bool',
    group: 'Rendering',
    description: 'Stops lighting from being recalculated, so it can look out of date.',
  },
  {
    name: 'DFIntDebugFRMQualityLevelOverride',
    kind: 'int',
    group: 'Rendering',
    description: 'Locks the graphics quality level from 1 (lowest) to 21 (highest).',
  },
  {
    name: 'FIntFRMMaxGrassDistance',
    kind: 'int',
    group: 'Rendering',
    description: 'Farthest distance at which terrain grass is drawn.',
  },
  {
    name: 'FIntFRMMinGrassDistance',
    kind: 'int',
    group: 'Rendering',
    description: 'Nearest distance at which terrain grass starts to thin out.',
  },
  {
    name: 'FIntGrassMovementReducedMotionFactor',
    kind: 'int',
    group: 'Interface',
    description: 'How much grass sways, as a percentage. 0 keeps it still.',
  },
];

const allowed = new Set(allowlist.map((f) => f.name));

// ---------- state ----------

const presets: Record<Exclude<Preset, 'custom'>, Pick<Config, 'graphics' | 'session'>> = {
  maximum: {
    graphics: {
      lowTextures: true,
      noMsaa: true,
      hideGrass: true,
      simplifyDistant: true,
      pauseVoxelizer: false,
      renderer: 'auto',
      qualityLevel: 0,
      frameCap: 0,
    },
    session: {
      highPriority: true,
      powerMode: true,
      ecoApps: [],
      pauseApps: [],
      disableFso: false,
      lowerResolution: { width: 1440, height: 900 },
      cleanLogs: true,
      gameMode: true,
    },
  },
  featherweight: {
    graphics: {
      lowTextures: true,
      noMsaa: true,
      hideGrass: true,
      simplifyDistant: true,
      pauseVoxelizer: false,
      renderer: 'auto',
      qualityLevel: 0,
      frameCap: 240,
    },
    session: {
      highPriority: true,
      powerMode: true,
      ecoApps: [],
      pauseApps: [],
      disableFso: false,
      lowerResolution: null,
      cleanLogs: true,
      gameMode: true,
    },
  },
  balanced: {
    graphics: {
      lowTextures: true,
      noMsaa: true,
      hideGrass: false,
      simplifyDistant: false,
      pauseVoxelizer: false,
      renderer: 'auto',
      qualityLevel: 0,
      frameCap: 240,
    },
    session: {
      highPriority: true,
      powerMode: false,
      ecoApps: [],
      pauseApps: [],
      disableFso: false,
      lowerResolution: null,
      cleanLogs: false,
      gameMode: true,
    },
  },
  off: {
    graphics: {
      lowTextures: false,
      noMsaa: false,
      hideGrass: false,
      simplifyDistant: false,
      pauseVoxelizer: false,
      renderer: 'auto',
      qualityLevel: 0,
      frameCap: 240,
    },
    session: {
      highPriority: false,
      powerMode: false,
      ecoApps: [],
      pauseApps: [],
      disableFso: false,
      lowerResolution: null,
      cleanLogs: false,
      gameMode: true,
    },
  },
};

const installedVersion = 'version-824aa25849794d67';

let config: Config = {
  channel: 'production',
  preset: 'featherweight',
  graphics: clone(presets.featherweight.graphics),
  session: { ...clone(presets.featherweight.session), ecoApps: ['chrome.exe', 'Discord.exe', 'Spotify.exe'], pauseApps: [] },
  customFlags: {},
  flagsEnabled: true,
  multiInstance: false,
  overlay: { enabled: false, corner: 'bottom-left' },
  motionBlur: { enabled: false, strength: 0.5 },
  returnHome: true,
  pack: 'classic',
};

const packsData: import('./api').Pack[] = [
  { id: 'potato', name: 'Potato', tier: 0, cost: 'free', description: 'The lightest the game can look. Flat textures, no grass, frozen lighting.' },
  { id: 'low', name: 'Low', tier: 1, cost: 'free', description: 'Small textures, no anti-aliasing, no grass.' },
  { id: 'classic', name: 'Classic', tier: 2, cost: 'free', description: 'Roblox as it comes, with no effects over it.' },
  { id: 'crisp', name: 'Crisp', tier: 3, cost: 'light', description: 'A touch of sharpening and contrast. No real FPS cost.' },
  { id: 'vivid', name: 'Vivid', tier: 4, cost: 'light', description: 'Punchier colour and a little sharpening.' },
  { id: 'cozy', name: 'Cozy', tier: 5, cost: 'light', description: 'A warm, soft, golden-hour look with a gentle vignette.' },
  { id: 'noir', name: 'Noir', tier: 6, cost: 'light', description: 'Cold, near-grey and high-contrast. A moody look.' },
  { id: 'dreamy', name: 'Dreamy', tier: 7, cost: 'medium', description: 'Soft bloom, pastel colour and a light haze.' },
  { id: 'cinematic', name: 'Cinematic', tier: 8, cost: 'medium', description: 'A filmic tone with grain, a strong vignette and a hint of bloom.' },
  { id: 'vibrant', name: 'Vibrant HD', tier: 9, cost: 'heavy', description: 'Rich saturated colour, crisp sharpening and a bright bloom.' },
  { id: 'max', name: 'Max Quality', tier: 10, cost: 'heavy', description: 'The best the game can look: highest detail, strong bloom, a soft haze and full grading.' },
];

let install: InstallInfo = {
  installedVersion: scenario.has('fresh') ? null : installedVersion,
  latestVersion: null,
  upToDate: !scenario.has('fresh'),
  error: null,
};

let protocolRegistered = !scenario.has('unregistered');

let mods: ModsInfo = scenario.has('nomods')
  ? { files: [], font: null, cursor: null }
  : {
      files: [
        { path: 'content\\sounds\\ouch.ogg', sizeKb: 14 },
        { path: 'content\\textures\\ui\\TopBar\\coloredlogo.png', sizeKb: 6 },
        { path: 'content\\sounds\\action_jump.mp3', sizeKb: 9 },
      ],
      font: null,
      cursor: null,
    };

const cursorPaths = [
  'content\\textures\\Cursors\\KeyboardMouse\\ArrowCursor.png',
  'content\\textures\\Cursors\\KeyboardMouse\\ArrowFarCursor.png',
];
const isCursorPath = (path: string) => cursorPaths.some((known) => known.toLowerCase() === path.toLowerCase());

function effectiveFlags(c: Config): Record<string, string> {
  const flags: Record<string, string> = {};
  const g = c.graphics;
  if (g.lowTextures) {
    flags['DFFlagTextureQualityOverrideEnabled'] = 'True';
    flags['DFIntTextureQualityOverride'] = '0';
  }
  if (g.noMsaa) flags['FIntDebugForceMSAASamples'] = '0';
  if (g.hideGrass) {
    flags['FIntFRMMinGrassDistance'] = '0';
    flags['FIntFRMMaxGrassDistance'] = '0';
    flags['FIntGrassMovementReducedMotionFactor'] = '0';
  }
  if (g.simplifyDistant) {
    flags['DFIntCSGLevelOfDetailSwitchingDistance'] = '0';
    flags['DFIntCSGLevelOfDetailSwitchingDistanceL12'] = '0';
    flags['DFIntCSGLevelOfDetailSwitchingDistanceL23'] = '0';
    flags['DFIntCSGLevelOfDetailSwitchingDistanceL34'] = '0';
  }
  if (g.pauseVoxelizer) flags['DFFlagDebugPauseVoxelizer'] = 'True';
  if (g.renderer === 'd3d11') flags['FFlagDebugGraphicsPreferD3D11'] = 'True';
  if (g.renderer === 'vulkan') flags['FFlagDebugGraphicsPreferVulkan'] = 'True';
  if (g.renderer === 'opengl') flags['FFlagDebugGraphicsPreferOpenGL'] = 'True';
  if (g.qualityLevel > 0) flags['DFIntDebugFRMQualityLevelOverride'] = String(g.qualityLevel);
  if (!c.flagsEnabled) return {};
  // Custom flags are written exactly as typed, allowlisted or not.
  for (const [name, value] of Object.entries(c.customFlags)) flags[name] = value;
  return flags;
}

const launchedWith: string[] = [];

function parseFlags(text: string): { flags: Record<string, string>; skipped: string[] } {
  if (text.trim() === '') throw new Error('There is nothing to import yet. Paste a flag list or choose a file.');
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new Error("That isn't valid JSON.");
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    throw new Error('A flag list is one JSON object, like {"FFlagExample": "True"}.');
  }
  const flags: Record<string, string> = {};
  const skipped: string[] = [];
  for (const [name, value] of Object.entries(parsed as Record<string, unknown>)) {
    if (!/^[A-Za-z0-9_]+$/.test(name)) skipped.push(`${name}: not a flag name`);
    else if (typeof value === 'boolean') flags[name] = value ? 'True' : 'False';
    else if (typeof value === 'number' || typeof value === 'string') flags[name] = String(value).trim();
    else skipped.push(`${name}: the value is not text, a number or true/false`);
  }
  return { flags, skipped };
}

function snapshot(): AppState {
  return clone({
    config,
    install,
    pc: {
      cpu: '11th Gen Intel(R) Core(TM) i5-1145G7 @ 2.60GHz',
      gpu: 'Intel(R) Iris(R) Xe Graphics',
      ramGb: 7.8,
      onBattery: scenario.has('battery'),
      screen: { width: 2256, height: 1504, refresh: 60 },
    },
    allowlist,
    effectiveFlags: effectiveFlags(config),
    ignoredFlags: Object.keys(config.customFlags).filter((name) => !allowed.has(name)),
    // Pretend the last launch included every flag saved before this page load.
    flagReport: {
      written: launchedWith,
      denied: launchedWith.filter((name) => !allowed.has(name)),
      checked: launchedWith.length > 0,
    },
    protocolRegistered,
    appVersion: '0.1.0',
  });
}

const processes: ProcessInfo[] = [
  { name: 'chrome.exe', memoryMb: 1384, count: 17 },
  { name: 'Discord.exe', memoryMb: 412, count: 6 },
  { name: 'msedgewebview2.exe', memoryMb: 356, count: 8 },
  { name: 'Code.exe', memoryMb: 298, count: 9 },
  { name: 'Spotify.exe', memoryMb: 241, count: 5 },
  { name: 'explorer.exe', memoryMb: 148, count: 1 },
  { name: 'OneDrive.exe', memoryMb: 96, count: 1 },
  { name: 'steamwebhelper.exe', memoryMb: 88, count: 4 },
  { name: 'PhoneExperienceHost.exe', memoryMb: 64, count: 1 },
  { name: 'Widgets.exe', memoryMb: 41, count: 1 },
];

const displayModes: Resolution[] = [
  { width: 2256, height: 1504 },
  { width: 1920, height: 1280 },
  { width: 1920, height: 1200 },
  { width: 1920, height: 1080 },
  { width: 1680, height: 1050 },
  { width: 1600, height: 900 },
  { width: 1504, height: 1003 },
  { width: 1440, height: 900 },
  { width: 1366, height: 768 },
  { width: 1280, height: 800 },
  { width: 1280, height: 720 },
  { width: 1128, height: 752 },
  { width: 1024, height: 768 },
];

// ---------- launch-progress ----------

const listeners = new Set<(p: LaunchProgress) => void>();
let launching = false;

function emit(progress: LaunchProgress): void {
  for (const listener of listeners) listener(progress);
}

/** A pretend launch that takes about four seconds. */
async function fakeLaunch(): Promise<void> {
  if (launching) return;
  launching = true;
  try {
    emit({ stage: 'checking', message: 'Checking for a Roblox update.', fraction: null });
    await wait(600);
    for (let i = 0; i <= 8; i++) {
      emit({ stage: 'downloading', message: 'Downloading the Roblox update.', fraction: i / 8 });
      await wait(170);
    }
    if (scenario.has('faillaunch')) {
      emit({
        stage: 'error',
        message: "The download stopped partway. Check your connection, then try again.",
        fraction: null,
      });
      return;
    }
    for (let i = 0; i <= 4; i++) {
      emit({ stage: 'installing', message: 'Unpacking Roblox.', fraction: i / 4 });
      await wait(150);
    }
    emit({ stage: 'applying', message: 'Writing your settings.', fraction: null });
    await wait(500);
    emit({ stage: 'starting', message: 'Starting Roblox.', fraction: null });
    await wait(600);
    install = { installedVersion, latestVersion: installedVersion, upToDate: true, error: null };
    emit({ stage: 'done', message: 'Roblox is running. This window will close.', fraction: null });
  } finally {
    launching = false;
  }
}

export function onLaunchProgress(handler: (p: LaunchProgress) => void): () => void {
  listeners.add(handler);
  return () => listeners.delete(handler);
}

// The launch window never calls `launch`: the backend starts by itself there.
if (location.hash === '#launch') void wait(500).then(fakeLaunch);

// ---------- Home (the custom front page) ----------

// Pictures are drawn here as flat tiles, so the mock never touches the network.
const tilePalette: [string, string][] = [
  ['#27457a', '#9cc0ff'],
  ['#5b2f6b', '#e3a6f2'],
  ['#1f5c4a', '#8fe0bd'],
  ['#7a4a1f', '#ffc98a'],
  ['#6b2f3a', '#ff9fae'],
  ['#2f5f6b', '#9fe3f2'],
  ['#44447a', '#bcbcff'],
  ['#5c5a1f', '#e6e08a'],
];

const tileShapes: ((ink: string) => string)[] = [
  (ink) => `<circle cx="75" cy="75" r="34" fill="${ink}"/>`,
  (ink) => `<path d="M75 36 L116 110 H34 Z" fill="${ink}"/>`,
  (ink) => `<rect x="40" y="78" width="70" height="34" fill="${ink}"/><rect x="56" y="42" width="38" height="36" fill="${ink}"/>`,
  (ink) => `<path d="M75 30 L120 75 L75 120 L30 75 Z" fill="${ink}"/>`,
  (ink) => `<rect x="30" y="42" width="90" height="16" fill="${ink}"/><rect x="30" y="67" width="90" height="16" fill="${ink}"/><rect x="30" y="92" width="90" height="16" fill="${ink}"/>`,
  (ink) => `<circle cx="75" cy="75" r="32" fill="none" stroke="${ink}" stroke-width="16"/>`,
  (ink) => `<rect x="36" y="36" width="34" height="34" fill="${ink}"/><rect x="80" y="36" width="34" height="34" fill="${ink}"/><rect x="36" y="80" width="34" height="34" fill="${ink}"/><rect x="80" y="80" width="34" height="34" fill="${ink}"/>`,
  (ink) => `<path d="M24 112 A51 51 0 0 1 126 112 Z" fill="${ink}"/>`,
];

const dataSvg = (width: number, height: number, body: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}">${body}</svg>`,
  )}`;

/** Spreads neighbouring games across the colours and shapes. */
function tileLook(index: number): { paper: string; ink: string; shape: (ink: string) => string } {
  const mixed = Math.imul(index + 11, 2654435761) >>> 0;
  const [paper, ink] = tilePalette[(mixed >>> 4) % tilePalette.length] as [string, string];
  const shape = tileShapes[(mixed >>> 12) % tileShapes.length] as (ink: string) => string;
  return { paper, ink, shape };
}

function tilePicture(index: number): string {
  const { paper, ink, shape } = tileLook(index);
  return dataSvg(150, 150, `<rect width="150" height="150" fill="${paper}"/>${shape(ink)}`);
}

function widePicture(index: number): string {
  const { paper, ink, shape } = tileLook(index);
  return dataSvg(
    320,
    180,
    `<rect width="320" height="180" fill="${paper}"/><rect y="138" width="320" height="42" fill="${ink}" opacity=".35"/>` +
      `<g transform="translate(85 8)">${shape(ink)}</g>`,
  );
}

// name, players online, like share
const catalog: [string, number, number | null][] = [
  ['Harbor Town Roleplay', 412300, 88],
  ['Tower of Nope', 187900, 74],
  ['Pet Hatchery Tycoon', 96400, 91],
  ['Sword Clash Arena', 64250, 83],
  ['Obby But You Are a Shopping Cart', 49113, 78],
  ['Midnight Delivery', 38700, 86],
  ['Build a Raft and Survive the Flood With Friends', 31050, 81],
  ['Blade Rush', 27640, 69],
  ['Mega Mansion Tycoon', 22480, 72],
  ['Cloudline Parkour', 18930, 90],
  ['Dig to the Other Side of the World', 15200, 77],
  ['Frostbite Hockey League', 12870, 84],
  ['Noodle Shop Simulator', 9940, 88],
  ['Find the Hidden Marker Pens', 8310, 93],
  ['Kart Chaos', 7125, 65],
  ['Whispering Halls [Horror]', 6480, 79],
  ['Super Striker Football', 5902, 82],
  ['Lumber Valley', 4770, 87],
  ['Dragon Rider Academy', 3950, 75],
  ['Escape the Bakery Obby', 3204, 58],
  ['Bee Garden Simulator', 2876, 94],
  ['Rails Across the Desert', 2410, 89],
  ['Fashion Runway Showdown', 1985, 71],
  ['Tiny Tanks', 1640, 80],
  ['Zombie Shift: Night at the Warehouse', 1312, 76],
  ['Skyblock Islands', 1087, 85],
  ['Anime Brawl Legends', 999, 62],
  ['Fishing Cove', 870, 92],
  ['Speed Run 5', 744, 68],
  ['Hide and Seek Extreme Mansion', 612, 79],
  ['Rocket Lab Tycoon', 505, 73],
  ['Ninja Training Simulator', 431, 66],
  ['Camping Trip: The Lost Trail', 356, 81],
  ['Pizza Rush Delivery Roleplay', 288, 77],
  ['Marble Run Mania', 214, 90],
  ['Castle Siege Defenders', 163, 70],
  ['Deep Sea Submarine Expedition', 127, 84],
  ['Trampoline Park', 96, null],
  ['Classic Sandbox Baseplate', 61, 55],
  ['Line Rider Remake', 38, null],
  ['A Very Long Hallway', 24, 49],
  ['Quiet Library Hangout', 12, 97],
  ['Colour Clash', 900000, 87],
  ['Volcano Island Survival', 254600, 80],
  ['Train to School Simulator', 71800, 67],
];

const universeOf = (index: number) => 4000000007 + index * 7919;
const placeOf = (index: number) => 100000037 + index * 104729;
const indexOfUniverse = (universeId: number) => {
  const index = (universeId - 4000000007) / 7919;
  return Number.isInteger(index) && index >= 0 && index < catalog.length ? index : -1;
};

function iconOf(index: number): string | null {
  if (index % 11 === 5) return null; // Roblox has no picture for it yet
  if (index === 8) return 'data:image/png;base64,AAAA'; // a picture that fails to load
  return tilePicture(index);
}

type Remembered = Pick<Game, 'universeId' | 'placeId' | 'name' | 'icon'>;

const remember = (index: number): Remembered => ({
  universeId: universeOf(index),
  placeId: placeOf(index),
  name: (catalog[index] as [string, number, number | null])[0],
  icon: iconOf(index),
});

const firstTime = scenario.has('homefresh');
let homeRecent: Remembered[] = firstTime ? [] : [4, 5, 0].map(remember);
let homePinned: Remembered[] = firstTime ? [] : [2, 43].map(remember);
let feedLoads = 0;

/** Player counts drift a little each time the feed is fetched again. */
function playingNow(index: number): number {
  const base = (catalog[index] as [string, number, number | null])[1];
  if (feedLoads <= 1) return base;
  const drift = (((index * 13 + feedLoads * 7) % 9) - 4) / 100;
  return Math.max(1, Math.round(base * (1 + drift)));
}

function toGame(entry: Remembered): Game {
  const index = indexOfUniverse(entry.universeId);
  const known = index >= 0 ? (catalog[index] as [string, number, number | null]) : null;
  return {
    ...entry,
    playing: known ? playingNow(index) : null,
    likePercent: known ? known[2] : null,
    pinned: homePinned.some((game) => game.universeId === entry.universeId),
  };
}

const gameAt = (index: number) => toGame(remember(index));

/** `count` different games, walking the catalog in steps. */
function pick(start: number, step: number, count: number): Game[] {
  const games: Game[] = [];
  for (let i = 0; i < count; i++) games.push(gameAt((start + i * step) % catalog.length));
  return games;
}

function homeFeed(): HomeFeed {
  const recent = homeRecent.map(toGame);
  const pinned = homePinned.map(toGame);
  if (scenario.has('homeerror')) {
    return {
      recent,
      pinned,
      sorts: [],
      error: "Couldn't reach Roblox. Check your internet connection.",
      account: signedIn ? mockAccount : null,
      friends: [],
      favorites: [],
      recentSource: 'local',
    };
  }
  const busiest = catalog
    .map((_, index) => index)
    .sort((a, b) => playingNow(b) - playingNow(a))
    .slice(0, 16)
    .map(gameAt);
  return {
    // Signed in, the list is Roblox's own recently played games.
    recent: signedIn ? accountRecent.map(toGame) : recent,
    pinned,
    account: signedIn ? mockAccount : null,
    friends: signedIn ? mockFriends : [],
    favorites: signedIn ? mockFavorites.map(gameAt) : [],
    recentSource: signedIn ? 'account' : 'local',
    sorts: [
      { id: 'top-trending', title: 'Top Trending', games: pick(4, 7, 16) },
      { id: 'top-playing-now', title: 'Top Playing Now', games: busiest },
      { id: 'up-and-coming', title: 'Up-and-Coming', games: pick(20, 2, 14) },
      { id: 'top-revisited', title: 'Top Revisited', games: pick(3, 4, 18) },
      { id: 'fun-with-friends', title: 'Fun with Friends', games: pick(10, 8, 15) },
    ],
    error: null,
  };
}

const creators = [
  'Harbor Works',
  'Nope Studios',
  'Paperclip Games',
  'Studio Marigold',
  'two_left_feet',
  'Brickwright Collective',
  'Lanternfish Interactive',
  'North Pier',
];
const genres = ['Roleplay', 'Obby', 'Tycoon', 'Fighting', 'Simulator', 'Adventure', 'Sports', null, 'Horror'];
const serverSizes = [6, 10, 12, 16, 20, 30, 50, 100];
const daysSinceUpdate = [0, 1, 3, 5, 9, 16, 30, 75, 200, 420];

function describe(name: string, index: number): string {
  if (index % 13 === 7) return '';
  const short = `Welcome to ${name}!\n\nPlay with friends, earn coins and unlock new areas. Updates every Friday.`;
  if (index % 3 === 1) return short;
  return [
    `Welcome to ${name}!`,
    '',
    'Explore the map with your friends, finish jobs to earn coins, and spend them on new gear, vehicles and places to live. Everything you unlock is saved, so you can carry on where you left off.',
    '',
    "What's new this week:",
    '- A new area on the north side of the map',
    '- 12 new items in the shop',
    '- Faster loading on low-end devices',
    '- Fixed doors that would not open in private servers',
    '',
    'Controls:',
    'Shift to sprint, E to interact, M to open the map.',
    '',
    'Tips for new players:',
    'Join a team at the town hall before you start, and keep an eye on the board next to it for daily jobs. They pay more than anything else early on.',
    '',
    'Like the game and add it to your favorites to hear about updates. Thank you for playing!',
  ].join('\n');
}

function gameDetail(universeId: number): GameDetail {
  const index = indexOfUniverse(universeId);
  if (index < 0) throw new Error("Roblox doesn't have a game with that ID.");
  const game = gameAt(index);
  const visits = (game.playing ?? 0) * (1500 + ((index * 37) % 900));
  const days = daysSinceUpdate[index % daysSinceUpdate.length] as number;
  return {
    ...game,
    description: describe(game.name, index),
    creator: creators[index % creators.length] as string,
    visits,
    favorites: Math.round(visits / 85),
    maxPlayers: serverSizes[index % serverSizes.length] as number,
    genre: genres[index % genres.length] ?? null,
    wide: index % 6 === 4 ? null : widePicture(index),
    updated: new Date(Date.now() - days * 86400000 - 3600000).toISOString(),
  };
}

// ---------- Roblox account on Home ----------

let signedIn = scenario.has('signedin');

const accountListeners = new Set<() => void>();

export function onAccountChanged(handler: () => void): () => void {
  accountListeners.add(handler);
  return () => accountListeners.delete(handler);
}

function accountChanged(): void {
  for (const listener of accountListeners) listener();
}

/** A flat head-and-shoulders picture, so mock people need no network either. */
function avatarPicture(index: number): string {
  const [paper, ink] = tilePalette[(index * 3 + 1) % tilePalette.length] as [string, string];
  return dataSvg(
    150,
    150,
    `<rect width="150" height="150" fill="${paper}"/><circle cx="75" cy="60" r="27" fill="${ink}"/>` +
      `<path d="M26 150 C26 108 124 108 124 150 Z" fill="${ink}"/>`,
  );
}

const mockAccount: Account = {
  userId: 2845117730,
  name: 'pebble_and_moss',
  displayName: 'Pebble',
  avatar: avatarPicture(0),
};

const gameName = (index: number) => (catalog[index] as [string, number, number | null])[0];

// In a game first, then online, then offline, the way the backend sends them.
const mockFriends: Friend[] = [
  {
    userId: 901,
    name: 'mira_builds',
    displayName: 'Mira',
    avatar: avatarPicture(1),
    status: 'in-game',
    location: gameName(0),
    placeId: placeOf(0),
    serverId: 'a3f1c2d4-5b6e-4f70-8a91-0c2d3e4f5a6b',
  },
  {
    userId: 902,
    name: 'TheRealOtter',
    displayName: 'TheRealOtter',
    avatar: avatarPicture(2),
    status: 'in-game',
    location: gameName(6),
    placeId: placeOf(6),
    serverId: '7d9e0f1a-2b3c-4d5e-9f60-718293a4b5c6',
  },
  {
    // Roblox says which game, but not which server: Join goes to the game.
    userId: 903,
    name: 'juniper_fox22',
    displayName: 'Juniper',
    avatar: avatarPicture(3),
    status: 'in-game',
    location: gameName(12),
    placeId: placeOf(12),
    serverId: null,
  },
  {
    // In a game that cannot be joined.
    userId: 904,
    name: 'quietcomet',
    displayName: 'Comet',
    avatar: null,
    status: 'in-game',
    location: null,
    placeId: null,
    serverId: null,
  },
  {
    userId: 905,
    name: 'brickwright_sam',
    displayName: 'Sam the Brickwright of the North Pier',
    avatar: avatarPicture(5),
    status: 'in-studio',
    location: 'Lumber Valley',
    placeId: null,
    serverId: null,
  },
  {
    userId: 906,
    name: 'noor_plays',
    displayName: 'Noor',
    avatar: avatarPicture(6),
    status: 'online',
    location: null,
    placeId: null,
    serverId: null,
  },
  {
    userId: 907,
    name: 'kestrel09',
    displayName: 'kestrel09',
    avatar: avatarPicture(7),
    status: 'online',
    location: 'Website',
    placeId: null,
    serverId: null,
  },
  {
    userId: 908,
    name: 'old_lantern',
    displayName: 'Lantern',
    avatar: avatarPicture(8),
    status: 'offline',
    location: null,
    placeId: null,
    serverId: null,
  },
  {
    userId: 909,
    name: 'tamsin_w',
    displayName: 'Tamsin',
    avatar: avatarPicture(9),
    status: 'offline',
    location: null,
    placeId: null,
    serverId: null,
  },
];

const mockFavorites = [9, 13, 20, 27, 34, 2];
let accountRecent = [0, 44, 12, 6, 21, 3, 17].map(remember);

// ---------- font library ----------

const fontFirsts = [
  'Alder', 'Atlas', 'Basalt', 'Birch', 'Cinder', 'Cobalt', 'Delta', 'Dune', 'Ember', 'Fable',
  'Fjord', 'Garnet', 'Harbor', 'Indigo', 'Juniper', 'Kestrel', 'Lumen', 'Marlow', 'Nimbus', 'Orchard',
  'Pallet', 'Quill', 'Rowan', 'Sable', 'Tundra', 'Umber', 'Vesper', 'Wren', 'Yarrow', 'Zephyr',
];

const fontKinds: [string, string][] = [
  ['Sans', 'sans-serif'],
  ['Grotesk', 'sans-serif'],
  ['Gothic', 'sans-serif'],
  ['Neue', 'sans-serif'],
  ['Rounded', 'sans-serif'],
  ['Serif', 'serif'],
  ['Slab', 'serif'],
  ['Text', 'serif'],
  ['Antiqua', 'serif'],
  ['Display', 'display'],
  ['Poster', 'display'],
  ['Stencil', 'display'],
  ['Script', 'handwriting'],
  ['Hand', 'handwriting'],
  ['Brush', 'handwriting'],
  ['Mono', 'monospace'],
  ['Code', 'monospace'],
];

const fontId = (family: string) => family.toLowerCase().replace(/[^a-z0-9]+/g, '-');

/** A few hundred made-up families across the categories, sorted by name. */
function buildFonts(): FontEntry[] {
  const fonts: FontEntry[] = [
    { id: 'figtree', family: 'Figtree', category: 'sans-serif' },
    { id: 'bricolage-grotesque', family: 'Bricolage Grotesque', category: 'sans-serif' },
    { id: 'alder-symbols', family: 'Alder Symbols', category: 'icons' },
    { id: 'wren-dingbats-2', family: 'Wren Dingbats 2', category: 'other' },
  ];
  fontFirsts.forEach((first, i) => {
    fontKinds.forEach(([kind, category], j) => {
      if ((i * 5 + j * 3) % 4 === 0) return; // leave gaps, as a real catalogue has
      const family = `${first} ${kind}`;
      fonts.push({ id: fontId(family), family, category });
    });
  });
  return fonts.sort((a, b) => a.family.localeCompare(b.family));
}

const mockFonts = buildFonts();

// ---------- cursor presets ----------

const cursorPicture = (body: string) => dataSvg(64, 64, body);
const arrowPath = 'M14 8 V50 L25 40 L32 57 L40 54 L33 37 H48 Z';

const mockCursors: CursorPreset[] = [
  {
    id: 'dot',
    name: 'Dot',
    description: 'A small white dot with a dark edge.',
    preview: cursorPicture('<circle cx="32" cy="32" r="7" fill="#fff" stroke="#111" stroke-width="3"/>'),
  },
  {
    id: 'ring',
    name: 'Ring',
    description: 'An open ring, so you can see what is under it.',
    preview: cursorPicture(
      '<circle cx="32" cy="32" r="13" fill="none" stroke="#111" stroke-width="7"/>' +
        '<circle cx="32" cy="32" r="13" fill="none" stroke="#fff" stroke-width="3"/>',
    ),
  },
  {
    id: 'crosshair',
    name: 'Crosshair',
    description: 'Four short lines around a clear centre.',
    preview: cursorPicture(
      '<path d="M32 8 V24 M32 40 V56 M8 32 H24 M40 32 H56" stroke="#111" stroke-width="8" stroke-linecap="round"/>' +
        '<path d="M32 8 V24 M32 40 V56 M8 32 H24 M40 32 H56" stroke="#fff" stroke-width="4" stroke-linecap="round"/>',
    ),
  },
  {
    id: 'small-arrow',
    name: 'Small arrow',
    description: 'The usual arrow at two thirds of the size.',
    preview: cursorPicture(
      `<g transform="translate(10 10) scale(.66)"><path d="${arrowPath}" fill="#fff" stroke="#111" stroke-width="4" stroke-linejoin="round"/></g>`,
    ),
  },
  {
    id: 'dark-arrow',
    name: 'Dark arrow',
    description: 'A black arrow with a white edge, for bright games.',
    preview: cursorPicture(
      `<path d="${arrowPath}" fill="#111" stroke="#fff" stroke-width="3" stroke-linejoin="round"/>`,
    ),
  },
  {
    id: 'bright-dot',
    name: 'Bright dot',
    description: 'A larger yellow dot that is hard to lose.',
    preview: cursorPicture('<circle cx="32" cy="32" r="11" fill="#ffd84a" stroke="#111" stroke-width="3"/>'),
  },
];

// ---------- update-status ----------

const updateListeners = new Set<(status: UpdateStatus) => void>();
let updateStory = false;

function tellUpdate(status: UpdateStatus): void {
  for (const listener of updateListeners) listener(status);
}

/** Plays through what the backend's updater reports, for ?mock=updating and ?mock=updatefail. */
async function playUpdate(): Promise<void> {
  const version = '0.2.14';
  await wait(700);
  tellUpdate({ state: 'checking', version: null, message: null });
  await wait(900);
  if (!scenario.has('updating') && !scenario.has('updatefail')) {
    tellUpdate({ state: 'none', version: null, message: null });
    return;
  }
  for (const percent of [5, 30, 55, 80]) {
    tellUpdate({ state: 'downloading', version, message: `Downloading, ${percent}% done.` });
    await wait(550);
  }
  if (scenario.has('updatefail')) {
    tellUpdate({
      state: 'error',
      version,
      message: "Featherstrap couldn't download its update. It will try again next time.",
    });
    return;
  }
  tellUpdate({ state: 'installing', version, message: 'Installing. Featherstrap will restart in a moment.' });
  await wait(2600);
  tellUpdate({ state: 'none', version: null, message: null }); // the real app would have restarted by now
}

export function onUpdateStatus(handler: (status: UpdateStatus) => void): () => void {
  updateListeners.add(handler);
  if (!updateStory) {
    updateStory = true;
    void playUpdate();
  }
  return () => updateListeners.delete(handler);
}

// ---------- file picking ----------

export async function pickSaveFile(defaultName: string): Promise<string | null> {
  return `C:\\Users\\you\\Documents\\${defaultName}`;
}

export async function pickFile(extensions: string[]): Promise<string | null> {
  const ext = extensions[0] ?? 'bin';
  const names: Record<string, string> = {
    ogg: 'classic-oof.ogg',
    png: 'small-arrow.png',
    ttf: 'Atkinson-Hyperlegible.ttf',
    otf: 'Atkinson-Hyperlegible.otf',
  };
  return `C:\\Users\\you\\Downloads\\${names[ext] ?? `file.${ext}`}`;
}

// ---------- commands ----------

type Args = Record<string, unknown> | undefined;

function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

export async function invoke(command: string, args?: Args): Promise<unknown> {
  await wait(40);
  switch (command) {
    case 'get_state':
      return snapshot();

    case 'save_config': {
      config = clone((args as { config: Config }).config);
      return snapshot();
    }

    case 'apply_preset': {
      const preset = (args as { preset: Preset }).preset;
      if (preset !== 'custom') {
        const keepApps = preset === 'off' ? [] : config.session.ecoApps;
        const keepPaused = preset === 'off' ? [] : config.session.pauseApps;
        config = {
          ...config,
          preset,
          graphics: clone(presets[preset].graphics),
          session: { ...clone(presets[preset].session), ecoApps: keepApps, pauseApps: keepPaused },
        };
        if (preset === 'maximum') {
          config = { ...config, pack: 'potato', motionBlur: { ...config.motionBlur, enabled: false }, overlay: { ...config.overlay, enabled: false } };
        }
      }
      return snapshot();
    }

    case 'packs_list':
      return clone(packsData);

    case 'check_update': {
      await wait(1100);
      if (scenario.has('offline')) {
        install = { ...install, latestVersion: null, error: 'No internet connection.' };
      } else if (scenario.has('update') || scenario.has('fresh')) {
        install = { ...install, latestVersion: 'version-9c1e55d0b7f24a31', upToDate: false, error: null };
      } else {
        install = { ...install, latestVersion: install.installedVersion, upToDate: true, error: null };
      }
      return clone(install);
    }

    case 'launch':
      void fakeLaunch();
      return undefined;

    case 'list_processes':
      return clone(processes);

    case 'list_display_modes':
      return clone(displayModes);

    case 'mods_list':
      return clone(mods);

    case 'mods_import': {
      const { sourcePath, targetRelPath } = args as { sourcePath: string; targetRelPath: string };
      const sizeKb = sourcePath.endsWith('.png') ? 3 : 18;
      mods = {
        ...mods,
        files: [...mods.files.filter((f) => f.path !== targetRelPath), { path: targetRelPath, sizeKb }],
        cursor: isCursorPath(targetRelPath) ? 'custom' : mods.cursor,
      };
      return clone(mods);
    }

    case 'mods_remove': {
      const { relPath } = args as { relPath: string };
      mods = { ...mods, files: mods.files.filter((f) => f.path !== relPath) };
      if (!mods.files.some((f) => isCursorPath(f.path))) mods = { ...mods, cursor: null };
      return clone(mods);
    }

    case 'mods_set_font': {
      const { sourcePath } = args as { sourcePath: string | null };
      mods = { ...mods, font: sourcePath === null ? null : fileName(sourcePath) };
      return clone(mods);
    }

    case 'set_protocol': {
      protocolRegistered = (args as { enabled: boolean }).enabled;
      return snapshot();
    }

    case 'flags_parse':
      return parseFlags((args as { text: string }).text);

    case 'flags_read_file':
      await wait(200);
      return parseFlags('{"DFIntTaskSchedulerTargetFps": 9999, "FFlagDebugSkyGray": true, "FIntRenderShadowIntensity": "0"}');

    case 'flags_export_text':
      return JSON.stringify(
        (args as { includePresets: boolean }).includePresets ? effectiveFlags(config) : config.customFlags,
        null,
        2,
      );

    case 'flags_export_file':
      console.info(`[mock] flags_export_file: ${(args as { path: string }).path}`);
      return undefined;

    case 'clean_cache':
      await wait(500);
      return { freedMb: 42 };

    case 'open_folder':
      console.info(`[mock] open_folder: ${(args as { which: string }).which}`);
      return undefined;

    case 'home_feed': {
      const { refresh } = args as { refresh: boolean };
      // The first fetch and a forced one go to "Roblox"; the rest come from the cache.
      if (refresh || feedLoads === 0) {
        await wait(700);
        feedLoads += 1;
      }
      return clone(homeFeed());
    }

    case 'home_search': {
      const words = (args as { query: string }).query.trim().toLowerCase();
      if (words === '') return [];
      await wait(320);
      return catalog
        .map((entry, index) => ({ name: entry[0].toLowerCase(), index }))
        .filter((entry) => entry.name.includes(words))
        .slice(0, 30)
        .map((entry) => gameAt(entry.index));
    }

    case 'home_game': {
      await wait(380);
      if (scenario.has('gamefail')) throw new Error("Roblox didn't answer in time.");
      return gameDetail((args as { universeId: number }).universeId);
    }

    case 'home_pin': {
      const { game, pinned } = args as { game: Remembered; pinned: boolean };
      homePinned = homePinned.filter((entry) => entry.universeId !== game.universeId);
      if (pinned) {
        homePinned.push({ universeId: game.universeId, placeId: game.placeId, name: game.name, icon: game.icon });
      }
      return clone(homePinned.map(toGame));
    }

    case 'home_forget': {
      const { universeId } = args as { universeId: number };
      homeRecent = homeRecent.filter((entry) => entry.universeId !== universeId);
      return clone(homeRecent.map(toGame));
    }

    case 'launch_place': {
      const { placeId } = args as { placeId: number };
      if (scenario.has('placefail')) throw new Error("This game can't be joined right now.");
      const index = (placeId - 100000037) / 104729;
      const played =
        Number.isInteger(index) && index >= 0 && index < catalog.length
          ? remember(index)
          : [...homeRecent, ...homePinned].find((entry) => entry.placeId === placeId);
      if (played) {
        homeRecent = [played, ...homeRecent.filter((entry) => entry.universeId !== played.universeId)];
        accountRecent = [played, ...accountRecent.filter((entry) => entry.universeId !== played.universeId)];
      }
      void fakeLaunch();
      return undefined;
    }

    case 'account_sign_in':
      // Stands in for Roblox's own sign-in window, which the mock cannot open.
      void wait(1200).then(() => {
        signedIn = true;
        accountChanged();
      });
      return undefined;

    case 'account_sign_out':
      signedIn = false;
      void wait(60).then(accountChanged);
      return undefined;

    case 'join_friend': {
      const { placeId, serverId } = args as { placeId: number; serverId: string | null };
      if (scenario.has('placefail')) throw new Error("This game can't be joined right now.");
      console.info(`[mock] join_friend: place ${placeId}, server ${serverId ?? 'any'}`);
      void fakeLaunch();
      return undefined;
    }

    case 'fonts_list':
      await wait(350);
      return clone(mockFonts);

    case 'fonts_use': {
      const { id } = args as { id: string };
      await wait(800);
      if (scenario.has('fontfail')) throw new Error("The download stopped partway. Check your connection.");
      const picked = mockFonts.find((entry) => entry.id === id);
      if (!picked) throw new Error("That font isn't in the library.");
      mods = { ...mods, font: picked.family };
      return clone(mods);
    }

    case 'cursors_list':
      return clone(mockCursors);

    case 'cursors_use': {
      const { id } = args as { id: string | null };
      await wait(150);
      const others = mods.files.filter((f) => !isCursorPath(f.path));
      mods = {
        ...mods,
        files: id === null ? others : [...others, ...cursorPaths.map((path) => ({ path, sizeKb: 2 }))],
        cursor: id,
      };
      return clone(mods);
    }

    default:
      throw new Error(`Unknown command: ${command}`);
  }
}
