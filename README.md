# Featherstrap

A light launcher for the official Roblox client on Windows, built for weak PCs. Rust + Tauri.

Featherstrap downloads the client from Roblox's own servers, writes the settings Roblox still
honours, tunes Windows for the length of the play session, starts the game, and gets out of the
way. It never modifies, injects into or reads the memory of the Roblox client.

Featherstrap is not made by, endorsed by or affiliated with Roblox Corporation.

## Install

Download the setup file from the [latest release](https://github.com/bobblyionized/Featherstrap/releases/latest)
and run it. After that the app updates itself: each time it starts it checks for a newer
release, verifies its signature, installs it and restarts.

## What it does

- **Home**: its own front page in place of Roblox's. Live games, search, pinned games, and one
  click straight into a game. Sign in to Roblox (on Roblox's own page) to see your friends, your
  favorites and your recently played games. Leaving a game brings you back here.
- **Installs and updates Roblox** from Roblox's CDN (every package is checksum-verified).
- **Performance presets**, from Off to Maximum: allowlisted flags, a frame limit up to "No
  limit", and session-only Windows tuning (priority, power mode, Game Mode, a lower screen
  resolution while playing, pausing chosen background apps). Everything is put back when
  Roblox closes, and at the next start if the app was killed.
- **Flag editor**: add, edit, search, import and export flags as JSON. Roblox only uses the
  flags on its allowlist; the editor reads Roblox's log and shows which ones it denied.
- **Motion blur**: frame blending drawn over the Roblox window from outside, with trails that
  last the same time at any frame rate.
- **Performance readout**: FPS, frame time, CPU, graphics and memory use in a corner.
- **Mods**: a font from a library of about 2,000 open-source fonts (Fontsource), built-in
  cursors, your own death sound, or any content file.
- **More than one Roblox window** (unofficial).

## Layout

```
crates/core      fs-core: all launcher logic, unit-tested, no UI
crates/overlay   fs-overlay: motion blur + readout (Windows.Graphics.Capture, D3D11)
app/             UI (plain TypeScript + Vite)
app/src-tauri    the exe: launcher window, `-player` launch window, `--watcher` session process
data/            flag allowlist, built-in cursors
tools/           scripts that generate bundled assets
docs/            contract between UI and backend, overlay notes
```

One exe, three modes: no arguments opens the launcher; `-player "<uri>"` is what roblox.com's
Play button runs; `--watcher` is the small process that stays alive while Roblox runs.

Data lives in `%LOCALAPPDATA%\com.featherstrap.app` (Roblox versions, mods, config, log).

## Build

```
cd app
npm install
npm run tauri build
```

Release builds are signed for the updater, so a local `tauri build` needs
`TAURI_SIGNING_PRIVATE_KEY` set (the maintainer's key; see `.github/workflows/release.yml`).
`npm run tauri build -- --no-bundle` builds just the exe without it.

Tests: `cargo test -p fs-core -p fs-overlay`.
Developer tool: `cargo run -p fs-core --example fsctl -- check`.

## Privacy

Featherstrap talks to Roblox's servers (client downloads, public game lists, and your own
account's friends, favorites and recently played when you sign in), to Fontsource's CDN for
fonts you pick, and to GitHub for updates. Your Roblox session stays on your PC and is only
ever sent to roblox.com.
