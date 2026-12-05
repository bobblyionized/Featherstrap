# Featherstrap frontend ↔ backend contract

The frontend (`app/src`, plain TypeScript + Vite) talks to the Rust backend (`app/src-tauri`)
only through the Tauri commands and events below. All JSON is camelCase.

## Types

```ts
type Preset = "maximum" | "featherweight" | "balanced" | "off" | "custom";
type Renderer = "auto" | "d3d11" | "vulkan" | "opengl";
type Corner = "top-left" | "top-right" | "bottom-left" | "bottom-right";

interface Config {
  channel: string;                 // "production" unless the user changes it
  preset: Preset;                  // becomes "custom" as soon as the user edits a toggle by hand
  graphics: {
    lowTextures: boolean;          // lowest texture quality
    noMsaa: boolean;               // anti-aliasing off
    hideGrass: boolean;
    simplifyDistant: boolean;      // CSG level-of-detail distances to 0
    pauseVoxelizer: boolean;       // stops lighting voxel updates (lighting can look stale)
    renderer: Renderer;
    qualityLevel: number;          // 0 = choose in game; otherwise 1..21 locks Roblox's quality level
    frameCap: 0 | 60 | 120 | 144 | 240; // 0 = no limit (written to Roblox as 9999)
  };
  session: {                       // all of these are undone when Roblox closes
    highPriority: boolean;
    powerMode: boolean;            // Windows "Best performance" power mode
    ecoApps: string[];             // process names, e.g. "chrome.exe", put in efficiency mode
    pauseApps: string[];           // process names frozen (suspended) while Roblox runs; resumed on exit
    disableFso: boolean;           // fullscreen optimizations off for Roblox
    lowerResolution: { width: number; height: number } | null; // screen resolution while playing
    cleanLogs: boolean;            // delete old Roblox logs before launch
    gameMode: boolean;             // Windows Game Mode on for the session
  };
  customFlags: Record<string, string>; // extra flags typed in the Flags page (only allowlisted ones are written)
  flagsEnabled: boolean;         // false = write no flag file at all (the user's list is kept)
  multiInstance: boolean;
  overlay: { enabled: boolean; corner: Corner };
  motionBlur: { enabled: boolean; strength: number }; // strength 0.1 .. 0.9
}

interface InstallInfo {
  installedVersion: string | null; // e.g. "version-824aa25849794d67"
  latestVersion: string | null;    // null until check_update has run
  upToDate: boolean;
  error: string | null;            // set when the version check failed (offline, etc.)
}

interface PcInfo {
  cpu: string;                     // "11th Gen Intel(R) Core(TM) i5-1145G7 @ 2.60GHz"
  gpu: string;                     // "Intel(R) Iris(R) Xe Graphics"
  ramGb: number;                   // 7.8
  onBattery: boolean;
  screen: { width: number; height: number; refresh: number };
}

interface FlagInfo {
  name: string;                    // "DFIntTextureQualityOverride"
  kind: "bool" | "int";
  group: "Geometry" | "Rendering" | "Interface";
  description: string;             // one plain sentence
}

interface AppState {
  config: Config;
  install: InstallInfo;
  pc: PcInfo;
  allowlist: FlagInfo[];                  // the flags Roblox still reads
  effectiveFlags: Record<string, string>; // exactly what will be written to ClientAppSettings.json
  ignoredFlags: string[];                 // customFlags names that are not on the allowlist
  flagReport: { written: string[]; denied: string[]; checked: boolean }; // from Roblox's log at the last launch
  protocolRegistered: boolean;            // true when clicking Play on roblox.com opens Featherstrap
  appVersion: string;
}

interface ModsInfo {
  files: { path: string; sizeKb: number }[]; // paths relative to the Modifications folder, backslashes
  font: string | null;                       // file name of the custom font, if one is set
}

interface LaunchProgress {
  stage: "checking" | "downloading" | "installing" | "applying" | "starting" | "done" | "error";
  message: string;                 // plain sentence for the user
  fraction: number | null;         // 0..1 while downloading/installing, else null
}
```

## Commands (`invoke(name, args)`)

| Command | Args | Returns | Notes |
|---|---|---|---|
| `get_state` | – | `AppState` | No network. Fast. |
| `save_config` | `{ config: Config }` | `AppState` | Saves and returns the fresh state (effectiveFlags recalculated). |
| `apply_preset` | `{ preset: Preset }` | `AppState` | Overwrites `graphics` and `session` with the preset's values. `custom` is a no-op. |
| `check_update` | – | `InstallInfo` | Hits Roblox's version endpoint. May take a second or two. |
| `launch` | – | `void` | Starts update → apply → start Roblox. Progress arrives as `launch-progress` events. The app exits by itself about a second after `done`. |
| `flags_parse` | `{ text: string }` | `{ flags: Record<string,string>; skipped: string[] }` | Parses a pasted JSON flag list. Saves nothing. |
| `flags_read_file` | `{ path: string }` | same as `flags_parse` | Reads and parses a picked .json file. |
| `flags_export_text` | `{ includePresets: boolean }` | `string` | The user's flags (or everything written) as JSON. |
| `flags_export_file` | `{ path: string; includePresets: boolean }` | `void` | Saves that JSON to a .json path from the save dialog. |
| `list_processes` | – | `{ name: string; memoryMb: number; count: number }[]` | Running apps, biggest memory first, for the "slow down background apps" chooser. |
| `list_display_modes` | – | `{ width: number; height: number }[]` | Resolutions the screen supports, largest first. |
| `mods_list` | – | `ModsInfo` | |
| `mods_import` | `{ sourcePath: string; targetRelPath: string }` | `ModsInfo` | Copies a file into the Modifications folder at that relative path. |
| `mods_remove` | `{ relPath: string }` | `ModsInfo` | |
| `mods_set_font` | `{ sourcePath: string \| null }` | `ModsInfo` | `null` removes the custom font. |
| `set_protocol` | `{ enabled: boolean }` | `AppState` | Makes Featherstrap (or stock Roblox again) the handler for roblox.com's Play button. |
| `clean_cache` | – | `{ freedMb: number }` | Deletes old logs and old Roblox versions. |
| `open_folder` | `{ which: "mods" \| "logs" \| "install" }` | `void` | Opens it in Explorer. |

File picking uses `@tauri-apps/plugin-dialog` (`open({ filters })`) on the frontend.
Window minimize/close/drag use `@tauri-apps/api/window` (`getCurrentWindow()`), the window is frameless.

## Events

- `launch-progress` → `LaunchProgress`

## Launch window

When Roblox is started from roblox.com, the exe is run as `Featherstrap.exe -player "<uri>"`.
It opens a small frameless window (about 440×190) at `index.html#launch`. In that mode the
frontend shows only the launch progress view and listens for `launch-progress`; the backend
starts the launch by itself (the frontend does not call `launch`).

## Preset mod target paths

- Death sound: `content\sounds\ouch.ogg`
- Cursor: `content\textures\Cursors\KeyboardMouse\ArrowCursor.png` and `ArrowFarCursor.png`

## Home (the custom front page)

Featherstrap's own replacement for Roblox's home screen. All game data comes from Roblox's
public web services (no sign-in). The backend does every network call; the page only loads
thumbnail images, from `https://*.rbxcdn.com`.

```ts
interface Game {
  universeId: number;
  placeId: number;            // the place to launch
  name: string;               // already cleaned of emoji by the backend
  playing: number | null;     // players online now
  likePercent: number | null; // 0..100, share of votes that are likes
  icon: string | null;        // square thumbnail URL, or null if Roblox has none yet
  pinned: boolean;
}

interface GameDetail extends Game {
  description: string;        // plain text, may be long and contain line breaks
  creator: string;
  visits: number | null;
  favorites: number | null;
  maxPlayers: number | null;
  genre: string | null;
  wide: string | null;        // 16:9 thumbnail URL
  updated: string | null;     // ISO date of the last update
}

interface HomeFeed {
  recent: Game[];             // games launched through Featherstrap, newest first
  pinned: Game[];
  sorts: { id: string; title: string; games: Game[] }[]; // e.g. "Top Trending", up to 18 games each
  error: string | null;       // set when Roblox could not be reached; recent/pinned may still be filled
}
```

| Command | Args | Returns | Notes |
|---|---|---|---|
| `home_feed` | `{ refresh: boolean }` | `HomeFeed` | Cached for 10 minutes unless `refresh` is true. Can take a few seconds. |
| `home_search` | `{ query: string }` | `Game[]` | Up to 30 results. Empty query returns `[]`. |
| `home_game` | `{ universeId: number }` | `GameDetail` | |
| `home_pin` | `{ game: { universeId: number; placeId: number; name: string; icon: string \| null }; pinned: boolean }` | `Game[]` | Returns the new pinned list. |
| `home_forget` | `{ universeId: number }` | `Game[]` | Removes a game from recent. Returns the new recent list. |
| `launch_place` | `{ placeId: number }` | `void` | Starts Roblox straight into that game. Same `launch-progress` events as `launch`; the app exits about a second after `done`. |

`Config` gains `returnHome: boolean`: when on, leaving a game closes Roblox and reopens
Featherstrap on Home, so Roblox's own home screen is never shown.

## Roblox account on Home

Signing in happens on Roblox's own sign-in page, in a separate window the backend opens.
The frontend never sees a password or a cookie; it only gets the results below.

```ts
interface Account {
  userId: number;
  name: string;         // username
  displayName: string;
  avatar: string | null; // headshot URL on *.rbxcdn.com
}

interface Friend {
  userId: number;
  name: string;
  displayName: string;
  avatar: string | null;
  status: "offline" | "online" | "in-game" | "in-studio";
  location: string | null; // what Roblox says they are doing, e.g. a game name (emoji removed)
  placeId: number | null;  // set when they are in a game that can be joined
  serverId: string | null; // the server they are in, when Roblox shares it
}
```

`HomeFeed` gains:

```ts
  account: Account | null;          // null = not signed in
  friends: Friend[];                // in a game first, then online, then offline; empty when signed out
  favorites: Game[];                // the account's favorite games; empty when signed out
  recentSource: "account" | "local"; // "account": `recent` is Roblox's own recently played list;
                                     // "local": games launched through Featherstrap
```

| Command | Args | Returns | Notes |
|---|---|---|---|
| `account_sign_in` | – | `void` | Opens Roblox's sign-in page in its own window. When the user finishes, the window closes and `account-changed` fires. |
| `account_sign_out` | – | `void` | Forgets the session; `account-changed` fires. |
| `join_friend` | `{ placeId: number; serverId: string \| null }` | `void` | Starts Roblox into that friend's server (or just the game when `serverId` is null). Same `launch-progress` events as `launch_place`. |

Event `account-changed` (no payload): reload with `home_feed { refresh: true }`.

## Font library

Fonts come from Fontsource (open-source fonts, including the Google Fonts catalogue).

```ts
interface FontEntry {
  id: string;        // e.g. "figtree"
  family: string;    // "Figtree"
  category: string;  // "sans-serif" | "serif" | "display" | "handwriting" | "monospace" | other
}
```

| Command | Args | Returns | Notes |
|---|---|---|---|
| `fonts_list` | – | `FontEntry[]` | About 1,900 entries, sorted by family. Cached for a day. |
| `fonts_use` | `{ id: string }` | `ModsInfo` | Downloads that font and makes it Roblox's font. `ModsInfo.font` becomes the family name. Needs Roblox installed once. |

To preview a font, the page may load
`https://cdn.jsdelivr.net/fontsource/fonts/{id}@latest/latin-400-normal.woff2` with the
FontFace API (the CSP allows that host for fonts). Load previews only for rows on screen.
`mods_set_font { sourcePath: null }` still removes the font; choosing a file still works.

## Cursor presets

```ts
interface CursorPreset {
  id: string;          // "dot", "ring", ...
  name: string;
  description: string;
  preview: string;     // data: URL of the cursor picture (transparent PNG, 64x64)
}
```

| Command | Args | Returns | Notes |
|---|---|---|---|
| `cursors_list` | – | `CursorPreset[]` | Built into the app. |
| `cursors_use` | `{ id: string \| null }` | `ModsInfo` | Sets that cursor (both of Roblox's arrow files), or removes it with `null`. |

`ModsInfo` gains `cursor: string | null`: the preset id in use, `"custom"` for a file the
user picked, or `null` for Roblox's own cursor.

## Updates

The app updates itself. On start the backend checks for a newer version and, if there is
one, installs it and restarts. The page only shows what is happening.

Event `update-status` → `{ state: "checking" | "none" | "downloading" | "installing" | "error"; version: string | null; message: string | null }`.
`AppState.appVersion` is the running version.

## Texture packs (looks)

A pack is a named look with three parts, none touching the Roblox process: a graphics
flavour (allowlisted flags + Roblox settings, applied at launch), an optional texture set
(files laid over the version folder), and a screen-effect profile drawn by the overlay,
live. Switching packs in game changes the effect instantly; graphics and textures apply at
the next launch.

```ts
interface Pack {
  id: string;          // "potato" ... "max"
  name: string;
  tier: number;        // 0 (most potato) .. 10 (max quality), for ordering
  cost: "free" | "light" | "medium" | "heavy"; // rough FPS cost of its effects
  description: string;
}
```

`Config` gains `pack: string` (a pack id; default "classic"). Setting it goes through
`save_config` like any other setting. Choosing the Maximum preset forces `pack: "potato"`,
`motionBlur.enabled: false` and `overlay.enabled: false`.

| Command | Args | Returns | Notes |
|---|---|---|---|
| `packs_list` | – | `Pack[]` | Built in, lowest tier first. |

### Overlay effect profile and live state

The watcher hands the overlay each pack's effect profile; it also writes
`pack_state.json` in the data folder, which the overlay watches so an in-game change
takes effect without a relaunch:

```jsonc
// pack_state.json
{ "pack": "dreamy", "motionBlur": true, "blurStrength": 0.5,
  "effect": { "exposure": 0.1, "contrast": 0, "saturation": 0.18, "temperature": 0,
              "tint": [0.03,-0.01,0.04], "vignette": 0.2, "sharpen": 0, "bloom": 0.55,
              "bloomThreshold": 0.68, "softness": 0.14, "grain": 0 } }
```

All effect values are centred so every default is "do nothing". The overlay applies them
as post-processing over the captured frame (grading in one pass; bloom adds passes). When
the user picks a pack or toggles motion blur in the in-game panel, the overlay writes the
new `pack` / `motionBlur` back into `pack_state.json`; the watcher mirrors the pack id into
`config.json` so it sticks next launch.

### In-game panel

The overlay draws one collapsible panel over the game: the performance readout (FPS, frame
time, 1% low, CPU, GPU, RAM, a frame-time graph), a motion-blur on/off toggle, and the pack
list (click to switch). A small arrow tab at the screen edge expands or collapses it, and a
hotkey shows or hides it. Collapsed, only the arrow takes clicks; expanded, the panel takes
clicks and the rest stays click-through to the game.
